//! Locating a usable `git` binary and checking its version.

use crate::env::Env;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MIN_GIT_VERSION: (u32, u32, u32) = (2, 38, 0);

#[cfg(unix)]
pub const NOT_FOUND_MESSAGE: &str = "git not found";
#[cfg(windows)]
pub const NOT_FOUND_MESSAGE: &str =
    "git not found. Install Git for Windows from https://git-scm.com/download/win";

/// File name of the git executable on this platform.
pub fn git_exe_name() -> &'static str {
    if cfg!(windows) {
        "git.exe"
    } else {
        "git"
    }
}

/// Git for Windows `cmd` directories, derived from the given variable lookup.
pub fn windows_git_dirs_from(get: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = get(var) {
            dirs.push(PathBuf::from(base).join("Git").join("cmd"));
        }
    }
    if let Some(base) = get("LOCALAPPDATA") {
        dirs.push(PathBuf::from(base).join("Programs").join("Git").join("cmd"));
    }
    dirs
}

/// Git for Windows `cmd` directories derived from the process environment.
pub fn windows_git_dirs() -> Vec<PathBuf> {
    windows_git_dirs_from(&|k| std::env::var(k).ok())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBinary {
    pub path: PathBuf,
    pub version: (u32, u32, u32),
}

#[derive(Debug, thiserror::Error)]
pub enum GitBinError {
    #[error("{}", NOT_FOUND_MESSAGE)]
    NotFound,
    #[error("git {}.{}.{} is too old (need at least {}.{}.{})",
        found.0, found.1, found.2, min.0, min.1, min.2)]
    TooOld {
        found: (u32, u32, u32),
        min: (u32, u32, u32),
    },
    #[error("could not determine git version from: {0:?}")]
    BadVersion(String),
    #[error("failed to run git: {0}")]
    Io(#[from] std::io::Error),
}

/// Parse `git version 2.39.5 (Apple Git-154)` into `(2, 39, 5)`.
/// A missing patch component counts as 0.
pub fn parse_git_version(s: &str) -> Option<(u32, u32, u32)> {
    let rest = s.trim().strip_prefix("git version ")?;
    let token = rest.split_whitespace().next()?;
    let mut parts = token.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = match parts.next() {
        Some(p) => {
            let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().ok()?
        }
        None => 0,
    };
    Some((major, minor, patch))
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(windows)]
fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

/// Fixed locations tried before `PATH`: Homebrew's git on macOS only. Elsewhere the list is
/// empty: on Windows `/opt/homebrew/bin/git` would resolve to `<current drive>:\opt\homebrew\bin\git`,
/// a directory any user can create, so it would be a binary-planting path.
pub fn preferred_git_locations() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        vec![PathBuf::from("/opt/homebrew/bin/git")]
    } else {
        Vec::new()
    }
}

/// The first executable of [`preferred_git_locations`], else the first `git` on `env["PATH"]`.
pub fn find_git(env: &Env) -> Result<GitBinary, GitBinError> {
    let preferred = preferred_git_locations();
    let refs: Vec<&Path> = preferred.iter().map(|p| p.as_path()).collect();
    find_git_in(env, &refs)
}

/// Like [`find_git`] with an injectable list of preferred locations.
pub fn find_git_in(env: &Env, preferred: &[&Path]) -> Result<GitBinary, GitBinError> {
    let path = preferred
        .iter()
        .find(|p| is_executable(p))
        .map(|p| p.to_path_buf())
        .or_else(|| {
            std::env::split_paths(env.get("PATH")?)
                .filter(|d| !d.as_os_str().is_empty())
                .map(|d| d.join(git_exe_name()))
                .find(|c| is_executable(c))
        })
        .ok_or(GitBinError::NotFound)?;

    let out = Command::new(&path).arg("--version").output()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let version = parse_git_version(&text).ok_or(GitBinError::BadVersion(text))?;
    if version < MIN_GIT_VERSION {
        return Err(GitBinError::TooOld {
            found: version,
            min: MIN_GIT_VERSION,
        });
    }
    Ok(GitBinary { path, version })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_git_dirs_reads_program_files() {
        let vars: std::collections::HashMap<&str, &str> = [
            ("ProgramFiles", r"C:\Program Files"),
            ("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
        ]
        .into_iter()
        .collect();
        let dirs = windows_git_dirs_from(&|k| vars.get(k).map(|v| v.to_string()));
        assert_eq!(
            dirs,
            vec![
                PathBuf::from(r"C:\Program Files").join("Git").join("cmd"),
                PathBuf::from(r"C:\Program Files (x86)").join("Git").join("cmd"),
                PathBuf::from(r"C:\Users\u\AppData\Local")
                    .join("Programs")
                    .join("Git")
                    .join("cmd"),
            ]
        );
        assert!(windows_git_dirs_from(&|_| None).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn not_found_message_is_unchanged_on_unix() {
        assert_eq!(NOT_FOUND_MESSAGE, "git not found");
        assert_eq!(GitBinError::NotFound.to_string(), "git not found");
    }

    #[cfg(windows)]
    #[test]
    fn not_found_message_names_git_for_windows() {
        assert!(NOT_FOUND_MESSAGE.contains("Git for Windows"));
        assert!(GitBinError::NotFound.to_string().contains("Git for Windows"));
    }

    #[test]
    fn find_git_in_splits_path_like_the_platform() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let fake = b.path().join(git_exe_name());
        std::fs::write(&fake, "").unwrap();
        crate::testutil::make_executable(&fake);
        let joined = std::env::join_paths([a.path(), b.path()]).unwrap();
        let env = env_with_path(&joined.to_string_lossy());
        assert!(is_executable(&fake));
        // The fake is not a real git, so a successful search surfaces as an
        // error from running it, never as NotFound.
        assert!(!matches!(find_git_in(&env, &[]), Err(GitBinError::NotFound)));
    }

    #[cfg(unix)]
    fn stub_git(dir: &Path, version_line: &str) -> PathBuf {
        let p = dir.join("git");
        std::fs::write(&p, format!("#!/bin/sh\n[ \"$1\" = __warm ] && exit 0\necho '{version_line}'\n")).unwrap();
        crate::testutil::make_executable(&p);
        // Absorb macOS's slow first-exec scan of fresh executables.
        assert!(std::process::Command::new(&p).arg("__warm").status().unwrap().success());
        p
    }

    fn env_with_path(p: &str) -> Env {
        Env::from([("PATH".to_string(), p.to_string())])
    }

    #[test]
    fn parses_versions() {
        assert_eq!(parse_git_version("git version 2.51.2\n"), Some((2, 51, 2)));
        assert_eq!(
            parse_git_version("git version 2.39.5 (Apple Git-154)"),
            Some((2, 39, 5))
        );
        assert_eq!(parse_git_version("nope"), None);
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn find_git_prefers_path_order_and_rejects_old() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        stub_git(old.path(), "git version 2.20.0");
        let new_git = stub_git(new.path(), "git version 2.45.1");

        let env = env_with_path(&format!("{}:{}", old.path().display(), new.path().display()));
        match find_git_in(&env, &[]) {
            Err(GitBinError::TooOld { found, min }) => {
                assert_eq!(found, (2, 20, 0));
                assert_eq!(min, (2, 38, 0));
            }
            other => panic!("expected TooOld, got {other:?}"),
        }

        let env = env_with_path(&new.path().display().to_string());
        let g = find_git_in(&env, &[]).unwrap();
        assert_eq!(g.path, new_git);
        assert_eq!(g.version, (2, 45, 1));
    }

    #[cfg(unix)] // runs a shell script as the fake git
    #[test]
    fn preferred_location_wins_over_path() {
        let pref = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let pref_git = stub_git(pref.path(), "git version 2.50.0");
        stub_git(other.path(), "git version 2.40.0");
        let env = env_with_path(&other.path().display().to_string());
        let g = find_git_in(&env, &[Path::new("/nonexistent/git"), &pref_git]).unwrap();
        assert_eq!(g.path, pref_git);
    }

    #[test]
    fn homebrew_git_is_preferred_on_macos_only() {
        let locations = preferred_git_locations();
        if cfg!(target_os = "macos") {
            assert_eq!(locations, vec![PathBuf::from("/opt/homebrew/bin/git")]);
        } else {
            assert!(locations.is_empty(), "{locations:?}");
        }
    }

    #[test]
    fn not_found() {
        let d = tempfile::tempdir().unwrap();
        let env = env_with_path(&d.path().display().to_string());
        assert!(matches!(find_git_in(&env, &[]), Err(GitBinError::NotFound)));
    }
}
