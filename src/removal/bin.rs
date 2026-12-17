//! A Recycle Bin payload may outlive its restore record. Never act on a
//! container itself. Folder actions operate on the scanned payloads only.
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
        "Windows manages this entry. Only your own Recycle Bin contents can be removed.",
        "O Windows gerencia esta entrada. Só é possível remover conteúdo da sua própria Lixeira.",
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
    if !payload(name) {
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

fn payload(name: &str) -> bool {
    name.len() > 2 && name.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("$R"))
}

pub(super) fn container(path: &Path) -> bool {
    inside(path) && path.components().count() <= 4
}

// Resolve the selected folder, never the contents of another account or disk.
// Only scan-time entries are eligible, even if the bin changes during confirmation.
pub(super) fn targets(selected: &Target) -> Result<Vec<Target>, String> {
    let tree = selected.tree.read().map_err(|_| changed())?;
    if !tree.complete || !selected.is_dir || !container(&selected.path) {
        return Err(changed());
    }
    let anchor = tree.anchor.as_ref().ok_or_else(changed)?;
    let rel = selected
        .path
        .strip_prefix(&anchor.base)
        .map_err(|_| changed())?;
    let mut dir = ROOT;
    let mut last = None;
    for part in rel.iter() {
        let n = tree
            .branches
            .get(dir)
            .and_then(|b| b.nodes.iter().find(|n| part == n.name.as_ref()))
            .ok_or_else(changed)?;
        if n.dir == 0 {
            return Err(changed());
        }
        dir = n.dir;
        last = Some(n);
    }
    let node = last.ok_or_else(changed)?;
    if node.identity != selected.id || node.files != selected.count || node.size != selected.size {
        return Err(changed());
    }
    let mut parent = selected.path.clone();
    let sid = current_sid().ok_or_else(blocked)?;
    if parent.components().count() == 3 {
        let account = tree
            .branches
            .get(dir)
            .and_then(|b| {
                b.nodes
                    .iter()
                    .find(|n| n.name.eq_ignore_ascii_case(&sid) && n.dir != 0)
            })
            .ok_or_else(blocked)?;
        dir = account.dir;
        parent.push(&*account.name);
    } else if !parent
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case(&sid))
    {
        return Err(blocked());
    }
    let items: Vec<_> = tree
        .branches
        .get(dir)
        .ok_or_else(changed)?
        .nodes
        .iter()
        .filter(|n| payload(&n.name))
        .map(|n| Target::from_entry(&parent, n, &selected.tree))
        .collect();
    if items.is_empty() {
        return Err(tr(
            "No recycled files or folders found for this account.",
            "Nenhum arquivo ou pasta na Lixeira desta conta.",
        )
        .into());
    }
    Ok(items)
}

pub(super) fn empty(selected: &Target) -> Result<(), String> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut items = targets(selected)?;
    selected.progress.checked.store(0, Relaxed);
    selected.progress.deleted.store(0, Relaxed);
    for item in &items {
        let mut journal = fastdelete::Journal::new(item.progress.clone());
        item.checked(Mode::Erase, &mut journal, None)?;
        selected.progress.checked.fetch_add(1, Relaxed);
    }
    for (i, item) in items.iter_mut().enumerate() {
        // A surviving hard link may now own the bytes of a previous entry.
        // Refresh only the displayed allocation, never the identity or path.
        {
            let tree = selected.tree.read().map_err(|_| changed())?;
            let mut dir = ROOT;
            let rel = item
                .path
                .strip_prefix(&tree.anchor.as_ref().ok_or_else(changed)?.base)
                .map_err(|_| changed())?;
            for part in rel.iter() {
                let n = tree
                    .branches
                    .get(dir)
                    .and_then(|b| b.nodes.iter().find(|n| part == n.name.as_ref()))
                    .ok_or_else(changed)?;
                dir = n.dir;
                item.size = n.size;
            }
        }
        item.run(Mode::Erase, Pin::erase)
            .map_err(|e| partial(i, e))?;
        selected.progress.deleted.fetch_add(1, Relaxed);
    }
    Ok(())
}
