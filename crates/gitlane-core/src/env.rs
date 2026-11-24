//! Capture of the user's login-shell environment.
//!
//! An app launched from Finder does not inherit the shell's `PATH` or
//! `SSH_AUTH_SOCK`, so we ask the login shell for its environment once.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

pub type Env = BTreeMap<String, String>;

const START: &[u8] = b"__GITLANE_ENV_START__";
const END: &[u8] = b"__GITLANE_ENV_END__";
const FALLBACK_PATH_PREFIX: &str = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin";

#[derive(Debug, thiserror::Error)]
pub enum EnvError {
    #[error("login shell timed out")]
    Timeout,
    #[error("failed to run login shell: {0}")]
    Io(#[from] std::io::Error),
    #[error("environment markers not found in login shell output")]
    MarkersNotFound,
}

/// Run `<shell> -l -i -c '<print env between markers>'` and parse the result.
/// The child is killed if it does not finish within `timeout`.
pub fn capture_login_shell_env(shell: &Path, timeout: Duration) -> Result<Env, EnvError> {
    let script = "printf \"__GITLANE_ENV_START__\"; /usr/bin/env -0; printf \"__GITLANE_ENV_END__\"";
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let res = stdout.read_to_end(&mut buf).map(|_| buf);
        let _ = tx.send(res);
    });

    // Not joined on timeout: a grandchild may keep the pipe open after the kill.
    let received = rx.recv_timeout(timeout);
    // Ensure the shell is gone and reaped in every case.
    let _ = child.kill();
    let _ = child.wait();

    match received {
        Ok(Ok(bytes)) => parse_env_output(&bytes).ok_or(EnvError::MarkersNotFound),
        Ok(Err(e)) => Err(EnvError::Io(e)),
        Err(RecvTimeoutError::Timeout) => Err(EnvError::Timeout),
        Err(RecvTimeoutError::Disconnected) => Err(EnvError::MarkersNotFound),
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_env_output(bytes: &[u8]) -> Option<Env> {
    let from = find(bytes, START)? + START.len();
    let rest = &bytes[from..];
    let body = &rest[..find(rest, END)?];
    let mut env = Env::new();
    for entry in body.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        if let Some((k, v)) = entry.split_once('=') {
            if !k.is_empty() {
                env.insert(k.to_string(), v.to_string());
            }
        }
    }
    Some(env)
}

/// The process environment with `PATH` prefixed by the standard locations.
fn fallback_env(current: impl Iterator<Item = (String, String)>) -> Env {
    let mut env: Env = current.collect();
    let path = match env.get("PATH") {
        Some(p) if !p.is_empty() => format!("{FALLBACK_PATH_PREFIX}:{p}"),
        _ => FALLBACK_PATH_PREFIX.to_string(),
    };
    env.insert("PATH".to_string(), path);
    env
}

fn shell_or_default(shell: Option<String>) -> String {
    match shell {
        Some(s) if !s.is_empty() => s,
        _ => "/bin/zsh".to_string(),
    }
}

/// Environment used for every `git` call: the login shell's, or a fallback.
pub fn launch_env() -> Env {
    let shell = shell_or_default(std::env::var("SHELL").ok());
    match capture_login_shell_env(Path::new(&shell), Duration::from_secs(5)) {
        Ok(env) => env,
        Err(e) => {
            eprintln!("gitlane: login shell env capture failed ({e}); using fallback env");
            fallback_env(std::env::vars())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    fn fake_shell(dir: &Path, body: &str) -> std::path::PathBuf {
        let p = dir.join("fakesh");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn capture_reads_env_from_shell() {
        let d = tempfile::tempdir().unwrap();
        let sh = fake_shell(
            d.path(),
            r#"printf '__GITLANE_ENV_START__FOO=bar\0PATH=/x\0__GITLANE_ENV_END__'"#,
        );
        let env = capture_login_shell_env(&sh, Duration::from_secs(5)).unwrap();
        assert_eq!(env.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(env.get("PATH").map(String::as_str), Some("/x"));
        assert_eq!(env.len(), 2);
    }

    #[test]
    fn capture_ignores_shell_noise() {
        let d = tempfile::tempdir().unwrap();
        let sh = fake_shell(
            d.path(),
            r#"printf 'Welcome!\n__GITLANE_ENV_START__FOO=bar\0PATH=/x\0__GITLANE_ENV_END__bye\n'"#,
        );
        let env = capture_login_shell_env(&sh, Duration::from_secs(5)).unwrap();
        assert_eq!(env.len(), 2);
        assert_eq!(env["FOO"], "bar");
        assert_eq!(env["PATH"], "/x");
    }

    #[test]
    fn capture_times_out_and_falls_back() {
        let d = tempfile::tempdir().unwrap();
        let sh = fake_shell(d.path(), "sleep 30");
        let t = Instant::now();
        let r = capture_login_shell_env(&sh, Duration::from_millis(200));
        assert!(matches!(r, Err(EnvError::Timeout)), "{r:?}");
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn capture_errors_without_markers() {
        let d = tempfile::tempdir().unwrap();
        let sh = fake_shell(d.path(), "echo hi");
        let r = capture_login_shell_env(&sh, Duration::from_secs(5));
        assert!(matches!(r, Err(EnvError::MarkersNotFound)), "{r:?}");
    }

    #[test]
    fn fallback_prefixes_path() {
        let env = fallback_env(vec![("PATH".into(), "/a".into()), ("X".into(), "1".into())].into_iter());
        assert_eq!(env["PATH"], format!("{FALLBACK_PATH_PREFIX}:/a"));
        assert_eq!(env["X"], "1");
        let env = fallback_env(std::iter::empty());
        assert_eq!(env["PATH"], FALLBACK_PATH_PREFIX);
    }

    #[test]
    fn shell_default() {
        assert_eq!(shell_or_default(None), "/bin/zsh");
        assert_eq!(shell_or_default(Some(String::new())), "/bin/zsh");
        assert_eq!(shell_or_default(Some("/bin/bash".into())), "/bin/bash");
    }
}
