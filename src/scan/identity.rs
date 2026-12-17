//! Scan-time evidence for deletion. Atlas reads other volumes, but only a
//! fixed local NTFS volume has the identity contract used for removal.
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};
use windows_sys::Win32::{Storage::FileSystem::*, System::WindowsProgramming::DRIVE_FIXED};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub volume: u64,
    pub id: u64,
    pub directory: bool,
}

impl Key {
    pub fn read(file: &File) -> io::Result<Self> {
        Self::with_metadata(file).map(|(key, _)| key)
    }

    pub(super) fn with_metadata(file: &File) -> io::Result<(Self, std::fs::Metadata)> {
        let metadata = file.metadata()?;
        let a = metadata.file_attributes();
        if a & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut info = FILE_ID_INFO::default();
        // SAFETY: a live file handle and a writable FILE_ID_INFO of the exact size.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                ptr::from_mut(&mut info).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // FileIdBothDirectoryInfo enumerates NTFS IDs as 64 bits. Never
        // truncate a wider ID or accept an unavailable identity.
        let id = u64::try_from(u128::from_le_bytes(info.FileId.Identifier))
            .map_err(|_| io::ErrorKind::InvalidData)?;
        if id == 0 || info.VolumeSerialNumber == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((
            Self {
                volume: info.VolumeSerialNumber,
                id,
                directory: a & FILE_ATTRIBUTE_DIRECTORY != 0,
            },
            metadata,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub base: PathBuf,
    pub chain: Vec<Key>,
    guid_root: PathBuf,
}

pub fn attributes(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

pub(crate) fn volume_path(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: capacity is in UTF-16 units. The API reports the required
        // size including NUL on shortage; a successful length excludes it.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                VOLUME_NAME_GUID,
            )
        } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            return Ok(OsString::from_wide(&buf[..n]).into());
        }
        if n > 32768 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        buf.resize(n + 1, 0);
    }
}

fn fixed_ntfs(root: &Path, file: &File) -> bool {
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let mut fs = [0u16; 32];
    // SAFETY: a terminated drive root and writable filesystem-name storage.
    unsafe {
        GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED
            && GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                fs.as_mut_ptr(),
                fs.len() as u32,
            ) != 0
            && fs.starts_with(&[78, 84, 70, 83, 0]) // NTFS
    }
}

impl Anchor {
    pub fn capture(base: &Path) -> Option<Self> {
        if !matches!(base.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || !base.is_absolute()
        {
            return None;
        }
        let mut paths: Vec<_> = base.ancestors().collect();
        let root = paths.pop()?;
        let f = attributes(root).ok()?;
        if !fixed_ntfs(root, &f) {
            return None;
        }
        let key = Key::read(&f).ok()?;
        let guid_root = volume_path(&f).ok()?;
        // A SUBST pointing at a subdirectory must not make that directory
        // look like a disk root. Keep the actual volume GUID across scans.
        if !key.directory
            || guid_root.to_str()?.trim_end_matches('\\').contains(r"}\")
            || !guid_root.to_str()?.starts_with(r"\\?\Volume{")
        {
            return None;
        }
        let mut anchor = Self {
            base: base.to_owned(),
            chain: vec![key],
            guid_root,
        };
        for path in paths.into_iter().rev() {
            let current = attributes(path).ok()?;
            let child = Key::read(&current).ok()?;
            if !child.directory || child.volume != key.volume || !anchor.matches(path, &current) {
                return None;
            }
            anchor.chain.push(child);
        }
        Some(anchor)
    }

    pub(crate) fn cache_binding(&self) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        for path in [&self.base, &self.guid_root] {
            let raw = path.to_str()?.as_bytes();
            bytes.extend_from_slice(&u32::try_from(raw.len()).ok()?.to_le_bytes());
            bytes.extend_from_slice(raw);
        }
        for key in &self.chain {
            bytes.extend_from_slice(&key.volume.to_le_bytes());
            bytes.extend_from_slice(&key.id.to_le_bytes());
            bytes.push(u8::from(key.directory));
        }
        Some(bytes)
    }

    pub fn matches(&self, path: &Path, file: &File) -> bool {
        let Some(root) = self.base.ancestors().last() else {
            return false;
        };
        let Ok(relative) = path.strip_prefix(root) else {
            return false;
        };
        let mut expected = self.guid_root.clone();
        if !relative.as_os_str().is_empty() {
            expected.push(relative);
        }
        volume_path(file).is_ok_and(|actual| {
            actual
                .as_os_str()
                .eq_ignore_ascii_case(expected.as_os_str())
        })
    }
}
