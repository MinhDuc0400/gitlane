use crate::state::{apply_cli_once, apply_open, open_info, restore, restore_failed, TabsView};
use gitlane_core::env::launch_env;
use gitlane_core::git_bin::find_git;
use gitlane_core::runner::GitRunner;
use gitlane_core::tabs::{save_tabs, SavedTabs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tauri::State;

/// Built once (login-shell env + git lookup); the error is the message shown on every tab.
pub static RUNNER: LazyLock<Result<GitRunner, String>> = LazyLock::new(|| {
    let env = launch_env();
    let git = find_git(&env).map_err(|e| e.to_string())?;
    Ok(GitRunner::new(git, env))
});

pub struct AppState {
    /// Every mutation (apply + persist) happens inside this lock, on the current state.
    pub saved: Mutex<SavedTabs>,
    pub file: PathBuf,
    /// Positional CLI path; consumed exactly once by `init`.
    pub cli: Mutex<Option<String>>,
}

impl AppState {
    fn persist(&self, saved: &SavedTabs) {
        if let Err(e) = save_tabs(&self.file, saved) {
            log::warn!("could not save tabs to {}: {e}", self.file.display());
        }
    }

    /// Every command calls this first (on a blocking thread): waits for RUNNER, then applies
    /// the CLI path once. Later calls are no-ops.
    fn init(&self) {
        match &*RUNNER {
            Ok(runner) => {
                apply_cli_once(&self.cli, runner, &self.saved, &|s| self.persist(s));
            }
            Err(_) => {
                self.cli.lock().unwrap().take();
            }
        }
    }

    /// Mutate the current state and persist, in one critical section; returns a snapshot.
    fn mutate(&self, f: impl FnOnce(&mut SavedTabs)) -> SavedTabs {
        let mut s = self.saved.lock().unwrap();
        f(&mut s);
        self.persist(&s);
        s.clone()
    }
}

fn view(saved: &SavedTabs) -> TabsView {
    match &*RUNNER {
        Ok(r) => restore(r, saved),
        Err(msg) => restore_failed(saved, msg),
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_tabs(state: State<'_, Arc<AppState>>) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        let saved = st.saved.lock().unwrap().clone();
        Ok(view(&saved))
    })
    .await
}

#[tauri::command]
pub async fn open_repo_tab(state: State<'_, Arc<AppState>>, path: String) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        let runner = RUNNER.as_ref().map_err(|e| e.clone())?;
        let info = open_info(runner, Path::new(&path))?; // slow, outside the lock
        let saved = st.mutate(|s| apply_open(s, info));
        Ok(view(&saved))
    })
    .await
}

#[tauri::command]
pub async fn close_tab(state: State<'_, Arc<AppState>>, index: usize) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        let saved = st.mutate(|s| s.close(index));
        Ok(view(&saved))
    })
    .await
}

#[tauri::command]
pub async fn set_active_tab(state: State<'_, Arc<AppState>>, index: usize) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        let saved = st.mutate(|s| s.set_active(index));
        Ok(view(&saved))
    })
    .await
}
