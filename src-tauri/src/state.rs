//! Tab logic independent of Tauri, so it is testable with a real git runner.

use gitlane_core::repo::{open_repo, RepoInfo};
use gitlane_core::runner::GitRunner;
use gitlane_core::tabs::SavedTabs;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Debug)]
pub struct TabView {
    pub path: PathBuf,
    pub repo: Option<RepoInfo>,
    pub error: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct TabsView {
    pub tabs: Vec<TabView>,
    pub active: Option<usize>,
}

/// Re-open every saved path. Failures are kept as tabs carrying the error text.
pub fn restore(runner: &GitRunner, saved: &SavedTabs) -> TabsView {
    let tabs = saved
        .paths
        .iter()
        .map(|path| match open_repo(runner, path) {
            Ok(info) => TabView { path: path.clone(), repo: Some(info), error: None },
            Err(e) => TabView { path: path.clone(), repo: None, error: Some(e.to_string()) },
        })
        .collect();
    TabsView { tabs, active: saved.active }
}

/// Every saved tab shown with the same error (git could not be found).
pub fn restore_failed(saved: &SavedTabs, message: &str) -> TabsView {
    let tabs = saved
        .paths
        .iter()
        .map(|path| TabView { path: path.clone(), repo: None, error: Some(message.to_string()) })
        .collect();
    TabsView { tabs, active: saved.active }
}

/// Open `path` (any folder inside a repo), dedupe on the repo root, and activate it.
pub fn open_tab(runner: &GitRunner, saved: &mut SavedTabs, path: &Path) -> Result<TabsView, String> {
    let info = open_repo(runner, path).map_err(|e| e.to_string())?;
    saved.add_or_activate(info.root);
    Ok(restore(runner, saved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitlane_core::env::Env;
    use gitlane_core::git_bin::find_git;
    use gitlane_core::testutil::TestRepo;

    fn real_runner() -> GitRunner {
        let env: Env = std::env::vars().collect();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    #[test]
    fn missing_repo_tab_is_kept_with_error() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a")]);
        let gone = tempfile::tempdir().unwrap().path().join("deleted");
        let root = std::fs::canonicalize(repo.path()).unwrap();
        let saved = SavedTabs { paths: vec![root.clone(), gone.clone()], active: Some(1) };
        let view = restore(&real_runner(), &saved);
        assert_eq!(view.tabs.len(), 2);
        assert!(view.tabs[0].repo.is_some());
        assert!(view.tabs[1].repo.is_none());
        let err = view.tabs[1].error.as_deref().unwrap();
        assert!(err.contains(gone.to_str().unwrap()), "{err}");
        assert_eq!(view.tabs[1].path, gone);
        assert_eq!(view.active, Some(1));
    }

    #[test]
    fn opening_subfolder_of_open_repo_activates_existing_tab() {
        let repo = TestRepo::new();
        repo.commit("one", &[("sub/a.txt", "a")]);
        let runner = real_runner();
        let mut saved = SavedTabs::default();
        let v = open_tab(&runner, &mut saved, repo.path()).unwrap();
        assert_eq!(v.tabs.len(), 1);
        let v = open_tab(&runner, &mut saved, &repo.path().join("sub")).unwrap();
        assert_eq!(v.tabs.len(), 1);
        assert_eq!(v.active, Some(0));
        assert_eq!(saved.paths, vec![std::fs::canonicalize(repo.path()).unwrap()]);
    }

    #[test]
    fn open_tab_error_leaves_saved_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = SavedTabs::default();
        let err = open_tab(&real_runner(), &mut saved, dir.path()).unwrap_err();
        assert!(err.starts_with("Not a Git repository"), "{err}");
        assert_eq!(saved, SavedTabs::default());
    }

    #[test]
    fn restore_failed_marks_all_tabs() {
        let saved = SavedTabs { paths: vec!["/a".into(), "/b".into()], active: Some(0) };
        let v = restore_failed(&saved, "no git");
        assert!(v.tabs.iter().all(|t| t.error.as_deref() == Some("no git")));
    }
}
