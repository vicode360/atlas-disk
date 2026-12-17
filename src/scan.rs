#[path = "scan/identity.rs"]
pub mod identity;
#[path = "scan/patch.rs"]
mod patch;
use identity::{Anchor, Key};
use rayon::prelude::*;
use std::{
    cell::RefCell,
    collections::HashSet,
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc, RwLock,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*};

pub const ROOT: usize = 1;
// IDs come from NTFS. Keep the index keyed and fast for large volumes.
type IdSet = HashSet<i64, ahash::RandomState>;
type Location = (usize, usize);
type LinkIndex = std::collections::HashMap<u64, Vec<Location>>;

#[derive(Default)]
pub struct Stats {
    pub first_bytes_us: AtomicUsize,
    pub errors: AtomicUsize,
    pub issues: std::sync::Mutex<Vec<(std::path::PathBuf, String)>>,
    pub skipped: AtomicUsize,
    pub cancel: AtomicBool,
    next: AtomicUsize,
}
pub const ISSUE_LIMIT: usize = 160;
impl Stats {
    fn issue(&self, path: &Path, reason: impl ToString) {
        if self.errors.fetch_add(1, Relaxed) < ISSUE_LIMIT {
            self.issues
                .lock()
                .unwrap()
                .push((path.to_owned(), reason.to_string()));
        }
    }
}
struct Raw {
    name: Box<str>,
    size: u64,
    logical: u64,
    attributes: u32,
    id: i64,
    modified: i64,
    branch: usize,
}
#[derive(Clone, Default)]
pub struct Node {
    pub name: Box<str>,
    pub size: u64,
    // Keep the actual allocation even when a hard link earns no map area.
    pub allocated: u64,
    #[allow(dead_code)]
    pub logical: u64,
    #[allow(dead_code)]
    pub attributes: u32,
    pub modified: i64,
    pub files: u64,
    pub dir: usize,
    pub identity: u64,
}
#[derive(Default)]
pub struct Branch {
    pub fully_enumerated: bool,
    pub parent: Option<(usize, usize)>,
    pub nodes: Vec<Node>,
}
#[derive(Default)]
pub struct Tree {
    pub anchor: Option<Anchor>,
    pub complete: bool,
    pub branches: Vec<Branch>,
    pub size: u64,
    pub files: u64,
    pub dirs: usize,
    pub(crate) links: LinkIndex,
}
pub type Shared = RwLock<Tree>;
thread_local! {static BUF:RefCell<Vec<u64>>=RefCell::new(vec![0;8192]);}
fn list(
    path: &Path,
    s: &Stats,
    nodes: &mut Vec<Raw>,
    expected: Option<Key>,
    verified: &mut bool,
) -> std::io::Result<()> {
    let f = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if let Some(expected) = expected {
        if Key::read(&f)? != expected {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    BUF.with_borrow_mut(|buf| loop {
        if s.cancel.load(Relaxed) {
            return Ok(());
        }
        let base = buf.as_mut_ptr().cast::<u8>();
        // Windows returns 8-byte aligned records with a variable UTF-16 suffix.
        if unsafe {
            GetFileInformationByHandleEx(
                f.as_raw_handle(),
                FileIdBothDirectoryInfo,
                base.cast(),
                65536,
            )
        } == 0
        {
            let e = std::io::Error::last_os_error();
            return if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                Ok(())
            } else {
                Err(e)
            };
        }
        let mut off = 0usize;
        loop {
            if !off.is_multiple_of(8) || off + size_of::<FILE_ID_BOTH_DIR_INFO>() > 65536 {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let r = unsafe { &*base.add(off).cast::<FILE_ID_BOTH_DIR_INFO>() };
            let start = off + std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            let len = r.FileNameLength as usize;
            if start + len > 65536 || !len.is_multiple_of(2) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let raw = unsafe { std::slice::from_raw_parts(base.add(start).cast::<u16>(), len / 2) };
            if raw != [46] && raw != [46, 46] {
                let dir = r.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
                if r.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    *verified = false;
                    s.skipped.fetch_add(1, Relaxed);
                } else if let Ok(name) = String::from_utf16(raw) {
                    nodes.push(Raw {
                        name: name.into(),
                        size: r.AllocationSize.max(0) as u64,
                        logical: r.EndOfFile.max(0) as u64,
                        attributes: r.FileAttributes,
                        id: r.FileId,
                        modified: r.LastWriteTime,
                        branch: usize::from(dir),
                    });
                } else {
                    *verified = false;
                    s.issue(path, "Invalid filename in this folder");
                }
            }
            if r.NextEntryOffset == 0 {
                break;
            }
            off += r.NextEntryOffset as usize;
        }
    })
}

// A parent is sent before its children. Stable directory IDs and entry offsets
// let the UI keep multiple branches open while unrelated subtrees are arriving.
type Batch = (usize, Vec<Raw>, bool);
fn walk(
    path: &Path,
    id: usize,
    s: &Stats,
    tx: &mpsc::SyncSender<Batch>,
    depth: usize,
    expected: Option<Key>,
) {
    if s.cancel.load(Relaxed) {
        return;
    }
    let mut nodes = Vec::new();
    let mut verified = true;
    if depth > 512 {
        verified = false;
        s.issue(path, "Folder depth limit reached");
    } else if let Err(err) = list(path, s, &mut nodes, expected, &mut verified) {
        verified = false;
        if err.kind() == std::io::ErrorKind::PermissionDenied {
            s.issue(path, "Access denied by Windows");
        } else {
            s.issue(path, err);
        }
    }
    let mut dirs = Vec::new();
    for row in &mut nodes {
        if row.branch != 0 {
            let child = s.next.fetch_add(1, Relaxed) + ROOT + 1;
            row.branch = child;
            dirs.push((
                child,
                path.join(&*row.name),
                expected.map(|prev| Key {
                    volume: prev.volume,
                    id: row.id as u64,
                    directory: true,
                }),
            ));
        }
    }
    if tx.send((id, nodes, verified)).is_err() {
        return;
    }
    if dirs.is_empty() {
        return;
    }
    dirs.into_par_iter()
        .for_each(|(child, p, key)| walk(&p, child, s, tx, depth + 1, key));
}
impl Tree {
    // Directory index entries of distinct hard links can retain different
    // allocation and time values after writing through only one alias. Ask
    // the currently pinned file for common metadata and give one stable
    // pathname (rather than the first parallel enumeration) the allocation.
    fn settle_links(&mut self, root: &Path, stats: &Stats) {
        if self.links.is_empty() {
            return;
        }
        let Some(anchor) = self.anchor.clone() else {
            return;
        };
        let Some(root_key) = anchor.chain.last().copied() else {
            return;
        };
        let mut aliases =
            std::collections::HashMap::<u64, Vec<(usize, usize, std::path::PathBuf)>>::new();
        for (branch, b) in self.branches.iter().enumerate().skip(ROOT) {
            if stats.cancel.load(Relaxed) {
                return;
            }
            for (slot, n) in b
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.dir == 0 && self.links.contains_key(&n.identity))
            {
                let mut current = branch;
                let mut parts = vec![n.name.as_ref()];
                while let Some((parent, offset)) = self.branches[current].parent {
                    parts.push(self.branches[parent].nodes[offset].name.as_ref());
                    current = parent;
                }
                let mut full = root.to_owned();
                full.extend(parts.into_iter().rev());
                aliases
                    .entry(n.identity)
                    .or_default()
                    .push((branch, slot, full));
            }
        }
        // Resolve independent file identities concurrently. Attribution and
        // ancestor totals remain single-writer and deterministic.
        let resolved: Vec<_> = aliases
            .into_par_iter()
            .map(|(id, mut group)| {
                if stats.cancel.load(Relaxed) {
                    return (id, group, None);
                }
                group.sort_unstable_by(|a, b| a.2.cmp(&b.2));
                let key = Key {
                    volume: root_key.volume,
                    id,
                    directory: false,
                };
                let info = group.iter().find_map(|(_, _, path)| {
                    use std::os::windows::fs::MetadataExt;
                    let handle = identity::attributes(path).ok()?;
                    let (actual, metadata) = Key::with_metadata(&handle).ok()?;
                    if actual != key || !anchor.matches(path, &handle) {
                        return None;
                    }
                    let mut data = FILE_STANDARD_INFO::default();
                    // SAFETY: output exactly matches the info class and the handle remains live.
                    if unsafe {
                        GetFileInformationByHandleEx(
                            handle.as_raw_handle(),
                            FileStandardInfo,
                            std::ptr::from_mut(&mut data).cast(),
                            size_of::<FILE_STANDARD_INFO>() as u32,
                        )
                    } == 0
                    {
                        return None;
                    }
                    if data.DeletePending || data.NumberOfLinks < 2 {
                        return None;
                    }
                    let mtime = i64::try_from(metadata.last_write_time()).ok()?;
                    Some((
                        data.AllocationSize.max(0) as u64,
                        data.EndOfFile.max(0) as u64,
                        mtime,
                    ))
                });
                (id, group, info)
            })
            .collect();
        for (id, group, info) in resolved {
            if stats.cancel.load(Relaxed) {
                return;
            }
            self.links
                .insert(id, group.iter().map(|&(b, s, _)| (b, s)).collect());
            let Some((allocated, logical, modified)) = info else {
                for (branch, _, path) in group {
                    self.branches[branch].fully_enumerated = false;
                    stats.issue(&path, "Hard link allocation could not be verified");
                }
                continue;
            };
            // First undo attribution from progressive merging for every alias.
            for (branch, slot, _) in &group {
                let n = &mut self.branches[*branch].nodes[*slot];
                let before = std::mem::take(&mut n.size);
                n.allocated = allocated;
                n.logical = logical;
                n.modified = modified;
                self.move_bytes(*branch, before, 0);
            }
            let (branch, slot, _) = group[0];
            self.branches[branch].nodes[slot].size = allocated;
            self.move_bytes(branch, 0, allocated);
        }
    }

    fn move_bytes(&mut self, mut branch: usize, before: u64, after: u64) {
        self.size = self.size - before + after;
        while let Some((parent, slot)) = self.branches[branch].parent {
            let n = &mut self.branches[parent].nodes[slot];
            n.size = n.size - before + after;
            branch = parent;
        }
    }

    fn merge(&mut self, (id, rows, verified): Batch, seen: &mut IdSet) {
        let mut bytes = 0;
        let mut count = 0;
        let mut children = Vec::with_capacity(rows.len());
        if rows.len() > 128 {
            seen.reserve(rows.len());
        }
        for row in rows {
            if row.branch != 0 {
                let d = row.branch;
                if self.branches.len() <= d {
                    self.branches.resize_with(d + 1, Branch::default);
                }
                self.branches[d].parent = Some((id, children.len()));
                children.push(Node {
                    name: row.name,
                    identity: row.id as u64,
                    dir: d,
                    size: 0,
                    allocated: 0,
                    modified: row.modified,
                    logical: row.logical,
                    attributes: row.attributes,
                    files: 0,
                });
            } else {
                let size = if row.id == 0 || seen.insert(row.id) {
                    row.size
                } else {
                    self.links.entry(row.id as u64).or_default();
                    0
                };
                bytes += size;
                count += 1;
                children.push(Node {
                    name: row.name,
                    identity: row.id as u64,
                    dir: 0,
                    size,
                    allocated: row.size,
                    modified: row.modified,
                    logical: row.logical,
                    attributes: row.attributes,
                    files: 1,
                });
            }
        }
        self.branches[id].fully_enumerated = verified;
        self.branches[id].nodes = children;
        self.dirs += 1;
        self.files += count;
        self.size += bytes;
        if count == 0 {
            return;
        }
        let mut p = id;
        while let Some((parent, slot)) = self.branches[p].parent {
            let entry = &mut self.branches[parent].nodes[slot];
            entry.size += bytes;
            entry.files += count;
            p = parent;
        }
    }
}
pub fn scan(path: &Path, s: &Stats, threads: usize, tree: &Shared) {
    scan_bound(path, s, threads, tree, None);
}

pub fn scan_bound(
    path: &Path,
    s: &Stats,
    threads: usize,
    tree: &Shared,
    previous: Option<&Anchor>,
) -> bool {
    let started = Instant::now();
    let (tx, rx) = mpsc::sync_channel(1024);
    let anchor = Anchor::capture(path);
    if previous.is_some() && previous != anchor.as_ref() {
        tree.write()
            .unwrap()
            .branches
            .resize_with(2, Branch::default);
        s.issue(path, "Selected location changed. Choose it again.");
        return false;
    }
    let expected = anchor.as_ref().and_then(|a| a.chain.last().copied());
    {
        let mut t = tree.write().unwrap();
        t.anchor = anchor;
        t.complete = false;
        t.branches.resize_with(2, Branch::default);
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(16 << 20)
        .build()
        .unwrap();
    std::thread::scope(|scope| {
        let workers = &pool;
        scope.spawn(move || {
            workers.install(|| walk(path, ROOT, s, &tx, 0, expected));
        });
        let mut seen = IdSet::default();
        let mut first = true;
        while let Ok(batch) = rx.recv() {
            if s.cancel.load(Relaxed) {
                break;
            }
            let mut out = tree.write().unwrap();
            out.merge(batch, &mut seen);
            let t = Instant::now();
            for b in rx.try_iter().take(127) {
                out.merge(b, &mut seen);
                if t.elapsed() > Duration::from_millis(2) {
                    break;
                }
            }
            if first && out.size > 0 {
                s.first_bytes_us
                    .store(started.elapsed().as_micros().max(1) as usize, Relaxed);
                first = false;
            }
        }
        drop(rx);
    });
    let mut tree = tree.write().unwrap();
    if !s.cancel.load(Relaxed) && !tree.links.is_empty() {
        let t: &mut Tree = &mut tree;
        pool.install(|| t.settle_links(path, s));
    }
    tree.complete = !s.cancel.load(Relaxed);
    true
}

// Re-read dirty subtrees with the same directory primitive as a full scan.
// All untouched leaves come from the last complete tree. Rebuild allocation
// attribution over the whole resulting set so hard links crossing branch
// boundaries are counted once even when either link was renamed or removed.
pub fn reconcile(
    root: &Path,
    old: &Tree,
    parents: &std::collections::BTreeSet<std::path::PathBuf>,
    anchor: &Anchor,
    stats: &Stats,
) -> Option<Tree> {
    if !old.complete
        || old.anchor.as_ref() != Some(anchor)
        || Anchor::capture(root).as_ref() != Some(anchor)
    {
        return None;
    }
    let mut dirty = HashSet::new();
    for path in parents {
        let mut branch = ROOT;
        for part in path.components() {
            let std::path::Component::Normal(name) = part else {
                return None;
            };
            let Some(child) = old
                .branches
                .get(branch)?
                .nodes
                .iter()
                .find(|n| n.dir != 0 && name == std::ffi::OsStr::new(n.name.as_ref()))
            else {
                break;
            };
            branch = child.dir;
        }
        // If a directory no longer exists in the old tree, refresh the
        // deepest old ancestor rather than trying to infer its children.
        dirty.insert(branch);
    }
    if dirty.is_empty() {
        return None;
    }
    let mut fresh = Tree {
        anchor: Some(anchor.clone()),
        ..Tree::default()
    };
    fresh.branches.resize_with(ROOT + 1, Branch::default);
    struct Rebuild<'a> {
        old: &'a Tree,
        fresh: &'a mut Tree,
        dirty: HashSet<usize>,
        allocated: IdSet,
        sightings: std::collections::HashMap<i64, bool>,
        next: usize,
        volume: u64,
        stats: &'a Stats,
    }
    impl Rebuild<'_> {
        fn branch(
            &mut self,
            path: &mut std::path::PathBuf,
            id: usize,
            old_id: usize,
            key: Key,
            forced: bool,
            depth: usize,
        ) -> Option<()> {
            if self.stats.cancel.load(Relaxed) || depth > 512 {
                return None;
            }
            let read = forced || self.dirty.contains(&old_id);
            let mut rows = Vec::new();
            let verified = if read {
                let mut verified = true;
                list(path, self.stats, &mut rows, Some(key), &mut verified).ok()?;
                if !forced && id != ROOT {
                    // A child's create/rename changes the directory's own
                    // timestamp. Its row is in the untouched parent, so refresh
                    // that row too without scanning the other subtrees.
                    use std::os::windows::fs::MetadataExt;
                    let handle = identity::attributes(path).ok()?;
                    if Key::read(&handle).ok()? != key {
                        return None;
                    }
                    let meta = handle.metadata().ok()?;
                    let (parent, slot) = self.fresh.branches.get(id)?.parent?;
                    let entry = self.fresh.branches.get_mut(parent)?.nodes.get_mut(slot)?;
                    entry.modified = meta.last_write_time() as i64;
                    entry.attributes = meta.file_attributes();
                }
                if self.stats.cancel.load(Relaxed) {
                    return None;
                }
                verified
            } else {
                let old = self.old.branches.get(old_id)?;
                rows = old
                    .nodes
                    .iter()
                    .map(|n| Raw {
                        name: n.name.clone(),
                        size: n.allocated,
                        logical: n.logical,
                        attributes: n.attributes,
                        id: n.identity as i64,
                        modified: n.modified,
                        branch: n.dir,
                    })
                    .collect();
                old.fully_enumerated
            };
            let mut children = Vec::new();
            for n in &mut rows {
                if n.branch != 0 {
                    let slot = self.next;
                    self.next = self.next.checked_add(1)?;
                    children.push((slot, n.branch, n.name.clone(), n.id as u64));
                    n.branch = slot;
                } else if self
                    .sightings
                    .insert(n.id, read)
                    .is_some_and(|was_read| was_read != read)
                {
                    // A change to one hard-link alias can also modify metadata or
                    // allocated bytes on an alias outside the dirty subtree.
                    // Freshly scan both before attributing bytes or exposing rows.
                    return None;
                }
            }
            self.fresh.merge((id, rows, verified), &mut self.allocated);
            for (slot, child, name, identity) in children {
                path.push(name.as_ref());
                self.branch(
                    path,
                    slot,
                    child,
                    Key {
                        volume: self.volume,
                        id: identity,
                        directory: true,
                    },
                    read,
                    depth + 1,
                )?;
                path.pop();
            }
            Some(())
        }
    }
    let key = *anchor.chain.last()?;
    Rebuild {
        old,
        fresh: &mut fresh,
        dirty,
        allocated: IdSet::default(),
        sightings: std::collections::HashMap::new(),
        next: ROOT + 1,
        volume: key.volume,
        stats,
    }
    .branch(&mut root.to_path_buf(), ROOT, ROOT, key, false, 0)?;
    if stats.cancel.load(Relaxed) || Anchor::capture(root).as_ref() != Some(anchor) {
        return None;
    }
    fresh.settle_links(root, stats);
    if stats.cancel.load(Relaxed) || Anchor::capture(root).as_ref() != Some(anchor) {
        return None;
    }
    fresh.complete = true;
    Some(fresh)
}

#[cfg(test)]
mod verify {
    use super::*;
    #[test]
    fn live_parent_totals_and_links() {
        let mut t = Tree::default();
        t.branches.resize_with(2, Branch::default);
        let mut ids = IdSet::default();
        let entry = |name: &str, dir: bool, id, size| Raw {
            name: name.into(),
            branch: if dir { id as usize } else { 0 },
            id,
            modified: 0,
            logical: size,
            attributes: 0,
            size,
        };
        t.merge(
            (
                1,
                vec![entry("A", true, 2, 0), entry("B", true, 3, 0)],
                true,
            ),
            &mut ids,
        );
        t.merge(
            (
                2,
                vec![entry("C", true, 4, 0), entry("one", false, 50, 4096)],
                true,
            ),
            &mut ids,
        );
        assert_eq!(t.branches[1].nodes[0].size, 4096);
        t.merge((4, vec![entry("two", false, 80, 8192)], true), &mut ids);
        assert_eq!(t.branches[1].nodes[0].size, 12288);
        assert_eq!(t.branches[1].nodes[0].files, 2);
        t.merge((3, vec![entry("dup", false, 50, 4096)], true), &mut ids);
        assert_eq!(t.size, 12288);
        assert_eq!(t.files, 3);
    }
    #[test]
    fn fixed_ntfs_root_chain() {
        let dir = std::env::current_dir().unwrap();
        let anchor = Anchor::capture(&dir).expect("local fixed NTFS test workspace");
        assert_eq!(anchor.chain.len(), dir.ancestors().count());
        assert!(anchor
            .chain
            .iter()
            .all(|key| key.volume == anchor.chain[0].volume && key.directory && key.id != 0));
        let file = identity::attributes(&dir).unwrap();
        assert!(anchor.matches(&dir, &file));
        assert!(!anchor.matches(&dir.join("not-the-same-path"), &file));
    }
    #[test]
    fn automatic_refresh_cannot_follow_a_remapped_root() {
        let dir = std::env::current_dir().unwrap();
        let mut previous = Anchor::capture(&dir).unwrap();
        previous.chain[0].volume ^= 1;
        let data = Shared::default();
        let stats = Stats::default();
        assert!(!scan_bound(&dir, &stats, 1, &data, Some(&previous)));
        let tree = data.read().unwrap();
        assert_eq!(tree.dirs, 0);
        assert!(!tree.complete);
        assert_eq!(stats.errors.load(Relaxed), 1);
    }
    #[test]
    fn disk_read() {
        let tmp = std::env::temp_dir().join(format!("atlas-ntfs-{}", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        let f = tmp.join("um teste ã.bin");
        std::fs::write(&f, vec![33u8; 65536]).unwrap();
        let tree = Shared::default();
        scan(&tmp, &Stats::default(), 1, &tree);
        let single = tree.read().unwrap().size;
        assert!(single > 0);
        std::fs::hard_link(&f, tmp.join("outro")).unwrap();
        let two = Shared::default();
        scan(&tmp, &Stats::default(), 4, &two);
        assert_eq!(two.read().unwrap().size, single);
        std::fs::remove_file(f).unwrap();
        std::fs::remove_file(tmp.join("outro")).unwrap();
        std::fs::remove_dir(tmp).unwrap();
    }
    #[test]
    fn cancellation_stops_reader() {
        let s = Stats::default();
        s.cancel.store(true, Relaxed);
        let out = Shared::default();
        scan(Path::new("."), &s, 3, &out);
        assert_eq!(out.read().unwrap().dirs, 0);
    }
}
