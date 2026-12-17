# Contributing to Atlas

Start with the [English guide](README.md) or [guia em português](README.pt-BR.md). Pull requests and reports are welcome in English or Portuguese. Follow the [code of conduct](CODE_OF_CONDUCT.md).

## Pick one change

Use the bug or feature form. Describe a **synthetic** folder tree and one observable acceptance check. For instance: “Two names refer to the same 64 KiB file. The scan should count its allocated bytes once.” Do not paste home directories, real file lists or private screenshots. Use the [private reporting procedure](SECURITY.md) for safety or security problems.

Before starting a fix, link the issue to a version milestone and record its owner, area and priority. P0 means a data-loss, wrong-target or integrity risk; stop distribution and investigate. P1 covers a startup failure, repeatable crash or wrong total. P2 covers a cosmetic issue with a workaround. The maintainer confirms severity.

## Build locally

Use Windows x64, the Visual Studio C++ build tools, the Windows SDK, PowerShell 7 and stable Rust for `x86_64-pc-windows-msvc`. Install Rust's Clippy and rustfmt components. Run from the repository root:

```powershell
./.github/scripts/check-docs.ps1
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release --all-targets
cargo build --locked --release --bin Atlas
```

Keep `Cargo.lock` under version control. Include an intentional dependency update and its lockfile change together. The CI benchmark reads one generated file, never a real drive. Run removal integration checks only in a disposable Windows VM using synthetic files and separate sentinel files. Do not enable ignored tests as a group.

CI audits Windows dependencies with [cargo-deny](https://embarkstudios.github.io/cargo-deny/). To reproduce this check, install the pinned tool once and run the audit with network access:

```powershell
cargo install --locked --version '=0.22.3' cargo-deny
./.github/scripts/check-dependencies.ps1
```

The dependency audit does not decide Atlas's own redistribution license. It checks the Windows dependency graph without changing the Cargo manifest or lockfile.

## Submit and review

Use a focused branch and [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), for example `fix(scan): count hard links once`. Link the issue, describe behavior before and after, and record commands, results and untested cases. Update both guides and language strings when behavior changes. Keep release notes in [the changelog](CHANGELOG.md).

Do not merge a failing check. For removal and release changes, request a second maintainer’s review when available. A sole maintainer should record the manual review in the PR. See the [maintainer checklist](docs/maintainer-checks.md) for the repository settings and acceptance tests.
