//! Tab logic independent of Tauri, so it is testable with a real git runner.

use gitlane_core::repo::{open_repo, RepoInfo};
use gitlane_core::runner::GitRunner;
use gitlane_core::tabs::SavedTabs;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

/// Validate `path` (any folder inside a repo). Slow: call without holding the state lock.
pub fn open_info(runner: &GitRunner, path: &Path) -> Result<RepoInfo, String> {
    open_repo(runner, path).map_err(|e| e.to_string())
}

/// Activate (adding if needed) the tab for `info`, deduping on the repo root.
/// Cheap: apply it to the *current* state inside the same critical section as the save.
pub fn apply_open(saved: &mut SavedTabs, info: RepoInfo) {
    saved.add_or_activate(info.root);
}

/// Open and apply in one go (used by tests).
#[cfg(test)]
pub fn open_tab(runner: &GitRunner, saved: &mut SavedTabs, path: &Path) -> Result<TabsView, String> {
    apply_open(saved, open_info(runner, path)?);
    Ok(restore(runner, saved))
}

/// Apply the startup CLI path exactly once. The `cli` lock is held for the whole operation, so
/// concurrent callers wait for it and then find nothing left to do. Returns true if it ran.
/// `persist` is called while the `saved` lock is held.
pub fn apply_cli_once(
    cli: &Mutex<Option<String>>,
    runner: &GitRunner,
    saved: &Mutex<SavedTabs>,
    persist: &dyn Fn(&SavedTabs),
) -> bool {
    let mut guard = cli.lock().unwrap();
    let Some(arg) = guard.take() else { return false };
    match open_info(runner, Path::new(&arg)) {
        Ok(info) => {
            let mut s = saved.lock().unwrap();
            apply_open(&mut s, info);
            persist(&s);
        }
        Err(e) => log::warn!("ignoring CLI path {arg}: {e}"),
    }
    true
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

    #[test]
    fn apply_open_preserves_concurrent_close() {
        let a = TestRepo::new();
        a.commit("1", &[("a", "a")]);
        let b = TestRepo::new();
        b.commit("1", &[("a", "a")]);
        let c = TestRepo::new();
        c.commit("1", &[("a", "a")]);
        let runner = real_runner();
        let canon = |r: &TestRepo| std::fs::canonicalize(r.path()).unwrap();
        let mut state = SavedTabs::default();
        open_tab(&runner, &mut state, a.path()).unwrap();
        open_tab(&runner, &mut state, b.path()).unwrap();
        // Open of C is computed (slowly) against the older snapshot...
        let info_c = open_info(&runner, c.path()).unwrap();
        // ...meanwhile A is closed on the current state.
        state.close(0);
        apply_open(&mut state, info_c);
        assert_eq!(state.paths, vec![canon(&b), canon(&c)]);
        assert_eq!(state.active, Some(1));
    }

    #[test]
    fn cli_applies_once_even_if_invoked_twice() {
        let repo = TestRepo::new();
        repo.commit("1", &[("a", "a")]);
        let runner = real_runner();
        let cli = Mutex::new(Some(repo.path().to_string_lossy().into_owned()));
        let saved = Mutex::new(SavedTabs::default());
        let saves = std::sync::atomic::AtomicUsize::new(0);
        let persist = |_: &SavedTabs| {
            saves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        };
        assert!(apply_cli_once(&cli, &runner, &saved, &persist));
        // user closes it; a second init must not resurrect it
        saved.lock().unwrap().close(0);
        assert!(!apply_cli_once(&cli, &runner, &saved, &persist));
        assert!(saved.lock().unwrap().paths.is_empty());
        assert_eq!(saves.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn bad_cli_path_is_consumed_without_saving() {
        let dir = tempfile::tempdir().unwrap();
        let cli = Mutex::new(Some(dir.path().to_string_lossy().into_owned()));
        let saved = Mutex::new(SavedTabs::default());
        assert!(apply_cli_once(&cli, &real_runner(), &saved, &|_| panic!("no save")));
        assert!(!apply_cli_once(&cli, &real_runner(), &saved, &|_| panic!("no save")));
    }
}
