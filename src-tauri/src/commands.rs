use crate::state::{open_tab, restore, restore_failed, TabsView};
use gitlane_core::env::launch_env;
use gitlane_core::git_bin::find_git;
use gitlane_core::runner::GitRunner;
use gitlane_core::tabs::{save_tabs, SavedTabs};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use tauri::State;

/// Built once (login-shell env + git lookup); the error is the message shown on every tab.
pub static RUNNER: LazyLock<Result<GitRunner, String>> = LazyLock::new(|| {
    let env = launch_env();
    let git = find_git(&env).map_err(|e| e.to_string())?;
    Ok(GitRunner::new(git, env))
});

pub struct AppState {
    pub saved: Mutex<SavedTabs>,
    pub file: PathBuf,
    /// Positional CLI path, applied by the first `get_tabs` (after the runner is ready).
    pub pending_cli: Mutex<Option<String>>,
    /// Serializes writes: the UI may issue overlapping commands (e.g. StrictMode double effects).
    pub save_lock: Mutex<()>,
}

impl AppState {
    fn persist(&self, saved: &SavedTabs) {
        let _guard = self.save_lock.lock().unwrap();
        if let Err(e) = save_tabs(&self.file, saved) {
            log::warn!("could not save tabs to {}: {e}", self.file.display());
        }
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
pub async fn get_tabs(state: State<'_, AppState>) -> Result<TabsView, String> {
    let cli = state.pending_cli.lock().unwrap().take();
    let has_cli = cli.is_some();
    let mut saved = state.saved.lock().unwrap().clone();
    let (v, saved) = blocking(move || {
        if let (Some(arg), Ok(runner)) = (cli, &*RUNNER) {
            if let Err(e) = open_tab(runner, &mut saved, Path::new(&arg)) {
                log::warn!("ignoring CLI path {arg}: {e}");
            }
        }
        Ok((view(&saved), saved))
    })
    .await?;
    if has_cli {
        state.persist(&saved);
        *state.saved.lock().unwrap() = saved;
    }
    Ok(v)
}

#[tauri::command]
pub async fn open_repo_tab(state: State<'_, AppState>, path: String) -> Result<TabsView, String> {
    let runner = RUNNER.as_ref().map_err(|e| e.clone());
    let mut saved = state.saved.lock().unwrap().clone();
    let (view, saved) = blocking(move || {
        let v = open_tab(runner?, &mut saved, Path::new(&path))?;
        Ok((v, saved))
    })
    .await?;
    state.persist(&saved);
    *state.saved.lock().unwrap() = saved;
    Ok(view)
}

#[tauri::command]
pub async fn close_tab(state: State<'_, AppState>, index: usize) -> Result<TabsView, String> {
    let saved = {
        let mut s = state.saved.lock().unwrap();
        s.close(index);
        state.persist(&s);
        s.clone()
    };
    blocking(move || Ok(view(&saved))).await
}

#[tauri::command]
pub async fn set_active_tab(state: State<'_, AppState>, index: usize) -> Result<TabsView, String> {
    let saved = {
        let mut s = state.saved.lock().unwrap();
        s.set_active(index);
        state.persist(&s);
        s.clone()
    };
    blocking(move || Ok(view(&saved))).await
}
