//! A Recycle Bin payload may outlive its restore record. Never act on a
//! whole bin, an account directory or a restore record selected on its own.
use super::*;
use std::{mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(super) fn current_sid() -> Option<String> {
    // SAFETY: query the process token only. The aligned backing buffer owns
    // the SID until conversion. Each Windows allocation is released once.
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buf = [0usize; 128];
        let mut used = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of::<[usize; 128]>() as u32,
            &mut used,
        );
        CloseHandle(token);
        if ok == 0 || used < size_of::<TOKEN_USER>() as u32 {
            return None;
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut sid = ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return None;
        }
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16(std::slice::from_raw_parts(sid, len)).ok();
        LocalFree(sid.cast());
        text
    }
}

pub(super) fn inside(path: &Path) -> bool {
    path.components()
        .nth(2)
        .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

fn blocked() -> String {
    tr(
        "Select an individual item in your own Recycle Bin.",
        "Selecione um item individual da sua própria Lixeira.",
    )
    .into()
}

// Only the top-level $R payload has a corresponding $I restore record.
// Descendants of a recycled folder are ordinary entries.
pub(super) fn record_name(path: &Path, mode: Mode) -> Result<Option<String>, String> {
    if !inside(path) {
        return Ok(None);
    }
    if mode != Mode::Erase {
        return Err(blocked());
    }
    let mut tail = path.components().skip(3);
    let sid = current_sid().ok_or_else(blocked)?;
    if tail
        .next()
        .is_none_or(|p| !p.as_os_str().eq_ignore_ascii_case(&sid))
    {
        return Err(blocked());
    }
    let name = tail
        .next()
        .and_then(|p| p.as_os_str().to_str())
        .ok_or_else(blocked)?;
    if !name.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("$R")) || name.len() <= 2 {
        return Err(blocked());
    }
    Ok(tail.next().is_none().then(|| format!("$I{}", &name[2..])))
}

// Never infer authority from the $I name alone. The record must be an
// ordinary file with the exact identity in the same scanned directory.
pub(super) fn pin_record(
    target: &Target,
    name: Option<&str>,
    siblings: &[Node],
    anchor: &Anchor,
) -> Result<Option<Pin>, String> {
    let Some(name) = name else { return Ok(None) };
    let path = target.path.with_file_name(name);
    let mut records = siblings
        .iter()
        .filter(|n| n.name.eq_ignore_ascii_case(name));
    let Some(record) = records.next() else {
        return match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            _ => Err(changed()),
        };
    };
    if record.dir != 0 || records.next().is_some() {
        return Err(changed());
    }
    let path = target.path.with_file_name(&*record.name);
    Pin::acquire(anchor, &path, child_key(anchor, record), true).map(Some)
}
