//! Throwaway-repo helpers for tests. Uses `std::process::Command` directly so
//! the harness does not depend on the code under test.

use crate::env::{normalize_env_keys, Env};
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// The test process's environment with its keys normalized (`Path` -> `PATH`
/// on Windows), so `find_git` and friends see what production's `launch_env`
/// would give them. Every test that needs an `Env` starts from this.
pub fn process_env() -> Env {
    normalize_env_keys(std::env::vars().collect())
}

/// Marks a file executable so git can run it as a hook: `chmod 0o755` on unix.
/// On Windows files have no mode bit and git runs hooks through its bundled
/// `sh`, so this does nothing.
pub fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// A path as production reports it: canonical, but without the Windows `\\?\` verbatim prefix
/// (`repo::open_repo` normalizes with `dunce`). Use this instead of `std::fs::canonicalize` for the
/// expected side of any assertion on a repo root.
pub fn canonical(path: &Path) -> std::path::PathBuf {
    dunce::canonicalize(path).expect("canonicalize")
}

pub struct TestRepo {
    pub dir: TempDir,
    root: std::path::PathBuf,
}

impl TestRepo {
    /// New repo at the root of a fresh temp dir.
    pub fn new() -> TestRepo {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().to_path_buf();
        Self::init(dir, root)
    }

    /// New repo in a subfolder of a fresh temp dir with exactly this name.
    pub fn new_in(path_name: &str) -> TestRepo {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().join(path_name);
        std::fs::create_dir_all(&root).expect("mkdir repo");
        Self::init(dir, root)
    }

    fn init(dir: TempDir, root: std::path::PathBuf) -> TestRepo {
        let repo = TestRepo { dir, root };
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "Test User"]);
        repo.git(&["config", "user.email", "test@example.com"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// A bare repo (`git init --bare -b main`), for use as a path remote.
    pub fn bare() -> TestRepo {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().to_path_buf();
        let repo = TestRepo { dir, root };
        repo.git(&["init", "--bare", "-b", "main"]);
        repo
    }

    /// Clone of `origin` (by path) in a fresh temp dir, with the same user config.
    pub fn clone_of(origin: &TestRepo) -> TestRepo {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().join("clone");
        let out = Command::new("git")
            .arg("clone")
            .arg(origin.path())
            .arg(&root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("spawn git clone");
        assert!(out.status.success(), "git clone failed: {}", String::from_utf8_lossy(&out.stderr));
        let repo = TestRepo { dir, root };
        repo.git(&["config", "user.name", "Test User"]);
        repo.git(&["config", "user.email", "test@example.com"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    /// Write files (no staging).
    pub fn write(&self, files: &[(&str, &str)]) {
        for (name, content) in files {
            self.write_bytes(name, content.as_bytes());
        }
    }

    pub fn write_bytes(&self, path: &str, bytes: &[u8]) {
        let p = self.root.join(path);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(&p, bytes).expect("write file");
    }

    /// Run git in the repo; stdout on success, stderr on failure.
    pub fn try_git(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("spawn git");
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }

    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// Write `files` (path, content), stage everything, commit; returns the sha.
    pub fn commit(&self, msg: &str, files: &[(&str, &str)]) -> String {
        self.write_and_stage(files);
        self.git(&["commit", "--allow-empty", "-m", msg]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// Like [`commit`](Self::commit), with author and committer date `@<unix_time> +0000`.
    pub fn commit_at(&self, msg: &str, files: &[(&str, &str)], unix_time: i64) -> String {
        self.write_and_stage(files);
        self.git_at(&["commit", "--allow-empty", "-m", msg], unix_time);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn write_and_stage(&self, files: &[(&str, &str)]) {
        for (name, content) in files {
            let p = self.root.join(name);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("mkdir");
            }
            std::fs::write(&p, content).expect("write file");
        }
        self.git(&["add", "-A"]);
    }

    pub fn branch(&self, name: &str) {
        self.git(&["branch", name]);
    }

    pub fn checkout(&self, name: &str) {
        self.git(&["checkout", name]);
    }

    /// Non-fast-forward merge of `name` into the current branch; returns the merge sha.
    pub fn merge(&self, name: &str, msg: &str) -> String {
        self.git(&["merge", "--no-ff", "-m", msg, name]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// Like [`merge`](Self::merge), with author and committer date `@<unix_time> +0000`.
    pub fn merge_at(&self, name: &str, msg: &str, unix_time: i64) -> String {
        self.git_at(&["merge", "--no-ff", "-m", msg, name], unix_time);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    /// Run git in the repo; returns stdout, panics on failure.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_env(args, &[])
    }

    /// Git only reads `<unix_time> +0000` as a raw timestamp for values above
    /// 100,000,000; the `@` prefix makes small test times like 100 parse too.
    fn git_at(&self, args: &[&str], unix_time: i64) -> String {
        let date = format!("@{unix_time} +0000");
        self.git_env(
            args,
            &[("GIT_AUTHOR_DATE", &date), ("GIT_COMMITTER_DATE", &date)],
        )
    }

    fn git_env(&self, args: &[&str], envs: &[(&str, &str)]) -> String {
        let out = Command::new("git")
            .args(args)
            .envs(envs.iter().copied())
            .current_dir(&self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

impl Default for TestRepo {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repos_do_not_depend_on_machine_autocrlf() {
        let r = TestRepo::new();
        assert_eq!(r.git(&["config", "core.autocrlf"]).trim(), "false");
        let origin = TestRepo::bare();
        let c = TestRepo::clone_of(&origin);
        assert_eq!(c.git(&["config", "core.autocrlf"]).trim(), "false");
    }

    #[cfg(unix)]
    #[test]
    fn make_executable_sets_the_mode_bits() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hook");
        std::fs::write(&f, "#!/bin/sh\n").unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o111, 0);
        make_executable(&f);
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    fn bare_and_clone_roundtrip() {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("first", &[("f.txt", "hi\n")]);
        a.git(&["push", "origin", "main"]);
        let b = TestRepo::clone_of(&origin);
        assert_eq!(b.head(), a.head());
        a.write(&[("g.txt", "x")]);
        assert!(a.try_git(&["rev-parse", "nope"]).is_err());
        assert_eq!(a.try_git(&["status", "--porcelain"]).unwrap().trim(), "?? g.txt");
    }
}
