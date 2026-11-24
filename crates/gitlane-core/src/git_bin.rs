//! Locating a usable `git` binary and checking its version.

use crate::env::Env;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MIN_GIT_VERSION: (u32, u32, u32) = (2, 38, 0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBinary {
    pub path: PathBuf,
    pub version: (u32, u32, u32),
}

#[derive(Debug, thiserror::Error)]
pub enum GitBinError {
    #[error("git not found")]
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

fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// `/opt/homebrew/bin/git` if executable, else the first `git` on `env["PATH"]`.
pub fn find_git(env: &Env) -> Result<GitBinary, GitBinError> {
    find_git_in(env, &[Path::new("/opt/homebrew/bin/git")])
}

/// Like [`find_git`] with an injectable list of preferred locations.
pub fn find_git_in(env: &Env, preferred: &[&Path]) -> Result<GitBinary, GitBinError> {
    let path = preferred
        .iter()
        .find(|p| is_executable(p))
        .map(|p| p.to_path_buf())
        .or_else(|| {
            env.get("PATH")?
                .split(':')
                .filter(|d| !d.is_empty())
                .map(|d| Path::new(d).join("git"))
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

    fn stub_git(dir: &Path, version_line: &str) -> PathBuf {
        let p = dir.join("git");
        std::fs::write(&p, format!("#!/bin/sh\n[ \"$1\" = __warm ] && exit 0\necho '{version_line}'\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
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
    fn not_found() {
        let d = tempfile::tempdir().unwrap();
        let env = env_with_path(&d.path().display().to_string());
        assert!(matches!(find_git_in(&env, &[]), Err(GitBinError::NotFound)));
    }
}
