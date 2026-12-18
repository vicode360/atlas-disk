#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Each event loop owns its process' main thread. The map is the same binary,
// launched by the tray with a private stdin/stdout control channel.
#[cfg(target_os = "macos")]
mod cache;
#[cfg(target_os = "macos")]
#[path = "../../../src/duplicates.rs"]
mod duplicates;
#[cfg(target_os = "macos")]
#[path = "../../../src/history.rs"]
mod history;
#[cfg(target_os = "macos")]
#[path = "../../../src/lang.rs"]
mod lang;
#[cfg(target_os = "macos")]
#[path = "../../../src/map.rs"]
mod map;
#[cfg(target_os = "macos")]
mod scan;
#[cfg(target_os = "macos")]
#[path = "../../../src/search.rs"]
mod search;
#[cfg(target_os = "macos")]
#[path = "../../../src/ui.rs"]
mod ui;
#[cfg(target_os = "macos")]
mod workspace;

fn main() {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--atlas-map")) {
        if let Err(error) = workspace::run() {
            eprintln!("Atlas: {error}");
            std::process::exit(1);
        }
        return;
    }
    macleaner_lib::run();
}
