//! macOS volume enumeration for the shared Atlas treemap.
#[path = "scan/bulk.rs"]
mod bulk;
#[path = "../../../src/scan/patch.rs"]
mod patch;

use rayon::prelude::*;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, File, Metadata, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};

pub const ROOT: usize = 1;
// Darwin SF_DATALESS. Do not hydrate iCloud placeholders when comparing files.
pub const DATALESS: u32 = 0x40000000;
pub const ISSUE_LIMIT: usize = 160;
const MAX_DEPTH: usize = 512;

type Location = (usize, usize);
type LinkIndex = HashMap<u64, Vec<Location>>;

include!("../../../src/tree.rs");

pub type Shared = RwLock<Tree>;

#[derive(Default)]
pub struct Tree {
    pub anchor: Option<identity::Anchor>,
    pub complete: bool,
    pub branches: Vec<Branch>,
    pub size: u64,
    pub files: u64,
    pub dirs: usize,
    pub(crate) links: LinkIndex,
}

#[derive(Default)]
pub struct Stats {
    pub first_bytes_us: AtomicUsize,
    pub errors: AtomicUsize,
    pub issues: Mutex<Vec<(PathBuf, String)>>,
    pub skipped: AtomicUsize,
    pub cancel: AtomicBool,
    pub processed: AtomicUsize,
    next: AtomicUsize,
}

impl Stats {
    fn issue(&self, path: &Path, reason: impl ToString) {
        if self.errors.fetch_add(1, Relaxed) < ISSUE_LIMIT {
            if let Ok(mut issues) = self.issues.lock() {
                issues.push((path.to_owned(), reason.to_string()));
            }
        }
    }
}

struct Raw {
    name: Box<str>,
    size: u64,
    logical: u64,
    attributes: u32,
    id: u64,
    modified: i64,
    branch: usize,
}

pub mod identity {
    use super::*;
    #[derive(Clone, PartialEq, Eq)]
    pub struct Anchor {
        pub base: PathBuf,
        pub device: u64,
        pub(crate) inode: u64,
    }
    impl Anchor {
        pub fn capture(root: &Path) -> Option<Self> {
            let m = fs::symlink_metadata(root).ok()?;
            m.is_dir().then(|| Self {
                base: root.to_owned(),
                device: m.dev(),
                inode: m.ino(),
            })
        }
        pub fn cache_binding(&self) -> Option<Vec<u8>> {
            let mut bytes = Vec::from(b"macOS-v1".as_slice());
            bytes.extend(self.device.to_le_bytes());
            bytes.extend(self.inode.to_le_bytes());
            bytes.extend(self.base.as_os_str().as_encoded_bytes());
            Some(bytes)
        }
        pub fn matches(&self, path: &Path, inode: u64) -> bool {
            if Self::capture(&self.base).as_ref() != Some(self) {
                return false;
            }
            let Ok(rel) = path.strip_prefix(&self.base) else {
                return false;
            };
            if rel.as_os_str().is_empty() {
                return false;
            }
            let mut cur = self.base.clone();
            let mut last = None;
            for comp in rel.components() {
                let Component::Normal(name) = comp else {
                    return false;
                };
                cur.push(name);
                let Ok(m) = fs::symlink_metadata(&cur) else {
                    return false;
                };
                if m.is_symlink() || m.dev() != self.device {
                    return false;
                }
                last = Some(m);
            }
            last.is_some_and(|m| m.ino() == inode && m.dev() == self.device && !m.is_symlink())
        }
    }
}

pub(crate) fn stamp(m: &Metadata) -> i64 {
    // Same 100 ns units and epoch used by the cross-platform age filter.
    116_444_736_000_000_000i64
        .saturating_add(m.mtime().saturating_mul(10_000_000))
        .saturating_add(m.mtime_nsec() / 100)
}

pub(crate) fn flags(m: &Metadata) -> u32 {
    std::os::macos::fs::MetadataExt::st_flags(m)
}

pub fn checked_file(
    anchor: &identity::Anchor,
    path: &Path,
    id: u64,
    size: u64,
    modified: i64,
) -> Option<File> {
    let valid = |m: &Metadata| {
        m.is_file()
            && m.dev() == anchor.device
            && m.ino() == id
            && flags(m) & DATALESS == 0
            && m.len() == size
            && stamp(m) == modified
    };
    if !valid(&fs::symlink_metadata(path).ok()?) || !anchor.matches(path, id) {
        return None;
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    valid(&f.metadata().ok()?).then_some(f)
}

// A parent is sent before its children. Stable directory IDs and entry offsets
// let the UI keep multiple branches open while unrelated subtrees are arriving.
type Batch = (usize, Vec<Raw>, bool);

fn walk(
    path: &Path,
    id: usize,
    anchor: &identity::Anchor,
    expected_inode: u64,
    stats: &Stats,
    tx: &mpsc::SyncSender<Batch>,
    depth: usize,
) {
    if stats.cancel.load(Relaxed) {
        return;
    }
    let mut nodes = Vec::new();
    let mut verified = true;
    if depth > MAX_DEPTH {
        verified = false;
        stats.issue(path, "Folder depth limit reached");
    } else if let Err(err) = bulk::list(
        path,
        anchor,
        expected_inode,
        stats,
        &mut nodes,
        &mut verified,
    ) {
        verified = false;
        if err.kind() == io::ErrorKind::PermissionDenied {
            stats.issue(path, "Access denied by macOS");
        } else {
            stats.issue(path, err);
        }
    }
    stats.processed.fetch_add(nodes.len(), Relaxed);
    let mut dirs = Vec::new();
    for row in &mut nodes {
        if row.branch != 0 {
            let child = stats.next.fetch_add(1, Relaxed) + ROOT + 1;
            row.branch = child;
            dirs.push((child, path.join(&*row.name), row.id));
        }
    }
    if tx.send((id, nodes, verified)).is_err() || dirs.is_empty() {
        return;
    }
    dirs.into_par_iter().for_each(|(child, p, child_inode)| {
        walk(&p, child, anchor, child_inode, stats, tx, depth + 1)
    });
}

impl Tree {
    fn move_bytes(&mut self, mut branch: usize, before: u64, after: u64) {
        self.size = self.size - before + after;
        while let Some((parent, slot)) = self.branches[branch].parent {
            let n = &mut self.branches[parent].nodes[slot];
            n.size = n.size - before + after;
            branch = parent;
        }
    }

    fn merge(&mut self, (id, rows, verified): Batch, first_seen: &mut HashMap<u64, Location>) {
        let mut bytes = 0u64;
        let mut count = 0u64;
        let mut children = Vec::with_capacity(rows.len());
        if rows.len() > 128 {
            first_seen.reserve(rows.len());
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
                    identity: row.id,
                    dir: d,
                    size: 0,
                    allocated: 0,
                    modified: row.modified,
                    logical: row.logical,
                    attributes: row.attributes,
                    files: 0,
                });
            } else {
                let slot = children.len();
                let size = if row.id == 0 {
                    row.size
                } else if let Some(&orig) = first_seen.get(&row.id) {
                    let group = self.links.entry(row.id).or_insert_with(|| vec![orig]);
                    group.push((id, slot));
                    0
                } else {
                    first_seen.insert(row.id, (id, slot));
                    row.size
                };
                bytes += size;
                count += 1;
                children.push(Node {
                    name: row.name,
                    identity: row.id,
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

#[cfg(test)]
pub fn scan(root: &Path, stats: &Stats, workers: usize, out: &Shared) {
    scan_bound(root, stats, workers, out, None);
}

pub fn scan_bound(
    root: &Path,
    stats: &Stats,
    workers: usize,
    out: &Shared,
    previous: Option<&identity::Anchor>,
) -> bool {
    if stats.cancel.load(Relaxed) {
        return false;
    }
    let started = Instant::now();
    let anchor = identity::Anchor::capture(root);
    if previous.is_some() && previous != anchor.as_ref() {
        if let Ok(mut t) = out.write() {
            t.branches.resize_with(2, Branch::default);
            t.complete = false;
        }
        stats.issue(root, "Selected location changed. Choose it again.");
        return false;
    }
    let Some(anchor) = anchor else {
        stats.issue(root, "Selected location changed. Choose it again.");
        return false;
    };

    let threads = if workers == 0 {
        std::thread::available_parallelism()
            .map_or(6, usize::from)
            .clamp(4, 12)
    } else {
        workers
    };

    {
        let mut t = out.write().expect("tree rwlock poisoned");
        t.anchor = Some(anchor.clone());
        t.complete = false;
        t.size = 0;
        t.files = 0;
        t.dirs = 0;
        t.links.clear();
        t.branches.clear();
        t.branches.resize_with(2, Branch::default);
    }

    let (tx, rx) = mpsc::sync_channel::<Batch>(1024);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(8 << 20)
        .build()
        .expect("failed to build scan thread pool");

    std::thread::scope(|scope| {
        let pool_ref = &pool;
        let anchor_ref = &anchor;
        scope.spawn(move || {
            pool_ref.install(|| walk(root, ROOT, anchor_ref, anchor_ref.inode, stats, &tx, 0));
        });
        let mut first_seen = HashMap::new();
        let mut first = true;
        while let Ok(batch) = rx.recv() {
            if stats.cancel.load(Relaxed) {
                break;
            }
            let mut tree = out.write().expect("tree rwlock poisoned");
            tree.merge(batch, &mut first_seen);
            let burst_start = Instant::now();
            for b in rx.try_iter().take(127) {
                if stats.cancel.load(Relaxed) {
                    break;
                }
                tree.merge(b, &mut first_seen);
                if burst_start.elapsed() > Duration::from_millis(2) {
                    break;
                }
            }
            if first && tree.size > 0 {
                stats
                    .first_bytes_us
                    .store(started.elapsed().as_micros().max(1) as usize, Relaxed);
                first = false;
            }
        }
        drop(rx);
    });

    let mut tree = out.write().expect("tree rwlock poisoned");
    let valid_end =
        !stats.cancel.load(Relaxed) && identity::Anchor::capture(root).as_ref() == Some(&anchor);
    tree.complete = valid_end;
    valid_end
}

/// Re-read only dirty subtrees with the same `bulk::list` primitive as a full scan.
/// Untouched leaves come from the last complete tree. Hard-link attribution and
/// `links` are rebuilt across the resulting tree. Returns `None` if any invariant
/// fails so the caller can fall back to a full scan.
pub fn reconcile(
    root: &Path,
    old: &Tree,
    parents: &BTreeSet<PathBuf>,
    anchor: &identity::Anchor,
    stats: &Stats,
) -> Option<Tree> {
    if !old.complete
        || old.anchor.as_ref() != Some(anchor)
        || identity::Anchor::capture(root).as_ref() != Some(anchor)
    {
        return None;
    }
    let mut dirty = HashSet::new();
    for path in parents {
        let mut branch = ROOT;
        for part in path.components() {
            let Component::Normal(name) = part else {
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
        // If a directory no longer exists in the old tree, refresh its deepest
        // surviving ancestor rather than inferring its children.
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
        first_seen: HashMap<u64, Location>,
        sightings: HashMap<u64, bool>,
        next: usize,
        anchor: &'a identity::Anchor,
        stats: &'a Stats,
    }
    impl Rebuild<'_> {
        fn branch(
            &mut self,
            path: &mut PathBuf,
            id: usize,
            old_id: usize,
            expected_inode: u64,
            forced: bool,
            depth: usize,
        ) -> Option<()> {
            if self.stats.cancel.load(Relaxed) || depth > MAX_DEPTH {
                return None;
            }
            let read = forced || self.dirty.contains(&old_id);
            let mut rows = Vec::new();
            let verified = if read {
                let mut verified = true;
                bulk::list(
                    path,
                    self.anchor,
                    expected_inode,
                    self.stats,
                    &mut rows,
                    &mut verified,
                )
                .ok()?;
                if !forced && id != ROOT {
                    let meta = fs::symlink_metadata(&*path).ok()?;
                    if meta.is_symlink()
                        || !meta.is_dir()
                        || meta.dev() != self.anchor.device
                        || meta.ino() != expected_inode
                    {
                        return None;
                    }
                    let (parent, slot) = self.fresh.branches.get(id)?.parent?;
                    let entry = self.fresh.branches.get_mut(parent)?.nodes.get_mut(slot)?;
                    entry.modified = stamp(&meta);
                    entry.attributes = flags(&meta);
                }
                if self.stats.cancel.load(Relaxed) {
                    return None;
                }
                verified
            } else {
                let old_branch = self.old.branches.get(old_id)?;
                rows = old_branch
                    .nodes
                    .iter()
                    .map(|n| Raw {
                        name: n.name.clone(),
                        size: n.allocated,
                        logical: n.logical,
                        attributes: n.attributes,
                        id: n.identity,
                        modified: n.modified,
                        branch: n.dir,
                    })
                    .collect();
                old_branch.fully_enumerated
            };

            let mut children = Vec::new();
            for row in &mut rows {
                if row.branch != 0 {
                    let slot = self.next;
                    self.next = self.next.checked_add(1)?;
                    children.push((slot, row.branch, row.name.clone(), row.id));
                    row.branch = slot;
                } else if row.id != 0
                    && self
                        .sightings
                        .insert(row.id, read)
                        .is_some_and(|was_read| was_read != read)
                {
                    // A change to one hard-link alias can affect metadata or
                    // allocated bytes on an alias outside the dirty subtree.
                    return None;
                }
            }

            self.fresh.merge((id, rows, verified), &mut self.first_seen);
            for (slot, child, name, child_inode) in children {
                path.push(name.as_ref());
                self.branch(path, slot, child, child_inode, read, depth + 1)?;
                path.pop();
            }
            Some(())
        }
    }

    Rebuild {
        old,
        fresh: &mut fresh,
        dirty,
        first_seen: HashMap::new(),
        sightings: HashMap::new(),
        next: ROOT + 1,
        anchor,
        stats,
    }
    .branch(&mut root.to_path_buf(), ROOT, ROOT, anchor.inode, false, 0)?;

    if stats.cancel.load(Relaxed) || identity::Anchor::capture(root).as_ref() != Some(anchor) {
        return None;
    }
    fresh.complete = true;
    Some(fresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let id = TEST_SEQ.fetch_add(1, Relaxed);
            let path = std::env::temp_dir()
                .join(format!("atlas-scan-{label}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
        fn canonical(&self) -> PathBuf {
            self.0.canonicalize().expect("canonical temp dir")
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bulk_list_matches_symlink_metadata() {
        let tmp = TempDir::new("bulk");
        let root = tmp.canonical();
        let sub = root.join("empty_dir");
        fs::create_dir(&sub).expect("create empty_dir");
        let regular = root.join("café_naïve_🚀.bin");
        fs::write(&regular, vec![7u8; 4096]).expect("write utf8 file");
        let link_dst = root.join("hardlink.bin");
        fs::hard_link(&regular, &link_dst).expect("create hard link");
        let sparse = root.join("sparse.bin");
        {
            let f = File::create(&sparse).expect("create sparse file");
            f.set_len(1 << 20).expect("set sparse length");
        }
        let sym = root.join("sym");
        std::os::unix::fs::symlink(&regular, &sym).expect("create symlink");

        let anchor = identity::Anchor::capture(&root).expect("capture anchor");
        let stats = Stats::default();
        let mut nodes = Vec::new();
        let mut verified = true;
        bulk::list(
            &root,
            &anchor,
            anchor.inode,
            &stats,
            &mut nodes,
            &mut verified,
        )
        .expect("bulk::list succeeded");

        assert!(!verified, "symlink should mark directory unverified");
        assert_eq!(stats.skipped.load(Relaxed), 1);

        let by_name: HashMap<&str, &Raw> = nodes.iter().map(|n| (&*n.name, n)).collect();
        assert!(!by_name.contains_key("sym"));
        assert!(!by_name.contains_key("."));
        assert!(!by_name.contains_key(".."));

        for name in [
            "empty_dir",
            "café_naïve_🚀.bin",
            "hardlink.bin",
            "sparse.bin",
        ] {
            let m = fs::symlink_metadata(root.join(name)).expect("symlink_metadata");
            let row = by_name.get(name).expect("entry present in bulk::list");
            assert_eq!(row.id, m.ino(), "inode mismatch for {name}");
            assert_eq!(row.attributes, flags(&m), "flags mismatch for {name}");
            assert_eq!(row.modified, stamp(&m), "mtime mismatch for {name}");
            assert_eq!(row.branch != 0, m.is_dir(), "dir flag mismatch for {name}");
            if m.is_file() {
                assert_eq!(row.logical, m.len(), "logical len mismatch for {name}");
                assert_eq!(
                    row.size,
                    m.blocks().saturating_mul(512),
                    "alloc size mismatch for {name}"
                );
            } else {
                assert_eq!(row.size, 0);
                assert_eq!(row.logical, 0);
            }
        }
        assert_eq!(by_name["café_naïve_🚀.bin"].id, by_name["hardlink.bin"].id);
    }

    #[test]
    fn anchor_matches_allows_symlinked_root_and_rejects_traversal_or_symlinks() {
        let tmp = TempDir::new("anchor");
        let real_root = tmp.canonical().join("real");
        fs::create_dir(&real_root).expect("create real root");
        let sub = real_root.join("sub");
        fs::create_dir(&sub).expect("create sub");
        let file = sub.join("ok.txt");
        fs::write(&file, b"hello").expect("write file");
        let child_link = real_root.join("child_link");
        std::os::unix::fs::symlink(&file, &child_link).expect("create child symlink");
        let root_alias = tmp.path().join("alias_root");
        std::os::unix::fs::symlink(&real_root, &root_alias).expect("create root alias");

        // Capture through non-canonical prefix (simulates APFS firmlink like /var -> /private/var).
        let base_alias = root_alias.join("sub");
        // root_alias itself is a symlink, so use tmp.path() -> /var symlink form when testing firmlink:
        let anchor_real = identity::Anchor::capture(&real_root).expect("anchor real");
        let file_ino = fs::symlink_metadata(&file).expect("meta").ino();
        let sym_ino = fs::symlink_metadata(&child_link).expect("sym meta").ino();

        assert!(anchor_real.matches(&file, file_ino));
        assert!(!anchor_real.matches(&real_root, anchor_real.inode));
        assert!(!anchor_real.matches(&child_link, sym_ino));
        assert!(!anchor_real.matches(&child_link, file_ino));
        assert!(!anchor_real.matches(&file, file_ino + 999));
        assert!(!anchor_real.matches(&real_root.join("sub/../sub/ok.txt"), file_ino));
        assert!(!anchor_real.matches(&tmp.canonical().join("other"), file_ino));

        // Capture via /var (non-canonical symlink on macOS) — matches without canonicalize().
        if let Some(anchor_unnorm) = identity::Anchor::capture(tmp.path()) {
            let unnorm_file = tmp.path().join("real").join("sub").join("ok.txt");
            assert!(
                anchor_unnorm.matches(&unnorm_file, file_ino),
                "Anchor::matches must work under non-canonical root prefix"
            );
        }
        // Directory accessed through symlink parent is rejected when symlink sits below base.
        let alias_anchor = identity::Anchor::capture(tmp.path()).expect("anchor tmp");
        assert!(!alias_anchor.matches(&base_alias.join("ok.txt"), file_ino));
    }

    #[test]
    fn parallel_scan_hard_links_symlinks_and_detach_transfer() {
        let tmp = TempDir::new("parallel");
        let root = tmp.canonical();
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir(&a).expect("create a");
        fs::create_dir(&b).expect("create b");
        let f1 = a.join("file.bin");
        fs::write(&f1, vec![9u8; 65536]).expect("write file");
        let f2 = b.join("link.bin");
        fs::hard_link(&f1, &f2).expect("create hard link");
        std::os::unix::fs::symlink(&root, a.join("loop")).expect("create loop symlink");

        let stats = Stats::default();
        let data = Shared::default();
        scan(&root, &stats, 4, &data);

        let expected_alloc = fs::metadata(&f1)
            .expect("meta")
            .blocks()
            .saturating_mul(512);
        let file_ino = fs::metadata(&f1).expect("meta").ino();
        let mut tree = data.write().expect("lock tree");
        assert!(tree.complete);
        assert_eq!(tree.dirs, 3);
        assert_eq!(tree.files, 2);
        assert_eq!(tree.size, expected_alloc);
        assert_eq!(stats.skipped.load(Relaxed), 1);
        assert!(stats.first_bytes_us.load(Relaxed) > 0);
        assert_eq!(tree.links.get(&file_ino).map(Vec::len), Some(2));

        // Detach whichever alias currently owns the allocation; total size must stay intact!
        let aliases = tree.links.get(&file_ino).expect("links").clone();
        let (owner_d, owner_s) = aliases
            .iter()
            .copied()
            .find(|&(d, s)| tree.branches[d].nodes[s].size > 0)
            .expect("one alias owns bytes");
        assert!(tree.detach_slot(owner_d, owner_s, file_ino, None).is_some());
        assert_eq!(tree.files, 1);
        assert_eq!(tree.size, expected_alloc);
        assert!(tree.links.is_empty());
        // Detaching the final surviving file drops total size and files to 0.
        let (last_d, last_s) = aliases
            .into_iter()
            .find(|&loc| loc != (owner_d, owner_s))
            .expect("surviving alias");
        assert!(tree.detach_slot(last_d, last_s, file_ino, None).is_some());
        assert_eq!(tree.files, 0);
        assert_eq!(tree.size, 0);
    }

    #[test]
    fn detach_folder_updates_ancestors_and_dirs() {
        let tmp = TempDir::new("detach-dir");
        let root = tmp.canonical();
        let folder = root.join("folder");
        let nested = folder.join("nested");
        fs::create_dir_all(&nested).expect("create nested");
        let f = nested.join("data.bin");
        fs::write(&f, vec![3u8; 32768]).expect("write data");
        let folder_ino = fs::symlink_metadata(&folder).expect("meta").ino();

        let data = Shared::default();
        scan(&root, &Stats::default(), 0, &data);
        let mut tree = data.write().expect("lock tree");
        assert_eq!(tree.dirs, 3);
        assert_eq!(tree.files, 1);
        assert!(tree.size > 0);
        assert!(tree.detach(&folder, folder_ino, true, None).is_some());
        assert_eq!(tree.dirs, 1);
        assert_eq!(tree.files, 0);
        assert_eq!(tree.size, 0);
    }

    #[test]
    fn reconcile_updates_dirty_parent() {
        let tmp = TempDir::new("reconcile");
        let root = tmp.canonical();
        let keep = root.join("keep");
        let dirty = root.join("dirty");
        fs::create_dir(&keep).expect("create keep");
        fs::create_dir(&dirty).expect("create dirty");
        fs::write(keep.join("a.bin"), vec![1u8; 16384]).expect("write a");
        fs::write(dirty.join("b.bin"), vec![2u8; 16384]).expect("write b");

        let stats = Stats::default();
        let data = Shared::default();
        scan(&root, &stats, 2, &data);
        let old = data.read().expect("read tree");
        let anchor = old.anchor.clone().expect("anchor");
        let old_size = old.size;

        let added = dirty.join("c.bin");
        fs::write(&added, vec![3u8; 32768]).expect("write c");
        let added_alloc = fs::metadata(&added)
            .expect("meta")
            .blocks()
            .saturating_mul(512);

        let mut parents = BTreeSet::new();
        parents.insert(PathBuf::from("dirty"));
        let fresh = reconcile(&root, &old, &parents, &anchor, &Stats::default())
            .expect("reconcile succeeded");
        assert!(fresh.complete);
        assert_eq!(fresh.files, 3);
        assert_eq!(fresh.size, old_size + added_alloc);
        assert_eq!(fresh.dirs, 3);
    }

    #[test]
    fn cancellation_stops_reader() {
        let tmp = TempDir::new("cancel");
        let root = tmp.canonical();
        fs::write(root.join("file.bin"), vec![1u8; 4096]).expect("write");
        let stats = Stats::default();
        stats.cancel.store(true, Relaxed);
        let out = Shared::default();
        assert!(!scan_bound(&root, &stats, 3, &out, None));
        let tree = out.read().expect("read tree");
        assert_eq!(tree.dirs, 0);
        assert!(!tree.complete);
    }

    #[test]
    fn scan_bound_refuses_remapped_root() {
        let tmp = TempDir::new("remap");
        let root = tmp.canonical();
        let mut previous = identity::Anchor::capture(&root).expect("capture anchor");
        previous.inode ^= 1;
        let data = Shared::default();
        let stats = Stats::default();
        assert!(!scan_bound(&root, &stats, 2, &data, Some(&previous)));
        let tree = data.read().expect("read tree");
        assert_eq!(tree.dirs, 0);
        assert!(!tree.complete);
        assert_eq!(stats.errors.load(Relaxed), 1);
    }
}
