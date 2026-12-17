# Atlas 1.0.0-beta.3 validation

The beta is for evaluation on Windows x64 with fixed local NTFS. Use disposable files to try removal. The portable executable is unsigned. This page records the scope of testing and the remaining work before a release candidate.

## What changed

A confirmed removal updates the existing tree on the worker thread. Atlas drops the selected subtree, subtracts its totals from the parent chain and keeps the other branch IDs stable. If another hard link survives in the map, it receives the allocated bytes. The disk usage counter is queried separately because files in the Recycle Bin still occupy space. A successful removal never starts a new scan. A refusal leaves the map interactive. A partially completed permanent operation subtracts only confirmed removals. Each attempt revalidates its target. F5 is available to refresh after external changes. Atlas still verifies the selected subtree before removal.

Windows can expose stale information for one [hard link](https://learn.microsoft.com/en-us/windows/win32/fileio/hard-links-and-junctions) after writes through another name. Atlas reads directories in batches with [GetFileInformationByHandleEx](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getfileinformationbyhandleex), tracks file IDs, and resolves repeated IDs on the existing worker pool. It validates identity, reads allocation from the open handle and chooses a stable owner. MFT and journal experiments remain in the developer benchmark.

The permanent deletion worker adapts the RustyFiles index queue, storage seek-penalty query and child-first directory removal. Atlas uses the scanned identities, pins all directory handles and checks file access before the first removal. An exclusive open detects conflicting file use. It reopens and verifies each file on commitment and never forces another program to close. Access can still change after preflight. The Windows Shell handles moves to the bin. The hosted VM checks paired and orphaned Recycle Bin data, sibling preservation and a simulated game tree containing a locked file and read-only asset.

## Warm scan results from beta.1

Each row compares the alpha and beta scanner on the same data using ten threads. Times are medians in milliseconds. Byte totals and entry counts matched. These measure enumeration and accounting. Startup, first paint and file removal are separate costs.

| Input | Runs per build | Alpha | Beta |
| --- | ---: | ---: | ---: |
| 100,000 generated entries, hosted Windows | 5 | 39 ms | 35 ms |
| 1,000,000 generated entries, hosted Windows | 5 | 268 ms | 233 ms |
| 2,400 files with one more name each, local SSD | 13 | 163 ms | 38 ms |
| 36,865 files in 8,355 source directories, local SSD | 13 | 74 ms | 77 ms |

The local source tree was slightly slower. Its runs overlapped substantially (70–96 ms for alpha and 68–115 ms for beta). Hard-link-heavy and synthetic results should not be extrapolated to whole drives or cold scans.

The [Windows performance lab](https://github.com/vicode360/atlas-disk/actions/runs/50051143752) compared `643500b` with the scanner in `36cd74a` on the PR merge tree `75cabc1`. The lab alternated the order after warm-up. Median sampled peak working sets at one million entries were 161,292,288 and 159,809,536 bytes. At 100,000 they were 18,124,800 and 18,722,816 bytes. The first nonzero batch in the beta warm-ups arrived within 3 ms in each VM. A single warm-up does not measure visible latency. Local runs used Windows 11 x64, SATA SSD and a separate warm-up. To repeat the large test, run the NTFS performance lab workflow on disposable hosted runners. See the [benchmark protocol](Atlas-0.7-protocolo-de-benchmark.md).

Five consecutive local CPU frame tests on 2,000 synthetic items gave p95 values of 1.239, 1.199, 0.955, 0.984 and 1.013 ms. A separate probe during benchmarking reached 4.202 ms under load, above the 4 ms target. The CPU test includes egui tessellation. GPU presentation, cold starts and first visible rectangle timing on a 100,000-entry local tree remain unverified.

## Quality checks

| Area | Automated coverage | Still needed |
| --- | --- | --- |
| Startup | Launched and reopened the extracted desktop build with isolated settings, non-elevated Windows 11 on SSD and only Windows directories on PATH | Clean VM without Rust, dedicated standard user and physical HDD |
| Scanner | Unicode, long names, empty directories, hard links, denied reads, sparse and compressed files, interrupted reads, changed root and junction rejection | More hardware, real access policies and background load |
| UI | 700 × 470 logical points at 100%, 150% and 200%, EN/PT-BR, dark/light, focus, reduced motion and accessible button names on the drive picker. Map hit tests and keyboard shortcuts. Synthetic screenshots of search and both confirmation dialogs. | Windows Narrator, visual review across physical DPI settings and complete keyboard walkthrough |
| File actions | Real file and folder disposal in a disposable hosted VM, external sentinels, cancellation before dispatch, stale targets, partial failure, simulated Shell refusal of recycling, stable unaffected branches and hard-link reassignment | Exercise Windows with the bin actually disabled or full in an isolated VM |
| Distribution | Locked Windows dependencies, SHA-256, binary path checks, package metadata, app and third-party license texts | Signed distribution and independent validation |

## Test the beta

1. Use a folder of invented names. Expand two branches. Change the zoom, remove a disposable item from one branch in a VM and check that the second branch stays open. Check that the map does not restart and verify that the bin still holds a recycled item.
2. Turn on history for a test folder. Save a snapshot, add a large file and a copy in another test folder, rescan and save again. Compare the snapshots, identify growth and verify the two copies in Duplicate review. Turn off history to clear it.
3. Report the build, Windows version, symptoms and steps with synthetic data through [Issues](https://github.com/vicode360/atlas-disk/issues/new/choose). Report safety issues [privately](../SECURITY.md). Never attach actual paths or disk maps.

Record independent feedback from at least three testers before advancing to the release candidate. Unresolved critical and high-severity defects block promotion.
