# Code signing policy

This page describes how the release files of **Project Launcher** are built and signed.

## Windows

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

*(Status: application pending – Windows installers are not signed yet. This note is removed once the first signed release is published.)*

## macOS

The macOS app is signed with the maintainer's own Apple Developer ID certificate ("Developer ID Application: Melanie Klenner") and notarized by Apple.

## How releases are built

- All release files are built automatically by GitHub Actions from the source code in this repository – see [`.github/workflows/release.yml`](.github/workflows/release.yml).
- A release build only starts when the maintainer pushes a version tag (`v*`).
- Nothing is built or signed on a private computer. Only files produced by this workflow are signed.
- Every signing request is approved manually by an approver (see below) before the release is published.

## Team roles and members

- **Committers and reviewers:** [klennerlab](https://github.com/klennerlab) (Melanie Klenner, owner of this repository)
- **Approvers:** [klennerlab](https://github.com/klennerlab) (Melanie Klenner)

Changes proposed by anyone else (pull requests) are reviewed by a committer before they are merged. All team members use multi-factor authentication for GitHub and SignPath.

## Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

In detail: Project Launcher has no account, no cloud, no telemetry, no analytics and no automatic update check. All data is stored locally on your computer. The only network requests the app makes are to the websites you add yourself, in order to load their icon (favicon); these icons are cached locally.

## Uninstalling

- **Windows:** Settings → Apps → Installed apps → Project Launcher → Uninstall. (The portable `.exe` is not installed – just delete the file.)
- **macOS:** Drag "Project Launcher" from the Applications folder to the Trash.
- **Linux:** Run `sudo apt remove project-launcher` (`.deb` package) or `sudo dnf remove project-launcher` (`.rpm` package).

## Reporting a problem

If you believe a release file violates this policy or has been tampered with, please open an issue at <https://github.com/klennerlab/project-launcher/issues>.
