//! The Tauri menu and winit each need the macOS main thread. Launch our own
//! signed executable in map mode and exchange fixed messages over inherited pipes.
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct Host(Mutex<Option<Child>>);
impl Host {
    pub fn quit(&self) {
        if let Ok(mut lock) = self.0.lock() {
            if let Some(input) = lock.as_mut().and_then(|p| p.stdin.as_mut()) {
                let _ = writeln!(input, "quit");
            }
        }
    }
}

#[tauri::command]
pub fn open_map(app: AppHandle) -> Result<(), String> {
    launch(&app).map_err(|e| e.to_string())
}

pub fn launch(app: &AppHandle) -> std::io::Result<()> {
    let state = app.state::<Host>();
    let mut lock = state.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(child) = lock.as_mut() {
        if child.try_wait()?.is_none() {
            if let Some(input) = child.stdin.as_mut() {
                writeln!(input, "focus")?;
            }
            return Ok(());
        }
    }
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--atlas-map")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let stream = child.stdout.take().expect("map output");
    let id = child.id();
    *lock = Some(child);
    let handle = app.clone();
    std::thread::spawn(move || {
        for msg in BufReader::new(stream).lines().map_while(Result::ok) {
            if matches!(
                msg.as_str(),
                "cleanup" | "developer" | "uninstaller" | "settings"
            ) {
                let app = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    super::show_popover(&app);
                    let _ = app.emit("tray-action", msg);
                });
            }
        }
        let state = handle.state::<Host>();
        let mut lock = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if lock.as_ref().is_some_and(|c| c.id() == id) {
            if let Some(mut proc) = lock.take() {
                drop(lock);
                let _ = proc.wait();
            }
        }
    });
    Ok(())
}
