use crate::lang::tr;
use crate::scan::Node;
use std::{
    fs::{self, OpenOptions},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use windows::{
    core::{implement, Ref, HRESULT, PCWSTR},
    Win32::{Foundation::E_ABORT, System::Com::*, UI::Shell::*},
};
use windows_core::Result as ComResult;
use windows_sys::Win32::Storage::FileSystem::*;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Trash,
    Erase,
}
#[derive(Clone, Debug)]
pub struct Target {
    pub path: PathBuf,
    pub id: u64,
    pub is_dir: bool,
    pub size: u64,
    pub count: u64,
}
impl Target {
    pub fn from_entry(parent: &Path, n: &Node) -> Self {
        Self {
            path: parent.join(&*n.name),
            id: n.identity,
            is_dir: n.dir != 0,
            size: n.size,
            count: n.files,
        }
    }
    fn check(&self) -> Result<(), String> {
        let path = &self.path;
        if self.id == 0
            || !path.is_absolute()
            || path.file_name().is_none()
            || path.parent().is_none()
        {
            return Err(tr(
                "Select a file or folder on the map.",
                "Selecione um arquivo ou uma pasta dentro do mapa.",
            )
            .into());
        }
        let comps: Vec<_> = path.components().collect();
        if !matches!(comps.first(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        {
            return Err(tr(
                "Deletion is available on local drives only.",
                "A exclusão pelo Atlas está disponível em unidades locais.",
            )
            .into());
        }
        if comps.iter().skip(2).any(|part| match part {
            Component::Normal(s) => {
                let x = s.to_string_lossy();
                x.ends_with([' ', '.']) || x.contains(':')
            }
            _ => true,
        }) {
            return Err(tr("Invalid path.", "Caminho inválido para a operação.").into());
        }
        if comps.len() <= 3
            && [
                "$Recycle.Bin",
                "Users",
                "Program Files",
                "Program Files (x86)",
                "ProgramData",
                "Windows",
                "System Volume Information",
            ]
            .iter()
            .any(|s| path.file_name().unwrap().eq_ignore_ascii_case(s))
        {
            return Err(tr("Protected system folder.", "Pasta do sistema protegida.").into());
        }
        if std::env::current_exe().is_ok_and(|exe| exe.starts_with(path)) {
            return Err(tr(
                "Atlas is running from this location.",
                "O Atlas está sendo executado neste local.",
            )
            .into());
        }
        for dir in path.ancestors().skip(1) {
            let m = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
            if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(tr("The path contains a link or reparse point. Rescan the drive.","Um dos diretórios do caminho é um link ou ponto de reanálise. Atualize o mapa.").into());
            }
        }
        let (id, folder) = identity(path).map_err(|e| e.to_string())?;
        if id != self.id || folder != self.is_dir {
            return Err(tr(
                "The item changed since the last scan. Rescan and try again.",
                "O item mudou desde a leitura. Atualize o mapa antes de tentar novamente.",
            )
            .into());
        }
        Ok(())
    }
    pub fn apply(&self, mode: Mode) -> Result<(), String> {
        self.check()?;
        match mode {
            Mode::Erase => if self.is_dir {
                fs::remove_dir_all(&self.path)
            } else {
                fs::remove_file(&self.path)
            }
            .map_err(|e| e.to_string()),
            Mode::Trash => recycle(&self.path),
        }
    }
}
fn identity(path: &Path) -> std::io::Result<(u64, bool)> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if i.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(std::io::Error::other(tr(
            "The item is now a link or reparse point.",
            "O item agora é um link ou ponto de reanálise.",
        )));
    }
    Ok((
        ((i.nFileIndexHigh as u64) << 32) | i.nFileIndexLow as u64,
        i.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
    ))
}
fn allowed(flags: u32) -> bool {
    flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0
}
#[derive(Default)]
struct Report {
    denied: AtomicBool,
    recycled: AtomicBool,
}
#[implement(IFileOperationProgressSink)]
struct RecycleGuard(Arc<Report>);
impl IFileOperationProgressSink_Impl for RecycleGuard_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> ComResult<()> {
        // Veto an irreversible shell fallback. Erase has its own confirmation flow.
        if !allowed(flags) {
            self.0.denied.store(true, Ordering::Relaxed);
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        hr: HRESULT,
        new_item: Ref<IShellItem>,
    ) -> ComResult<()> {
        if hr.is_ok() && new_item.is_some() {
            self.0.recycled.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
    fn StartOperations(&self) -> ComResult<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> ComResult<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> ComResult<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> ComResult<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> ComResult<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> ComResult<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> ComResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> ComResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> ComResult<()> {
        Ok(())
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn recycle(path: &Path) -> Result<(), String> {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let report = Arc::new(Report::default());
    let result = (|| -> ComResult<bool> {
        // COM is initialized on the dedicated operation thread and all interfaces
        // are released before the apartment.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _apt = Apartment;
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(
                FOF_ALLOWUNDO
                    | FOFX_RECYCLEONDELETE
                    | FOF_NOERRORUI
                    | FOFX_EARLYFAILURE
                    | FOF_SILENT
                    | FOF_NOCONFIRMATION
                    | FOF_WANTNUKEWARNING,
            )?;
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
            let guard: IFileOperationProgressSink = RecycleGuard(report.clone()).into();
            let cookie = op.Advise(&guard)?;
            op.DeleteItem(&item, None)?;
            let res = op.PerformOperations();
            let aborted = op.GetAnyOperationsAborted()?;
            op.Unadvise(cookie)?;
            res?;
            Ok(!aborted.as_bool())
        }
    })();
    if report.denied.load(Ordering::Relaxed) {
        return Err(tr(
            "Windows could not recycle this item. Permanent deletion was blocked.",
            "O Windows não ofereceu a Lixeira para este item. A exclusão direta foi bloqueada.",
        )
        .into());
    }
    let done = result.map_err(|e| e.to_string())?;
    if done && report.recycled.load(Ordering::Relaxed) && matches!(path.try_exists(), Ok(false)) {
        Ok(())
    } else {
        Err(tr("Windows did not confirm the move. Check the item and Recycle Bin capacity.","O Windows não confirmou o envio à Lixeira. Verifique o item e o espaço disponível na Lixeira.").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{scan, Shared, Stats, ROOT};
    #[test]
    fn recycle_fallback_is_vetoed() {
        assert!(!allowed(0));
        assert!(allowed(0x80));
        assert!(!allowed(0x100));
    }
    #[test]
    fn cannot_target_volume() {
        let t = Target {
            path: PathBuf::from("C:\\"),
            id: 1,
            is_dir: true,
            count: 0,
            size: 0,
        };
        assert!(t.check().is_err());
    }
    #[test]
    #[ignore = "creates isolated disposable fixtures and exercises Windows Recycle Bin"]
    fn disposable_windows_fixture() {
        let dir = std::env::current_dir().unwrap().join(format!(
            "atlas-check-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        for mode in [Mode::Trash, Mode::Erase] {
            for folder in [false, true] {
                let path = dir.join(format!("{name}-ação-{mode:?}-{folder}"));
                if folder {
                    fs::create_dir(&path).unwrap();
                    fs::write(path.join("sample.txt"), b"Atlas test").unwrap();
                } else {
                    fs::write(&path, b"Atlas test").unwrap();
                }
                let data = Shared::default();
                scan(&dir, &Stats::default(), 1, &data);
                let t = data.read().unwrap();
                let v = &t.branches[ROOT].nodes;
                assert_eq!(v.len(), 1);
                let target = Target::from_entry(&dir, &v[0]);
                assert_eq!(target.path, path);
                assert_eq!(target.is_dir, folder);
                let mut wrong = target.clone();
                wrong.id ^= 1;
                assert!(wrong.check().is_err());
                assert!(path.exists());
                println!("checking {mode:?} folder={folder}");
                let result = target.apply(mode);
                assert!(result.is_ok(), "{result:?}, exists={:?}", path.try_exists());
                assert!(!path.try_exists().unwrap());
            }
        }
        fs::remove_dir(dir).unwrap();
    }
}
