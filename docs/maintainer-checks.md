# Atlas 0.5.1 maintainer checks

These are manual setup and verification steps. A local copy of the configuration does not change GitHub settings. The CI and documentation patch does not modify removal behavior; the VM matrix below is for a later removal change.

## Repository

- [ ] Create the version milestone and assign each issue an owner, area, priority and acceptance test. Link the implementing PR and record its test results.
- [ ] Protect `main` with pull requests and required checks **Windows x64 MSVC** and **Windows dependency policy**. Block forced updates and deletion. Restrict creation, updates and deletion of `v*` tags to the approved release workflow or designated maintainers.
- [ ] If rulesets are unavailable, record the reviewed commit, reviewer and both passing checks before a manual merge. Require an independent removal/release review where possible. A sole maintainer documents their manual review.
- [ ] Verify that fork PRs receive no secrets or write permissions and run only on GitHub-hosted runners. Keep checkout credentials disabled. Pin external actions to full commit hashes and review Dependabot updates before merging.
- [ ] Confirm weekly updates cover Cargo and GitHub Actions. Review the Windows dependency graph, font notices and advisories. The dependency policy does not grant a project license.

## Evidence before merging

1. Use an isolated test branch with a deliberately failing non-destructive assertion. Confirm a failed Windows check prevents merge, or record the manual rejection. Restore that assertion and require passing checks on the corrected commit.
2. Build from a clean checkout using the [contributor commands](../CONTRIBUTING.md). Record the commit, Windows edition/build, Rust host and test counts, including skipped cases. Confirm English and Portuguese strings in both confirmation flows.
3. In a disposable Windows 11 x64 VM on local NTFS, use a fresh synthetic tree for each case. Keep separate sentinel files outside the target. Record contents before and after; never substitute user files.

| Case | Required observation |
| --- | --- |
| Item replaced or type changed while confirming | The operation stops. The replacement remains untouched. |
| Drive remapped, ancestor replaced or junction encountered | An unverifiable target is refused. Outside files remain unchanged. |
| Root, protected directory or running application | No removal starts. Ordinary documents remain browsable. |
| Escape or Cancel in either confirmation | The original and external sentinels are unchanged. |
| Recycle Bin requested | Either verify that Windows recycled exactly the selected item, or that Atlas refused before any removal. Permanent fallback is never a pass. |
| Partial failure | Report the affected item, reflect only confirmed removals and verify that the map stays usable. |
| Valid individual permanent action | Verify the confirmed target was removed, external sentinels survived and the map refreshed. |

Record unsupported cases as limitations, not passes. Hold back distribution on a wrong target or unexpected permanent removal. Use the [beta validation record](beta-validation.md) to track remaining release checks.
