# Windows native — design (draft)

**Status:** draft, awaiting approval. Nothing here is built yet.
**Milestone:** [Windows native](https://github.com/MinhDuc0400/gitlane/milestone/1)
**Parent spec:** [git-gui-design](2026-11-24-git-gui-design.md)

## Intent

Gitlane runs natively on Windows (x86_64), built and installed the same way as the Mac builds: one command, a locally built app, no change to the user's Git setup. Git keeps running through the system `git`, so SSH keys and credential helpers keep working.

## Goals

- `Gitlane` runs on Windows 10/11 x86_64 with Git for Windows installed.
- Every Git operation the Mac build supports works on Windows, including cancel.
- Shortcuts use Ctrl where the Mac uses ⌘. The help overlay shows the right key.
- A PowerShell installer builds the app and installs it to a Start-menu-findable location.
- The test suite passes on Windows.

## Non-goals

- Linux (its own milestone, later).
- Code signing, an auto-updater, or a Microsoft Store listing.
- ARM64 Windows.
- Changing the Mac behaviour. Mac tests and the Intel Mac build must still pass.

## Constraints

- No Windows machine is available to me here. Anything I claim works on Windows has to come from a Windows run: a CI runner or a machine you use.
- Git for Windows must be installed. Gitlane uses its `git.exe`.

## What has to change

Found by searching the code for Unix-only calls:

| Area | Where | Why it breaks on Windows | Direction |
|---|---|---|---|
| Process groups | `crates/gitlane-core/src/runner.rs` | `setsid` and `killpg` do not exist | Put each git process in a Job Object; cancel terminates the job |
| Login-shell environment | `crates/gitlane-core/src/env.rs` | Assumes `/bin/zsh` and `/usr/bin/env -0` | On Windows, use the inherited environment and add Git for Windows' directory to PATH |
| Helper scripts | `editor.rs`, `external.rs`, `branch.rs`, `history.rs`, `wip.rs` tests | `#!/bin/sh` fake editors and hooks, Unix file modes | Write Windows-compatible fakes (`.cmd` or the app's own helper binary), or skip with a clear reason |
| Editor and git discovery | `git_bin.rs`, `external.rs` | `/usr/local/bin`, `/bin/sh` defaults | Windows defaults: `git.exe` from PATH or Git for Windows' install path |
| Shortcuts | `src/keys/actions.ts`, `useShortcuts.ts`, `HelpOverlay.tsx`, and the ⌘ labels in `src/` | ⌘ only | Map ⌘ to Ctrl on Windows; show the platform's key in labels and help |
| Line endings | patch and diff code | CRLF in working files | Keep patch application byte-exact; add a test with a CRLF file |
| Installer | `scripts/install.sh` | bash only | Add `scripts/install.ps1` |
| Bundle | `src-tauri/tauri.conf.json` | Bundles set to `all` | Build an NSIS installer or MSI; the icon `icons/icon.ico` already exists |

## Approaches

1. **Port and test on a Windows machine you own.** Most reliable. Needs you at that machine for each test run.
2. **Port and test on GitHub Actions' Windows runner.** I get a real Windows environment without you present. It needs a workflow file and a pushed branch.
3. **Port only, no Windows test.** Fastest, but I could not confirm it works. Not recommended.

**Recommendation: approach 2.** Approach 1 is the fallback if you would rather test on your own machine.

## Work order

1. Process handling: Job Object runner, cancel by termination, a test that a cancelled git process and its children stop.
2. Environment and git discovery on Windows.
3. Test helpers that work on Windows, or skip with a reason.
4. Ctrl shortcuts and labels.
5. `install.ps1` and an installer bundle.
6. CI: a Windows job that runs `cargo test`, `cargo clippy` and `pnpm test`.
7. Owner checks on a real Windows machine.

## Open questions

- Approach 1 or 2?
- Is it fine for CI to run Windows builds from this repo on GitHub?
- Which Windows version is the target (Windows 11 only, or Windows 10 too)?

## How it will be verified

- Windows CI job green: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `pnpm test`, `pnpm build`.
- Mac gate still green on every change.
- The installer run once on Windows, with the result recorded.
- Owner checklist in `docs/measurements.md` for anything CI cannot see (window rendering, Ctrl shortcuts, installer).
