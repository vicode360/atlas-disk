//! macOS volume enumeration for the shared Atlas treemap.
use std::{
    collections::HashSet,
    fs::{self, File, Metadata, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        RwLock,
    },
};

pub const ROOT: usize = 1;
// Darwin SF_DATALESS. Do not hydrate iCloud placeholders when comparing files.
pub const DATALESS: u32 = 0x40000000;
include!("../../../src/tree.rs");
pub type Shared = RwLock<Tree>;

#[derive(Default)]
pub struct Tree {
    pub anchor: Option<identity::Anchor>,
    pub complete: bool,
    pub branches: Vec<Branch>,
    pub size: u64,
    pub files: u64,
}

#[derive(Default)]
pub struct Stats {
    pub cancel: AtomicBool,
    pub processed: AtomicUsize,
    pub skipped: AtomicUsize,
    pub errors: AtomicUsize,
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
            Self::capture(&self.base).as_ref() == Some(self)
                && path.starts_with(&self.base)
                && path != self.base
                && path.canonicalize().as_deref().ok() == Some(path)
                && fs::symlink_metadata(path)
                    .is_ok_and(|m| m.dev() == self.device && m.ino() == inode && !m.is_symlink())
        }
    }
}

fn stamp(m: &Metadata) -> i64 {
    // Same 100 ns units and epoch used by the cross-platform age filter.
    116_444_736_000_000_000i64
        .saturating_add(m.mtime().saturating_mul(10_000_000))
        .saturating_add(m.mtime_nsec() / 100)
}
fn flags(m: &Metadata) -> u32 {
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

pub fn scan(root: &Path, stats: &Stats, _workers: usize, out: &Shared) {
    let Some(anchor) = identity::Anchor::capture(root) else {
        stats.errors.fetch_add(1, Relaxed);
        return;
    };
    let mut tree = Tree::default();
    tree.branches.resize_with(2, Branch::default);
    let mut stack = vec![(root.to_path_buf(), ROOT, anchor.inode)];
    let mut links = HashSet::new();
    while let Some((path, d, expected)) = stack.pop() {
        if stats.cancel.load(Relaxed) {
            return;
        }
        if !fs::symlink_metadata(&path)
            .is_ok_and(|m| m.is_dir() && m.dev() == anchor.device && m.ino() == expected)
        {
            stats.skipped.fetch_add(1, Relaxed);
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            stats.errors.fetch_add(1, Relaxed);
            continue;
        };
        let mut nodes = Vec::new();
        let mut complete = true;
        for entry in entries {
            if stats.cancel.load(Relaxed) {
                return;
            }
            let Ok((entry, m)) = entry.and_then(|e| Ok((e.file_name(), e.metadata()?))) else {
                stats.errors.fetch_add(1, Relaxed);
                complete = false;
                continue;
            };
            if m.dev() != anchor.device
                || (!m.is_dir() && !m.is_file())
                || flags(&m) & DATALESS != 0
            {
                stats.skipped.fetch_add(1, Relaxed);
                complete = false;
                continue;
            }
            let Ok(name) = entry.into_string() else {
                stats.skipped.fetch_add(1, Relaxed);
                complete = false;
                continue;
            };
            let allocated = m.blocks().saturating_mul(512);
            let mut n = Node {
                name: name.into(),
                allocated,
                logical: m.len(),
                attributes: flags(&m),
                modified: stamp(&m),
                identity: m.ino(),
                ..Default::default()
            };
            if m.is_dir() {
                n.dir = tree.branches.len();
                tree.branches.push(Branch {
                    parent: Some((d, nodes.len())),
                    ..Default::default()
                });
                stack.push((path.join(&*n.name), n.dir, m.ino()));
            } else {
                n.files = 1;
                if m.nlink() <= 1 || links.insert(m.ino()) {
                    n.size = allocated
                }
            }
            nodes.push(n);
            stats.processed.fetch_add(1, Relaxed);
        }
        tree.branches[d].nodes = nodes;
        tree.branches[d].fully_enumerated = complete;
    }
    // Children are always assigned a larger index than their parent.
    for d in (ROOT..tree.branches.len()).rev() {
        let b = &tree.branches[d];
        let bytes = b.nodes.iter().map(|n| n.size).sum();
        let files = b.nodes.iter().map(|n| n.files).sum();
        if let Some((up, index)) = b.parent {
            let n = &mut tree.branches[up].nodes[index];
            n.size = bytes;
            n.files = files;
        } else {
            tree.size = bytes;
            tree.files = files
        }
    }
    if !stats.cancel.load(Relaxed) && identity::Anchor::capture(root).as_ref() == Some(&anchor) {
        tree.anchor = Some(anchor);
        tree.complete = true;
        *out.write().unwrap() = tree;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_nested_hard_links_and_skip_symlinks() {
        let path = std::env::temp_dir().join(format!("atlas-tree-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let root = path.canonicalize().unwrap();
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("file"), vec![9u8; 65536]).unwrap();
        fs::hard_link(sub.join("file"), root.join("link")).unwrap();
        std::os::unix::fs::symlink(&root, sub.join("loop")).unwrap();
        let stats = Stats::default();
        let data = Shared::default();
        scan(&root, &stats, 1, &data);
        let t = data.read().unwrap();
        assert!(t.complete);
        assert_eq!(t.branches.len(), 3);
        assert_eq!(t.files, 2);
        assert_eq!(
            t.size,
            fs::metadata(sub.join("file")).unwrap().blocks() * 512
        );
        assert_eq!(stats.skipped.load(Relaxed), 1);
        assert!(!t
            .anchor
            .as_ref()
            .unwrap()
            .matches(&sub.join("loop"), fs::metadata(&root).unwrap().ino()));
        fs::remove_dir_all(root).unwrap();
    }
}
