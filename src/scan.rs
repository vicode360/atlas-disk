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
#[derive(Default)]
pub struct Stats {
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
    id: i64,
    branch: usize,
}
#[derive(Clone)]
pub struct Node {
    pub name: Box<str>,
    pub size: u64,
    pub files: u64,
    pub dir: usize,
    pub identity: u64,
}
#[derive(Default)]
pub struct Branch {
    pub parent: Option<(usize, usize)>,
    pub nodes: Vec<Node>,
}
#[derive(Default)]
pub struct Tree {
    pub branches: Vec<Branch>,
    pub size: u64,
    pub files: u64,
    pub dirs: usize,
}
pub type Shared = RwLock<Tree>;
thread_local! {static BUF:RefCell<Vec<u64>>=RefCell::new(vec![0;8192]);}
fn list(path: &Path, s: &Stats, nodes: &mut Vec<Raw>) -> std::io::Result<()> {
    let f = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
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
                    s.skipped.fetch_add(1, Relaxed);
                } else if let Ok(name) = String::from_utf16(raw) {
                    nodes.push(Raw {
                        name: name.into(),
                        size: r.AllocationSize.max(0) as u64,
                        id: r.FileId,
                        branch: usize::from(dir),
                    });
                } else {
                    s.issue(path, "Nome de arquivo inválido nesta pasta");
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
type Batch = (usize, Vec<Raw>);
fn walk(path: &Path, id: usize, s: &Stats, tx: &mpsc::SyncSender<Batch>, depth: usize) {
    if s.cancel.load(Relaxed) {
        return;
    }
    let mut nodes = Vec::new();
    if depth > 512 {
        s.issue(path, "Limite de profundidade alcançado");
    } else if let Err(err) = list(path, s, &mut nodes) {
        if err.kind() == std::io::ErrorKind::PermissionDenied {
            s.issue(path, "Acesso negado pelo Windows");
        } else {
            s.issue(path, err);
        }
    }
    let mut dirs = Vec::new();
    for row in &mut nodes {
        if row.branch != 0 {
            let child = s.next.fetch_add(1, Relaxed) + ROOT + 1;
            row.branch = child;
            dirs.push((child, path.join(&*row.name)));
        }
    }
    if tx.send((id, nodes)).is_err() {
        return;
    }
    dirs.into_par_iter()
        .for_each(|(child, p)| walk(&p, child, s, tx, depth + 1));
}
impl Tree {
    fn merge(&mut self, (id, rows): Batch, seen: &mut HashSet<i64>) {
        let mut bytes = 0;
        let mut count = 0;
        let mut children = Vec::with_capacity(rows.len());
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
                    files: 0,
                });
            } else {
                let size = if row.id == 0 || seen.insert(row.id) {
                    row.size
                } else {
                    0
                };
                bytes += size;
                count += 1;
                children.push(Node {
                    name: row.name,
                    identity: row.id as u64,
                    dir: 0,
                    size,
                    files: 1,
                });
            }
        }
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
    let (tx, rx) = mpsc::sync_channel(1024);
    tree.write()
        .unwrap()
        .branches
        .resize_with(2, Branch::default);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .stack_size(16 << 20)
                .build()
                .unwrap()
                .install(|| walk(path, ROOT, s, &tx, 0));
        });
        let mut seen = HashSet::new();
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
        }
        drop(rx);
    });
}
#[cfg(test)]
mod verify {
    use super::*;
    #[test]
    fn live_parent_totals_and_links() {
        let mut t = Tree::default();
        t.branches.resize_with(2, Branch::default);
        let mut ids = HashSet::new();
        let entry = |name: &str, dir: bool, id, size| Raw {
            name: name.into(),
            branch: if dir { id as usize } else { 0 },
            id,
            size,
        };
        t.merge(
            (1, vec![entry("A", true, 2, 0), entry("B", true, 3, 0)]),
            &mut ids,
        );
        t.merge(
            (
                2,
                vec![entry("C", true, 4, 0), entry("one", false, 50, 4096)],
            ),
            &mut ids,
        );
        assert_eq!(t.branches[1].nodes[0].size, 4096);
        t.merge((4, vec![entry("two", false, 80, 8192)]), &mut ids);
        assert_eq!(t.branches[1].nodes[0].size, 12288);
        assert_eq!(t.branches[1].nodes[0].files, 2);
        t.merge((3, vec![entry("dup", false, 50, 4096)]), &mut ids);
        assert_eq!(t.size, 12288);
        assert_eq!(t.files, 3);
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
