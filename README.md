# Gitlane

Gitlane is a personal Git GUI for macOS (Apple Silicon and Intel) and Windows 10/11 (x64), built to replace GitKraken for everyday work: commit graph, staging (file, hunk and line), commit, fetch, pull, push, branches, stashes, tags, worktrees, interactive rebase, conflicts, and a keyboard-driven workflow. It is built with Tauri 2, React and TypeScript, with all Git logic in a Rust core crate (`crates/gitlane-core`). It runs your system `git`, so your existing SSH keys and credential helpers are used unchanged.

## Download

Prebuilt apps of the latest release (all releases: [Releases](https://github.com/MinhDuc0400/gitlane/releases)):

| System | Download |
|---|---|
| Windows 10/11 (x64), installer | [Gitlane-windows-x64-setup.exe](https://github.com/MinhDuc0400/gitlane/releases/latest/download/Gitlane-windows-x64-setup.exe) |
| Windows 10/11 (x64), portable (no install) | [Gitlane-windows-x64-portable.zip](https://github.com/MinhDuc0400/gitlane/releases/latest/download/Gitlane-windows-x64-portable.zip) |
| macOS, Apple Silicon | [Gitlane-macos-arm64.dmg](https://github.com/MinhDuc0400/gitlane/releases/latest/download/Gitlane-macos-arm64.dmg) |
| macOS, Intel | [Gitlane-macos-x64.dmg](https://github.com/MinhDuc0400/gitlane/releases/latest/download/Gitlane-macos-x64.dmg) |

Each release also has a `SHA256SUMS.txt` with the checksums. You still need Git installed (Git for Windows, or the Xcode Command Line Tools on a Mac).

The apps are not signed, so the system warns once:

- **Windows:** SmartScreen may show "Windows protected your PC". Choose **More info**, then **Run anyway**. The installer installs for the current user only (no administrator rights). The portable version is a single `Gitlane.exe`: unzip it anywhere and run it. It needs the Microsoft Edge WebView2 runtime, which Windows 10/11 normally already have.
- **macOS:** open the `.dmg` and drag Gitlane to Applications, then open it from Applications (not from the `.dmg` window). The first time, macOS says it cannot verify that Gitlane is free of malware: choose **Done**, open **System Settings**, **Privacy & Security**, scroll down and choose **Open Anyway** next to Gitlane, then confirm. You only do this once. Instead of those steps you can run `xattr -dr com.apple.quarantine /Applications/Gitlane.app` in Terminal. If macOS says Gitlane "is damaged", your download is from before that was fixed in v0.1.0: download the `.dmg` again.

To build it yourself instead, follow the sections below.

## Requirements on a Mac

- macOS on Apple Silicon (arm64) or Intel (x86_64). Each Mac builds its own app; there is no universal build yet.
- Git (Xcode Command Line Tools is enough)
- Rust, installed with Homebrew: `brew install rustup`, then `rustup-init -y`
- Node 22: `brew install node@22`
- pnpm 9.15.9 (the install script enables it through Corepack when available)

## Requirements on Windows

- Windows 10 (1809 or later) or Windows 11, 64-bit (x64). The app is built on your own PC; there is no ARM64 build.
- Git for Windows (`winget install --id Git.Git -e`)
- Rust, installed with rustup (`winget install --id Rustlang.Rustup -e`, or https://rustup.rs)
- Node 22 or later (`winget install --id OpenJS.NodeJS.LTS -e` installs the current LTS)
- pnpm 9.15.9 (the install script enables it through Corepack when available)
- Visual Studio Build Tools with the **Desktop development with C++** workload (`winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`)

## Install on a Mac

From a clone of this repository:

```bash
scripts/install.sh
```

The script checks the requirements, installs the locked JavaScript dependencies, builds `Gitlane.app` in release mode, and copies it to `/Applications` (or `~/Applications` if `/Applications` is not writable). It does not change your shell profile.

If `cargo` is not found after installing rustup, open a new terminal, or add rustup's bin directory to your `PATH` yourself. The first time you open the app, right-click it in Finder and choose **Open**: it is built locally and is not notarized, so macOS asks once.

To remove it: `rm -rf /Applications/Gitlane.app`. Gitlane keeps its own data (the list of open tabs and view state) in the app's data folder; deleting that folder resets it. No repository is changed by uninstalling.

## Install on Windows

From a clone of this repository, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

The script checks the requirements, installs the locked JavaScript dependencies, builds the NSIS installer in release mode, and runs it. Gitlane is installed for the current user (no administrator rights needed). The script does not change your `PATH` or your PowerShell profile; if a tool is not found right after you installed it, open a new terminal. Windows client editions default to the Restricted execution policy, which refuses to run scripts, so the command above bypasses it for this one run. To only check the requirements, add `-CheckOnly` after the script name.

The first time you run the app, Windows SmartScreen may show "Windows protected your PC" (the app is not signed). If it does, choose **More info**, then **Run anyway**.

To remove it: Windows **Settings**, **Apps**, **Installed apps**, Gitlane, **Uninstall**. Gitlane keeps its own data (the list of open tabs and view state) in the app's data folder; deleting that folder resets it. No repository is changed by uninstalling.

## Develop

```bash
pnpm install
pnpm tauri dev          # run the app with hot reload
```

Tests:

```bash
cargo test --workspace  # Rust core and integration tests (real git on throwaway repositories)
cargo clippy --workspace --all-targets -- -D warnings
pnpm test               # UI tests (Vitest)
pnpm build              # type-check and production build
```

Cargo needs the rustup bin directory on `PATH` in every shell (for example `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`).

## Layout

- `src/` — React UI (graph, side panel, diff, file history and blame, WIP and commit box, rebase editor, conflict editor, keyboard shortcuts)
- `src-tauri/` — Tauri shell: commands, the per-repo session that wraps every write, the window
- `crates/gitlane-core/` — Git logic: status, diffs, staging and patches, branches, remotes, history rewriting, conflicts, the editor helper used for rebase messages
- `scripts/` — `install.sh`, `install.ps1`, and the memory measurement script (`pnpm measure`)
- `docs/` — the design spec, the implementation plans for each phase, and `measurements.md` (performance results and the owner checklists)

## Keyboard

Press **⌘/** (**Ctrl+/** on Windows) in the app to see every shortcut. Shortcuts are defined in one table (`src/keys/actions.ts`). Keys are ignored while you type in a text field, except the few that are safe there.

## Status

Phases 0 to 5 of the design spec are implemented. macOS (Apple Silicon and Intel) and Windows 10/11 x86_64 are supported. Windows is built and tested by the CI workflow `.github/workflows/windows.yml` on every push to `windows-*` branches and on pull requests, and can be built locally with `scripts\install.ps1`. Pushing a tag such as `v0.1.0` (matching the version in `src-tauri/tauri.conf.json`) runs `.github/workflows/release.yml`, which builds the Windows installer and portable exe and both macOS apps and publishes them as a GitHub Release. The owner's checks that need the real app are listed in `docs/measurements.md` (one checklist per phase, and a Windows native one). Known open items are listed at the end of the Phase 5 section there.
