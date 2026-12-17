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
mod bin;
mod fastdelete;
mod recycle;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Trash,
    Erase,
}

#[derive(Default)]
pub struct Progress {
    pub checked: std::sync::atomic::AtomicUsize,
    pub deleted: std::sync::atomic::AtomicUsize,
    pub can_retry: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Default)]
pub struct Target {
    pub path: PathBuf,
    pub id: u64,
    pub is_dir: bool,
    pub size: u64,
    pub count: u64,
    pub progress: Arc<Progress>,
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
        "The item or its location changed. Check the selected path.",
        "O item ou o local mudou. Confira o caminho selecionado.",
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
        validate_name(name)?;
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

fn validate_name(name: &str) -> Result<(), String> {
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
    Ok(())
}

fn incomplete() -> String {
    tr(
        "Some entries could not be verified. Check permissions and links in this folder.",
        "Há itens não verificados. Confira as permissões e os links da pasta.",
    )
    .into()
}

fn windows_error(path: &Path, e: std::io::Error) -> String {
    let reason = match e.raw_os_error() {
        Some(32 | 33 | 1224) => tr(
            "File in use. Close the app using it, then try again.",
            "Arquivo em uso. Feche o programa que o utiliza e tente de novo.",
        ),
        Some(5 | 1314) => tr(
            "Windows denied access. Check the file permissions.",
            "O Windows negou acesso. Confira as permissões do arquivo.",
        ),
        Some(145) => tr(
            "The folder is no longer empty.",
            "A pasta não está mais vazia.",
        ),
        _ => tr(
            "Windows could not remove this item.",
            "O Windows não conseguiu remover o item.",
        ),
    };
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    format!("{reason}\n{name} · {e}")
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
        let exclusive = erase && !key.directory;
        let access = FILE_READ_ATTRIBUTES
            | if exclusive { 0 } else { FILE_READ_DATA }
            | if erase { DELETE } else { 0 };
        let file = OpenOptions::new()
            .access_mode(access)
            .share_mode(if exclusive { 0 } else { FILE_SHARE_READ })
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|e| windows_error(path, e))?;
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
        let readonly = self
            .file
            .metadata()
            .map_err(|e| windows_error(&self.path, e))?
            .permissions()
            .readonly();
        let ok = if readonly {
            // Ignore only this attribute on this verified handle. Changing
            // attributes by path could affect another surviving hard link.
            let flags = FILE_DISPOSITION_INFO_EX {
                Flags: FILE_DISPOSITION_FLAG_DELETE
                    | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
            };
            unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfoEx,
                    std::ptr::from_ref(&flags).cast(),
                    size_of_val(&flags) as u32,
                )
            }
        } else {
            let flags = FILE_DISPOSITION_INFO { DeleteFile: true };
            unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfo,
                    std::ptr::from_ref(&flags).cast(),
                    size_of_val(&flags) as u32,
                )
            }
        };
        if ok == 0 {
            return Err(windows_error(&self.path, std::io::Error::last_os_error()));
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
    for entry in fs::read_dir(path).map_err(|e| windows_error(path, e))? {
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

// Only the Shell recycling path uses serial preflight. The permanent
// engine pins directories and checks all files before committing.
fn verify_recycle(tree: &Tree, anchor: &Anchor, current: &Pin, dir: usize) -> Result<(), String> {
    if dir == 0 {
        return Ok(());
    }
    let branch = tree.branches.get(dir).ok_or_else(changed)?;
    if !branch.fully_enumerated {
        return Err(incomplete());
    }
    verify_children(&current.path, &branch.nodes)?;
    for child in &branch.nodes {
        validate_name(&child.name)?;
        let path = current.path.join(&*child.name);
        let pin = Pin::acquire(anchor, &path, child_key(anchor, child), false)?;
        verify_recycle(tree, anchor, &pin, child.dir)?;
    }
    Ok(())
}

impl Target {
    pub fn from_entry(parent: &Path, n: &Node, tree: &Arc<Shared>) -> Self {
        Self {
            path: parent.join(&*n.name),
            id: n.identity,
            is_dir: n.dir != 0,
            size: n.size,
            count: n.files,
            progress: Arc::default(),
            tree: tree.clone(),
        }
    }

    pub fn bin_container(&self) -> bool {
        self.is_dir && bin::container(&self.path)
    }

    pub fn in_bin(&self) -> bool {
        bin::inside(&self.path)
    }

    pub fn apply(&self, mode: Mode) -> Result<(), String> {
        if mode == Mode::Erase && self.bin_container() {
            return bin::empty(self);
        }
        self.run(mode, Pin::erase)
    }

    #[cfg(test)]
    fn execute(
        &self,
        mut commit: impl FnMut(Pin, &Anchor) -> Result<(), String> + Send,
    ) -> Result<(), String> {
        let f = std::sync::Mutex::new(&mut commit);
        self.run(Mode::Erase, |p, a| f.lock().unwrap()(p, a))
    }

    fn run(
        &self,
        mode: Mode,
        commit: impl Fn(Pin, &Anchor) -> Result<(), String> + Sync,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering::Relaxed;
        self.progress.can_retry.store(false, Relaxed);
        let mut journal = fastdelete::Journal::new(self.progress.clone());
        let result = self.checked(mode, &mut journal, Some(&commit));
        let removed = journal.count();
        if removed > 0 {
            let mut tree = self.tree.write().map_err(|_| changed())?;
            journal.patch(&mut tree, self).ok_or_else(changed)?;
        } else if result.is_err() && mode == Mode::Erase {
            self.progress.can_retry.store(true, Relaxed);
        }
        result.map_err(|e| partial(removed, e))
    }

    fn checked(
        &self,
        mode: Mode,
        journal: &mut fastdelete::Journal,
        commit: Option<&fastdelete::Commit<'_>>,
    ) -> Result<(), String> {
        validate_path(&self.path)?;
        let record = bin::record_name(&self.path, mode)?;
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
            let pin = Pin::acquire(anchor, &path, key, mode == Mode::Erase)?;
            for p in &parents {
                p.verify(anchor)?;
            }
            if mode == Mode::Trash {
                if commit.is_none() {
                    return Err(changed());
                }
                verify_recycle(&tree, anchor, &pin, node.dir)?;
                recycle::send(pin, anchor)?;
                journal.root = true;
                return Ok(());
            }
            let record =
                bin::pin_record(self, record.as_deref(), &tree.branches[dir].nodes, anchor)?;
            fastdelete::delete(&tree, anchor, pin, node.dir, journal, commit)?;
            if let (Some(record), Some(commit)) = (record, commit) {
                let receipt = (record.path.clone(), record.key.id);
                commit(record, anchor)?;
                journal.record = Some(receipt);
            }
            return Ok(());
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
