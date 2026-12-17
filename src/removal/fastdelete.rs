//! Adapted from RustyFiles rf-win fastdelete::delete_inner and
//! drives::seek_penalty at a70eab8e9cc8d05074a96c5dd9a97a6287bd7222.
//! Copyright (c) 2026 Özer Güzel (gelenmedya), MIT, see docs/RustyFiles-LICENSE.txt.
//!
//! Atlas keeps the parallel index queue and deepest-first folder pass.
//! We use the verified scan as the work list, hold each parent open, and
//! commit by file handle. No fallback can repeat a delete by pathname.
use super::*;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
    thread,
};

fn seek_penalty(path: &Path) -> Option<bool> {
    use windows_sys::Win32::System::{Ioctl::*, IO::DeviceIoControl};
    let letter = path.to_str()?.as_bytes().first().copied()?;
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    let device = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(format!(r"\\.\{}:", letter as char))
        .ok()?;
    let q = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut desc = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut got = 0;
    // SAFETY: synchronous device-property query, no volume data access.
    let ok = unsafe {
        DeviceIoControl(
            device.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            std::ptr::from_ref(&q).cast(),
            size_of_val(&q) as u32,
            std::ptr::from_mut(&mut desc).cast(),
            size_of_val(&desc) as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && got as usize >= size_of_val(&desc)).then_some(desc.IncursSeekPenalty)
}

fn threads_for(path: &Path, files: usize) -> usize {
    if files < 32 {
        return 1;
    }
    let cores = thread::available_parallelism().map_or(4, |n| n.get());
    match seek_penalty(path) {
        Some(true) => 2,
        Some(false) => cores.clamp(2, 16),
        None => cores.clamp(2, 8),
    }
}

type Slot = (usize, usize, u64);
pub(super) type Commit<'a> = dyn Fn(Pin, &Anchor) -> Result<(), String> + Sync + 'a;

#[derive(Default)]
pub(super) struct Journal {
    files: Mutex<Vec<Slot>>,
    progress: Arc<Progress>,
    // Deleted folders in child-first order. Branch IDs survive slot swaps.
    dirs: Vec<usize>,
    pub(super) root: bool,
    pub(super) record: Option<(PathBuf, u64)>,
}
impl Journal {
    pub(super) fn new(progress: Arc<Progress>) -> Self {
        progress.checked.store(0, Ordering::Relaxed);
        progress.deleted.store(0, Ordering::Relaxed);
        Self {
            progress,
            ..Default::default()
        }
    }
    pub(super) fn count(&self) -> usize {
        self.files.lock().unwrap().len() + self.dirs.len() + usize::from(self.root)
    }

    pub(super) fn patch(self, tree: &mut Tree, target: &Target) -> Option<()> {
        let time = target
            .path
            .parent()
            .and_then(|p| fs::symlink_metadata(p).ok())
            .map(|m| {
                use std::os::windows::fs::MetadataExt;
                m.last_write_time() as i64
            });
        if self.root {
            tree.detach(&target.path, target.id, target.is_dir, time)?;
            if let Some((path, id)) = self.record {
                tree.detach(&path, id, false, time)?;
            }
        } else {
            let mut files = self.files.into_inner().ok()?;
            files.sort_unstable();
            for (d, i, id) in files.into_iter().rev() {
                tree.detach_slot(d, i, id, None)?;
            }
            for dir in self.dirs {
                let (parent, slot) = tree.branches.get(dir)?.parent?;
                let node = tree.branches.get(parent)?.nodes.get(slot)?;
                if node.dir != dir || !tree.branches[dir].nodes.is_empty() {
                    return None;
                }
                tree.detach_slot(parent, slot, node.identity, None)?;
            }
        }
        Some(())
    }
}

// Stop assigning work at the first failure and join any in-flight operations
// before returning their receipts to the UI. Each index is claimed only once.
fn parallel<T: Sync>(
    files: &[T],
    threads: usize,
    action: impl Fn(&T) -> Result<(), String> + Sync,
) -> Result<(), String> {
    if threads == 1 {
        return files.iter().try_for_each(action);
    }
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let error = Mutex::new(None);
    thread::scope(|s| {
        for _ in 0..threads.clamp(1, files.len().max(1)) {
            let work = &action;
            s.spawn(|| {
                while !stop.load(Ordering::Acquire) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(f) = files.get(i) else { return };
                    if let Err(e) = work(f) {
                        if !stop.swap(true, Ordering::AcqRel) {
                            *error.lock().unwrap() = Some(e);
                        }
                        break;
                    }
                }
            });
        }
    });
    error.into_inner().unwrap().map_or(Ok(()), Err)
}

pub(super) fn delete(
    tree: &Tree,
    anchor: &Anchor,
    root: Pin,
    dir: usize,
    journal: &mut Journal,
    commit: Option<&Commit<'_>>,
) -> Result<(), String> {
    if dir == 0 {
        let Some(commit) = commit else { return Ok(()) };
        commit(root, anchor)?;
        journal.root = true;
        return Ok(());
    }
    let mut dirs = vec![(root, dir)];
    let mut files = Vec::new();
    let mut links = Vec::new();
    let mut current = 0;
    while current < dirs.len() {
        let id = dirs[current].1;
        let branch = tree.branches.get(id).ok_or_else(changed)?;
        if !branch.fully_enumerated {
            return Err(incomplete());
        }
        let path = dirs[current].0.path.clone();
        verify_children(&path, &branch.nodes)?;
        for (slot, n) in branch.nodes.iter().enumerate() {
            validate_name(&n.name)?;
            if n.dir != 0 {
                let pin = Pin::acquire(anchor, &path.join(&*n.name), child_key(anchor, n), true)?;
                dirs.push((pin, n.dir));
            } else {
                if tree.links.contains_key(&n.identity) {
                    // Names of the same NTFS file cannot be opened exclusively together.
                    links.push((current, slot));
                } else {
                    files.push((current, slot));
                }
            }
        }
        current += 1;
    }
    let threads = threads_for(&dirs[0].0.path, files.len());
    let open = |&(parent, slot): &(usize, usize)| {
        let (folder, d) = &dirs[parent];
        let n = &tree.branches[*d].nodes[slot];
        Pin::acquire(
            anchor,
            &folder.path.join(&*n.name),
            child_key(anchor, n),
            true,
        )
    };
    // If a game or another program already holds any file, keep the entire
    // selection intact. Reopen and recheck on commit to catch replacements.
    let verify = |loc: &(usize, usize)| {
        drop(open(loc)?);
        journal.progress.checked.fetch_add(1, Ordering::Relaxed);
        Ok(())
    };
    parallel(&files, threads, verify)?;
    parallel(&links, 1, verify)?;
    for (p, _) in &dirs {
        p.verify(anchor)?;
    }
    let Some(commit) = commit else { return Ok(()) };
    let remove = |loc: &(usize, usize)| {
        let p = open(loc)?;
        let id = p.key.id;
        commit(p, anchor)?;
        journal
            .files
            .lock()
            .unwrap()
            .push((dirs[loc.0].1, loc.1, id));
        journal.progress.deleted.fetch_add(1, Ordering::Relaxed);
        Ok(())
    };
    parallel(&files, threads, remove)?;
    parallel(&links, 1, remove)?;
    for (p, id) in dirs.into_iter().rev() {
        commit(p, anchor)?;
        if id == dir {
            journal.root = true;
        } else {
            journal.dirs.push(id);
        }
    }
    Ok(())
}
