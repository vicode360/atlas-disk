use crate::{
    lang::tr,
    scan::{
        identity::{Anchor, Key},
        Node, Shared, Tree, ROOT,
    },
};
use std::{
    fs::{self, File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
};
use windows_sys::Win32::Storage::FileSystem::*;
mod recycle;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Trash,
    Erase,
}

#[derive(Clone, Default)]
pub struct Target {
    pub path: PathBuf,
    pub id: u64,
    pub is_dir: bool,
    pub size: u64,
    pub count: u64,
    // Keep the actual scan behind this menu, not the current path or a later
    // scan. A menu selection never initiates an I/O operation on the UI thread.
    pub tree: Arc<Shared>,
}

pub fn recycle_blocked() -> &'static str {
    tr(
        "Recycling was blocked. Atlas will not retry with permanent deletion.",
        "Envio à Lixeira bloqueado. O Atlas não tentará excluir permanentemente.",
    )
}

fn changed() -> String {
    tr(
        "Atlas could not verify the item or its location. Check the refreshed map.",
        "O Atlas não conseguiu confirmar o item ou sua localização. Confira o mapa atualizado.",
    )
    .into()
}

fn validate_path(path: &Path) -> Result<(), String> {
    let mut components = path.components();
    if !matches!(components.next(),Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        || components.next() != Some(Component::RootDir)
    {
        return Err(changed());
    }
    let text = path.to_str().ok_or_else(changed)?;
    // Do not let DOS normalization reinterpret a name at the Shell boundary.
    for name in text.get(3..).ok_or_else(changed)?.split('\\') {
        let stem = name
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let device = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|s| {
                s.chars().count() == 1
                    && s.contains([
                        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
                    ])
            })
        });
        if name.is_empty()
            || name.ends_with([' ', '.'])
            || name.contains(['/', ':', '*', '?', '"', '<', '>', '|'])
            || name.chars().any(char::is_control)
            || device
        {
            return Err(changed());
        }
    }
    let first = components
        .next()
        .and_then(|c| c.as_os_str().to_str())
        .ok_or_else(changed)?;
    if [
        "Windows",
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
        "System Volume Information",
        "Recovery",
        "Boot",
        "EFI",
        "PerfLogs",
        "pagefile.sys",
        "hiberfil.sys",
        "swapfile.sys",
        "bootmgr",
    ]
    .iter()
    .any(|s| first.eq_ignore_ascii_case(s))
        || first.starts_with('$')
        || first.eq_ignore_ascii_case("Users") && components.count() < 2
    {
        return Err(tr(
            "Protected system or profile folder.",
            "Pasta do sistema ou de perfil protegida.",
        )
        .into());
    }
    let exe = std::env::current_exe().map_err(|_| changed())?;
    if exe
        .ancestors()
        .any(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    {
        return Err(tr(
            "Atlas is running from this location.",
            "O Atlas está sendo executado neste local.",
        )
        .into());
    }
    Ok(())
}

struct Pin {
    file: File,
    key: Key,
    path: PathBuf,
}

impl Pin {
    fn acquire(anchor: &Anchor, path: &Path, key: Key, erase: bool) -> Result<Self, String> {
        // Deny delete sharing (rename included). Do not follow a reparse
        // point at the final component. Each ancestor is already pinned.
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_READ_DATA | if erase { DELETE } else { 0 })
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|e| format!("{} {e}", changed()))?;
        let pin = Self {
            file,
            key,
            path: path.to_owned(),
        };
        pin.verify(anchor)?;
        Ok(pin)
    }
    fn verify(&self, anchor: &Anchor) -> Result<(), String> {
        if self.key.volume != anchor.chain[0].volume
            || Key::read(&self.file).ok() != Some(self.key)
            || !anchor.matches(&self.path, &self.file)
        {
            return Err(changed());
        }
        Ok(())
    }
    fn erase(self, anchor: &Anchor) -> Result<(), String> {
        self.verify(anchor)?;
        // SAFETY: the same open, non-share-delete handle just verified above
        // is used to set disposition. There is no second path-based delete.
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        if unsafe {
            SetFileInformationByHandle(
                self.file.as_raw_handle(),
                FileDispositionInfo,
                std::ptr::from_ref(&disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        drop(self.file);
        if !matches!(self.path.try_exists(), Ok(false)) {
            return Err(tr(
                "Windows did not confirm removal.",
                "O Windows não confirmou a exclusão.",
            )
            .into());
        }
        Ok(())
    }
}

fn child_key(anchor: &Anchor, node: &Node) -> Key {
    Key {
        volume: anchor.chain[0].volume,
        id: node.identity,
        directory: node.dir != 0,
    }
}

fn verify_children(path: &Path, nodes: &[Node]) -> Result<(), String> {
    let mut expected: std::collections::HashSet<&str> =
        nodes.iter().map(|n| n.name.as_ref()).collect();
    if expected.len() != nodes.len() {
        return Err(changed());
    }
    for entry in fs::read_dir(path).map_err(|_| changed())? {
        let name = entry.map_err(|_| changed())?.file_name();
        if !expected.remove(name.to_str().ok_or_else(changed)?) {
            return Err(changed());
        }
    }
    if !expected.is_empty() {
        return Err(changed());
    }
    Ok(())
}

// Preflight the full subtree before the first change. On the second pass
// walk only the scanned entries (never a newly discovered name), opening
// and checking each child again. A later addition makes the OS reject the
// final nonempty directory disposition rather than deleting that addition.
fn walk(
    tree: &Tree,
    anchor: &Anchor,
    current: Pin,
    dir: usize,
    erase: bool,
    commit: &mut dyn FnMut(Pin, &Anchor) -> Result<(), String>,
) -> Result<(), String> {
    if dir != 0 {
        let branch = tree.branches.get(dir).ok_or_else(changed)?;
        if !branch.fully_enumerated {
            return Err(changed());
        }
        let children = &branch.nodes;
        verify_children(&current.path, children)?;
        for child in children {
            let path = current.path.join(child.name.as_ref());
            validate_path(&path)?;
            let pin = Pin::acquire(anchor, &path, child_key(anchor, child), erase)?;
            walk(tree, anchor, pin, child.dir, erase, commit)?;
        }
    }
    if erase {
        commit(current, anchor)?;
    }
    Ok(())
}

type Recycle = fn(Pin, &Anchor) -> Result<(), String>;

impl Target {
    pub fn from_entry(parent: &Path, n: &Node, tree: &Arc<Shared>) -> Self {
        Self {
            path: parent.join(&*n.name),
            id: n.identity,
            is_dir: n.dir != 0,
            size: n.size,
            count: n.files,
            tree: tree.clone(),
        }
    }

    pub fn apply(&self, mode: Mode) -> Result<(), String> {
        match mode {
            Mode::Trash => self.checked(Some(recycle::send), |_, _| Err(changed())),
            Mode::Erase => self.execute(Pin::erase),
        }?;
        // Shell success and permanent handle disposition have independent
        // confirmation paths. Neither patches the model until confirmed.
        use std::os::windows::fs::MetadataExt;
        let time = self
            .path
            .parent()
            .and_then(|p| std::fs::symlink_metadata(p).ok())
            .map(|m| m.last_write_time() as i64);
        self.tree
            .write()
            .map_err(|_| changed())?
            .detach(&self.path, self.id, self.is_dir, time)
            .ok_or_else(changed)
    }

    fn execute(
        &self,
        commit: impl FnMut(Pin, &Anchor) -> Result<(), String>,
    ) -> Result<(), String> {
        self.checked(None, commit)
    }

    fn checked(
        &self,
        recycle: Option<Recycle>,
        mut commit: impl FnMut(Pin, &Anchor) -> Result<(), String>,
    ) -> Result<(), String> {
        validate_path(&self.path)?;
        let tree = self.tree.read().map_err(|_| changed())?;
        if !tree.complete {
            return Err(tr(
                "Complete the scan before removing items.",
                "Conclua a análise antes de remover itens.",
            )
            .into());
        }
        let anchor = tree.anchor.as_ref().ok_or_else(|| {
            tr(
                "Removal requires a verified local fixed NTFS drive.",
                "A remoção exige uma unidade NTFS local fixa e verificada.",
            )
            .to_owned()
        })?;
        let relative = self
            .path
            .strip_prefix(&anchor.base)
            .map_err(|_| changed())?;
        let mut parents = Vec::new();
        let bases: Vec<_> = anchor.base.ancestors().collect();
        if bases.len() != anchor.chain.len() {
            return Err(changed());
        }
        for (p, key) in bases.into_iter().rev().zip(&anchor.chain) {
            parents.push(Pin::acquire(anchor, p, *key, false)?);
        }
        let mut dir = ROOT;
        let mut path = anchor.base.clone();
        let mut components = relative.components().peekable();
        while let Some(Component::Normal(name)) = components.next() {
            let node = tree
                .branches
                .get(dir)
                .and_then(|b| b.nodes.iter().find(|n| name == n.name.as_ref()))
                .ok_or_else(changed)?;
            path.push(name);
            let key = child_key(anchor, node);
            if components.peek().is_some() {
                if !key.directory {
                    return Err(changed());
                }
                parents.push(Pin::acquire(anchor, &path, key, false)?);
                dir = node.dir;
                continue;
            }
            if self.id != key.id
                || self.is_dir != key.directory
                || self.path != path
                || self.count != node.files
                || self.size != node.size
            {
                return Err(changed());
            }
            let pin = Pin::acquire(anchor, &path, key, false)?;
            walk(&tree, anchor, pin, node.dir, false, &mut commit)?;
            for p in &parents {
                p.verify(anchor)?;
            }
            // The Shell moves the selected item as one unit. Never hand this
            // request to the destructive, per-entry commit loop.
            if let Some(send) = recycle {
                let pin = Pin::acquire(anchor, &path, key, false)?;
                return send(pin, anchor);
            }
            let pin = Pin::acquire(anchor, &path, key, true)?;
            let mut removed = 0;
            return walk(&tree, anchor, pin, node.dir, true, &mut |p, a| {
                commit(p, a)?;
                removed += 1;
                Ok(())
            })
            .map_err(|e| partial(removed, e));
        }
        Err(changed())
    }
}

fn partial(removed: usize, reason: String) -> String {
    if removed == 0 {
        return reason;
    }
    format!(
        "{} {removed}. {reason}",
        tr(
            "Deletion stopped. Entries already removed:",
            "Exclusão interrompida. Itens já removidos:"
        )
    )
}

#[cfg(test)]
mod tests;
