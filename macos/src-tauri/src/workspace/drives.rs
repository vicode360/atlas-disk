//! macOS volume discovery with Finder-accurate APFS space reporting.
use crate::ui::{tr, Drive};
use std::path::{Path, PathBuf};

fn statvfs_space(path: &Path) -> Option<(u64, u64)> {
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is NUL-terminated and `info` is sized for `libc::statvfs`,
    // initialized by the OS only when the call returns 0.
    let stat = unsafe {
        if libc::statvfs(c_path.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        info.assume_init()
    };
    let unit = stat.f_frsize;
    #[allow(clippy::useless_conversion)]
    let blocks = u64::from(stat.f_blocks);
    #[allow(clippy::useless_conversion)]
    let bavail = u64::from(stat.f_bavail);
    Some((unit.saturating_mul(blocks), unit.saturating_mul(bavail)))
}

fn important_available_bytes(path: &Path) -> Option<u64> {
    use objc2_foundation::{
        NSNumber, NSString, NSURLVolumeAvailableCapacityForImportantUsageKey, NSURL,
    };

    let path_str = path.to_str()?;
    objc2::rc::autoreleasepool(|_| {
        let ns_path = NSString::from_str(path_str);
        let url = NSURL::fileURLWithPath(&ns_path);
        let mut value = None;
        // SAFETY: `NSURLVolumeAvailableCapacityForImportantUsageKey` is a valid Foundation key
        // and `value` receives an optional retained `NSNumber` object from Cocoa.
        let ok = unsafe {
            url.getResourceValue_forKey_error(
                &mut value,
                NSURLVolumeAvailableCapacityForImportantUsageKey,
            )
        }
        .is_ok();
        if !ok {
            return None;
        }
        value
            .and_then(|obj| obj.downcast::<NSNumber>().ok())
            .and_then(|num| u64::try_from(num.longLongValue()).ok())
    })
}

/// Returns `(capacity, used)` matching Finder's APFS available space when available.
pub fn volume_space(path: &Path) -> (u64, u64) {
    let Some((capacity, statvfs_avail)) = statvfs_space(path) else {
        return (0, 0);
    };
    let available = important_available_bytes(path)
        .unwrap_or(statvfs_avail)
        .min(capacity);
    (capacity, capacity.saturating_sub(available))
}

/// Returns Finder-accurate used bytes for the volume containing `path` (or its closest existing ancestor).
pub fn volume_used(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let (capacity, used) = volume_space(existing);
    (capacity > 0).then_some(used)
}

/// Enumerates Home, Macintosh HD · Data, and mounted `/Volumes/*` roots.
pub fn drives() -> Vec<Drive> {
    let mut out = Vec::new();
    let mut add = |raw: PathBuf, title: String| {
        if let Ok(path) = raw.canonicalize() {
            if path.is_dir() && !out.iter().any(|d: &Drive| d.path == path) {
                let (capacity, used) = volume_space(&path);
                out.push(Drive {
                    path,
                    title,
                    capacity,
                    used,
                });
            }
        }
    };
    if let Some(home) = dirs::home_dir() {
        add(home, tr("Home folder", "Pasta pessoal").into());
    }
    add(
        PathBuf::from("/System/Volumes/Data"),
        "Macintosh HD · Data".into(),
    );
    if let Ok(entries) = std::fs::read_dir("/Volumes") {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                let name = entry.file_name().to_string_lossy().into_owned();
                add(entry.path(), name);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_space_and_used_on_root_are_sane() {
        let root = Path::new("/");
        let (capacity, used) = volume_space(root);
        assert!(capacity > 0, "root capacity must be positive");
        assert!(
            used <= capacity,
            "used ({used}) must not exceed capacity ({capacity})"
        );

        let used_opt = volume_used(root).expect("volume_used(/) should return Some");
        assert!(used_opt <= capacity);

        // Non-existent child falls back to closest existing ancestor.
        let missing = root.join("nonexistent-atlas-volume-probe-xyz");
        let missing_used = volume_used(&missing).expect("volume_used on missing child");
        assert!(missing_used <= capacity);
    }

    #[test]
    fn drives_discovers_valid_volumes_without_duplicates() {
        let list = drives();
        assert!(!list.is_empty(), "expected at least one macOS volume");
        for (i, d) in list.iter().enumerate() {
            assert!(d.capacity > 0, "drive {} has zero capacity", d.title);
            assert!(
                d.used <= d.capacity,
                "drive {} has used > capacity",
                d.title
            );
            assert!(
                !list[..i].iter().any(|prev| prev.path == d.path),
                "duplicate canonical path {}",
                d.path.display()
            );
        }
    }
}
