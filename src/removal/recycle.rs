//! Keep ancestors pinned through the Shell call. A second, share-delete
//! metadata handle follows the original across the move for verification.
use super::{changed, Anchor, Pin};
use crate::{
    lang::tr,
    scan::identity::{attributes, volume_path, Key},
};
use std::{
    fs::File,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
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

fn allowed(flags: u32) -> bool {
    flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0
}
struct Report {
    path: PathBuf,
    authorized: AtomicBool,
    anchor: Anchor,
    original: File,
    key: Key,
    denied: AtomicBool,
    recycled: AtomicBool,
}
impl Report {
    fn permit(&self, flags: u32, path: &Path) -> bool {
        if !allowed(flags) {
            return false;
        }
        // The Shell probes DELETE access before the first callback. Keep a
        // share-delete handle open and compare it with a fresh, non-following
        // lookup at the last possible veto. Do not authorize a second request.
        if path != self.path || self.authorized.swap(true, Ordering::Relaxed) {
            return false;
        }
        let Ok(now) = attributes(path) else {
            return false;
        };
        Key::read(&now).ok() == Some(self.key)
            && self.anchor.matches(path, &now)
            && self.anchor.matches(path, &self.original)
            && Key::read(&self.original).ok() == Some(self.key)
    }
    fn moved(&self, before: &Path) -> bool {
        let Ok(after) = volume_path(&self.original) else {
            return false;
        };
        let Ok(prefix) = volume_path_for_root(&self.anchor) else {
            return false;
        };
        let Ok(relative) = after.strip_prefix(prefix) else {
            return false;
        };
        let Some(first) = relative.components().next() else {
            return false;
        };
        first.as_os_str().eq_ignore_ascii_case("$Recycle.Bin")
            && Key::read(&self.original).ok() == Some(self.key)
            && matches!(before.try_exists(), Ok(false))
    }
}
fn volume_path_for_root(anchor: &Anchor) -> std::io::Result<PathBuf> {
    volume_path(&attributes(
        anchor
            .base
            .ancestors()
            .last()
            .ok_or(std::io::ErrorKind::InvalidInput)?,
    )?)
}
fn shell_path(item: Ref<IShellItem>) -> Option<PathBuf> {
    // SAFETY: the callback supplies a borrowed shell item. The Shell returns
    // a COM-allocated NUL-terminated string, copied before freeing it.
    unsafe {
        let ptr = item.as_ref()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        if ptr.is_null() {
            return None;
        }
        let name = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        name.map(PathBuf::from)
    }
}
#[implement(IFileOperationProgressSink)]
struct RecycleGuard(Arc<Report>);
impl IFileOperationProgressSink_Impl for RecycleGuard_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> ComResult<()> {
        if !shell_path(item).is_some_and(|p| self.0.permit(flags, &p)) {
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
pub(super) fn send(pin: Pin, anchor: &Anchor) -> Result<(), String> {
    pin.verify(anchor)?;
    let path = pin.path.clone();
    let original = attributes(&path).map_err(|_| changed())?;
    if Key::read(&original).ok() != Some(pin.key) || !anchor.matches(&path, &original) {
        return Err(changed());
    }
    let report = Arc::new(Report {
        key: pin.key,
        original,
        anchor: anchor.clone(),
        path: path.clone(),
        authorized: AtomicBool::new(false),
        denied: AtomicBool::new(false),
        recycled: AtomicBool::new(false),
    });
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();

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
            pin.verify(anchor)
                .map_err(|_| windows_core::Error::from(E_ABORT))?;
            drop(pin);
            let res = op.PerformOperations();
            let aborted = op.GetAnyOperationsAborted()?;
            op.Unadvise(cookie)?;
            res?;
            Ok(!aborted.as_bool())
        }
    })();
    #[cfg(test)]
    eprintln!(
        "Shell recycle: authorized={}, vetoed={}, confirmed={}, verified={}",
        report.authorized.load(Ordering::Relaxed),
        report.denied.load(Ordering::Relaxed),
        report.recycled.load(Ordering::Relaxed),
        report.moved(&path)
    );
    if report.denied.load(Ordering::Relaxed) {
        return Err(super::recycle_blocked().into());
    }
    let done = result.map_err(|e| e.to_string())?;
    if done
        && report.authorized.load(Ordering::Relaxed)
        && report.recycled.load(Ordering::Relaxed)
        && report.moved(&path)
    {
        Ok(())
    } else {
        Err(tr("Windows did not confirm the move. Check the item and Recycle Bin capacity.","O Windows não confirmou o envio à Lixeira. Verifique o item e o espaço disponível na Lixeira.").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_permanent_fallback_is_vetoed() {
        assert!(!allowed(0));
        assert!(!allowed(0x40));
        assert!(allowed(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32));
    }
}
