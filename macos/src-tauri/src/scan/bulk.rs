//! Fast macOS directory enumeration via Darwin `getattrlistbulk(2)` with
//! safe fallback to `fs::read_dir` + `fs::symlink_metadata`.
use super::{flags, identity::Anchor, stamp, Raw, Stats, DATALESS};
use std::{
    cell::RefCell,
    ffi::CString,
    fs::{self, File},
    io,
    os::unix::{
        fs::MetadataExt,
        io::{AsRawFd, FromRawFd},
    },
    path::Path,
    sync::atomic::Ordering::Relaxed,
};

const ATTR_BIT_MAP_COUNT: u16 = 5;
const ATTR_CMN_NAME: u32 = 0x0000_0001;
const ATTR_CMN_DEVID: u32 = 0x0000_0002;
const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
const ATTR_CMN_MODTIME: u32 = 0x0000_0400;
const ATTR_CMN_FLAGS: u32 = 0x0004_0000;
const ATTR_CMN_FILEID: u32 = 0x0200_0000;
const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;

const ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
const ATTR_FILE_ALLOCSIZE: u32 = 0x0000_0004;
const ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;

const FSOPT_NOFOLLOW: u64 = 0x0000_0001;

const VREG: u32 = 1;
const VDIR: u32 = 2;

const REQUEST_COMMON: u32 = ATTR_CMN_RETURNED_ATTRS
    | ATTR_CMN_NAME
    | ATTR_CMN_DEVID
    | ATTR_CMN_OBJTYPE
    | ATTR_CMN_MODTIME
    | ATTR_CMN_FLAGS
    | ATTR_CMN_FILEID;
const REQUEST_FILE: u32 = ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH;

const BUF_U64_LEN: usize = 8192; // 64 KiB, 8-byte aligned

#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AttributeSet {
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AttrRef {
    attr_dataoffset: i32,
    attr_length: u32,
}

extern "C" {
    fn getattrlistbulk(
        dirfd: libc::c_int,
        attr_list: *mut AttrList,
        attr_buf: *mut libc::c_void,
        attr_buf_size: libc::size_t,
        options: u64,
    ) -> libc::c_int;
}

thread_local! {
    static BUF: RefCell<Vec<u64>> = RefCell::new(vec![0u64; BUF_U64_LEN]);
}

fn stamp_timespec(sec: i64, nsec: i64) -> i64 {
    // Same 100 ns units and Windows FILETIME epoch used by the shared age filter.
    116_444_736_000_000_000i64
        .saturating_add(sec.saturating_mul(10_000_000))
        .saturating_add(nsec / 100)
}

fn read_unaligned<T: Copy>(slice: &[u8], off: &mut usize) -> Option<T> {
    let size = std::mem::size_of::<T>();
    let end = off.checked_add(size)?;
    if end > slice.len() {
        return None;
    }
    // SAFETY: `end <= slice.len()` guarantees `size` valid initialized bytes starting at `*off`.
    // `read_unaligned` is required because `getattrlistbulk` packs fields on 4-byte boundaries
    // (including 64-bit integers and `timespec`).
    let value = unsafe { std::ptr::read_unaligned(slice.as_ptr().add(*off).cast::<T>()) };
    *off = end;
    Some(value)
}

fn parse_entry(
    entry: &[u8],
    parent: &Path,
    anchor: &Anchor,
    stats: &Stats,
    nodes: &mut Vec<Raw>,
    verified: &mut bool,
) -> io::Result<()> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "malformed getattrlistbulk entry",
        )
    };
    let mut off = 4usize; // skip leading u32 entry length

    let returned: AttributeSet = read_unaligned(entry, &mut off).ok_or_else(invalid)?;
    let cmn = returned.commonattr;
    let file_bits = returned.fileattr;

    let name_ref_off = off;
    let name_ref: Option<AttrRef> = (cmn & ATTR_CMN_NAME != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;
    let dev_raw: Option<i32> = (cmn & ATTR_CMN_DEVID != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;
    let objtype: Option<u32> = (cmn & ATTR_CMN_OBJTYPE != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;
    let mtime: Option<libc::timespec> = (cmn & ATTR_CMN_MODTIME != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;
    let entry_flags: Option<u32> = (cmn & ATTR_CMN_FLAGS != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;
    let file_id: Option<u64> = (cmn & ATTR_CMN_FILEID != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;

    if file_bits & ATTR_FILE_LINKCOUNT != 0 {
        let _: u32 = read_unaligned(entry, &mut off).ok_or_else(invalid)?;
    }
    let alloc_size: Option<i64> = (file_bits & ATTR_FILE_ALLOCSIZE != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;
    let data_len: Option<i64> = (file_bits & ATTR_FILE_DATALENGTH != 0)
        .then(|| read_unaligned(entry, &mut off).ok_or_else(invalid))
        .transpose()?;

    let (Some(name_ref), Some(dev_raw), Some(objtype), Some(file_id)) =
        (name_ref, dev_raw, objtype, file_id)
    else {
        *verified = false;
        stats.skipped.fetch_add(1, Relaxed);
        return Ok(());
    };

    let name_start = (name_ref_off as isize)
        .checked_add(name_ref.attr_dataoffset as isize)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(invalid)?;
    let name_end = name_start
        .checked_add(name_ref.attr_length as usize)
        .filter(|&end| end <= entry.len())
        .ok_or_else(invalid)?;
    let mut name_bytes = &entry[name_start..name_end];
    if let Some(nul) = name_bytes.iter().position(|&b| b == 0) {
        name_bytes = &name_bytes[..nul];
    }
    if name_bytes == b"." || name_bytes == b".." || name_bytes.is_empty() {
        return Ok(());
    }

    let Ok(name) = std::str::from_utf8(name_bytes) else {
        *verified = false;
        stats.issue(parent, "Invalid filename in this folder");
        return Ok(());
    };

    let dev = dev_raw as u64;
    let effective_flags = match entry_flags {
        Some(f) => f,
        None => match fs::symlink_metadata(parent.join(name)) {
            Ok(m) => std::os::macos::fs::MetadataExt::st_flags(&m),
            Err(_) => {
                *verified = false;
                stats.skipped.fetch_add(1, Relaxed);
                return Ok(());
            }
        },
    };

    if dev != anchor.device
        || effective_flags & DATALESS != 0
        || (objtype != VREG && objtype != VDIR)
    {
        *verified = false;
        stats.skipped.fetch_add(1, Relaxed);
        return Ok(());
    }

    let modified = mtime.map_or(0, |t| stamp_timespec(t.tv_sec, t.tv_nsec));

    let (size, logical, branch) = if objtype == VDIR {
        (0, 0, 1)
    } else if let (Some(alloc), Some(len)) = (alloc_size, data_len) {
        (alloc.max(0) as u64, len.max(0) as u64, 0)
    } else {
        // Fallback per-entry only if filesystem omitted file sizes.
        match fs::symlink_metadata(parent.join(name)) {
            Ok(m) if m.is_file() && m.dev() == anchor.device && m.ino() == file_id => {
                (m.blocks().saturating_mul(512), m.len(), 0)
            }
            _ => {
                *verified = false;
                stats.skipped.fetch_add(1, Relaxed);
                return Ok(());
            }
        }
    };

    nodes.push(Raw {
        name: name.into(),
        size,
        logical,
        attributes: effective_flags,
        id: file_id,
        modified,
        branch,
    });
    Ok(())
}

fn list_fallback(
    path: &Path,
    anchor: &Anchor,
    stats: &Stats,
    nodes: &mut Vec<Raw>,
    verified: &mut bool,
) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        if stats.cancel.load(Relaxed) {
            return Ok(());
        }
        let Ok(entry) = entry else {
            *verified = false;
            stats.issue(path, "Could not read directory entry");
            continue;
        };
        let file_name = entry.file_name();
        if file_name == "." || file_name == ".." {
            continue;
        }
        let Ok(name) = file_name.into_string() else {
            *verified = false;
            stats.issue(path, "Invalid filename in this folder");
            continue;
        };
        let m = match fs::symlink_metadata(path.join(&name)) {
            Ok(meta) => meta,
            Err(err) => {
                *verified = false;
                if err.kind() == io::ErrorKind::PermissionDenied {
                    stats.issue(path, "Access denied by macOS");
                } else {
                    stats.issue(path, err);
                }
                continue;
            }
        };
        let entry_flags = flags(&m);
        if m.dev() != anchor.device || (!m.is_dir() && !m.is_file()) || entry_flags & DATALESS != 0
        {
            *verified = false;
            stats.skipped.fetch_add(1, Relaxed);
            continue;
        }
        let is_dir = m.is_dir();
        nodes.push(Raw {
            name: name.into(),
            size: if is_dir {
                0
            } else {
                m.blocks().saturating_mul(512)
            },
            logical: if is_dir { 0 } else { m.len() },
            attributes: entry_flags,
            id: m.ino(),
            modified: stamp(&m),
            branch: usize::from(is_dir),
        });
    }
    Ok(())
}

pub(super) fn list(
    path: &Path,
    anchor: &Anchor,
    expected_inode: u64,
    stats: &Stats,
    nodes: &mut Vec<Raw>,
    verified: &mut bool,
) -> io::Result<()> {
    let cpath = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
    // SAFETY: `cpath` is a valid NUL-terminated C string. Flags restrict opening to a
    // directory without following symlinks and set close-on-exec.
    let fd = unsafe {
        libc::open(
            cpath.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a valid, freshly opened descriptor owned solely by this `File`.
    let dir = unsafe { File::from_raw_fd(fd) };
    let meta = dir.metadata()?;
    if !meta.is_dir() || meta.dev() != anchor.device || meta.ino() != expected_inode {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "directory identity changed",
        ));
    }

    let mut attr_list = AttrList {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: REQUEST_COMMON,
        volattr: 0,
        dirattr: 0,
        fileattr: REQUEST_FILE,
        forkattr: 0,
    };

    let mut emitted = 0usize;
    let fallback = BUF.with_borrow_mut(|buf| loop {
        if stats.cancel.load(Relaxed) {
            return Ok(false);
        }
        let buf_bytes_len = buf.len() * std::mem::size_of::<u64>();
        // SAFETY: `dir.as_raw_fd()` is a live open directory descriptor; `attr_list` is fully
        // initialized; `buf` is 8-byte aligned and valid for writes of `buf_bytes_len` bytes.
        let count = unsafe {
            getattrlistbulk(
                dir.as_raw_fd(),
                &mut attr_list,
                buf.as_mut_ptr().cast(),
                buf_bytes_len,
                FSOPT_NOFOLLOW,
            )
        };
        if count == 0 {
            return Ok(false);
        }
        if count < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            if emitted == 0
                && matches!(
                    err.raw_os_error(),
                    Some(libc::ENOTSUP | libc::EINVAL | libc::EOPNOTSUPP | libc::ENOSYS)
                )
            {
                return Ok(true);
            }
            return Err(err);
        }
        // SAFETY: `buf` is a valid initialized `Vec<u64>` slice of length `buf_bytes_len` bytes,
        // and no mutable references to `buf` escape this block while reading.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf_bytes_len) };
        let mut off = 0usize;
        for _ in 0..(count as usize) {
            let Some(remaining) = bytes.len().checked_sub(off) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "getattrlistbulk offset overflow",
                ));
            };
            if remaining < 4 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "truncated getattrlistbulk entry header",
                ));
            }
            let len =
                u32::from_ne_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
                    as usize;
            if len < 4 || len > remaining {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid getattrlistbulk entry length",
                ));
            }
            parse_entry(&bytes[off..off + len], path, anchor, stats, nodes, verified)?;
            off += len;
        }
        emitted += count as usize;
    })?;

    if fallback {
        drop(dir);
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.dev() != anchor.device || meta.ino() != expected_inode {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "directory identity changed before fallback enumeration",
            ));
        }
        list_fallback(path, anchor, stats, nodes, verified)?;
    }
    Ok(())
}
