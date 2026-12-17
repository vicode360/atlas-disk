# Atlas 0.5

A live disk map for Windows x64, built with Rust and egui. [Roadmap to 1.0](ROADMAP.md) · [Português](README.pt-BR.md)

Open **Atlas.exe** and pick a drive, choose a folder, or drop a folder onto the window. Scans are read-only. English and dark mode are the defaults. Click **EN** to switch to Portuguese or **PT** to restore English. Language and theme preferences are saved under `%LOCALAPPDATA%\Atlas`.

## Explore

- Click a folder to expand it in place. Click its header to collapse it.
- Scroll to zoom, drag to pan, and press Esc to fit the map.
- Hover for file counts and percentages. Open the info panel for scan statistics, the color key and read errors.
- Ctrl+F filters the current file list. F5 rescans the selected root.
- Right-click a file or folder to open it in Explorer, copy its path, or remove it. **Move to Recycle Bin** and **Delete permanently** require separate confirmations. The latter cannot be undone. Removing a folder includes all its current contents, even items omitted from the scan.

## Reading the map

Tiles share all available space from the first measured bytes. Area represents allocated size, and darker blue means more files. The footer compares the mapped bytes to the used space reported by Windows at scan start. This measures coverage, not time remaining. A completed scan may show less than 100% due to access restrictions, skipped reparse points and filesystem metadata.

## Build and test

Use Rust stable with the Windows x64 MSVC toolchain and Windows SDK.

    cargo build --locked --release
    cargo test --locked --release --bin Atlas
    cargo clippy --locked --release --all-targets -- -D warnings

The optional Recycle Bin integration test operates on disposable fixtures and can leave test entries in the Windows Recycle Bin. It is skipped by default.
