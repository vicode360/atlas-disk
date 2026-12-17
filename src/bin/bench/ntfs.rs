//! Read-only benchmark. No names or paths from the volume journal are logged.
//! The application never uses these experimental results for removal or display.
use crate::scan::{self, identity::Anchor, Stats, Tree, ROOT};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{File, OpenOptions},
    io::{self, ErrorKind},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::atomic::Ordering::Relaxed,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::ERROR_HANDLE_EOF,
    System::{Ioctl::*, IO::DeviceIoControl},
};

fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}

fn control(file: &File, code: u32, input: &[u8], output: &mut [u8]) -> io::Result<usize> {
    let mut bytes = 0;
    // SAFETY: synchronous handle, slices live through the call and buffer lengths
    // match. Only the query, enumerate and read controls below are used.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            if input.is_empty() {
                std::ptr::null()
            } else {
                input.as_ptr().cast()
            },
            input.len().try_into().map_err(|_| invalid())?,
            output.as_mut_ptr().cast(),
            output.len().try_into().map_err(|_| invalid())?,
            &mut bytes,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if bytes as usize > output.len() {
        return Err(invalid());
    }
    Ok(bytes as usize)
}

#[derive(Clone, Copy, Debug)]
struct Mark {
    id: u64,
    first: i64,
    next: i64,
}
impl Mark {
    fn read(file: &File) -> io::Result<Self> {
        let mut buf = [0; 128];
        if control(file, FSCTL_QUERY_USN_JOURNAL, &[], &mut buf)? < 32 {
            return Err(invalid());
        }
        let mark = Self {
            id: u64::from_le_bytes(buf[..8].try_into().unwrap()),
            first: i64::from_le_bytes(buf[8..16].try_into().unwrap())
                .max(i64::from_le_bytes(buf[24..32].try_into().unwrap())),
            next: i64::from_le_bytes(buf[16..24].try_into().unwrap()),
        };
        if mark.first < 0 || mark.next < mark.first {
            return Err(invalid());
        }
        Ok(mark)
    }
    fn follows(self, prev: Self) -> bool {
        self.id == prev.id && self.first <= prev.next && prev.next <= self.next
    }
}

// NTFS v2 records use 64-bit references. Reject other versions and malformed
// lengths rather than guessing. Skip filenames and never retain unrelated IDs.
fn records(mut buf: &[u8], mut visit: impl FnMut(u64, u64)) -> io::Result<u64> {
    if buf.len() < 8 {
        return Err(invalid());
    }
    let next = u64::from_le_bytes(buf[..8].try_into().unwrap());
    buf = &buf[8..];
    while !buf.is_empty() {
        if buf.len() < 60 || buf[4..6] != 2u16.to_le_bytes() {
            return Err(invalid());
        }
        let len = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        let bytes = u16::from_le_bytes(buf[56..58].try_into().unwrap()) as usize;
        let start = u16::from_le_bytes(buf[58..60].try_into().unwrap()) as usize;
        if len > buf.len()
            || !len.is_multiple_of(8)
            || start < 60
            || !start.is_multiple_of(2)
            || !bytes.is_multiple_of(2)
            || start + bytes > len
        {
            return Err(invalid());
        }
        visit(
            u64::from_le_bytes(buf[8..16].try_into().unwrap()),
            u64::from_le_bytes(buf[16..24].try_into().unwrap()),
        );
        buf = &buf[len..];
    }
    Ok(next)
}

fn enumerate(file: &File, mut missing: HashSet<u64>, buf: &mut [u8]) -> io::Result<()> {
    let mut cursor = 0u64;
    for _ in 0..4096 {
        // MFT_ENUM_DATA_V0: first record, low USN, high USN.
        let mut req = [0; 24];
        req[..8].copy_from_slice(&cursor.to_le_bytes());
        req[16..].copy_from_slice(&i64::MAX.to_le_bytes());
        let n = match control(file, FSCTL_ENUM_USN_DATA, &req, buf) {
            Err(e) if e.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) => break,
            result => result?,
        };
        let next = records(&buf[..n], |id, _| {
            missing.remove(&id);
        })?;
        if next <= cursor {
            return Err(invalid());
        }
        if missing.is_empty() {
            return Ok(());
        }
        cursor = next;
    }
    if !missing.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

fn changes(
    file: &File,
    before: Mark,
    buf: &mut [u8],
    mut visit: impl FnMut(u64, u64),
) -> io::Result<()> {
    let stop = Mark::read(file)?;
    if !stop.follows(before) {
        return Err(invalid());
    }
    let mut cursor = before.next;
    for _ in 0..256 {
        if cursor >= stop.next {
            return if Mark::read(file)?.follows(before) {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        // READ_USN_JOURNAL_DATA_V0: all reasons, never wait for more changes.
        let mut req = [0; 40];
        req[..8].copy_from_slice(&cursor.to_le_bytes());
        req[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        req[32..].copy_from_slice(&before.id.to_le_bytes());
        let n = control(file, FSCTL_READ_USN_JOURNAL, &req, buf)?;
        let next = i64::try_from(records(&buf[..n], &mut visit)?).map_err(|_| invalid())?;
        if next <= cursor {
            return Err(invalid());
        }
        cursor = next;
    }
    Err(invalid())
}

fn full(root: &Path) -> io::Result<Tree> {
    let stats = Stats::default();
    let tree = scan::Shared::default();
    scan::scan(root, &stats, 10, &tree);
    let got = tree.into_inner().map_err(|_| invalid())?;
    if !got.complete || stats.errors.load(Relaxed) > 0 || stats.skipped.load(Relaxed) > 0 {
        return Err(invalid());
    }
    Ok(got)
}

fn index(tree: &Tree) -> io::Result<HashMap<u64, usize>> {
    let a = tree.anchor.as_ref().ok_or_else(invalid)?;
    let mut ids = HashMap::from([(a.chain.last().ok_or_else(invalid)?.id, ROOT)]);
    for branch in tree.branches.iter().skip(ROOT) {
        if !branch.fully_enumerated {
            return Err(invalid());
        }
        for n in &branch.nodes {
            if n.identity == 0 || ids.insert(n.identity, n.dir).is_some() {
                // Reconcile aliases with the full scanner rather than guessing.
                return Err(invalid());
            }
        }
    }
    Ok(ids)
}
fn relative(tree: &Tree, mut branch: usize) -> io::Result<PathBuf> {
    let mut names = vec![];
    while branch != ROOT {
        let (parent, pos) = tree
            .branches
            .get(branch)
            .and_then(|b| b.parent)
            .ok_or_else(invalid)?;
        names.push(tree.branches[parent].nodes[pos].name.as_ref());
        branch = parent;
    }
    Ok(names.into_iter().rev().collect())
}

fn same(a: &Tree, b: &Tree) -> bool {
    if a.anchor != b.anchor || (a.files, a.dirs, a.size) != (b.files, b.dirs, b.size) {
        return false;
    }
    type Row<'a> = (u64, u64, &'a str, u64, u64, i64, u32, bool);
    fn rows(t: &Tree) -> HashSet<Row<'_>> {
        t.branches
            .iter()
            .skip(ROOT)
            .flat_map(|branch| {
                let parent = branch
                    .parent
                    .map(|(dir, slot)| t.branches[dir].nodes[slot].identity)
                    .unwrap_or(0);
                branch.nodes.iter().map(move |n| {
                    (
                        parent,
                        n.identity,
                        n.name.as_ref(),
                        n.size,
                        n.logical,
                        n.modified,
                        n.attributes,
                        n.dir != 0,
                    )
                })
            })
            .collect()
    }
    rows(a) == rows(b)
}

fn compare(root: &Path, drive: &File, mark: Mark, tree: &Tree) -> io::Result<()> {
    let anchor = tree.anchor.as_ref().ok_or_else(invalid)?;
    let ids = index(tree)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let start = Instant::now();
    enumerate(drive, ids.keys().copied().collect(), &mut buf)?;
    let mft = start.elapsed();
    let start = Instant::now();
    let mut dirty = BTreeSet::new();
    let mut ambiguous = false;
    changes(drive, mark, &mut buf, |id, parent| {
        match ids.get(&parent).copied() {
            Some(dir) if dir >= ROOT => {
                dirty.insert(dir);
            }
            _ if ids.contains_key(&id) => ambiguous = true,
            _ => (),
        }
    })?;
    if ambiguous || dirty.len() > 512 || Anchor::capture(root).as_ref() != Some(anchor) {
        return Err(invalid());
    }
    let paths = dirty
        .iter()
        .map(|&i| relative(tree, i))
        .collect::<io::Result<BTreeSet<_>>>()?;
    let stats = Stats::default();
    let refreshed = if paths.is_empty() {
        None
    } else {
        let t = scan::reconcile(root, tree, &paths, anchor, &stats).ok_or_else(invalid)?;
        if stats.skipped.load(Relaxed) > 0 || stats.errors.load(Relaxed) > 0 {
            return Err(invalid());
        }
        Some(t)
    };
    let delta = start.elapsed();
    let t = Instant::now();
    let reference = full(root)?;
    let rescan = t.elapsed();
    if !same(refreshed.as_ref().unwrap_or(tree), &reference) {
        return Err(io::Error::other("NTFS result differs from reference scan"));
    }
    println!(
        "ntfs=verified ids={} dirty={} mft_us={} journal_and_refresh_us={} reference_us={}",
        ids.len(),
        dirty.len(),
        mft.as_micros(),
        delta.as_micros(),
        rescan.as_micros()
    );
    Ok(())
}

fn open(root: &Path) -> io::Result<(File, Mark, Anchor)> {
    let anchor = Anchor::capture(root).ok_or_else(invalid)?;
    let drive = root.to_str().and_then(|s| s.get(..2)).ok_or_else(invalid)?;
    if !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(':') {
        return Err(invalid());
    }
    let handle = OpenOptions::new()
        .read(true)
        .open(format!(r"\\.\{drive}"))?;
    let mark = Mark::read(&handle)?;
    Ok((handle, mark, anchor))
}

pub fn run(root: &Path) -> io::Result<()> {
    let opened = open(root);
    let tree = full(root)?;
    println!(
        "reference files={} dirs={} bytes={}",
        tree.files, tree.dirs, tree.size
    );
    let result = opened.and_then(|(drive, mark, anchor)| {
        if tree.anchor.as_ref() != Some(&anchor) {
            return Err(invalid());
        }
        compare(root, &drive, mark, &tree)
    });
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::Other => Err(e),
        Err(e) => {
            println!(
                "ntfs=fallback reason={:?} os={:?}",
                e.kind(),
                e.raw_os_error()
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_and_lengths_are_checked_before_exposing_ids() {
        let mut b = vec![0u8; 72];
        b[..8].copy_from_slice(&12u64.to_le_bytes());
        b[8] = 64;
        b[12] = 2;
        b[16] = 42;
        b[24] = 27;
        b[64] = 2;
        b[66] = 60;
        let mut got = vec![];
        assert_eq!(records(&b, |a, p| got.push((a, p))).unwrap(), 12);
        assert_eq!(got, [(42, 27)]);
        for (i, v) in [
            (8, 0),
            (8, 63),
            (8, 72),
            (12, 3),
            (66, 2),
            (64, 32),
            (64, 1),
        ] {
            let mut bad = b.clone();
            bad[i] = v;
            assert!(records(&bad, |_, _| panic!("invalid record")).is_err());
        }
        for n in 0..b.len() {
            if n != 8 {
                assert!(records(&b[..n], |_, _| panic!("truncated")).is_err())
            }
        }
    }
    #[test]
    fn dirty_child_refreshes_parent_entry_and_matches_full_scan() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
        };
        let root = std::env::current_dir()
            .unwrap()
            .join(format!("atlas-check-refresh-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let old = full(&root).unwrap();
        let new = sub.join("new.bin");
        std::fs::write(&new, [5u8; 16384]).unwrap();
        OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&sub)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .unwrap();
        let fresh = scan::reconcile(
            &root,
            &old,
            &BTreeSet::from([PathBuf::from("sub")]),
            old.anchor.as_ref().unwrap(),
            &Stats::default(),
        )
        .unwrap();
        let check = full(&root).unwrap();
        std::fs::remove_file(new).unwrap();
        std::fs::remove_dir(sub).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert_eq!(
            fresh.branches[ROOT].nodes[0].modified,
            check.branches[ROOT].nodes[0].modified
        );
        assert!(same(&fresh, &check));
    }

    #[test]
    #[ignore = "Windows hosted runner only. Uses a fresh synthetic NTFS tree"]
    fn hosted_ntfs_refresh() {
        assert_eq!(
            std::env::var("RUNNER_ENVIRONMENT").as_deref(),
            Ok("github-hosted")
        );
        let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join(format!("atlas-check-ntfs-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("existing.bin"), [1u8; 8192]).unwrap();
        let Ok((drive, mark, _)) = open(&root) else {
            // Some runner images do not expose a journal. Report that explicitly.
            println!("ntfs=unavailable on hosted runner, validating the regular scan");
            assert_eq!(full(&root).unwrap().files, 1);
            return;
        };
        let old = full(&root).unwrap();
        std::fs::write(sub.join("new.bin"), [5u8; 16384]).unwrap();
        compare(&root, &drive, mark, &old).unwrap();
        assert_eq!(full(&root).unwrap().files, 2);
    }
    #[test]
    fn reject_rollover_reset_and_gaps() {
        let a = Mark {
            id: 3,
            first: 1,
            next: 17,
        };
        assert!(Mark { next: 99, ..a }.follows(a));
        for b in [
            Mark { id: 4, ..a },
            Mark {
                first: 18,
                next: 19,
                ..a
            },
            Mark { next: 16, ..a },
        ] {
            assert!(!b.follows(a));
        }
    }
}
