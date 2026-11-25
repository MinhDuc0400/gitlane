//! The single place Gitlane runs `git` through.

use crate::env::Env;
use crate::git_bin::GitBinary;
use serde::ser::SerializeStruct;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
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
}

impl GitError {
    fn kind(&self) -> &'static str {
        match self {
            GitError::Spawn(_) => "spawn",
            GitError::Failed { .. } => "failed",
            GitError::Timeout => "timeout",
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

#[derive(Debug, Clone)]
pub struct GitRunner {
    git: GitBinary,
    env: Env,
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Lossy line without its trailing `\n` / `\r\n`.
fn line_string(mut b: Vec<u8>) -> String {
    if b.last() == Some(&b'\n') {
        b.pop();
        if b.last() == Some(&b'\r') {
            b.pop();
        }
    }
    lossy(&b)
}

impl GitRunner {
    pub fn new(git: GitBinary, env: Env) -> Self {
        GitRunner { git, env }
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
        let mut child = self
            .command(cwd, args, access)
            .spawn()
            .map_err(|e| GitError::Spawn(e.to_string()))?;
        let mut out = child.stdout.take().expect("piped stdout");
        let mut err = child.stderr.take().expect("piped stderr");
        let t_out = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            buf
        });
        let t_err = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.read_to_end(&mut buf);
            buf
        });
        let status = child.wait().map_err(|e| GitError::Spawn(e.to_string()))?;
        let stdout = t_out.join().unwrap_or_default();
        let stderr = lossy(&t_err.join().unwrap_or_default());
        if status.success() {
            Ok(GitOutput { stdout, stderr })
        } else {
            Err(Self::failed(args, status.code(), stderr))
        }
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
        let mut child = self
            .command(cwd, args, access)
            .spawn()
            .map_err(|e| GitError::Spawn(e.to_string()))?;
        let out = child.stdout.take().expect("piped stdout");
        let err = child.stderr.take().expect("piped stderr");
        let (tx, rx) = mpsc::channel::<StreamLine>();

        fn pump<R: Read + Send + 'static>(
            r: R,
            tx: mpsc::Sender<StreamLine>,
            wrap: fn(String) -> StreamLine,
        ) -> thread::JoinHandle<()> {
            thread::spawn(move || {
                let mut r = BufReader::new(r);
                loop {
                    let mut buf = Vec::new();
                    match r.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if tx.send(wrap(line_string(buf))).is_err() {
                                break;
                            }
                        }
                    }
                }
            })
        }
        let h1 = pump(out, tx.clone(), StreamLine::Stdout);
        let h2 = pump(err, tx, StreamLine::Stderr);

        let mut stderr_text = String::new();
        for line in rx {
            if let StreamLine::Stderr(s) = &line {
                stderr_text.push_str(s);
                stderr_text.push('\n');
            }
            on_line(line);
        }
        let _ = h1.join();
        let _ = h2.join();
        let status = child.wait().map_err(|e| GitError::Spawn(e.to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(Self::failed(args, status.code(), stderr_text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::{find_git, GitBinary};
    use crate::testutil::TestRepo;
    use std::os::unix::fs::PermissionsExt;

    fn process_env() -> Env {
        std::env::vars().collect()
    }

    fn real_runner() -> GitRunner {
        let env = process_env();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    /// Returns (tempdir guard, runner using a stub "git" script with `body`).
    fn stub_runner(body: &str, env: Env) -> (tempfile::TempDir, GitRunner) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("git");
        std::fs::write(&path, format!("#!/bin/sh\n[ \"$1\" = __warm ] && exit 0\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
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
}
