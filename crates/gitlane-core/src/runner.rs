//! The single place Gitlane runs `git` through.

use crate::env::Env;
use crate::git_bin::GitBinary;
use crate::ops::RestorePoint;
use crate::sys::{self, ProcessGroup, Stop};
use serde::ser::SerializeStruct;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutput {
    pub stdout: Vec<u8>,
    /// Lossy UTF-8.
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamLine {
    Stdout(String),
    Stderr(String),
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("failed to run git: {0}")]
    Spawn(String),
    #[error("{stderr}")]
    Failed {
        code: Option<i32>,
        stderr: String,
        args: Vec<String>,
    },
    #[error("git timed out")]
    Timeout,
    #[error("Cancelled")]
    Cancelled,
    /// Cancelled after the op had already moved HEAD (e.g. in a `post-commit` hook):
    /// `restore` undoes that move.
    #[error("Cancelled")]
    CancelledAfterMove { restore: RestorePoint },
}

impl GitError {
    fn kind(&self) -> &'static str {
        match self {
            GitError::Spawn(_) => "spawn",
            GitError::Failed { .. } => "failed",
            GitError::Timeout => "timeout",
            GitError::Cancelled | GitError::CancelledAfterMove { .. } => "cancelled",
        }
    }
}

impl serde::Serialize for GitError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("GitError", 2)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

#[derive(Debug, Default)]
struct CancelState {
    cancelled: bool,
    group: Option<ProcessGroup>,
}

/// Shared handle; `cancel()` marks it and terminates the running child's process group
/// (its Job Object on Windows).
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<Mutex<CancelState>>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        let mut st = self.0.lock().unwrap();
        st.cancelled = true;
        if let Some(group) = &st.group {
            group.stop(Stop::Graceful);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }

    /// Record the running child's group; if cancel already raced in, kill it now.
    fn set_group(&self, group: ProcessGroup) {
        let mut st = self.0.lock().unwrap();
        if st.cancelled {
            group.stop(Stop::Graceful);
        }
        st.group = Some(group);
    }

    fn clear_group(&self) {
        self.0.lock().unwrap().group = None;
    }
}

/// After a cancel: how often the child's group is signalled again...
const CANCEL_TICK: std::time::Duration = std::time::Duration::from_millis(100);
/// ...and how long it gets to exit on SIGTERM before SIGKILL.
const CANCEL_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
/// ...and how long after SIGKILL the pipes are still waited on (see `run_with`).
const KILL_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Default)]
pub struct RunOptions<'a> {
    pub stdin: Option<&'a [u8]>,
    /// Applied after the defaults (may override them).
    pub env: &'a [(&'a str, &'a str)],
    /// Exit codes besides 0 that count as success.
    pub ok_codes: &'a [i32],
    pub cancel: Option<&'a CancelToken>,
}

#[derive(Debug, Clone)]
pub struct GitRunner {
    git: GitBinary,
    env: Env,
    editor_helper: Option<PathBuf>,
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

impl GitRunner {
    pub fn new(git: GitBinary, env: Env) -> Self {
        GitRunner { git, env, editor_helper: None }
    }

    /// The executable run in editor-helper mode for `GIT_SEQUENCE_EDITOR` / `GIT_EDITOR`.
    pub fn with_editor_helper(mut self, path: Option<PathBuf>) -> Self {
        self.editor_helper = path;
        self
    }

    pub fn editor_helper(&self) -> Option<&Path> {
        self.editor_helper.as_deref()
    }

    /// The captured login-shell environment every `git` call (and spawned editor) uses.
    pub fn env(&self) -> &Env {
        &self.env
    }

    pub fn git(&self) -> &GitBinary {
        &self.git
    }

    fn command(&self, cwd: &Path, args: &[&str], access: Access) -> Command {
        let mut cmd = Command::new(&self.git.path);
        if access == Access::Read {
            cmd.arg("--no-optional-locks");
        }
        cmd.args(["-c", "color.ui=false", "-c", "core.quotepath=false"]);
        cmd.args(args);
        cmd.current_dir(cwd);
        cmd.env_clear();
        cmd.envs(&self.env);
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("LC_ALL", "en_US.UTF-8");
        cmd.env("SSH_ASKPASS_REQUIRE", "never");
        if access == Access::Read {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd
    }

    fn failed(args: &[&str], code: Option<i32>, stderr: String) -> GitError {
        GitError::Failed {
            code,
            stderr,
            args: args.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn run(&self, cwd: &Path, args: &[&str], access: Access) -> Result<GitOutput, GitError> {
        self.run_with(cwd, args, access, &RunOptions::default(), None)
    }

    /// Like `run`, but delivers output line by line on the calling thread.
    /// Stdout order is preserved; interleaving with stderr is best-effort.
    pub fn run_streaming(
        &self,
        cwd: &Path,
        args: &[&str],
        access: Access,
        on_line: &mut dyn FnMut(StreamLine),
    ) -> Result<(), GitError> {
        self.run_with(cwd, args, access, &RunOptions::default(), Some(on_line)).map(|_| ())
    }

    /// The general runner: optional stdin, extra env, extra success codes, cancel, and
    /// line streaming. Stdout is always captured; lines (split on `\n` and `\r`) are
    /// also delivered to `on_line` when given.
    pub fn run_with(
        &self,
        cwd: &Path,
        args: &[&str],
        access: Access,
        opts: &RunOptions,
        mut on_line: Option<&mut dyn FnMut(StreamLine)>,
    ) -> Result<GitOutput, GitError> {
        if opts.cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(GitError::Cancelled);
        }
        let mut cmd = self.command(cwd, args, access);
        if access == Access::Write {
            cmd.env("GIT_EDITOR", "true");
            cmd.env("GIT_MERGE_AUTOEDIT", "no");
        }
        for (k, v) in opts.env {
            cmd.env(k, v);
        }
        cmd.stdin(if opts.stdin.is_some() { Stdio::piped() } else { Stdio::null() });
        // Unix: new session and process group, so there is no controlling terminal (nothing
        // can prompt on /dev/tty) and killpg reaches hooks and ssh children; pid == pgid.
        // Windows: new process group without a console window, plus a Job Object (below).
        sys::isolate(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| GitError::Spawn(e.to_string()))?;
        let group = match ProcessGroup::adopt(&child) {
            Ok(g) => g,
            Err(e) => {
                // Never run without a way to stop the whole tree.
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError::Spawn(format!("could not set up process control: {e}")));
            }
        };
        if let Some(c) = opts.cancel {
            c.set_group(group.clone());
        }

        let stdin_thread = child.stdin.take().map(|mut stdin| {
            let data = opts.stdin.unwrap_or_default().to_vec();
            thread::spawn(move || {
                // A child that exits early closes the pipe; that is not our error.
                let _ = stdin.write_all(&data);
            })
        });
        let out = child.stdout.take().expect("piped stdout");
        let err = child.stderr.take().expect("piped stderr");
        let (tx, rx) = mpsc::channel::<StreamLine>();
        let emit = on_line.is_some();
        let h_out = pump(out, tx.clone(), StreamLine::Stdout, emit);
        let h_err = pump(err, tx, StreamLine::Stderr, emit);

        // Until both pipes close. After a cancel, the group is signalled again every tick: a
        // process forked while the first SIGTERM was delivered never got it (pending signals
        // are not inherited) and would hold the pipes open. A group still there after
        // `CANCEL_GRACE` gets SIGKILL. The leader is not reaped before `wait` below, so `pgid`
        // cannot name another group meanwhile. (Windows has no grace period: the first stop
        // already terminates the whole job.)
        //
        // A descendant that left the group (its own `setsid`, e.g. an ssh ControlPersist
        // master) can hold the pipes open forever. `KILL_GRACE` after SIGKILL the pipes are
        // abandoned: the pump threads are detached (they end when that process closes them),
        // the killed leader is reaped, and the run is `Cancelled`.
        let mut cancelled_at: Option<std::time::Instant> = None;
        let mut abandoned = false;
        loop {
            match rx.recv_timeout(CANCEL_TICK) {
                Ok(line) => {
                    if let Some(f) = on_line.as_mut() {
                        f(line);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if opts.cancel.is_some_and(|c| c.is_cancelled()) {
                let since = cancelled_at.get_or_insert_with(std::time::Instant::now).elapsed();
                group.stop(if since >= CANCEL_GRACE { Stop::Force } else { Stop::Graceful });
                if since >= CANCEL_GRACE + KILL_GRACE {
                    abandoned = true;
                    break;
                }
            }
        }
        if abandoned {
            // The leader got SIGKILL above, so this returns promptly.
            let _ = child.wait();
            if let Some(c) = opts.cancel {
                c.clear_group();
            }
            return Err(GitError::Cancelled);
        }
        let stdout = h_out.join().unwrap_or_default();
        let stderr = lossy(&h_err.join().unwrap_or_default());
        if let Some(t) = stdin_thread {
            let _ = t.join();
        }
        let status = child.wait().map_err(|e| GitError::Spawn(e.to_string()));
        let cancelled = opts.cancel.is_some_and(|c| {
            let was = c.is_cancelled();
            c.clear_group();
            was
        });
        let status = status?;
        let ok = status.success() || status.code().is_some_and(|c| opts.ok_codes.contains(&c));
        if ok {
            Ok(GitOutput { stdout, stderr })
        } else if cancelled {
            Err(GitError::Cancelled)
        } else {
            Err(Self::failed(args, status.code(), stderr))
        }
    }
}

/// Reads `r` to the end, returning the raw bytes; when `emit`, also sends each
/// `\n`/`\r`-separated non-empty piece as a line.
fn pump<R: Read + Send + 'static>(
    mut r: R,
    tx: mpsc::Sender<StreamLine>,
    wrap: fn(String) -> StreamLine,
    emit: bool,
) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut all = Vec::new();
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let n = match r.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            all.extend_from_slice(&chunk[..n]);
            if !emit {
                continue;
            }
            for &b in &chunk[..n] {
                if b == b'\n' || b == b'\r' {
                    if !pending.is_empty() {
                        let _ = tx.send(wrap(lossy(&pending)));
                        pending.clear();
                    }
                } else {
                    pending.push(b);
                }
            }
        }
        if emit && !pending.is_empty() {
            let _ = tx.send(wrap(lossy(&pending)));
        }
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::{find_git, GitBinary};
    use crate::testutil::TestRepo;

    fn process_env() -> Env {
        std::env::vars().collect()
    }

    fn real_runner() -> GitRunner {
        let env = process_env();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    /// Returns (tempdir guard, runner using a stub "git" script with `body`).
    #[cfg(unix)]
    fn stub_runner(body: &str, env: Env) -> (tempfile::TempDir, GitRunner) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("git");
        std::fs::write(&path, format!("#!/bin/sh\n[ \"$1\" = __warm ] && exit 0\n{body}\n")).unwrap();
        crate::testutil::make_executable(&path);
        // Absorb macOS's slow first-exec scan of fresh executables.
        assert!(std::process::Command::new(&path).arg("__warm").status().unwrap().success());
        let git = GitBinary { path, version: (2, 51, 0) };
        (dir, GitRunner::new(git, env))
    }

    #[test]
    fn run_returns_stdout() {
        let repo = TestRepo::new();
        let out = real_runner()
            .run(repo.path(), &["rev-parse", "--is-inside-work-tree"], Access::Read)
            .unwrap();
        assert_eq!(out.stdout, b"true\n");
    }

    #[test]
    fn failure_returns_stderr_verbatim() {
        let repo = TestRepo::new();
        let err = real_runner()
            .run(repo.path(), &["rev-parse", "does-not-exist"], Access::Read)
            .unwrap_err();
        match err {
            GitError::Failed { stderr, code, .. } => {
                assert!(stderr.contains("does-not-exist"), "{stderr}");
                assert_eq!(code, Some(128));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn error_display_and_serialize() {
        let e = GitError::Failed { code: Some(1), stderr: "boom\n".into(), args: vec![] };
        assert_eq!(e.to_string(), "boom\n");
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "failed");
        assert_eq!(v["message"], "boom\n");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn sets_safety_env() {
        let (dir, r) = stub_runner("env\nfor a in \"$@\"; do echo \"ARG:$a\"; done", Env::new());
        let read = r.run(dir.path(), &["status"], Access::Read).unwrap();
        let s = String::from_utf8(read.stdout).unwrap();
        for want in [
            "GIT_TERMINAL_PROMPT=0",
            "LC_ALL=en_US.UTF-8",
            "SSH_ASKPASS_REQUIRE=never",
            "ARG:color.ui=false",
            "ARG:core.quotepath=false",
            "GIT_OPTIONAL_LOCKS=0",
            "ARG:--no-optional-locks",
            "ARG:status",
        ] {
            assert!(s.contains(want), "missing {want} in {s}");
        }
        let write = r.run(dir.path(), &["status"], Access::Write).unwrap();
        let s = String::from_utf8(write.stdout).unwrap();
        assert!(s.contains("GIT_TERMINAL_PROMPT=0"));
        assert!(!s.contains("GIT_OPTIONAL_LOCKS"), "{s}");
        assert!(!s.contains("--no-optional-locks"), "{s}");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn uses_supplied_env_not_process_env() {
        std::env::set_var("GITLANE_PROCESS_ONLY", "1");
        let mut env = Env::new();
        env.insert("GITLANE_PROBE".into(), "1".into());
        let (dir, r) = stub_runner("env", env);
        let out = r.run(dir.path(), &[], Access::Write).unwrap();
        let s = String::from_utf8(out.stdout).unwrap();
        assert!(s.contains("GITLANE_PROBE=1"));
        assert!(!s.contains("GITLANE_PROCESS_ONLY"));
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn streaming_delivers_lines_in_order() {
        let (dir, r) = stub_runner("echo a\necho b\necho e >&2", Env::new());
        let mut got = Vec::new();
        r.run_streaming(dir.path(), &[], Access::Write, &mut |l| got.push(l)).unwrap();
        let out: Vec<_> = got
            .iter()
            .filter_map(|l| match l {
                StreamLine::Stdout(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(out, ["a", "b"]);
        assert!(got.contains(&StreamLine::Stderr("e".into())));
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn streaming_reports_failure() {
        let (dir, r) = stub_runner("echo nope >&2\nexit 3", Env::new());
        let err = r.run_streaming(dir.path(), &[], Access::Write, &mut |_| {}).unwrap_err();
        match err {
            GitError::Failed { code, stderr, .. } => {
                assert_eq!(code, Some(3));
                assert!(stderr.contains("nope"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn non_utf8_output_does_not_panic() {
        let (dir, r) = stub_runner("printf '\\377\\n'\nprintf '\\377\\n' >&2", Env::new());
        let out = r.run(dir.path(), &[], Access::Write).unwrap();
        assert!(out.stdout.contains(&0xFF));
        assert!(out.stderr.contains('\u{FFFD}'));
        let mut n = 0;
        r.run_streaming(dir.path(), &[], Access::Write, &mut |_| n += 1).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn spawn_failure_is_reported() {
        let git = GitBinary { path: "/nonexistent/git".into(), version: (2, 51, 0) };
        let r = GitRunner::new(git, Env::new());
        let err = r.run(Path::new("/"), &[], Access::Read).unwrap_err();
        assert!(matches!(err, GitError::Spawn(_)));
    }

    #[cfg(unix)]
    fn run_opts<'a>() -> RunOptions<'a> {
        RunOptions::default()
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn stdin_is_delivered() {
        let (dir, r) = stub_runner("cat", Env::new());
        let input: Vec<u8> = (0..2 * 1024 * 1024).map(|i| b'a' + (i % 26) as u8).collect();
        let opts = RunOptions { stdin: Some(&input), ..run_opts() };
        let out = r.run_with(dir.path(), &[], Access::Write, &opts, None).unwrap();
        assert_eq!(out.stdout, input);
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn write_access_sets_editor_env() {
        let (dir, r) = stub_runner("env", Env::new());
        let s = String::from_utf8(
            r.run_with(dir.path(), &[], Access::Write, &run_opts(), None).unwrap().stdout,
        )
        .unwrap();
        assert!(s.contains("GIT_EDITOR=true"), "{s}");
        assert!(s.contains("GIT_MERGE_AUTOEDIT=no"), "{s}");
        let s = String::from_utf8(
            r.run_with(dir.path(), &[], Access::Read, &run_opts(), None).unwrap().stdout,
        )
        .unwrap();
        assert!(!s.contains("GIT_EDITOR"), "{s}");
        assert!(!s.contains("GIT_MERGE_AUTOEDIT"), "{s}");
        let env = [("GIT_EDITOR", "vi")];
        let opts = RunOptions { env: &env, ..run_opts() };
        let s = String::from_utf8(
            r.run_with(dir.path(), &[], Access::Write, &opts, None).unwrap().stdout,
        )
        .unwrap();
        assert!(s.contains("GIT_EDITOR=vi"), "{s}");
        assert!(!s.contains("GIT_EDITOR=true"), "{s}");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn ok_codes_accept_exit_1() {
        let (dir, r) = stub_runner("echo x\nexit 1", Env::new());
        assert!(r.run_with(dir.path(), &[], Access::Read, &run_opts(), None).is_err());
        let opts = RunOptions { ok_codes: &[1], ..run_opts() };
        let out = r.run_with(dir.path(), &[], Access::Read, &opts, None).unwrap();
        assert_eq!(out.stdout, b"x\n");
    }

    #[cfg(unix)]
    fn pid_alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn cancel_kills_process_group() {
        let tmp = tempfile::tempdir().unwrap();
        let pidfile = tmp.path().join("pid");
        let (dir, r) = stub_runner(
            &format!("sleep 30 &\necho $! > '{}'\nwait", pidfile.display()),
            Env::new(),
        );
        let token = CancelToken::new();
        let t2 = token.clone();
        let canceller = thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(200));
            t2.cancel();
        });
        let start = std::time::Instant::now();
        let opts = RunOptions { cancel: Some(&token), ..run_opts() };
        let res = r.run_with(dir.path(), &[], Access::Write, &opts, None);
        canceller.join().unwrap();
        assert!(matches!(res, Err(GitError::Cancelled)), "{res:?}");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        let pid = std::fs::read_to_string(&pidfile).unwrap().trim().to_string();
        let mut dead = false;
        for _ in 0..20 {
            if !pid_alive(&pid) {
                dead = true;
                break;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
        if !dead {
            let _ = std::process::Command::new("kill").args(["-9", &pid]).status();
        }
        assert!(dead, "background child {pid} survived cancel");
    }

    /// Runs `body` as git, cancels once it printed `started`; returns how long run_with took.
    #[cfg(unix)]
    fn cancel_after_start(body: &str) -> (Result<GitOutput, GitError>, std::time::Duration) {
        let (dir, r) = stub_runner(body, Env::new());
        let token = CancelToken::new();
        let t2 = token.clone();
        let start = std::time::Instant::now();
        let opts = RunOptions { cancel: Some(&token), ..run_opts() };
        let mut cancelled = false;
        let res = r.run_with(
            dir.path(),
            &[],
            Access::Write,
            &opts,
            Some(&mut |l| {
                if l == StreamLine::Stdout("started".into()) && !cancelled {
                    cancelled = true;
                    t2.cancel();
                }
            }),
        );
        (res, start.elapsed())
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn cancel_reaches_a_child_forked_after_the_signal() {
        // A process forked while SIGTERM is delivered does not get it (pending signals are not
        // inherited); here the shell forks one in its TERM trap, deterministically.
        let (res, took) = cancel_after_start("trap 'sleep 30 & exit 1' TERM\necho started\nwhile :; do sleep 0.05; done");
        assert!(matches!(res, Err(GitError::Cancelled)), "{res:?}");
        assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn cancel_kills_a_group_that_ignores_sigterm() {
        let (res, took) = cancel_after_start("trap '' TERM\necho started\nsleep 30");
        assert!(matches!(res, Err(GitError::Cancelled)), "{res:?}");
        assert!(took < std::time::Duration::from_secs(10), "took {took:?}");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn cancel_returns_when_an_escaped_descendant_holds_the_pipes() {
        // A descendant in its own session (like an ssh ControlPersist master) is out of the
        // group's reach and keeps stdout/stderr open; cancel must still return.
        let tmp = tempfile::tempdir().unwrap();
        let pidfile = tmp.path().join("pid");
        // The pid is written only once setsid is done, so the cancel cannot reach it.
        let p = pidfile.display();
        let (res, took) = cancel_after_start(&format!(
            "perl -MPOSIX -e 'POSIX::setsid() > 0 or die; open F, \">\", shift; print F $$; close F; exec @ARGV' '{p}' sleep 30 &\n\
             while [ ! -s '{p}' ]; do sleep 0.01; done\necho started\nsleep 30"
        ));
        let escaped = std::fs::read_to_string(&pidfile).unwrap().trim().to_string();
        let _ = std::process::Command::new("kill").args(["-9", &escaped]).status();
        assert!(matches!(res, Err(GitError::Cancelled)), "{res:?}");
        assert!(took < CANCEL_GRACE + std::time::Duration::from_secs(2), "took {took:?}");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn cancel_before_start_does_not_spawn() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("marker");
        let (dir, r) = stub_runner(&format!("touch '{}'", marker.display()), Env::new());
        let token = CancelToken::new();
        token.cancel();
        assert!(token.is_cancelled());
        let opts = RunOptions { cancel: Some(&token), ..run_opts() };
        let res = r.run_with(dir.path(), &[], Access::Write, &opts, None);
        assert!(matches!(res, Err(GitError::Cancelled)));
        assert!(!marker.exists());
    }

    #[test]
    fn cancelled_error_display_and_kind() {
        let v = serde_json::to_value(GitError::Cancelled).unwrap();
        assert_eq!(v["kind"], "cancelled");
        assert_eq!(v["message"], "Cancelled");
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn child_has_no_controlling_terminal() {
        // /dev/tty fails whenever the test run is headless, so also require the
        // child to lead its own process group (pid == pgid), which only setsid gives.
        let (dir, r) = stub_runner(
            "(exec 3</dev/tty) 2>/dev/null && echo tty || echo none\nset -- $(ps -o pid=,pgid= -p $$)\n[ \"$1\" = \"$2\" ] && echo leader || echo follower",
            Env::new(),
        );
        for access in [Access::Read, Access::Write] {
            let out = r.run_with(dir.path(), &[], access, &run_opts(), None).unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), "none\nleader\n");
        }
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn streaming_splits_carriage_returns() {
        let (dir, r) = stub_runner("printf 'a\\rb\\n'", Env::new());
        let mut got = Vec::new();
        let mut cb = |l| got.push(l);
        let out = r.run_with(dir.path(), &[], Access::Write, &run_opts(), Some(&mut cb)).unwrap();
        assert_eq!(got, [StreamLine::Stdout("a".into()), StreamLine::Stdout("b".into())]);
        assert_eq!(out.stdout, b"a\rb\n");
    }
}
