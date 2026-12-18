# Atlas for macOS

Atlas combines the native disk map with the menu bar tools from [Macleaner 0.4.2](https://github.com/vicode360/macleaner/tree/9fac8a56ed82e6128fcbce1d66db74aa02e8793d). This directory lives in the Atlas repository. Clone the full repository to include the shared Rust sources.

## Try the preview

[Atlas macOS builds](https://github.com/vicode360/atlas-disk/actions/workflows/macos.yml) produce separate Apple Silicon (`arm64`) and Intel (`x86_64`) disk images and SHA-256 files. Use a successful run from `main`. GitHub requires sign-in to download workflow artifacts. The images are ad-hoc signed and not Apple-notarized. Gatekeeper can prevent opening them. Building from the source tree is an alternative for testing.

Quit Macleaner before starting Atlas. The menu bar component keeps its original bundle identifier, `com.macleaner.app`, to reuse local settings and cleanup rules. The two apps should not run together. macOS may ask for permissions again.

1. Choose your home folder, the Data volume, a mounted disk, or a folder. Start small to inspect the behavior before scanning a whole disk.
2. Click a folder to reveal its children inside its current rectangle. Click the header to collapse it. Scroll to zoom, drag to pan, and press Esc to fit. Right-click for Finder, path, and Trash options.
3. Search with ⌘K, or use **Large files** to review up to 1,000 of the largest files by allocation. **Duplicates** compares local files by size, hash and byte equality. It never removes matches automatically.
4. Use the map options button for color layers, animations, and optional live refresh. A change triggers a debounced rescan of the chosen root. The map reconnects open folders by filesystem identity. This can be expensive for large disks.
5. **History** is off by default. It keeps local, unencrypted folder metadata only when enabled. Save two scans of one location to compare their allocations. Clearing history revokes outstanding writes. No file contents are stored.
6. Open **Cleanup**, **Developer**, **Applications** or **Settings** to bring up the menu bar panel. Developer controls are opt-in. Closing the map leaves the panel available. Use its map button to reopen Atlas and its context menu to quit.

## Storage and cleanup

The map counts allocated blocks. It counts a hard-linked file once per scan, stays on the selected filesystem, skips symlinks and dataless placeholders, and reports inaccessible entries. APFS clones, snapshots, purgeable storage and protected folders can make totals differ from Finder. A block size is not a promise of reclaimable space.

The map offers confirmed Trash moves within ordinary personal folders. It checks the original volume, inode and canonical path again. Avoid changing a file or its parents during a move. The menu bar panel retains the specialized Macleaner flows for caches, developer projects, toolchains, Xcode, Docker, application leftovers, snapshots and optional AI classification. Read the action-specific confirmation. Snapshot deletion and tool-managed cleanup can be irreversible.

The panel supports English, Brazilian Portuguese and Spanish. The shared map supports English and Brazilian Portuguese. The optional update client expects a signed macOS feed on Atlas releases. CI previews do not publish update metadata or contain a private signing key.

## Build on a Mac

Install Xcode Command Line Tools, current stable Rust and Node.js 24. From the repository root run

```bash
cd macos
npm ci
npm run build
cargo test --release --locked --manifest-path src-tauri/Cargo.toml
npm run tauri build -- --ci --bundles app
bash package.sh
```

Use `npm run tauri dev` for development. The packaging script verifies the architecture and ad-hoc signature, creates the DMG with an Applications shortcut, verifies the image, and writes its SHA-256 checksum.

## Source layout

- [Map workspace](src-tauri/src/workspace.rs) and [volume scanner](src-tauri/src/scan.rs) integrate macOS with the [shared renderer](../src/map.rs), [search](../src/search.rs), [duplicate engine](../src/duplicates.rs) and [history](../src/history.rs).
- [Map host](src-tauri/src/map_host.rs) starts a second instance of the bundled executable with `--atlas-map`. Winit and the Tauri accessory each own a main thread in their own process. Inherited pipes carry a small set of fixed UI actions. The bridge does not listen on a network port.
- [Cleanup scanner](src-tauri/src/scanner.rs), [rules](src-tauri/rules/known.toml) and the [panel](src/main.ts) retain the original cleanup logic. The full treemap reads the filesystem independently of the panel's limited subfolder previews.
- [Product notes](PRODUCT.md) and [design notes](DESIGN.md) describe the menu bar component.
