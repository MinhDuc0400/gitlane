# Windows Native Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gitlane builds, passes its tests and runs on Windows 10/11 x86_64 with Git for Windows, with the Mac builds unchanged.

**Architecture:** The Unix-only calls (process groups, login shell, `sh` scripts, Unix file modes, ⌘) move behind small `cfg(unix)` / `cfg(windows)` seams: one new module `sys` for process control, a few cfg'd functions in `env`, `git_bin`, `external` and `editor`, and a `platform` module in the UI. Git is still the system `git` CLI. Windows is verified on a GitHub Actions Windows runner; a local `cargo check --target x86_64-pc-windows-gnu` gives a fast compile loop on the Mac.

**Tech Stack:** Rust (gitlane-core, src-tauri), `windows-sys` (Job Objects, Windows only), `dunce` (path canonicalisation), React/TypeScript, PowerShell, GitHub Actions.

**Spec:** `docs/superpowers/specs/2026-11-29-windows-native-design.md` (parent: `docs/superpowers/specs/2026-11-24-git-gui-design.md`).

## Global Constraints

- Mac behaviour is unchanged. After every task on the Mac: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm test && pnpm build` all pass. Never run `cargo fmt --all`.
- Cargo needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` in each shell.
- Local Windows compile gate (from Task 1 on): `cargo check -p gitlane-core --target x86_64-pc-windows-gnu` (target already installed). From Task 7 on it also covers `-p gitlane`.
- Git stays the system `git` CLI. `MIN_GIT_VERSION` stays `(2, 38, 0)`. On macOS the not-found message stays exactly `git not found`.
- Windows target: x86_64, Windows 10 1809+ / 11, Git for Windows installed. No ARM64, no Linux, no signing (spec non-goals).
- New dependencies only: `windows-sys` (under `[target.'cfg(windows)'.dependencies]`, features `Win32_Foundation`, `Win32_Security`, `Win32_System_JobObjects`, `Win32_System_Threading`) and `dunce`. Use the newest release at least two weeks old; `libc` moves under `[target.'cfg(unix)'.dependencies]`.
- Never write to `~/code/team-repo`. Do not edit `~/.zshrc`. Do not touch GitKraken.
- Pushing a branch to origin (which starts a GitHub Actions run) needs the user's confirmation first. Task 7 ends at that stop.
- Cancel semantics on Windows: there is no SIGTERM. `Stop::Graceful` and `Stop::Force` both terminate the whole job at once. This is the one deliberate behaviour difference; the cancel-after-move restore point must still work.

## Review Focus

Failure modes the spec implies that no task's happy path would catch, most likely first:

1. **Path forms.** Git prints `C:/Users/x/repo`, Rust and the dialog use `C:\Users\x\repo`, `canonicalize` yields `\\?\C:\...`. The UI must only ever see `C:\Users\x\repo` (no `\\?\`), one form per repo. Pinned in Task 2.
2. **Environment key case and separator.** Windows has `Path`, not `PATH`, and `;` separates entries. Lookups of `PATH` must still find git. Pinned in Task 2.
3. **Cancel kills the whole tree.** A cancelled `git` with a child process (hook, ssh) leaves nothing running, and the pipes close. Pinned in Task 1.
4. **Paths with spaces and non-ASCII** (a user named `Đức Nguyễn`, `C:\Users\Đức Nguyễn\...`) in the rebase editor helper command, which git runs through its bundled `sh`. Pinned in Task 3.
5. **CRLF working files** (Git for Windows defaults to `core.autocrlf=true`): line and hunk staging stays byte-exact, and test repos do not depend on the machine's autocrlf. Pinned in Task 4.
6. **Git for Windows missing:** the user gets an actionable message, not "git not found". Pinned in Task 2.

---

### Task 1: Process-control seam (`sys`) and the runner on top of it

**Files:**
- Create: `crates/gitlane-core/src/sys.rs`
- Modify: `crates/gitlane-core/src/lib.rs` (add `pub mod sys;`), `crates/gitlane-core/Cargo.toml`, `crates/gitlane-core/src/runner.rs`, `crates/gitlane-core/src/env.rs` (gate its Unix-only login-shell capture with `#[cfg(unix)]`, nothing else yet)
- Test: unit tests in `sys.rs` and the existing `runner.rs` tests

**Interfaces:**
- Produces (`gitlane_core::sys`):
  - `pub enum Stop { Graceful, Force }` (`Clone, Copy, Debug, PartialEq, Eq`)
  - `pub fn isolate(cmd: &mut std::process::Command)`: unix = `setsid` in `pre_exec` (exactly today's behaviour); windows = `creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)`.
  - `pub fn detach(cmd: &mut std::process::Command)`: unix = `process_group(0)`; windows = `creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)`.
  - `#[derive(Clone, Debug)] pub struct ProcessGroup` (cheap to clone, `Send + Sync`)
  - `ProcessGroup::adopt(child: &std::process::Child) -> std::io::Result<ProcessGroup>`: unix = remember `child.id()` as the pgid; windows = create a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, assign the child to it.
  - `ProcessGroup::stop(&self, how: Stop)`: unix = `killpg` with SIGTERM for `Graceful`, SIGKILL for `Force`; windows = `TerminateJobObject` for both. Safe to call repeatedly and after the group is gone.
- Consumes: nothing.
- Changes in `runner.rs`: `CancelState.pgid: Option<i32>` becomes `group: Option<ProcessGroup>`; `CancelToken::cancel`, `set_pgid` (rename `set_group(ProcessGroup)`) and the cancel loop in `run_with` call `group.stop(Stop::Graceful)` then `Stop::Force` after `CANCEL_GRACE`, replacing every `libc::killpg`. `cmd.pre_exec(setsid)` becomes `sys::isolate(&mut cmd)`. Remove `use std::os::unix::process::CommandExt` from `runner.rs`.

- [ ] **Step 1: Write the failing tests** in `sys.rs`:
  - `stop_force_kills_the_whole_tree` (cfg unix): spawn `sh -c 'sleep 30 & wait'` through `isolate` + `adopt`; `stop(Force)`; `child.wait()` returns within 2 s and the grandchild `sleep` pid (read from a temp file the script writes) is gone (`libc::kill(pid, 0) != 0`).
  - `stop_terminates_the_whole_tree` (cfg windows): the same shape with `cmd /C "ping -n 30 127.0.0.1 >NUL"`: after `stop(Force)` `child.wait()` returns within 2 s.
  - `stop_twice_is_harmless` (both): calling `stop` twice after the child exited does not panic.
- [ ] **Step 2: Run** `cargo test -p gitlane-core sys:: ` on the Mac. Expected: FAIL, `sys` does not exist.
- [ ] **Step 3: Implement** `sys.rs` as specified; the Windows half uses `windows-sys` (`CreateJobObjectW`, `SetInformationJobObject` with `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`, `AssignProcessToJobObject` with `child.as_raw_handle()`, `TerminateJobObject`, `CloseHandle` in a `Drop` on an inner `Arc`). Assign immediately after spawn; the tiny window before assignment is accepted and noted in a comment. Update `Cargo.toml` dependency tables.
- [ ] **Step 4: Refactor** `runner.rs` as listed above; keep every comment that explains the Unix behaviour next to its `cfg(unix)` branch, and add one line saying Windows has no grace period.
- [ ] **Step 5: Verify** on the Mac: `cargo test -p gitlane-core` (all existing runner tests, including the cancel tests, pass unchanged) and the full Mac gate. Run `cargo check -p gitlane-core --target x86_64-pc-windows-gnu --lib`. Expected: the only remaining errors are in `env.rs`, `git_bin.rs`, `external.rs` (their `std::os::unix` and `libc` uses), none in `runner.rs` or `sys.rs`.
- [ ] **Step 6: Commit** `feat(core): sys seam for process groups; runner uses it`

### Task 2: Environment, git discovery and path forms on Windows

**Files:**
- Modify: `crates/gitlane-core/src/env.rs`, `crates/gitlane-core/src/git_bin.rs`, `crates/gitlane-core/src/repo.rs`, `crates/gitlane-core/Cargo.toml` (add `dunce`)
- Test: unit tests in those files

**Interfaces:**
- Produces:
  - `env::normalize_env_keys(env: Env) -> Env`: a key equal to `PATH` ignoring ASCII case becomes exactly `PATH` (if both `Path` and `PATH` exist, `PATH` wins). Always compiled, pure.
  - `env::launch_env() -> Env`: unchanged on unix. On windows: `normalize_env_keys(std::env::vars().collect())`, then each existing Git for Windows `cmd` directory from `git_bin::windows_git_dirs()` that is missing from `PATH` is appended.
  - `git_bin::git_exe_name() -> &'static str`: `"git"` on unix, `"git.exe"` on windows.
  - `git_bin::windows_git_dirs() -> Vec<PathBuf>` (always compiled, reads `ProgramFiles`, `ProgramFiles(x86)`, `LOCALAPPDATA` and returns `<dir>\Git\cmd`, `<LOCALAPPDATA>\Programs\Git\cmd`; empty when those variables are unset).
  - `git_bin::NOT_FOUND_MESSAGE: &str`: `"git not found"` on unix; on windows `"git not found. Install Git for Windows from https://git-scm.com/download/win"`. `GitBinError::NotFound` displays it.
  - `is_executable` on windows = `metadata.is_file()`; the PATH search uses `std::env::split_paths` and `git_exe_name()`.
  - `repo::open_repo`'s `canon` uses `dunce::canonicalize` (falls back to the given path).
- Consumes: nothing from Task 1.

- [ ] **Step 1: Write the failing tests** (all run on the Mac unless marked):
  - `normalize_env_keys_folds_path_case`: `{"Path": "a"}` → `{"PATH": "a"}`; `{"Path":"a","PATH":"b"}` → `PATH == "b"`, no `Path` key left; other keys untouched.
  - `windows_git_dirs_reads_program_files`: with the three variables set through the function's injectable lookup (`fn windows_git_dirs_from(get: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf>`), returns the three expected paths; with none set, empty.
  - `not_found_message_is_unchanged_on_unix` (cfg unix): equals `"git not found"`. `not_found_message_names_git_for_windows` (cfg windows): contains `Git for Windows`.
  - `find_git_in_splits_path_like_the_platform`: a temp dir holding an executable named `git_exe_name()` and `PATH` built with `std::env::join_paths` is found.
  - `open_repo_root_has_no_verbatim_prefix` (cfg windows): `open_repo` on a temp repo returns a `root` whose string does not start with `\\?\` and a `git_dir` likewise.
- [ ] **Step 2: Run** them. Expected: FAIL, items missing.
- [ ] **Step 3: Implement** as specified. `capture_login_shell_env`, `fallback_env`, `shell_or_default`, `FALLBACK_PATH_PREFIX` become `#[cfg(unix)]`; add a `#[cfg(windows)] pub fn launch_env()`.
- [ ] **Step 4: Verify** the Mac gate, then `cargo check -p gitlane-core --target x86_64-pc-windows-gnu --lib`. Expected: no errors left in `env.rs`, `git_bin.rs`, `repo.rs`; remaining errors only in `external.rs`.
- [ ] **Step 5: Commit** `feat(core): Windows environment, git discovery and path forms`

### Task 3: Opening editors, revealing files, and the rebase editor command

**Files:**
- Modify: `crates/gitlane-core/src/external.rs`, `crates/gitlane-core/src/editor.rs`
- Test: their unit tests

**Interfaces:**
- Consumes: `sys::detach(&mut Command)` (Task 1).
- Produces:
  - `editor::forward_slashes(s: &str) -> String`: replaces `\` with `/`. Pure, always compiled. `editor_command` applies it to the helper path and to `arg` only when `cfg!(windows)`; the single-quote shell quoting is unchanged (git runs `GIT_EDITOR` through its bundled `sh` on Windows).
  - `external::editor_argv` / `reveal_argv` / `spawn_detached` keep their signatures. Windows behaviour: fallback open = `["explorer", target]` (file or folder); reveal = `["explorer", "/select,<target>"]`; the `code` lookup searches `code.cmd` (and `code.exe`) with `split_paths`. `spawn_detached` uses `sys::detach`. The Unix half of the file (including the `open` argv) is unchanged.

- [ ] **Step 1: Write the failing tests:**
  - `forward_slashes_converts_backslashes` (Mac): `forward_slashes(r"C:\Users\Đức Nguyễn\g l.exe")` == `"C:/Users/Đức Nguyễn/g l.exe"`; a string without backslashes is unchanged.
  - `editor_command_quotes_spaces_and_non_ascii` (cfg windows): `editor_command(Path::new(r"C:\Users\Đức Nguyễn\g l.exe"), "message", Path::new(r"C:\a b\marker"))` == `"'C:/Users/Đức Nguyễn/g l.exe' '--gitlane-editor' 'message' 'C:/a b/marker'"`.
  - `windows_editor_and_reveal_argv` (cfg windows): no `GITLANE_EDITOR`, no `code` → `editor_argv` starts with `"explorer"`; `reveal_argv(r"C:\a\b.txt")` == `["explorer", r"/select,C:\a\b.txt"]`.
  - The existing macOS expectations (`open`, `open -t`, `open -R`) stay and gain `#[cfg(unix)]`.
- [ ] **Step 2: Run** `cargo test -p gitlane-core editor:: external::`. Expected: `forward_slashes` test FAILS (missing).
- [ ] **Step 3: Implement** as specified. Remove the unconditional `std::os::unix` imports (use them only under `cfg(unix)`).
- [ ] **Step 4: Verify** the Mac gate, then `cargo check -p gitlane-core --target x86_64-pc-windows-gnu`. Expected: clean for the library (tests may still fail to compile; that is Task 4).
- [ ] **Step 5: Commit** `feat(core): Windows editor open, reveal and rebase editor command`

### Task 4: Tests that run on Windows, and CRLF safety

**Files:**
- Modify: every test module found by `grep -rln -E '#!/bin/sh|PermissionsExt|os::unix|"kill"|perl|HOME|/bin/zsh' crates src-tauri/src` (known: `runner.rs`, `env.rs`, `external.rs`, `editor.rs`, `branch.rs`, `history.rs`, `refs.rs`, `git_bin.rs`, `wip.rs`, `tests/restore.rs`, `src-tauri/src/commands.rs`), `crates/gitlane-core/src/testutil.rs`
- Test: the suite itself, plus one new CRLF test

**Interfaces:**
- Produces: `testutil::make_executable(path: &Path)`: unix = `chmod 0o755`; windows = no-op. Test repos created by `testutil` set `core.autocrlf=false` and `core.symlinks=false`-safe defaults so results do not depend on the machine's git config.

Rules:
- A test that runs a script it wrote itself as a program (fake `git`, fake login shell, fake editor, `perl`/`kill` process games) gets `#[cfg(unix)]` with a one-line reason.
- A test that only installs a Git **hook** keeps running on Windows: replace its `PermissionsExt::set_mode` with `testutil::make_executable` (git runs hooks through its bundled `sh`, so `#!/bin/sh` hooks work).
- Tests that create symlinks get `#[cfg(unix)]`. Tests that read `HOME` use `HOME` or `USERPROFILE`, or skip as today.
- Keep a count of gated tests in the commit message so the reviewer sees what Windows does not cover.

- [ ] **Step 1: Write the failing test** `lines_patch_keeps_crlf_bytes` (core, runs on the Mac too): a repo with `core.autocrlf=false`, a tracked file `a.txt` with content `one\r\ntwo\r\nthree\r\n`, working copy changes line 2 to `TWO\r\n`; stage only that line through `lines_patch` + `apply_patch_action`; assert the index blob is exactly `one\r\nTWO\r\nthree\r\n`.
- [ ] **Step 2: Run** it. Expected: PASS or FAIL; if it passes, keep it as the pin (the point is to guard the behaviour); if it fails, fix `patch.rs` so CRLF lines stay byte-exact and record the cause in the commit message.
- [ ] **Step 3: Implement** the gating and `make_executable` as per the rules.
- [ ] **Step 4: Verify** the Mac gate (every test that ran before still runs on the Mac: compare test counts: core lib 296 + 5 ignored, rebase 32, conflicts 16, restore 4, app 50) and `cargo check --workspace --tests --target x86_64-pc-windows-gnu` compiles. Expected: no errors.
- [ ] **Step 5: Commit** `test: Windows-compatible tests; CRLF line staging pin`

### Task 5: Ctrl on Windows (UI shortcuts)

**Files:**
- Create: `src/keys/platform.ts`
- Modify: `src/keys/actions.ts`, `src/keys/useShortcuts.ts`, `src/keys/HelpOverlay.tsx`, any non-test file whose UI text contains `⌘` (`grep -rn '⌘' src --include='*.tsx' --include='*.ts'`)
- Test: `src/keys/platform.test.ts` (new), `src/keys/actions.test.ts`, `src/keys/useShortcuts.test.tsx`

**Interfaces:**
- Produces (`src/keys/platform.ts`):
  - `export type Platform = "mac" | "other"`
  - `export function platform(): Platform`: `"other"` when `navigator.userAgent` contains `Windows` or `Linux`; otherwise `"mac"` (jsdom's empty user agent therefore stays `"mac"`).
  - `export function setPlatformForTest(p: Platform | null): void`
  - `export function modPressed(e: KeyboardEvent): boolean`: `e.metaKey` on mac, `e.ctrlKey` on other.
- `matches(e, key)`: `mod` means `modPressed`; on `other` the Meta key must be up. `ctrl` as an explicit modifier keeps its meaning on mac only.
- `formatKey(key)`: mac unchanged (`⌘⇧F`); other: `mod`→`Ctrl`, `shift`→`Shift`, `alt`→`Alt`, `escape`→`Esc`, `enter`→`Enter`, parts joined with `+` (`Ctrl+Shift+F`, `Ctrl+/`).
- `useShortcuts`: the "prevent the default for a bound mod key" line uses `modPressed(e)` instead of `e.metaKey`.

- [ ] **Step 1: Write the failing tests:**
  - `platform.test.ts`: user agent `Mozilla/5.0 (Windows NT 10.0; Win64; x64)` → `"other"`; `(Macintosh; Intel Mac OS X 10_15_7)` → `"mac"`; empty → `"mac"`; `setPlatformForTest` overrides and `null` restores.
  - `actions.test.ts`: on `other`, `matches` is true for `{ctrlKey: true, key: "f"}` with `mod+f` and false for `{metaKey: true, key: "f"}`; `formatKey("mod+shift+f")` is `"Ctrl+Shift+F"`, `formatKey("mod+enter")` is `"Ctrl+Enter"`; on `mac` the existing expectations stay.
  - `useShortcuts.test.tsx`: on `other`, Ctrl+W with a running-op tab asks the same confirm as ⌘W does on mac; Ctrl+B inside a text field does not fire (git-op keys stay suppressed while typing); Ctrl+F still fires while typing (`whileTyping`).
- [ ] **Step 2: Run** `pnpm test src/keys` . Expected: FAIL.
- [ ] **Step 3: Implement** as specified; update the comments that say "Gitlane is macOS-only" in `actions.ts` and `useShortcuts.ts`; the help overlay shows `formatKey` output so it follows the platform automatically; replace any hard-coded `⌘` in UI text with `formatKey`.
- [ ] **Step 4: Verify** `pnpm test && pnpm build` and the Rust gate (unchanged).
- [ ] **Step 5: Commit** `feat(ui): Ctrl shortcuts on Windows`

### Task 6: Installer, bundle and docs for Windows

**Files:**
- Create: `scripts/install.ps1`
- Modify: `src-tauri/tauri.conf.json` (`bundle.windows.nsis.installMode`: `"currentUser"`), `README.md`, `docs/measurements.md` (a "Windows native" owner checklist section)

**Interfaces:**
- `scripts/install.ps1 [-CheckOnly]`: Windows x64 only (`$env:PROCESSOR_ARCHITECTURE -eq 'AMD64'`, else a clear error). Checks `git`, `cargo`, `node`, `pnpm` (enables it through `corepack` as `install.sh` does, `pnpm@9.15.9`) and the MSVC linker (`link.exe` found through `vswhere` or on PATH, else a message to install "Visual Studio Build Tools with the C++ workload"). `-CheckOnly` stops after the checks (exit 0 if everything is present). Without it: `pnpm install --frozen-lockfile`, `pnpm tauri build --bundles nsis`, then runs the newest `target\release\bundle\nsis\*-setup.exe`. It does not change the user's PATH or profile.

- [ ] **Step 1: Write** `install.ps1` as above, with `$ErrorActionPreference = 'Stop'`.
- [ ] **Step 2: Add** the `nsis` install mode to `tauri.conf.json`; confirm the JSON is valid and `pnpm build` still passes.
- [ ] **Step 3: Docs.** README: requirements for Windows (Git for Windows, Rust via rustup, Node 22, pnpm, Visual Studio Build Tools), the install command `scripts\install.ps1`, SmartScreen first-run note (built locally, not signed), uninstall via Windows Settings. Checklist in `docs/measurements.md`: window renders, Ctrl shortcuts (Ctrl+W closes the tab, not the window), fetch/pull/push with the user's credentials, cancel a push, rebase editor with a username containing a space, open in editor, reveal in Explorer, installer run once.
- [ ] **Step 4: Verify** on the Mac: `pwsh -NoProfile -Command "[scriptblock]::Create((Get-Content -Raw scripts/install.ps1)) | Out-Null"` if `pwsh` exists (else say it could not be parsed here; CI runs `-CheckOnly` in Task 7), `pnpm build`.
- [ ] **Step 5: Commit** `feat: Windows installer script, NSIS bundle mode and docs`

### Task 7: Windows CI and the Tauri shell compile

**Files:**
- Create: `.github/workflows/windows.yml`
- Modify: `src-tauri/src/*.rs` only where `cargo check -p gitlane --target x86_64-pc-windows-gnu` shows Unix-only code

**Interfaces:**
- Workflow `windows`: triggers `workflow_dispatch`, `pull_request`, and `push` on branches `windows-*`. One job on `windows-latest`: `actions/checkout@v4`, `pnpm/action-setup@v4` (version `9.15.9`), `actions/setup-node@v4` (node `22`, pnpm cache), stable Rust (preinstalled), then in order: `pwsh scripts/install.ps1 -CheckOnly`, `pnpm install --frozen-lockfile`, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `pnpm test`, `pnpm build`, `pnpm tauri build --bundles nsis`, upload `target/release/bundle/nsis/*-setup.exe` as an artifact.

- [ ] **Step 1: Run** `cargo check -p gitlane --target x86_64-pc-windows-gnu` on the Mac; fix any Unix-only code in `src-tauri/src` (known: a Unix-only test in `commands.rs`, handled by Task 4). Expected: clean.
- [ ] **Step 2: Write** the workflow as specified; validate YAML syntax locally (`python3 -c "import yaml,sys; yaml.safe_load(open('.github/workflows/windows.yml'))"`).
- [ ] **Step 3: Verify** the full Mac gate.
- [ ] **Step 4: Commit** `ci: Windows build and test workflow`
- [ ] **Step 5: STOP and ask the user** to approve pushing the `windows-native` branch to origin (it starts the workflow). Do not push without a yes.

### Task 8: Make CI green on Windows

**Files:** whatever the Windows run shows; no new design.

- [ ] **Step 1:** After the user approves, push the branch and read the run (`gh run watch`, `gh run view --log-failed`).
- [ ] **Step 2:** For each failure, write a failing test or confirm the failing one, fix, rerun the Mac gate, commit, push. Group fixes into at most 5 rounds; after that, stop and report what remains and what was ruled out.
- [ ] **Step 3:** When the Windows job is green, record in `docs/measurements.md` how many tests are `cfg(unix)`-only (the Windows coverage gap) and the Windows CI run link; update the README status line to "macOS (Apple Silicon and Intel) and Windows".
- [ ] **Step 4:** Whole-branch review, one fix wave, scoped re-review, full gate on the Mac and on the Windows job, then merge to `main` locally. Pushing `main` needs the user's yes.
