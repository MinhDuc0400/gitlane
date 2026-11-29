//! Capture of the user's login-shell environment.
//!
//! An app launched from Finder does not inherit the shell's `PATH` or
//! `SSH_AUTH_SOCK`, so we ask the login shell for its environment once.

use std::collections::BTreeMap;
#[cfg(unix)]
use std::io::Read;
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::sync::mpsc::{self, RecvTimeoutError};
#[cfg(unix)]
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::time::{Duration, Instant};

pub type Env = BTreeMap<String, String>;

/// Fold a key equal to `PATH` ignoring ASCII case (Windows spells it `Path`)
/// into exactly `PATH`. If several spellings exist, the exact `PATH` wins.
pub fn normalize_env_keys(env: Env) -> Env {
    let mut out = Env::new();
    let mut exact_path: Option<String> = None;
    for (k, v) in env {
        if k == "PATH" {
            exact_path = Some(v);
        } else if k.eq_ignore_ascii_case("PATH") {
            out.insert("PATH".to_string(), v);
        } else {
            out.insert(k, v);
        }
    }
    if let Some(v) = exact_path {
        out.insert("PATH".to_string(), v);
    }
    out
}

#[cfg(unix)]
const START: &[u8] = b"__GITLANE_ENV_START__";
#[cfg(unix)]
const END: &[u8] = b"__GITLANE_ENV_END__";
#[cfg(unix)]
const FALLBACK_PATH_PREFIX: &str = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin";

#[cfg(unix)]
#[derive(Debug, thiserror::Error)]
pub enum EnvError {
    #[error("login shell timed out")]
    Timeout,
    #[error("failed to run login shell: {0}")]
    Io(#[from] std::io::Error),
    #[error("environment markers not found in login shell output")]
    MarkersNotFound,
}

#[cfg(unix)]
/// Run `<shell> -l -i -c '<print env between markers>'` and parse the result.
/// The child is killed if it does not finish within `timeout`.
pub fn capture_login_shell_env(shell: &Path, timeout: Duration) -> Result<Env, EnvError> {
    let script = "printf \"__GITLANE_ENV_START__\"; /usr/bin/env -0; printf \"__GITLANE_ENV_END__\"";
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(shell);
    cmd.args(["-l", "-i", "-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // New session: no controlling terminal, so an interactive shell cannot be
    // stopped by SIGTTIN/SIGTTOU when Gitlane itself is launched from a tty.
    // The shell is its own session and group leader, so pid == pgid.
    // SAFETY: setsid is async-signal-safe and allowed between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = cmd.spawn()?;
    let pgid = child.id() as libc::pid_t;

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let buf: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = mpsc::channel::<std::io::Result<()>>();
    let reader_buf = Arc::clone(&buf);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) => {
                    let _ = tx.send(Ok(()));
                    return;
                }
                Ok(n) => {
                    let mut b = reader_buf.lock().unwrap();
                    b.extend_from_slice(&chunk[..n]);
                    if complete(&b) {
                        let _ = tx.send(Ok(()));
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        }
    });

    // Not joined: the reader exits on END marker/EOF, or when the pipe closes after the kill.
    let received = rx.recv_timeout(timeout);

    // Give a well-behaved shell a moment to exit on its own; if it is still
    // running (timeout, or lingering after the END marker) kill its whole
    // process group so no grandchild keeps our pipe open.
    let mut exited = false;
    if received.is_ok() {
        let deadline = Instant::now() + Duration::from_millis(100);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    // Clean exit after the END marker: nothing to kill. Otherwise (timeout, or
    // still running) always kill the group, even if the shell itself already
    // exited, since a grandchild may still hold the pipe open.
    if !exited {
        // SAFETY: plain syscall; the pgid is the shell's pid and is not reused
        // while group members (or the unreaped leader) remain.
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
        let _ = child.wait();
    }

    let parsed = parse_env_output(&buf.lock().unwrap());
    match received {
        Ok(Err(e)) => Err(EnvError::Io(e)),
        Ok(Ok(())) => parsed.ok_or(EnvError::MarkersNotFound),
        // Timed out: still use the output if both markers arrived.
        Err(RecvTimeoutError::Timeout) => parsed.ok_or(EnvError::Timeout),
        Err(RecvTimeoutError::Disconnected) => parsed.ok_or(EnvError::MarkersNotFound),
    }
}

#[cfg(unix)]
fn complete(bytes: &[u8]) -> bool {
    match find(bytes, START) {
        Some(i) => find(&bytes[i + START.len()..], END).is_some(),
        None => false,
    }
}

#[cfg(unix)]
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(unix)]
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

#[cfg(unix)]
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

#[cfg(unix)]
fn shell_or_default(shell: Option<String>) -> String {
    match shell {
        Some(s) if !s.is_empty() => s,
        _ => "/bin/zsh".to_string(),
    }
}

#[cfg(unix)]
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

#[cfg(windows)]
/// Environment used for every `git` call: the process environment with `PATH`
/// normalized and the Git for Windows `cmd` directories appended when missing.
pub fn launch_env() -> Env {
    let mut env = normalize_env_keys(std::env::vars().collect());
    let mut dirs: Vec<std::path::PathBuf> = env
        .get("PATH")
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    let mut changed = false;
    for d in crate::git_bin::windows_git_dirs() {
        if d.is_dir() && !dirs.contains(&d) {
            dirs.push(d);
            changed = true;
        }
    }
    if changed {
        if let Ok(joined) = std::env::join_paths(&dirs) {
            env.insert("PATH".to_string(), joined.to_string_lossy().into_owned());
        }
    }
    env
}

#[cfg(test)]
mod env_key_tests {
    use super::*;

    #[test]
    fn normalize_env_keys_folds_path_case() {
        let env = normalize_env_keys(Env::from([("Path".to_string(), "a".to_string())]));
        assert_eq!(env, Env::from([("PATH".to_string(), "a".to_string())]));

        let env = normalize_env_keys(Env::from([
            ("Path".to_string(), "a".to_string()),
            ("PATH".to_string(), "b".to_string()),
            ("Other".to_string(), "c".to_string()),
        ]));
        assert_eq!(env["PATH"], "b");
        assert!(!env.contains_key("Path"));
        assert_eq!(env["Other"], "c");
        assert_eq!(env.len(), 2);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake_shell(dir: &Path, body: &str) -> std::path::PathBuf {
        let p = dir.join("fakesh");
        std::fs::write(&p, format!("#!/bin/sh\n[ \"$1\" = __warm ] && exit 0\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        // macOS scans a fresh executable on its first exec (slow, queued
        // system-wide); do it now so timing assertions measure only capture.
        let st = Command::new(&p).arg("__warm").status().unwrap();
        assert!(st.success());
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

    fn pid_alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[test]
    fn capture_times_out_and_falls_back() {
        let d = tempfile::tempdir().unwrap();
        let pidfile = d.path().join("pid");
        let sh = fake_shell(
            d.path(),
            &format!("sleep 30 &\necho $! > {}\nwait", pidfile.display()),
        );
        let t = Instant::now();
        let r = capture_login_shell_env(&sh, Duration::from_secs(2));
        assert!(matches!(r, Err(EnvError::Timeout)), "{r:?}");
        assert!(t.elapsed() < Duration::from_secs(6));

        // The script must have started (and recorded the grandchild pid).
        let deadline = Instant::now() + Duration::from_secs(3);
        let pid: i32 = loop {
            if let Some(p) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse().ok())
            {
                break p;
            }
            assert!(Instant::now() < deadline, "fake shell never wrote its pid file");
            std::thread::sleep(Duration::from_millis(20));
        };
        // The grandchild must be gone (killed with the process group).
        let deadline = Instant::now() + Duration::from_secs(2);
        while pid_alive(pid) {
            assert!(Instant::now() < deadline, "grandchild sleep still alive");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn capture_returns_at_end_marker_even_if_pipe_held_open() {
        let d = tempfile::tempdir().unwrap();
        let sh = fake_shell(
            d.path(),
            r#"printf '__GITLANE_ENV_START__FOO=bar\0__GITLANE_ENV_END__'
sleep 30 &"#,
        );
        let t = Instant::now();
        let env = capture_login_shell_env(&sh, Duration::from_secs(10)).unwrap();
        assert_eq!(env["FOO"], "bar");
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn capture_runs_shell_in_its_own_session() {
        let d = tempfile::tempdir().unwrap();
        let sh = fake_shell(
            d.path(),
            r#"printf '__GITLANE_ENV_START__STAT=%s\0__GITLANE_ENV_END__' "$(ps -o stat= -p $$)""#,
        );
        let env = capture_login_shell_env(&sh, Duration::from_secs(5)).unwrap();
        assert!(env["STAT"].contains('s'), "not a session leader: {:?}", env["STAT"]);
    }

    /// Manual: `script -q /dev/null cargo test -p gitlane-core real_zsh -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_zsh_under_pty() {
        let t = Instant::now();
        let r = capture_login_shell_env(Path::new("/bin/zsh"), Duration::from_secs(5));
        println!("real zsh: {:?} in {:?}", r.as_ref().map(|e| e.len()), t.elapsed());
        assert!(r.is_ok(), "{r:?}");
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
