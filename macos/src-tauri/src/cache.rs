//! macOS persistence for Atlas' optional shared history. No file is created
//! until opt-in. A generation ticket revokes pending writes on clear/disable.
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
#[derive(Clone)]
pub struct Cache {
    file: Option<PathBuf>,
    generation: Arc<Mutex<u64>>,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            file: dirs::data_dir()
                .map(|p| p.join("com.macleaner.app").join("atlas-history-v1.bin")),
            generation: Arc::default(),
        }
    }
}
fn regular(p: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_file() && m.nlink() == 1 => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}
impl Cache {
    fn path(&self) -> io::Result<&Path> {
        self.file
            .as_deref()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    pub fn history_ticket(&self) -> Option<u64> {
        let generation = self.generation.lock().ok()?;
        regular(self.path().ok()?).ok()?.then_some(*generation)
    }
    pub fn set_history(&self, enable: bool) -> io::Result<()> {
        let mut generation = self.generation.lock().unwrap();
        let file = self.path()?;
        let exists = regular(file)?;
        if enable && !exists {
            fs::create_dir_all(file.parent().unwrap())?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(file)?;
        } else if !enable && exists {
            fs::remove_file(file)?;
        }
        *generation += 1;
        Ok(())
    }
    pub fn clear_history(&self) -> io::Result<()> {
        let mut generation = self.generation.lock().unwrap();
        if regular(self.path()?)? {
            self.replace(&[])?;
        }
        *generation += 1;
        Ok(())
    }
    pub fn read_history(&self) -> io::Result<Vec<u8>> {
        let _lock = self.generation.lock().unwrap();
        let mut data = Vec::new();
        if regular(self.path()?)? {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(self.path()?)?;
            file.take(crate::history::MAX_BYTES as u64 + 1)
                .read_to_end(&mut data)?;
            if data.len() > crate::history::MAX_BYTES {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(data)
    }
    pub fn write_history(&self, ticket: u64, bytes: &[u8]) -> io::Result<()> {
        let mut generation = self.generation.lock().unwrap();
        if *generation != ticket
            || !regular(self.path()?)?
            || bytes.len() > crate::history::MAX_BYTES
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.replace(bytes)?;
        *generation += 1;
        Ok(())
    }
    fn replace(&self, bytes: &[u8]) -> io::Result<()> {
        let file = self.path()?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = f
            .write_all(bytes)
            .and_then(|_| f.sync_all())
            .and_then(|_| fs::rename(&tmp, file));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}
#[test]
fn forget_revokes_background_writer() {
    let path = std::env::temp_dir().join(format!("atlas-history-test-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let store = Cache {
        file: Some(path.join("history")),
        generation: Arc::default(),
    };
    assert!(store.history_ticket().is_none());
    store.set_history(true).unwrap();
    store
        .write_history(store.history_ticket().unwrap(), b"example")
        .unwrap();
    let ticket = store.history_ticket().unwrap();
    store.clear_history().unwrap();
    assert!(store.write_history(ticket, b"stale").is_err());
    assert!(store.read_history().unwrap().is_empty());
    store.set_history(false).unwrap();
    fs::remove_dir(path).unwrap();
}
