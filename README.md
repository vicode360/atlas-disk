# Atlas 1.0.0-beta.3

A live disk map for Windows and macOS, built with Rust and egui. [Roadmap to 1.0](ROADMAP.md) · [Português](README.pt-BR.md)

## macOS preview

[Apple Silicon and Intel builds](https://github.com/vicode360/atlas-disk/actions/workflows/macos.yml) · [Mac guide and source](macos/README.md)

Atlas includes the menu bar cleanup tools from Macleaner. Click folders to open them in place, compare local snapshots, review duplicates, or switch to developer cleanup. CI disk images are ad-hoc signed and have not been notarized by Apple. The published Windows ZIP is unchanged.

## Windows x64 beta

[Download the portable ZIP and SHA256SUMS](https://github.com/vicode360/atlas-disk/releases/tag/v1.0.0-beta.3) · [Benchmarks and test gaps](docs/beta-validation.md) · [Report a bug](https://github.com/vicode360/atlas-disk/issues/new/choose)

Run the following command in the download folder. Compare the hash with the entry in `SHA256SUMS` before extracting. If they differ, discard the download.

```powershell
Get-FileHash .\Atlas-1.0.0-beta.3-windows-x64.zip -Algorithm SHA256
```

Extract the ZIP to a folder you control. The executable is unsigned. Use disposable data for removal tests. Physical HDD, Windows Narrator, a clean VM without Rust and a disabled or full Recycle Bin still need hands-on testing.

![Atlas showing the folder menu on synthetic data](docs/atlas-map.png)

Open **Atlas.exe** and pick a drive, choose a folder, or drop a folder onto the window. Scans are read-only. English and dark mode are the defaults. Click **EN** to switch to Portuguese or **PT** to restore English. Language and theme preferences are saved under `%LOCALAPPDATA%\Atlas`.

## Explore

- Click a folder to expand it in place. Click its header to collapse it.
- Scroll to zoom, drag to pan, and press Esc to fit the map.
- Hover for file counts and percentages. Open the info panel for scan statistics, the color key and read errors.
- Ctrl+F filters the current file list. F5 rescans the selected root.
- Right-click a file or folder to open it in Explorer, copy its path, or remove it. **Delete permanently** requires explicit confirmation and cannot be undone. A blocked Recycle Bin action never becomes a permanent deletion.

## Global search and selection

Press **Ctrl+K** to search the open scan. The results list includes files under “Other items” and entries with zero allocated bytes. Matching blocks and their parent folders stay in place; other blocks dim. Press **Esc** to return to the same map and folder-list context. **Ctrl+F** still filters one folder.

Combine terms: `*.mp4 >5GB`, `ext:pdf`, `"project notes"` or `age:<30d`. Sizes compare allocated bytes; `GB` is decimal, `GiB` is binary. Age uses the file or folder’s modification time and the scan start shown in Search syntax; `age:1y` means at least 365 days.

Use Ctrl to toggle results, Shift to select a range, or the arrow keys and Space in the results. Inspect and copy paths without removing files. Folder totals include scanned descendants; each hard-linked file with a known identity contributes its allocation only once.

## Live map and color layers (preview)

- Open **Map layers and live updates**, then enable **Watch this location** for this session on local NTFS. Atlas groups changes and rereads affected folders in the background. A lost or incomplete update takes a full rescan; F5 also requests one. The map keeps zoom and pan where possible. If the volume or location is no longer the one Atlas opened, select it again.
- Live mode is for inspection only. To use single-item removal, turn live mode off and press F5 for a fresh scan. Hard links visible at more than one path count once; Atlas uses handle metadata to verify their allocation.
- Choose **Density**, **File type** or **Age**. Tile area still represents allocated bytes. The legend and hover information identify categories. Atlas respects the Windows reduced-motion preference at startup and also offers a toolbar control.
- Native Windows tests use synthetic fixtures. A full Windows 10/11, removable-drive and visual/accessibility matrix has not been completed.

## Local history and duplicate review (preview)

Open **Map layers and live updates** to find **Storage history** and **Duplicate review**. History is off by default. After enabling it, save finished scans and compare only snapshots of the same verified local NTFS root. The panel shows dates, coverage, exact changes in allocated bytes, folder renames and unknown changes when access was lost. Forget individual snapshots, clear all history or switch it off to purge the local history file. Saving enforces six snapshots per root, 24 in total and 30 days of retention. The history under the local app settings contains folder metadata and volume/root identities in plaintext, not file contents. It cannot restore any file. Preview limit: 120,000 folders per snapshot and an overall 32 MiB store. An interrupted or out-of-space history write can leave its metadata unreadable; clear the history and save a new snapshot if that happens. This does not change scanned files.

Start **Find identical files** only when you want to compare file contents. Results require matching logical sizes, a temporary fingerprint and exact byte equality. Review groups or copy their paths. No delete action is available here. Atlas skips changed or inaccessible files, cloud placeholders and additional hard links to the same file. Cancel at any time.


## Optional local cache (preview)

Open **Local cache settings** to keep one preview of the latest completed scan, or clear it. The default is off. It stores file names, sizes and NTFS source identifiers in plaintext, only in a verified fixed local NTFS settings folder. One Atlas process controls the cache at a time. Turning it off or clearing it removes snapshots, including abandoned writes. Selecting the same fixed local NTFS source can display a read-only map with its save time while Atlas starts a fresh scan. A different volume/root or a damaged cache is ignored. The preview is never used for search, inspection of a live item, or removal; those features use the fresh scan only.

## Removal limits

- **Move to Recycle Bin** uses the Windows Shell after preflight on fixed local NTFS. Atlas checks the selected identity again in the Shell callback and verifies the original handle in the bin afterward. The Windows move is path-based and cannot be atomic with that check. Avoid concurrent changes. If Windows signals a permanent fallback, Atlas vetoes it and never retries as permanent deletion.
- Permanent removal requires a completed scan of a fixed, local NTFS volume. Atlas checks the volume GUID and serial, the file identity, type, normalized path and ancestor chain. Windows permissions apply even under `Program Files`. Atlas rejects drive roots, reparse points and unverified entries.
- Folder removal first checks the scanned subtree, then revalidates each item and removes it by its open handle, not by a second path lookup. A new, missing or unreadable entry stops processing. This is not a transaction: items removed before a failure cannot be restored by Atlas. After success, Atlas updates the affected branch and parent totals in place, preserving zoom and other open folders. Recycling still uses disk space. A refusal leaves the map usable. Close the app using a locked file before retrying. F5 remains available to check external changes. Both actions require a completed scan.
- In your own Recycle Bin, select a data item (`$R…`). Permanent deletion removes only that item and its verified restore record (`$I…`) when present. Orphaned payloads are supported. Select the Recycle Bin folder or your account folder to remove all your scanned recycled files and folders on that drive. This requires a separate confirmation.
- Atlas adapts [RustyFiles fastdelete](https://github.com/gelenmedya/rustyfiles/blob/a70eab8e9cc8d05074a96c5dd9a97a6287bd7222/crates/rf-win/src/fastdelete.rs) under the [MIT license](docs/RustyFiles-LICENSE.txt). Progress separates file checks from deletion. Removing a game folder does not uninstall the game in Steam.

## Reading the map

Tiles share all available space from the first measured bytes. Area represents allocated size, and darker blue means more files. The footer compares the mapped bytes to the used space reported by Windows at scan start. This measures coverage, not time remaining. A completed scan may show less than 100% due to access restrictions, skipped reparse points and filesystem metadata.

## Build and test

Use Rust stable with the Windows x64 MSVC toolchain and Windows SDK.

    cargo build --locked --release
    cargo test --locked --release --bin Atlas
    cargo clippy --locked --release --all-targets -- -D warnings

The default tests simulate the final action. The two ignored removal tests run only on disposable Windows NTFS machines in CI. They recycle and permanently delete their own fixtures and check an external sentinel. See the Windows check for results.

## NTFS benchmark

Build with `cargo build --release --locked --bin bench`. On a synthetic tree, `bench.exe <folder> --ntfs` checks the scanned identities against the [MFT enumeration](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data), reads the [USN journal](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_read_usn_journal), refreshes affected branches and compares them with a new full scan. These read-only controls operate on the volume. The benchmark discards unrelated records, prints aggregate metrics only and never requests elevation. `ntfs=fallback` means the regular scan ran without validating the fast path. Use the [measurement protocol](docs/Atlas-0.7-protocolo-de-benchmark.md) before interpreting timings. Atlas.exe keeps the normal scanner.

## Uninstall and erase local settings

Close Atlas and remove its extracted folder. To also delete preferences, previews and history, open `%LOCALAPPDATA%\Atlas` in Explorer, verify the location and remove that app folder. This discards saved snapshots and leaves scanned files in place.

Atlas source is [MIT licensed](LICENSE). The ZIP includes `THIRD-PARTY-NOTICES.txt` and lists dependencies in `build.json`. See [support](SUPPORT.md) and [private security reporting](SECURITY.md).
