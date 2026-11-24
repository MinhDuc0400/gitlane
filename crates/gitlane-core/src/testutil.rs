//! Throwaway-repo helpers for tests. Uses `std::process::Command` directly so
//! the harness does not depend on the code under test.

use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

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
        repo
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Write `files` (path, content), stage everything, commit; returns the sha.
    pub fn commit(&self, msg: &str, files: &[(&str, &str)]) -> String {
        for (name, content) in files {
            let p = self.root.join(name);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("mkdir");
            }
            std::fs::write(&p, content).expect("write file");
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "--allow-empty", "-m", msg]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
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

    /// Run git in the repo; returns stdout, panics on failure.
    pub fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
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
