# Reporting a security or file-safety problem

If Atlas may have selected the wrong item, **stop using removal actions**. Preserve available evidence privately. Do not reproduce the problem on real files or publish a screenshot of your disk.

## Report privately

1. If this repository shows **Security → Report a vulnerability**, use that form. Otherwise, contact the maintainer through the private channel used to grant project access. If neither is available, request a private contact without sending technical details.
2. Include the build or commit, Windows version, filesystem, action selected, expected result and observed result. Use invented names and a minimal synthetic tree. Remove usernames, actual paths, credentials and unrelated data.
3. Do not open a public issue or PR containing the details. Coordinate disclosure with the maintainer.

Atlas is pre-release. No supported-release window or response time is promised. A maintainer must verify the private reporting channel before a public beta.

## Maintainer response

Treat wrong-target removal, unintended permanent deletion or package tampering as P0. Pause distribution, determine which versions are affected and investigate in an isolated VM. Check that cancellation and failure leave unrelated files intact. Require a regression test and review before resuming distribution. Share mitigations and affected versions without exposing private data.
