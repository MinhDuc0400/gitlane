//! Opening a folder as a Git repository and reading its HEAD state.

use crate::runner::{Access, GitError, GitRunner};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum HeadState {
    Branch { name: String },
    Detached { sha: String },
    Unborn { name: String },
}

#[derive(Serialize, Clone, Debug)]
pub struct RepoInfo {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub name: String,
    pub head: HeadState,
}

#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    #[error("Not a Git repository: {}", .0.display())]
    NotARepo(PathBuf),
    #[error("Bare repositories aren't supported: {}", .0.display())]
    Bare(PathBuf),
    #[error("{0}")]
    Git(GitError),
}

impl RepoError {
    fn kind(&self) -> &'static str {
        match self {
            RepoError::NotARepo(_) => "NotARepo",
            RepoError::Bare(_) => "Bare",
            RepoError::Git(_) => "Git",
        }
    }
}

impl Serialize for RepoError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("RepoError", 2)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

impl From<GitError> for RepoError {
    fn from(e: GitError) -> Self {
        RepoError::Git(e)
    }
}

/// Validate `path` as (a folder inside) a non-bare Git repository and read HEAD.
pub fn open_repo(runner: &GitRunner, path: &Path) -> Result<RepoInfo, RepoError> {
    if !path.is_dir() {
        return Err(RepoError::NotARepo(path.to_path_buf()));
    }
    let read = |args: &[&str]| runner.run(path, args, Access::Read);

    let bare = match read(&["rev-parse", "--is-bare-repository"]) {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim() == "true",
        Err(GitError::Failed { stderr, .. }) if stderr.contains("not a git repository") => {
            return Err(RepoError::NotARepo(path.to_path_buf()));
        }
        Err(e) => return Err(e.into()),
    };
    if bare {
        return Err(RepoError::Bare(path.to_path_buf()));
    }

    let out = match read(&["rev-parse", "--show-toplevel", "--absolute-git-dir"]) {
        Ok(out) => out,
        Err(GitError::Failed { stderr, .. }) if stderr.contains("must be run in a work tree") => {
            return Err(RepoError::NotARepo(path.to_path_buf()));
        }
        Err(e) => return Err(e.into()),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let (Some(top), Some(git_dir)) = (lines.next(), lines.next()) else {
        return Err(RepoError::NotARepo(path.to_path_buf()));
    };
    let canon = |p: &str| dunce::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
    let root = canon(top);
    let git_dir = canon(git_dir);
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());

    let head = match read(&["symbolic-ref", "-q", "--short", "HEAD"]) {
        Ok(out) => {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            match read(&["rev-parse", "-q", "--verify", "HEAD"]) {
                Ok(_) => HeadState::Branch { name },
                Err(GitError::Failed { .. }) => HeadState::Unborn { name },
                Err(e) => return Err(e.into()),
            }
        }
        Err(GitError::Failed { .. }) => {
            let out = read(&["rev-parse", "-q", "--verify", "HEAD"])?;
            HeadState::Detached { sha: String::from_utf8_lossy(&out.stdout).trim().to_string() }
        }
        Err(e) => return Err(e.into()),
    };

    Ok(RepoInfo { root, git_dir, name, head })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::TestRepo;

    fn real_runner() -> GitRunner {
        let env: Env = std::env::vars().collect();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn canon(p: &Path) -> PathBuf {
        dunce::canonicalize(p).unwrap()
    }

    #[test]
    fn opens_repo_root() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a")]);
        let info = open_repo(&real_runner(), repo.path()).unwrap();
        assert_eq!(info.root, canon(repo.path()));
        assert_eq!(info.git_dir, canon(&repo.path().join(".git")));
        assert_eq!(info.head, HeadState::Branch { name: "main".into() });
    }

    #[cfg(windows)]
    #[test]
    fn open_repo_root_has_no_verbatim_prefix() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a")]);
        let info = open_repo(&real_runner(), repo.path()).unwrap();
        assert!(!info.root.to_string_lossy().starts_with(r"\\?\"), "{:?}", info.root);
        assert!(!info.git_dir.to_string_lossy().starts_with(r"\\?\"), "{:?}", info.git_dir);
    }

    #[test]
    fn opens_from_subfolder() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a")]);
        let sub = repo.path().join("a/b");
        std::fs::create_dir_all(&sub).unwrap();
        let info = open_repo(&real_runner(), &sub).unwrap();
        assert_eq!(info.root, canon(repo.path()));
    }

    #[test]
    fn unborn_head() {
        let repo = TestRepo::new();
        let info = open_repo(&real_runner(), repo.path()).unwrap();
        assert_eq!(info.head, HeadState::Unborn { name: "main".into() });
    }

    #[test]
    fn detached_head() {
        let repo = TestRepo::new();
        let sha = repo.commit("one", &[("a.txt", "a")]);
        repo.git(&["checkout", "--detach"]);
        let info = open_repo(&real_runner(), repo.path()).unwrap();
        assert_eq!(info.head, HeadState::Detached { sha: sha.clone() });
        assert_eq!(sha.len(), 40);
    }

    #[test]
    fn not_a_repo() {
        let dir = tempfile::tempdir().unwrap();
        let err = open_repo(&real_runner(), dir.path()).unwrap_err();
        assert!(matches!(err, RepoError::NotARepo(_)), "{err:?}");
    }

    #[test]
    fn not_a_repo_under_foreign_locale() {
        let mut env: Env = std::env::vars().collect();
        env.insert("LANG".into(), "vi_VN.UTF-8".into());
        env.insert("LC_ALL".into(), "de_DE.UTF-8".into());
        let runner = GitRunner::new(find_git(&env).expect("git"), env);
        let dir = tempfile::tempdir().unwrap();
        let err = open_repo(&runner, dir.path()).unwrap_err();
        assert!(matches!(err, RepoError::NotARepo(_)), "{err:?}");
    }

    #[test]
    fn opening_inside_git_dir_is_not_a_repo() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a")]);
        let err = open_repo(&real_runner(), &repo.path().join(".git")).unwrap_err();
        assert!(matches!(err, RepoError::NotARepo(_)), "{err:?}");
    }

    #[test]
    fn missing_path_is_not_a_repo() {
        let dir = tempfile::tempdir().unwrap();
        let err = open_repo(&real_runner(), &dir.path().join("nope")).unwrap_err();
        assert!(matches!(err, RepoError::NotARepo(_)), "{err:?}");
    }

    #[test]
    fn bare_repo_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new("git")
            .args(["init", "--bare", "-b", "main"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(out.status.success());
        let err = open_repo(&real_runner(), dir.path()).unwrap_err();
        assert!(matches!(err, RepoError::Bare(_)), "{err:?}");
    }

    #[test]
    fn opens_repo_with_space_and_unicode_in_path() {
        let repo = TestRepo::new_in("repo 2 Ức");
        repo.commit("one", &[("a.txt", "a")]);
        let info = open_repo(&real_runner(), repo.path()).unwrap();
        assert_eq!(info.name, "repo 2 Ức");
        assert_eq!(info.root, canon(repo.path()));
    }

    #[test]
    fn repo_error_serializes_kind_and_message() {
        let v = serde_json::to_value(RepoError::NotARepo("/x".into())).unwrap();
        assert_eq!(v["kind"], "NotARepo");
        assert_eq!(v["message"], "Not a Git repository: /x");
    }
}
