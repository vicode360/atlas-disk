//! macOS removal engine matching the Windows `Target`/`Mode`/`Progress` contract.
use crate::{
    lang::tr,
    scan::{self, Node, Shared},
};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        Arc, PoisonError,
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Trash,
    Erase,
}

#[derive(Default)]
pub struct Progress {
    pub checked: AtomicUsize,
    pub deleted: AtomicUsize,
    pub can_retry: AtomicBool,
}

#[derive(Clone, Default)]
pub struct Target {
    pub path: PathBuf,
    pub id: u64,
    pub is_dir: bool,
    pub size: u64,
    pub count: u64,
    pub tree: Arc<Shared>,
    pub progress: Arc<Progress>,
}

const PROTECTED_EXACT: &[&str] = &[
    "/",
    "/System",
    "/System/Volumes",
    "/System/Volumes/Data",
    "/usr",
    "/bin",
    "/sbin",
    "/dev",
    "/etc",
    "/private",
    "/private/etc",
    "/private/var",
    "/var",
    "/Library",
    "/Applications",
    "/Users",
    "/Volumes",
    "/cores",
    "/opt",
];

const PROTECTED_PREFIXES: &[&str] = &[
    "/System/Library",
    "/System/Cryptexes",
    "/System/iOSSupport",
    "/usr/bin",
    "/usr/sbin",
    "/usr/lib",
    "/usr/libexec",
    "/usr/share",
    "/bin",
    "/sbin",
    "/dev",
    "/etc",
    "/private/etc",
];

fn changed() -> String {
    tr(
        "The item or its location changed. Check the selected path.",
        "O item ou o local mudou. Confira o caminho selecionado.",
    )
    .into()
}

fn protected_error() -> String {
    tr(
        "This system location is protected and cannot be removed by Atlas.",
        "Este local do sistema é protegido e não pode ser removido pelo Atlas.",
    )
    .into()
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() && path.is_absolute() {
        PathBuf::from("/")
    } else {
        out
    }
}

fn is_retryable_io(err: &io::Error) -> bool {
    if matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    ) {
        return true;
    }
    matches!(
        err.raw_os_error(),
        Some(libc::EBUSY | libc::EAGAIN | libc::EACCES | libc::EPERM | libc::ETXTBSY)
    )
}

fn is_retryable_trash_error(err: &trash::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("permission")
        || msg.contains("busy")
        || msg.contains("in use")
        || msg.contains("temporar")
        || msg.contains("denied")
        || msg.contains("not permitted")
}

pub(crate) fn ns_file_manager_context() -> trash::TrashContext {
    let mut ctx = trash::TrashContext::new();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx
}

fn parent_mtime(path: &Path) -> Option<i64> {
    let parent = path.parent()?;
    let meta = fs::symlink_metadata(parent).ok()?;
    Some(scan::stamp(&meta))
}

impl Target {
    pub fn from_entry(parent: &Path, entry: &Node, tree: &Arc<Shared>) -> Self {
        Self {
            path: parent.join(&*entry.name),
            id: entry.identity,
            is_dir: entry.dir != 0,
            size: entry.size,
            count: entry.files,
            tree: Arc::clone(tree),
            progress: Arc::new(Progress::default()),
        }
    }

    pub fn in_bin(&self) -> bool {
        let normalized = normalize_lexical(&self.path);
        if let Some(home) = dirs::home_dir() {
            let user_trash = normalize_lexical(&home.join(".Trash"));
            if normalized.starts_with(&user_trash) && normalized != user_trash {
                return true;
            }
        }
        let mut comps = normalized.components();
        matches!(comps.next(), Some(Component::RootDir))
            && matches!(comps.next(), Some(Component::Normal(s)) if s == "Volumes")
            && matches!(comps.next(), Some(Component::Normal(_)))
            && matches!(comps.next(), Some(Component::Normal(s)) if s == ".Trashes")
            && matches!(comps.next(), Some(Component::Normal(_)))
            && comps.next().is_some()
    }

    pub fn bin_container(&self) -> bool {
        false
    }

    pub fn is_protected(path: &Path, scan_root: Option<&Path>) -> bool {
        if !path.is_absolute() {
            return true;
        }
        let normalized = normalize_lexical(path);
        if let Some(root) = scan_root {
            if normalized == normalize_lexical(root) {
                return true;
            }
        }
        if PROTECTED_EXACT.iter().any(|p| normalized == Path::new(p)) {
            return true;
        }
        if PROTECTED_PREFIXES
            .iter()
            .any(|p| normalized.starts_with(Path::new(p)))
        {
            return true;
        }
        if let Some(home) = dirs::home_dir() {
            if normalized == normalize_lexical(&home) {
                return true;
            }
        }
        false
    }

    pub fn apply(&self, mode: Mode) -> Result<(), String> {
        self.progress.can_retry.store(false, Relaxed);
        self.progress.checked.store(0, Relaxed);
        self.progress.deleted.store(0, Relaxed);
        let anchor = self
            .tree
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .anchor
            .clone()
            .ok_or_else(changed)?;

        if Self::is_protected(&self.path, Some(&anchor.base)) {
            return Err(protected_error());
        }
        if !self.path.is_absolute() || !anchor.matches(&self.path, self.id) {
            return Err(changed());
        }

        let meta = fs::symlink_metadata(&self.path).map_err(|err| {
            self.progress
                .can_retry
                .store(is_retryable_io(&err), Relaxed);
            changed()
        })?;
        if meta.is_symlink() || meta.dev() != anchor.device || meta.ino() != self.id {
            return Err(changed());
        }
        if self.is_dir != meta.is_dir() {
            return Err(changed());
        }

        match mode {
            Mode::Trash => self.apply_trash(),
            Mode::Erase => self.apply_erase(&anchor),
        }
    }

    fn apply_trash(&self) -> Result<(), String> {
        let ctx = ns_file_manager_context();
        if let Err(err) = ctx.delete(&self.path) {
            let retryable = is_retryable_trash_error(&err);
            self.progress.can_retry.store(retryable, Relaxed);
            return Err(format!(
                "{} ({err})",
                tr(
                    "Could not move the item to the Trash.",
                    "Não foi possível mover o item para a Lixeira."
                )
            ));
        }

        let mtime = parent_mtime(&self.path);
        let mut tree = self.tree.write().unwrap_or_else(PoisonError::into_inner);
        tree.detach(&self.path, self.id, self.is_dir, mtime);
        Ok(())
    }

    fn apply_erase(&self, anchor: &scan::identity::Anchor) -> Result<(), String> {
        if !self.is_dir {
            let meta = fs::symlink_metadata(&self.path).map_err(|err| {
                self.progress
                    .can_retry
                    .store(is_retryable_io(&err), Relaxed);
                changed()
            })?;
            if !meta.is_file()
                || meta.is_symlink()
                || meta.dev() != anchor.device
                || meta.ino() != self.id
            {
                return Err(changed());
            }
            self.progress.checked.store(1, Relaxed);
            if let Err(err) = fs::remove_file(&self.path) {
                self.progress
                    .can_retry
                    .store(is_retryable_io(&err), Relaxed);
                return Err(format!(
                    "{} ({err})",
                    tr(
                        "Could not delete this file permanently.",
                        "Não foi possível excluir este arquivo permanentemente."
                    )
                ));
            }
            self.progress.deleted.store(1, Relaxed);
            let mtime = parent_mtime(&self.path);
            let mut tree = self.tree.write().unwrap_or_else(PoisonError::into_inner);
            tree.detach(&self.path, self.id, false, mtime);
            return Ok(());
        }

        self.erase_dir(anchor)
    }

    fn erase_dir(&self, anchor: &scan::identity::Anchor) -> Result<(), String> {
        let mut files: Vec<(PathBuf, u64, bool)> = Vec::new();
        let mut dirs: Vec<(PathBuf, u64)> = vec![(self.path.clone(), self.id)];
        let mut stack: Vec<(PathBuf, u64)> = vec![(self.path.clone(), self.id)];

        while let Some((dir_path, expected_ino)) = stack.pop() {
            let meta = fs::symlink_metadata(&dir_path).map_err(|err| {
                self.progress
                    .can_retry
                    .store(is_retryable_io(&err), Relaxed);
                format!(
                    "{} ({err})",
                    tr(
                        "Could not inspect a folder before deletion.",
                        "Não foi possível verificar uma pasta antes da exclusão."
                    )
                )
            })?;
            if !meta.is_dir()
                || meta.is_symlink()
                || meta.dev() != anchor.device
                || meta.ino() != expected_ino
            {
                return Err(changed());
            }

            let entries = fs::read_dir(&dir_path).map_err(|err| {
                self.progress
                    .can_retry
                    .store(is_retryable_io(&err), Relaxed);
                format!(
                    "{} ({err})",
                    tr(
                        "Could not read folder contents before deletion.",
                        "Não foi possível ler o conteúdo da pasta antes da exclusão."
                    )
                )
            })?;

            for entry in entries {
                let entry = entry.map_err(|err| {
                    self.progress
                        .can_retry
                        .store(is_retryable_io(&err), Relaxed);
                    format!(
                        "{} ({err})",
                        tr(
                            "Could not read an item inside this folder.",
                            "Não foi possível ler um item dentro desta pasta."
                        )
                    )
                })?;
                let child_path = entry.path();
                let child_meta = fs::symlink_metadata(&child_path).map_err(|err| {
                    self.progress
                        .can_retry
                        .store(is_retryable_io(&err), Relaxed);
                    changed()
                })?;
                self.progress.checked.fetch_add(1, Relaxed);

                let ft = child_meta.file_type();
                if ft.is_symlink() {
                    // Never follow symlinks: unlink the symlink itself and keep its target intact.
                    files.push((child_path, child_meta.ino(), true));
                    continue;
                }
                if child_meta.dev() != anchor.device {
                    return Err(tr(
                        "This folder contains a mounted volume. Atlas will not cross disk boundaries.",
                        "Esta pasta contém um volume montado. O Atlas não cruzará limites de disco.",
                    )
                    .into());
                }
                if ft.is_dir() {
                    dirs.push((child_path.clone(), child_meta.ino()));
                    stack.push((child_path, child_meta.ino()));
                } else {
                    files.push((child_path, child_meta.ino(), false));
                }
            }
        }

        let mut removed_items: Vec<(PathBuf, u64, bool)> = Vec::new();
        let mut failure: Option<String> = None;

        for (file_path, expected_ino, is_symlink) in files {
            let meta = match fs::symlink_metadata(&file_path) {
                Ok(m) => m,
                Err(err) => {
                    self.progress
                        .can_retry
                        .store(is_retryable_io(&err), Relaxed);
                    failure = Some(changed());
                    break;
                }
            };
            let type_ok = if is_symlink {
                meta.is_symlink()
            } else {
                !meta.is_symlink() && !meta.is_dir()
            };
            if !type_ok || meta.dev() != anchor.device || meta.ino() != expected_ino {
                failure = Some(changed());
                break;
            }
            if let Err(err) = fs::remove_file(&file_path) {
                self.progress
                    .can_retry
                    .store(is_retryable_io(&err), Relaxed);
                failure = Some(format!(
                    "{} ({err})",
                    tr(
                        "Could not delete an item inside this folder.",
                        "Não foi possível excluir um item dentro desta pasta."
                    )
                ));
                break;
            }
            self.progress.deleted.fetch_add(1, Relaxed);
            removed_items.push((file_path, expected_ino, false));
        }

        if failure.is_none() {
            for (dir_path, expected_ino) in dirs.into_iter().rev() {
                let meta = match fs::symlink_metadata(&dir_path) {
                    Ok(m) => m,
                    Err(err) => {
                        self.progress
                            .can_retry
                            .store(is_retryable_io(&err), Relaxed);
                        failure = Some(changed());
                        break;
                    }
                };
                if !meta.is_dir()
                    || meta.is_symlink()
                    || meta.dev() != anchor.device
                    || meta.ino() != expected_ino
                {
                    failure = Some(changed());
                    break;
                }
                if let Err(err) = fs::remove_dir(&dir_path) {
                    self.progress
                        .can_retry
                        .store(is_retryable_io(&err), Relaxed);
                    failure = Some(format!(
                        "{} ({err})",
                        tr(
                            "Could not remove a folder after emptying its contents.",
                            "Não foi possível remover uma pasta após esvaziar seu conteúdo."
                        )
                    ));
                    break;
                }
                removed_items.push((dir_path, expected_ino, true));
            }
        }

        if let Some(err_msg) = failure {
            // Detach everything that was already removed so the map stays consistent.
            let mut tree = self.tree.write().unwrap_or_else(PoisonError::into_inner);
            for (removed_path, removed_ino, is_dir) in removed_items {
                let mtime = parent_mtime(&removed_path);
                tree.detach(&removed_path, removed_ino, is_dir, mtime);
            }
            return Err(err_msg);
        }

        let mtime = parent_mtime(&self.path);
        let mut tree = self.tree.write().unwrap_or_else(PoisonError::into_inner);
        tree.detach(&self.path, self.id, true, mtime);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{scan, Stats, ROOT};
    use std::os::unix::fs::symlink;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "atlas-removal-{label}-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
        fn canonical(&self) -> PathBuf {
            fs::canonicalize(&self.0).expect("canonicalize temp dir")
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn find_entry(tree: &Shared, parent_path: &Path, name: &str) -> (u64, Node) {
        let guard = tree.read().expect("read tree");
        let anchor = guard.anchor.as_ref().expect("anchor");
        let rel = parent_path.strip_prefix(&anchor.base).expect("strip");
        let mut dir = ROOT;
        for comp in rel.components() {
            let Component::Normal(part) = comp else {
                panic!("unexpected component");
            };
            let node = guard.branches[dir]
                .nodes
                .iter()
                .find(|n| n.name.as_ref() == part.to_string_lossy().as_ref())
                .expect("branch node");
            dir = node.dir;
        }
        let node = guard.branches[dir]
            .nodes
            .iter()
            .find(|n| n.name.as_ref() == name)
            .expect("entry node")
            .clone();
        (node.identity, node)
    }

    #[test]
    fn is_protected_checks_system_roots_and_allows_user_paths() {
        let scan_root = Path::new("/Users/tester/scan-root");
        assert!(Target::is_protected(Path::new("/"), None));
        assert!(Target::is_protected(
            Path::new("/System/Library/Fonts"),
            None
        ));
        assert!(Target::is_protected(Path::new("/usr/bin"), None));
        assert!(Target::is_protected(scan_root, Some(scan_root)));
        if let Some(home) = dirs::home_dir() {
            assert!(Target::is_protected(&home, None));
            assert!(!Target::is_protected(
                &home.join("Library/Caches/Foo"),
                Some(&home)
            ));
            assert!(!Target::is_protected(
                &home.join("Developer/proj/target"),
                Some(&home)
            ));
            assert!(!Target::is_protected(&home.join(".cache"), Some(&home)));
            assert!(!Target::is_protected(
                &home.join("Apps/Demo.app"),
                Some(&home)
            ));
            assert!(!Target::is_protected(&home.join("proj/.env"), Some(&home)));
        }
        assert!(!Target::is_protected(
            Path::new("/tmp/atlas-test/file.bin"),
            Some(Path::new("/tmp/atlas-test"))
        ));
        assert!(!Target::is_protected(
            Path::new("/Volumes/External/MyApp.app"),
            Some(Path::new("/Volumes/External"))
        ));
    }

    #[test]
    fn erase_deletes_single_file_and_detaches_from_tree() {
        let tmp = TempDir::new("single-file");
        let root = tmp.canonical();
        let file = root.join("sample.bin");
        fs::write(&file, vec![7u8; 8192]).expect("write file");

        let shared = Arc::new(Shared::default());
        scan(&root, &Stats::default(), 2, &shared);
        let (_, node) = find_entry(&shared, &root, "sample.bin");
        let target = Target::from_entry(&root, &node, &shared);
        assert!(target.size > 0);

        target.apply(Mode::Erase).expect("erase single file");
        assert!(!file.exists());
        let tree = shared.read().expect("read tree");
        assert_eq!(tree.size, 0);
        assert_eq!(tree.files, 0);
    }

    #[test]
    fn erase_deletes_nested_dir_with_dotfile_and_leaves_symlink_target_intact() {
        let outside = TempDir::new("outside");
        let outside_root = outside.canonical();
        let survivor = outside_root.join("keep.txt");
        fs::write(&survivor, b"do not delete").expect("write survivor");

        let tmp = TempDir::new("nested-dir");
        let root = tmp.canonical();
        let folder = root.join("bundle");
        let inner = folder.join("sub");
        fs::create_dir_all(&inner).expect("create inner");
        fs::write(inner.join(".hidden"), vec![1u8; 4096]).expect("write hidden");
        symlink(&survivor, inner.join("link-to-outside")).expect("create symlink");

        let shared = Arc::new(Shared::default());
        scan(&root, &Stats::default(), 2, &shared);
        let (_, node) = find_entry(&shared, &root, "bundle");
        let target = Target::from_entry(&root, &node, &shared);

        target.apply(Mode::Erase).expect("erase folder");
        assert!(!folder.exists());
        assert!(survivor.exists());
        let tree = shared.read().expect("read tree");
        assert_eq!(tree.dirs, 1);
        assert_eq!(tree.files, 0);
        assert_eq!(tree.size, 0);
    }

    #[test]
    fn erase_preserves_hardlink_total_size() {
        let tmp = TempDir::new("hardlink");
        let root = tmp.canonical();
        let a = root.join("alpha.bin");
        let b = root.join("beta.bin");
        fs::write(&a, vec![5u8; 16384]).expect("write alpha");
        fs::hard_link(&a, &b).expect("hard link beta");

        let shared = Arc::new(Shared::default());
        scan(&root, &Stats::default(), 2, &shared);
        let (initial_size, initial_files) = {
            let tree = shared.read().expect("read tree");
            (tree.size, tree.files)
        };
        assert!(initial_size > 0);
        assert_eq!(initial_files, 2);

        let (_, node_a) = find_entry(&shared, &root, "alpha.bin");
        let target = Target::from_entry(&root, &node_a, &shared);
        target.apply(Mode::Erase).expect("erase one alias");

        assert!(!a.exists());
        assert!(b.exists());
        let tree = shared.read().expect("read tree");
        assert_eq!(tree.files, 1);
        assert_eq!(tree.size, initial_size);
    }

    #[test]
    fn erase_refuses_replaced_inode_or_symlink() {
        let tmp = TempDir::new("toctou");
        let root = tmp.canonical();
        let file = root.join("item.bin");
        fs::write(&file, vec![1u8; 4096]).expect("write original");

        let shared = Arc::new(Shared::default());
        scan(&root, &Stats::default(), 2, &shared);
        let (_, node) = find_entry(&shared, &root, "item.bin");
        let target = Target::from_entry(&root, &node, &shared);

        // Replace with a brand-new inode.
        fs::remove_file(&file).expect("remove original");
        fs::write(&file, vec![2u8; 4096]).expect("write replacement");
        assert!(target.apply(Mode::Erase).is_err());
        assert!(file.exists());

        // Replace with a symlink.
        let decoy = root.join("decoy.bin");
        fs::write(&decoy, b"decoy").expect("write decoy");
        fs::remove_file(&file).expect("remove replacement");
        symlink(&decoy, &file).expect("create symlink");
        assert!(target.apply(Mode::Erase).is_err());
        assert!(decoy.exists());
    }

    #[test]
    fn erase_refuses_protected_path_and_scan_root() {
        let tmp = TempDir::new("protected");
        let root = tmp.canonical();
        let shared = Arc::new(Shared::default());
        scan(&root, &Stats::default(), 2, &shared);
        let root_ino = fs::symlink_metadata(&root).expect("meta").ino();

        let root_target = Target {
            path: root.clone(),
            id: root_ino,
            is_dir: true,
            size: 0,
            count: 0,
            tree: Arc::clone(&shared),
            progress: Arc::new(Progress::default()),
        };
        assert!(root_target.apply(Mode::Erase).is_err());
        assert!(root.exists());

        let sys_target = Target {
            path: PathBuf::from("/System/Library/Fonts"),
            id: 1,
            is_dir: true,
            size: 0,
            count: 0,
            tree: shared,
            progress: Arc::new(Progress::default()),
        };
        assert!(sys_target.apply(Mode::Erase).is_err());
    }

    #[test]
    fn ns_file_manager_context_uses_ns_file_manager_method() {
        let ctx = ns_file_manager_context();
        #[cfg(target_os = "macos")]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            assert!(matches!(ctx.delete_method(), DeleteMethod::NsFileManager));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = ctx;
    }
}
