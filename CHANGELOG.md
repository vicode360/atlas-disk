# Atlas changelog

## 1.0.0-beta.5

- Complete **Atlas Topo** UI/UX refactor across both the macOS popover (`440x580`) and the cross-platform `egui` Disk Map.
- MacOS popover: 4-tab layout (`Overview`, `Clean`, `Tools`, `Settings`), Topographic Storage Strip, explicit `Disk Map` (`Cmd+M`) header trigger, `1.2s` Hold-to-Confirm destructive sweep, stacking toasts, and `>=24x24px` WCAG SC 2.5.8 hit targets.
- Disk Map (`egui`): 3-plane 2.5D pointer parallax drive chooser (`z-far` coordinate grid, `z-mid` topographic arcs, `z-near` spring cards), Cobalt treemap palette, optical hover loupe, specular top rim, proportional tooltip share bar, and animated scanning pulse ring.

## 1.0.0-beta.3

- Empty the scanned contents of your Recycle Bin on one drive from its folder or your account folder. Check every selected file and folder for locks before starting. Keep Windows containers, unrelated files and other accounts intact.

## 1.0.0-beta.2

- Support permanent removal of individual recycled items, including orphaned data, and user-accessible game directories under Program Files.
- Adapt RustyFiles parallel deletion with exclusive file checks, verified handles, separate progress for preflight and deletion, and child-first directory removal.
- Keep the map interactive on refusal. Show the conflicting filename and apply partial results only for confirmed removals.

## 1.0.0-beta.1

- Update the map in place after confirmed recycling or permanent removal. Preserve zoom, unrelated folders and surviving hard-link allocations. Request a manual refresh after uncertain results.
- Speed up file ID accounting and verify hard links concurrently. See the [measured results and remaining test gaps](docs/beta-validation.md).
- Expose accessible drive and action names. Test the drive picker in both languages and themes at three DPI settings.
- Ship an unsigned portable Windows x64 preview with a checksum, MIT license, dependency inventory and third-party notices.

## 0.9.0-alpha.1 (private preview)

- Compare local folder snapshots and review verified duplicate files. History and cache are optional and store plaintext metadata locally.
- Add an experimental MFT and USN comparison to the benchmark. The desktop scanner still performs a full scan.
- This build targets fixed local NTFS volumes on Windows x64. Concurrent changes may interrupt file operations. Test on disposable data.

## 0.8.0-alpha.1

- Opt in to live updates and switch between density, type and age. Stop monitoring and refresh before removing files.

## 0.7.0-alpha.2

- Reopen a verified location with a dated, read-only cache while the fresh scan runs. Limit writes to a single local owner.

## 0.6.0

- Search the open scan with Ctrl+K. Select multiple results to inspect totals and copy paths.

## 0.5.1

- Verify the volume, ancestor chain and target before removal. Bind permanent deletion to checked handles and verify the object after the Windows Shell moves it to the Recycle Bin.

- Add Windows x64 MSVC checks for builds, formatting, Clippy, tests, documentation and a synthetic benchmark.
- Add a Windows dependency audit policy, weekly Cargo and Actions update configuration, contribution guides and issue templates.

## 0.5.0 (source baseline)

- Progressive disk map and folder list with separate single-item Recycle Bin and permanent deletion confirmations.
- English and Brazilian Portuguese interface, light and dark themes.

The [roadmap](ROADMAP.md) describes future work, not published releases.
