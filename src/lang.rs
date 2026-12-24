use std::cell::Cell;
use std::path::PathBuf;

// The window owns its language. Worker threads report errors without sharing UI state.
thread_local! {static PORTUGUESE:Cell<bool>=const{Cell::new(false)};}
pub fn pt() -> bool {
    PORTUGUESE.get()
}
pub fn tr(en: &'static str, br: &'static str) -> &'static str {
    if pt() {
        br
    } else {
        en
    }
}
fn settings() -> Option<PathBuf> {
    crate::ui::settings_path().map(|p| p.with_file_name("language.txt"))
}
pub fn load() {
    let saved = settings().and_then(|path| std::fs::read_to_string(path).ok());
    PORTUGUESE.set(saved.is_some_and(|s| s.trim() == "pt-BR"));
}
pub fn set(br: bool) {
    PORTUGUESE.set(br)
}
pub fn toggle() {
    set(!pt());
    if let Some(p) = settings() {
        if let Some(parent) = p.parent() {
            if std::fs::create_dir_all(parent).is_ok() {
                let _ = std::fs::write(p, tr("en", "pt-BR"));
            }
        }
    }
}
pub fn decimal(s: &str) -> String {
    if pt() {
        s.replace('.', ",")
    } else {
        s.to_string()
    }
}
pub fn files(n: u64) -> String {
    format!(
        "{} {}",
        crate::ui::group(n),
        if n == 1 {
            tr("file", "arquivo")
        } else {
            tr("files", "arquivos")
        }
    )
}
pub fn reason(s: &str) -> &str {
    if !pt() {
        return s;
    }
    match s {
        "Selected location changed. Choose it again." => "A origem mudou. Selecione-a novamente.",
        "Invalid filename in this folder" => "Nome de arquivo inválido nesta pasta",
        "Folder depth limit reached" => "Limite de profundidade alcançado",
        "Access denied by Windows" => "Acesso negado pelo Windows",
        "Access denied by macOS" => "Acesso negado pelo macOS",
        _ => s,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{group, percent, size};
    #[test]
    fn english_and_brazilian_portuguese() {
        assert!(!pt());
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(group(12345), "12,345");
        assert_eq!(percent(1, 8), "12.5%");
        assert_eq!(files(1), "1 file");
        assert_eq!(files(2), "2 files");
        #[cfg(windows)]
        assert!(crate::removal::recycle_blocked().contains("Recycling was blocked"));
        assert_eq!(
            reason("Access denied by Windows"),
            "Access denied by Windows"
        );
        PORTUGUESE.set(true);
        assert_eq!(size(1536), "1,5 KB");
        assert_eq!(group(12345), "12.345");
        assert_eq!(percent(1, 8), "12,5%");
        assert_eq!(files(2), "2 arquivos");
        #[cfg(windows)]
        assert!(crate::removal::recycle_blocked().contains("Envio à Lixeira bloqueado"));
        assert_eq!(files(1), "1 arquivo");
        assert_eq!(
            reason("Access denied by Windows"),
            "Acesso negado pelo Windows"
        );
        PORTUGUESE.set(false);
    }

    #[test]
    fn macos_reason_translation() {
        assert!(!pt());
        assert_eq!(reason("Access denied by macOS"), "Access denied by macOS");
        PORTUGUESE.set(true);
        assert_eq!(reason("Access denied by macOS"), "Acesso negado pelo macOS");
        PORTUGUESE.set(false);
    }
}
