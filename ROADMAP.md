# Atlas · Roadmap

Track [beta validation and open checks](docs/beta-validation.md). The checklists below describe the planned acceptance criteria.

[Português](ROADMAP.pt-BR.md) · [Using Atlas](README.md)

**17 December 2026** · Windows x64 · Rust + egui · Baseline `0.5.0` (`c900275`)

## From the first scan to stable

**1.0 goal** · Pick a drive, find what grew since the last scan and decide what to remove. The map stays responsive during the scan and the user controls each removal.

0.5.0 is the version in the source tree. There are no release tags yet. The following milestones are proposals without fixed dates. Each advances when its acceptance checks pass.

| Version | What changes | Stage |
| --- | --- | --- |
| `0.5.0` | Progressive map, list and single-item removal | Implemented |
| `0.5.1` | Deletion safeguards and Windows CI | Next |
| `0.6.0` | Map search and multi-select | Planned |
| `0.7.0` | Fast reopening and repeatable measurements | Planned |
| `0.8.0` | Live updates and color layers | Planned |
| `0.9.0` | Scan comparisons and duplicate review | Planned |
| `1.0.0-beta.1` | First public test after approval | Preview |
| `1.0.0-rc.1` | Full distribution rehearsal | Candidate |
| `1.0.0` | Verified portable package and support | Stable |

### What every release must preserve

- **Continuous map.** From the first measured byte, tiles cover 100% of the canvas. With 10 GB mapped, a 4 GB folder takes up 40% of the map. Drive coverage is a separate indicator.
- **Context stays visible.** Click to expand in place and click a title to collapse. Show names and sizes where they fit. Reveal details on demand. Default to English and dark mode, with Portuguese and light mode available.
- **Local control.** Scan only after the user chooses a source. Keep telemetry off by default. Recycling and permanent deletion require separate confirmations. Stop if recycling fails.

**Initial scope** · Target Windows 11 x64 on local NTFS for validation. Publish the exact versions tested. Show limitations for other volumes.

## 0.5.1 · Safety and repository setup

Start with the highest risk. If the drive changes during confirmation, Atlas must stop when it can no longer verify the target.

### First three pull requests

- [ ] **PR 1 · File safety.** In `src/removal.rs`, verify the volume, file ID, type and ancestors through the final operation. Test replacement, drive swaps, junctions, protected folders, cancellation and partial failure. Revalidate, report the outcome and rescan the affected area.
- [ ] **PR 2 · Continuous integration.** Add `.github/workflows/ci.yml` for PRs and `main` on Windows x64 with MSVC, stable Rust and a tracked `Cargo.lock`. Check relative links, examples and both translations.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release --all-targets
cargo build --locked --release --bin Atlas
```

- [ ] **PR 3 · Community.** Prepare `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `SUPPORT.md` and `CHANGELOG.md`. Add bug and feature forms under `.github/ISSUE_TEMPLATE/` and a PR template. Ask for synthetic examples without personal paths. Follow the [community guidelines](https://docs.github.com/en/communities/setting-up-your-project-for-healthy-contributions/about-community-profiles-for-public-repositories).

### Maintenance workflow

- [ ] Create one [milestone](https://docs.github.com/en/issues/using-labels-and-milestones-to-track-work/about-milestones) per version. Give each issue an owner, area, priority, reproduction steps or goal, and an acceptance test. Link the PR, record tests and use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), for example `fix(scan): count hard links once`.
- [ ] Protect `main` and `v*` tags with [rulesets](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets) where available. Require PRs and passing CI, block deletion and force pushes. Ask a second maintainer to review removal and release changes when available. A solo maintainer records a manual review.
- [ ] Apply [least privilege in Actions](https://docs.github.com/en/actions/reference/security/secure-use). Pin external actions by full commit SHA and isolate fork contributions from secrets and write access. Set up weekly [Dependabot](https://docs.github.com/en/code-security/dependabot/dependabot-version-updates/configuring-dependabot-version-updates) updates for Cargo and Actions. Check advisories and licenses with `cargo deny`.
- [ ] Before beta, isolate packaging in `.github/workflows/release.yml`. Check the tag against the package version and an approved commit on `main`. Limit write access to the draft release job. Require human review before publishing.

**Acceptance** · A failing test blocks a merge, with a manual check where automated rules are unavailable. A clean build passes. In a disposable environment, replacing the target during confirmation preserves the new item and all external files.

## Finding files faster

### 0.6.0 · Search and multi-select

- [ ] Open global search with `Ctrl+K`. Accept names, extensions, sizes and ages, such as `*.mp4 >5GB` and `age:1y`. Explain units and reference dates. Keep `Ctrl+F` in the list.
- [ ] Dim other tiles without moving folders. Include items grouped under “Other items” and zero-byte files in list results. `Esc` restores the viewport and expanded branches.
- [ ] Support Ctrl, Shift and keyboard selection. Total bytes without counting a descendant or hard link twice. Start with inspection and path copying. Keep removal single-item.

**Acceptance** · On a known tree, the map and list agree on matches. Changing language, stopping a scan or searching again keeps the UI usable and discards stale results.

### 0.7.0 · Caching and scan speed

- [ ] Add an optional, versioned local cache with a clear action. After the same root is selected, show the cache timestamp and refresh in the background. Block removal until the current item is verified. Discard corrupt or mismatched volume data.
- [ ] Compare the current parallel scanner with [MFT](https://learn.microsoft.com/en-us/windows/win32/fileio/master-file-table) and [USN Journal](https://learn.microsoft.com/en-us/windows/win32/fileio/change-journals) prototypes. Adopt a fast path only if it preserves permissions, totals and cancellation. Keep an unelevated full scan when the journal fails, changes or has gaps.

### How to measure

Use synthetic trees of 100,000 and 1 million entries. Record CPU, RAM, drive model, Windows, Rust and commit. Separate cold and warm reads. Compare five runs per version on the same machine with `bench.exe <folder> 1 4 10`.

| Metric | Proposed reference machine target |
| --- | --- |
| First tile | Within 1 s on the 100k tree on a local SSD |
| Elapsed time and peak RAM | Medians within 10% of baseline or better per scenario |
| Map CPU time | p95 at or below 4 ms on the 2,000-item `cpu_frames` test |
| Accuracy | Totals match the static reference dataset |

**Acceptance** · Time the first tile in the UI and track process memory. Publish the method and results. Enable the new scan path only if it cuts median time by at least 20% in the advertised scenario and meets the targets above.

One local 0.5.0 run of `cpu_frames` measured 1.97 ms at p95 for CPU drawing and tessellation. Measure disk scanning separately.

## Seeing what changed

### 0.8.0 · Live map

- [ ] Watch the open root while the user opts in. Batch bursts of changes, update affected branches and preserve zoom. Stop work on a root switch and discard events from the previous scan.
- [ ] Mark results stale on disconnects, queue overflow or permission changes. Reconcile with a fresh scan. Keep `F5` available.
- [ ] Put density, type and age in a single layer picker. Area still represents allocated bytes. Use legends and labels so the map works without relying on color.
- [ ] Animate tile changes from the interaction point. Allow the next click to interrupt a transition and respect reduced motion. Stop repainting when the map is idle.

**Acceptance** · Create, move, rename and remove 1,000 test entries. After the queue drains, compare with a fresh scan of the same idle tree. Totals and paths must agree, including after simulated event loss.

### 0.9.0 · History and duplicates

- [ ] **Time Machine.** Save, compare and delete local snapshots per volume and root. Show folder growth or shrinkage, dates and coverage. Set a retention limit and allow clearing all records. Keep history off by default.
- [ ] Handle renames, hard links and lost access. Mark the difference unknown when a folder becomes inaccessible. History stores metadata and cannot restore files.
- [ ] **Duplicates.** On demand, group by logical size, compare hashes and confirm byte for byte. Skip hard links to the same file, changing items and cloud-only files. Let users cancel and inspect each group.

**Acceptance** · In the fixture, adding 2 GB and removing 500 MB must yield the exact byte delta. Renaming preserves the total. Equal-size files with different contents must never appear as confirmed duplicates.

**Usability test** · Give beta testers two synthetic snapshots. Ask them to find the folder that grew most, explain the increase and identify an identical copy without deleting anything. Record mistakes and points of confusion.

### After 1.0

Prioritize from beta feedback. Evaluate cleanup suggestions, Recycle Bin restore, bulk actions and isolated file previews. The backlog also includes a minimap, extra themes, drag selection, an installer, WinGet and signed automatic updates.

## Public beta and release candidate

### 1.0.0-beta.1 · Before opening the repository

- [ ] The owner approves [licensing](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository) and the visibility change separately. Include `LICENSE`, package metadata and third-party notices. Check rights for icons, fonts and images.
- [ ] Audit Git history, authors, issues, attachments, artifacts and [Actions logs before changing visibility](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/managing-repository-settings/setting-repository-visibility). Remove personal information and revoke exposed credentials. Use screenshots with synthetic filenames.
- [ ] Prepare a description, topics, English and Portuguese READMEs, download and verification steps, limitations and uninstall instructions. Explain what lives in `%LOCALAPPDATA%\Atlas` and how to clear it.
- [ ] Configure [alerts, secret scanning and push protection](https://docs.github.com/en/repositories/creating-and-managing-repositories/best-practices-for-repositories), [CodeQL for Rust and Actions](https://docs.github.com/en/code-security/reference/code-scanning/workflow-configuration-options) and a [private security channel](https://docs.github.com/en/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability) where available. Test the route listed in `SECURITY.md`.

**Beta acceptance** · Pass the matrix below and resolve all P0 and P1 issues before the first public download. Publish as a pre-release, gather reports from at least three external testers and record results before advancing to the candidate.

### Minimum validation matrix

| Area | Required evidence |
| --- | --- |
| Windows | Clean VM, standard account, no Rust installed. Launch, close and relaunch the extracted app on SSD. Test an HDD too. |
| Scanning | Unicode, long paths, empty folders, sparse and compressed files, links, access denial and cancellation. |
| Interface | EN and PT-BR, light and dark, 700 × 470, 100%, 150% and 200% scaling, keyboard, Narrator and reduced motion. |
| Removal | Disposable VM only. Test recycling available and unavailable, permanent deletion and cancellation. Preserve sentinel files outside the target. |

### 1.0.0-rc.1 · Feature freeze

Repeat the matrix on the candidate package. Check preference migration from 0.5.0, invalidation of incompatible caches and return to the previous version. Rehearse the release below. Any package fix requires a fresh candidate and retest.

## 1.0.0 · Stable release

**Release decision** · The maintainer signs off on the matrix, measurements, license and support links. Assign an owner to every remaining issue. Any open P0 or P1 blocks stable release.

| Priority | Example | Action |
| --- | --- | --- |
| P0 | Data loss, wrong target or tampered artifact | Halt distribution and investigate |
| P1 | Startup failure, recurring crash or reproducibly wrong total | Fix and repeat the test before shipping |
| P2 | Visual defect with a working alternative | Document and schedule a fix |

### Publication checklist

- [ ] **1. Set the version.** Check the diff from the last candidate, `Cargo.toml`, `Cargo.lock`, EXE properties, changelog and EN/PT-BR notes. Create signed tag `v1.0.0` on the approved commit with green CI.
- [ ] **2. Build.** Compile the tag on clean Windows with a pinned Rust version. If a certificate is available, [sign and verify the EXE](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) before packaging. Otherwise disclose that the binary lacks an Authenticode signature.
- [ ] **3. Stage a draft.** Attach `Atlas-1.0.0-windows-x64.zip` with `Atlas.exe`, guide, license and notices. Include `SHA256SUMS`, an SPDX component inventory and [build provenance](https://docs.github.com/en/actions/concepts/security/artifact-attestations) where supported. Exclude `bench.exe`, test data and logs.
- [ ] **4. Verify the download.** Download the draft ZIP, compare SHA-256 and repeat the matrix on that exact package. A hash mismatch stops publication. Record the result, Windows build and commit.

```powershell
Get-FileHash .\Atlas-1.0.0-windows-x64.zip -Algorithm SHA256
```

- [ ] **5. Publish.** Include changes, limitations and support routes. Enable [immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases) where supported. [Publish stable](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository) as latest and check the download links and hash while signed out.

### After launch

Monitor reports for 72 hours and triage issues weekly. For P0, warn users, stop recommending the affected build and point to the last safe release if one exists. Handle vulnerabilities privately until coordinated disclosure.

Use [SemVer](https://semver.org/) for the documented compatibility contract. Ship a fix as `1.0.1`, a compatible feature as `1.1.0` and a breaking change as `2.0.0`. Preserve published tags and artifacts.
