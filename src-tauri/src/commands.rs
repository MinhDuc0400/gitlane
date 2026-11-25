use crate::session::{FindResult, GraphSummary, RowsPage, Sessions};
use crate::state::{apply_cli_once, apply_open, open_info, rekey, restore_failed, TabCache, TabsView};
use gitlane_core::diff::{self, CommitDetails, DiffOptions, FileChange, FileDiff};
use gitlane_core::env::launch_env;
use gitlane_core::external::{editor_argv, reveal_argv, spawn_detached};
use gitlane_core::git_bin::find_git;
use gitlane_core::refs::{self, SidePanelData};
use gitlane_core::runner::GitRunner;
use gitlane_core::tabs::{save_tabs, SavedTabs};
use gitlane_core::view::GraphFilter;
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
    /// Opened-repo info per tab; avoids running git for every tab on every command.
    pub cache: Mutex<TabCache>,
    /// One commit index + graph view per open repo.
    pub sessions: Sessions,
}

impl AppState {
    fn persist(&self, saved: &SavedTabs) {
        if let Err(e) = save_tabs(&self.file, saved) {
            log::warn!("could not save tabs to {}: {e}", self.file.display());
        }
    }

    /// Every command calls this first (on a blocking thread): waits for RUNNER, then applies
    /// the CLI path once. Later calls are no-ops.
    pub fn init(&self) {
        match &*RUNNER {
            Ok(runner) => {
                apply_cli_once(&self.cli, runner, &self.saved, &|s| self.persist(s));
            }
            Err(_) => {
                self.cli.lock().unwrap().take();
            }
        }
    }

    /// Tabs for a snapshot of the saved state, opening only tabs that are not cached yet.
    /// Git-not-found errors are not cached: they apply to every tab and have no repo to refresh.
    ///
    /// Tabs saved under a path other than their repo root (a subfolder) are re-keyed to the
    /// root first, so `is_open` and `close_tab` compare like with like.
    fn view(&self, saved: &SavedTabs) -> TabsView {
        let r = match &*RUNNER {
            Ok(r) => r,
            Err(msg) => return restore_failed(saved, msg),
        };
        let build = |s: &SavedTabs| self.cache.lock().unwrap().view(s, &|p| open_info(r, p));
        let view = build(saved);
        if !rekey(&mut saved.clone(), &view) {
            return view;
        }
        let rekeyed = self.mutate(|s| {
            rekey(s, &view);
        });
        build(&rekeyed)
    }

    /// Open (or activate) `path` in the saved tabs; used by commands and second launches.
    pub fn open_path(&self, path: &Path) -> Result<(), String> {
        let runner = RUNNER.as_ref().map_err(|e| e.clone())?;
        let info = open_info(runner, path)?; // slow, outside the lock
        self.cache.lock().unwrap().insert(info.root.clone(), info.clone());
        self.mutate(|s| apply_open(s, info));
        Ok(())
    }

    /// Whether `root` is a saved (open) tab. Takes `saved`; `Sessions` calls it under its map
    /// lock, so the lock order is slots, then saved (nothing takes them the other way round).
    fn is_open(&self, root: &Path) -> bool {
        self.saved.lock().unwrap().paths.iter().any(|p| p == root)
    }

    /// Mutate the current state and persist, in one critical section; returns a snapshot.
    fn mutate(&self, f: impl FnOnce(&mut SavedTabs)) -> SavedTabs {
        let mut s = self.saved.lock().unwrap();
        f(&mut s);
        self.persist(&s);
        s.clone()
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
        Ok(st.view(&saved))
    })
    .await
}

#[tauri::command]
pub async fn open_repo_tab(state: State<'_, Arc<AppState>>, path: String) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        st.open_path(Path::new(&path))?;
        let saved = st.saved.lock().unwrap().clone();
        Ok(st.view(&saved))
    })
    .await
}

#[tauri::command]
pub async fn close_tab(state: State<'_, Arc<AppState>>, path: String) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        // Forget the tab first: from then on no graph call can start a session for it, so
        // closing the session cannot race a re-creation.
        let saved = st.mutate(|s| {
            if let Some(i) = s.index_of(Path::new(&path)) {
                s.close(i);
            }
        });
        st.sessions.close(Path::new(&path));
        Ok(st.view(&saved))
    })
    .await
}

/// Unknown path: no change.
#[tauri::command]
pub async fn set_active_tab(state: State<'_, Arc<AppState>>, path: String) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        let saved = st.mutate(|s| {
            if let Some(i) = s.index_of(Path::new(&path)) {
                s.set_active(i);
            }
        });
        Ok(st.view(&saved))
    })
    .await
}

/// Forget the cached info for this tab and open it again (e.g. after the folder came back).
#[tauri::command]
pub async fn refresh_tab(state: State<'_, Arc<AppState>>, path: String) -> Result<TabsView, String> {
    let st = state.inner().clone();
    blocking(move || {
        st.init();
        st.cache.lock().unwrap().invalidate(Path::new(&path));
        let saved = st.saved.lock().unwrap().clone();
        Ok(st.view(&saved))
    })
    .await
}

#[tauri::command]
pub async fn graph_open(state: State<'_, Arc<AppState>>, root: String) -> Result<GraphSummary, String> {
    let st = state.inner().clone();
    blocking(move || {
        let session = st.sessions.get_or_open(&PathBuf::from(root), &|p| st.is_open(p))?;
        let g = session.graph.read().unwrap().clone();
        Ok(GraphSummary::of(&g))
    })
    .await
}

#[tauri::command]
pub async fn graph_rows(
    state: State<'_, Arc<AppState>>,
    root: String,
    start: u32,
    count: u32,
) -> Result<RowsPage, String> {
    let st = state.inner().clone();
    blocking(move || {
        let session = st.sessions.get_or_open(&PathBuf::from(root), &|p| st.is_open(p))?;
        let g = session.graph.read().unwrap().clone();
        let rows = g.view.rows(&g.index, start as usize, count as usize);
        Ok(RowsPage { generation: g.generation, start, rows })
    })
    .await
}

#[tauri::command]
pub async fn graph_find(
    state: State<'_, Arc<AppState>>,
    root: String,
    query: String,
) -> Result<FindResult, String> {
    let st = state.inner().clone();
    blocking(move || {
        let session = st.sessions.get_or_open(&PathBuf::from(root), &|p| st.is_open(p))?;
        let g = session.graph.read().unwrap().clone();
        Ok(FindResult { generation: g.generation, rows: g.view.find(&g.index, &query) })
    })
    .await
}

#[tauri::command]
pub async fn graph_set_filter(
    state: State<'_, Arc<AppState>>,
    root: String,
    filter: GraphFilter,
) -> Result<GraphSummary, String> {
    let st = state.inner().clone();
    blocking(move || {
        let g = st.sessions.set_filter(&PathBuf::from(root), filter, &|p| st.is_open(p))?;
        Ok(GraphSummary::of(&g))
    })
    .await
}

#[tauri::command]
pub async fn graph_row_of(
    state: State<'_, Arc<AppState>>,
    root: String,
    sha: String,
) -> Result<Option<u32>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let session = st.sessions.get_or_open(&PathBuf::from(root), &|p| st.is_open(p))?;
        let g = session.graph.read().unwrap().clone();
        Ok(g.row_of(&sha))
    })
    .await
}

fn runner() -> Result<&'static GitRunner, String> {
    RUNNER.as_ref().map_err(|e| e.clone())
}

#[tauri::command]
pub async fn side_panel(root: String) -> Result<SidePanelData, String> {
    blocking(move || refs::side_panel(runner()?, Path::new(&root)).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn commit_details(root: String, sha: String) -> Result<CommitDetails, String> {
    blocking(move || diff::commit_details(Path::new(&root), &sha)).await
}

/// `parent` is 1-based; `None` means the first parent (or the root commit's empty tree).
#[tauri::command]
pub async fn commit_files(root: String, sha: String, parent: Option<u32>) -> Result<Vec<FileChange>, String> {
    blocking(move || {
        diff::commit_files(runner()?, Path::new(&root), &sha, parent).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn file_diff(
    root: String,
    sha: String,
    parent: Option<u32>,
    path: String,
    old_path: Option<String>,
    ignore_whitespace: bool,
    force: bool,
) -> Result<FileDiff, String> {
    blocking(move || {
        let opts = DiffOptions { ignore_whitespace, force };
        diff::file_diff(runner()?, Path::new(&root), &sha, parent, &path, old_path.as_deref(), opts)
            .map_err(|e| e.to_string())
    })
    .await
}

fn existing(path: &str) -> Result<&Path, String> {
    let p = Path::new(path);
    if p.exists() {
        Ok(p)
    } else {
        Err(format!("File not found: {path}"))
    }
}

#[tauri::command]
pub async fn open_in_editor(path: String) -> Result<(), String> {
    blocking(move || {
        let runner = runner()?;
        let argv = editor_argv(runner.env(), existing(&path)?);
        spawn_detached(&argv, runner.env()).map_err(|e| format!("Could not start {}: {e}", argv[0]))
    })
    .await
}

#[tauri::command]
pub async fn reveal_in_finder(path: String) -> Result<(), String> {
    blocking(move || {
        let runner = runner()?;
        let argv = reveal_argv(existing(&path)?);
        spawn_detached(&argv, runner.env()).map_err(|e| format!("Could not start {}: {e}", argv[0]))
    })
    .await
}

/// Prints one `GITLANE_PERF <name>=<ms>` line on stdout for the perf scripts.
#[tauri::command]
pub fn report_perf(name: String, ms: f64) {
    println!("GITLANE_PERF {name}={ms:.1}");
}
