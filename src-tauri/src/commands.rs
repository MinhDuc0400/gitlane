use crate::session::{FindResult, GraphSummary, RowsPage, Sessions, BUSY};
use crate::state::{apply_cli_once, apply_open, open_info, rekey, restore_failed, TabCache, TabsView};
use gitlane_core::conflicts::{self, ConflictDoc, ConflictFile};
use gitlane_core::diff::{self, CommitDetails, DiffOptions, FileChange, FileDiff};
use gitlane_core::env::launch_env;
use gitlane_core::external::{editor_argv, reveal, spawn_detached};
use gitlane_core::filehist::{self, Blame, FileHistory};
use gitlane_core::git_bin::find_git;
use gitlane_core::history;
use gitlane_core::ops::{self, Op, OpClass, OpResult, RestorePoint};
use gitlane_core::rebase::{self, RebasePlan, RewriteInfo};
use gitlane_core::refs::{self, SidePanelData};
use gitlane_core::runner::{CancelToken, GitError, GitRunner, StreamLine};
use gitlane_core::status::{self, WorkingStatus};
use gitlane_core::tabs::{save_tabs, SavedTabs};
use gitlane_core::view::GraphFilter;
use gitlane_core::wip::{self, WorkingDiff};
use serde::Serialize;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// Built once (login-shell env + git lookup); the error is the message shown on every tab.
pub static RUNNER: LazyLock<Result<GitRunner, String>> = LazyLock::new(|| {
    let env = launch_env();
    let git = find_git(&env).map_err(|e| e.to_string())?;
    Ok(GitRunner::new(git, env).with_editor_helper(std::env::current_exe().ok()))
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
    /// Cancel handles of the running ops, by the UI's op id. A leaf lock.
    pub ops: Mutex<HashMap<u64, CancelToken>>,
    /// The background fetch holding each repo's remote lock: (op id, cancel). A user's remote
    /// op cancels it instead of failing with `BUSY`. A leaf lock.
    pub background: Mutex<HashMap<PathBuf, (u64, CancelToken)>>,
    /// `GITLANE_NO_AUTOFETCH=1` at launch (see `autofetch_disabled`): background fetches never run.
    pub no_autofetch: bool,
}

/// How long a user's remote op waits for a cancelled background fetch to let go of the lock:
/// the runner's cancel bound (SIGTERM 3 s, SIGKILL, 0.5 s) plus the refresh after it.
const PREEMPT_WAIT: Duration = Duration::from_secs(5);
const PREEMPT_POLL: Duration = Duration::from_millis(20);

/// Whether the `GITLANE_NO_AUTOFETCH` value turns auto-fetch off (only `"1"` does).
pub fn autofetch_disabled(value: Option<&str>) -> bool {
    value == Some("1")
}

/// A failed `run_op` as the UI receives it: git's error text, or, for an op cancelled after it
/// had moved HEAD, `{ message: "Cancelled", restore }` so the move can still be undone.
#[derive(Serialize, Debug, PartialEq)]
#[serde(untagged)]
pub enum OpError {
    Message(String),
    CancelledAfterMove { message: String, restore: Box<RestorePoint> },
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpError::Message(m) | OpError::CancelledAfterMove { message: m, .. } => f.write_str(m),
        }
    }
}

impl From<String> for OpError {
    fn from(m: String) -> Self {
        OpError::Message(m)
    }
}

/// Payload of the `op-output` event: one line of a running op's output.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OpOutputEvent {
    pub root: String,
    pub op_id: u64,
    pub line: String,
    pub stderr: bool,
}

impl OpOutputEvent {
    fn new(root: &str, op_id: u64, line: StreamLine) -> OpOutputEvent {
        let (line, stderr) = match line {
            StreamLine::Stdout(l) => (l, false),
            StreamLine::Stderr(l) => (l, true),
        };
        OpOutputEvent { root: root.to_string(), op_id, line, stderr }
    }
}

/// Keeps an op's cancel handle registered for as long as it lives.
struct Registered<'a> {
    ops: &'a Mutex<HashMap<u64, CancelToken>>,
    id: u64,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        self.ops.lock().unwrap().remove(&self.id);
    }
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

    /// Runs `op` inside `Sessions::write_op` (op lock, watcher suppressed, one refresh after),
    /// cancellable through `cancel_op(op_id)` meanwhile. A cancelled op fails with
    /// `GitError::Cancelled`'s message, `"Cancelled"`.
    ///
    /// A background fetch is skipped (`OpResult { skipped: true, .. }`) rather than run when
    /// auto-fetch is disabled, and rather than failed when another op holds the lock.
    ///
    /// A background fetch never blocks the user: a user's remote op (class Remote or Both)
    /// that finds the lock held by one cancels it and runs once the lock is free (waiting at
    /// most `PREEMPT_WAIT`). The fetch then ends as `"Cancelled"`. Any other `BUSY` stays.
    ///
    /// An op cancelled after it moved HEAD fails with `OpError::CancelledAfterMove`.
    pub fn run_op(
        &self,
        runner: &GitRunner,
        root: &Path,
        op_id: u64,
        op: &Op,
        on_line: &mut dyn FnMut(StreamLine),
    ) -> Result<OpResult, OpError> {
        let moved = RefCell::new(None);
        self.run_op_inner(runner, root, op_id, op, on_line, &moved).map_err(|message| match moved.take() {
            Some(restore) => OpError::CancelledAfterMove { message, restore: Box::new(restore) },
            None => OpError::Message(message),
        })
    }

    /// `run_op` with errors as text; a `CancelledAfterMove`'s restore point goes to `moved`.
    fn run_op_inner(
        &self,
        runner: &GitRunner,
        root: &Path,
        op_id: u64,
        op: &Op,
        on_line: &mut dyn FnMut(StreamLine),
        moved: &RefCell<Option<RestorePoint>>,
    ) -> Result<OpResult, String> {
        let to_text = |e: GitError| {
            if let GitError::CancelledAfterMove { restore } = &e {
                *moved.borrow_mut() = Some(restore.clone());
            }
            e.to_string()
        };
        let background = matches!(op, Op::Fetch { background: true });
        let skipped = || OpResult { skipped: true, ..OpResult::default() };
        if background && self.no_autofetch {
            return Ok(skipped());
        }
        let cancel = CancelToken::new();
        self.ops.lock().unwrap().insert(op_id, cancel.clone());
        let _registered = Registered { ops: &self.ops, id: op_id };
        let is_open = |p: &Path| self.is_open(p);
        if background {
            let res = self.sessions.write_op(root, &is_open, op.class(), || {
                // Registered only while it holds the lock, so only then can a user op cancel it.
                self.background.lock().unwrap().insert(root.to_path_buf(), (op_id, cancel.clone()));
                ops::run_op(runner, root, op, &cancel, on_line).map_err(to_text)
            });
            // After write_op, so the lock (held through its refresh) is free once this is gone.
            let mut bg = self.background.lock().unwrap();
            if bg.get(root).is_some_and(|(id, _)| *id == op_id) {
                bg.remove(root);
            }
            return match res {
                Err(e) if e == BUSY => Ok(skipped()),
                other => other,
            };
        }
        let preempts = op.class() != OpClass::Local;
        let mut deadline: Option<Instant> = None;
        loop {
            let res = self.sessions.write_op(root, &is_open, op.class(), || {
                ops::run_op(runner, root, op, &cancel, on_line).map_err(to_text)
            });
            if !preempts || !res.as_ref().is_err_and(|e| e == BUSY) {
                return res;
            }
            let fetch = self.background.lock().unwrap().get(root).map(|(_, t)| t.clone());
            let Some(fetch) = fetch else { return res };
            let until = *deadline.get_or_insert_with(|| Instant::now() + PREEMPT_WAIT);
            if Instant::now() >= until {
                return res;
            }
            if cancel.is_cancelled() {
                return Err(GitError::Cancelled.to_string());
            }
            fetch.cancel();
            std::thread::sleep(PREEMPT_POLL);
        }
    }

    /// Cancels the running op `op_id`; false when no such op is running.
    pub fn cancel_op(&self, op_id: u64) -> bool {
        let token = self.ops.lock().unwrap().get(&op_id).cloned();
        token.inspect(CancelToken::cancel).is_some()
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
    blocking(move || Ok(refs::side_panel(runner()?, Path::new(&root)))).await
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

/// The commits that touched a file, newest first, following renames. `rev` is a full commit id
/// (`None` = HEAD); `skip` rows are dropped first.
#[tauri::command]
pub async fn file_history(root: String, path: String, rev: Option<String>, skip: usize) -> Result<FileHistory, String> {
    blocking(move || {
        filehist::file_history(runner()?, Path::new(&root), &path, rev.as_deref(), skip).map_err(|e| e.to_string())
    })
    .await
}

/// Per-line blame of a file at a commit (`None` = the working copy).
#[tauri::command]
pub async fn file_blame(root: String, path: String, rev: Option<String>) -> Result<Blame, String> {
    blocking(move || {
        filehist::blame(runner()?, Path::new(&root), &path, rev.as_deref()).map_err(|e| e.to_string())
    })
    .await
}

/// What rewrites the commit supports, with the reason when one is blocked.
#[tauri::command]
pub async fn rewrite_info(root: String, sha: String) -> Result<RewriteInfo, String> {
    blocking(move || rebase::rewrite_info(runner()?, Path::new(&root), &sha).map_err(|e| e.to_string())).await
}

/// The unmerged paths with their conflict type.
#[tauri::command]
pub async fn conflict_files(root: String) -> Result<Vec<ConflictFile>, String> {
    blocking(move || conflicts::conflict_files(runner()?, Path::new(&root)).map_err(|e| e.to_string())).await
}

/// One text conflict as the editor opens it: both sides and the working-tree file.
#[tauri::command]
pub async fn conflict_doc(root: String, path: String) -> Result<ConflictDoc, String> {
    blocking(move || conflicts::conflict_doc(runner()?, Path::new(&root), &path).map_err(|e| e.to_string())).await
}

/// The commits an interactive rebase onto `base` (None = from the root) would list, oldest first.
#[tauri::command]
pub async fn rebase_plan(root: String, base: Option<String>) -> Result<RebasePlan, String> {
    blocking(move || rebase::rebase_plan(runner()?, Path::new(&root), base.as_deref()).map_err(|e| e.to_string()))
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
        reveal(existing(&path)?, runner.env()).map_err(|e| format!("Could not reveal {path}: {e}"))
    })
    .await
}

/// Writes the commit's patch to `dest` (from the save dialog). The repo itself is untouched,
/// so this does not go through `write_op`.
fn write_patch(runner: &GitRunner, root: &Path, sha: &str, dest: &str) -> Result<(), String> {
    if !Path::new(dest).is_absolute() || dest.ends_with('/') {
        return Err(format!("Invalid patch file path: {dest}"));
    }
    let bytes = history::format_patch(runner, root, sha).map_err(|e| e.to_string())?;
    std::fs::write(dest, bytes).map_err(|e| format!("Could not write {dest}: {e}"))
}

#[tauri::command]
pub async fn create_patch(root: String, sha: String, dest: String) -> Result<(), String> {
    blocking(move || write_patch(runner()?, Path::new(&root), &sha, &dest)).await
}

/// Every write to a repo goes through here (see `AppState::run_op`). Output lines are emitted
/// as `op-output` events while the op runs.
#[tauri::command]
pub async fn run_op(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    root: String,
    op_id: u64,
    op: Op,
) -> Result<OpResult, OpError> {
    let st = state.inner().clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        st.run_op(runner()?, Path::new(&root), op_id, &op, &mut |line| {
            let _ = app.emit("op-output", OpOutputEvent::new(&root, op_id, line));
        })
    })
    .await;
    res.map_err(|e| OpError::Message(e.to_string()))?
}

#[tauri::command]
pub async fn op_cancel(state: State<'_, Arc<AppState>>, op_id: u64) -> Result<bool, String> {
    let st = state.inner().clone();
    blocking(move || Ok(st.cancel_op(op_id))).await
}

#[tauri::command]
pub async fn working_status(root: String) -> Result<WorkingStatus, String> {
    blocking(move || status::working_status(runner()?, Path::new(&root)).map_err(|e| e.to_string())).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn working_diff(
    root: String,
    path: String,
    old_path: Option<String>,
    staged: bool,
    untracked: bool,
    ignore_whitespace: bool,
    force: bool,
) -> Result<WorkingDiff, String> {
    blocking(move || {
        let opts = DiffOptions { ignore_whitespace, force };
        wip::working_diff(runner()?, Path::new(&root), &path, old_path.as_deref(), staged, untracked, opts)
            .map_err(|e| e.to_string())
    })
    .await
}

/// Prints one `GITLANE_PERF <name>=<ms>` line on stdout for the perf scripts.
#[tauri::command]
pub fn report_perf(name: String, ms: f64) {
    println!("GITLANE_PERF {name}={ms:.1}");
}

/// Parses `GITLANE_PERF_DIFF=<sha>:<path>` (split at the first `:`; both parts non-empty).
pub fn parse_perf_diff(value: Option<&str>) -> Option<(String, String)> {
    let (sha, path) = value?.split_once(':')?;
    (!sha.is_empty() && !path.is_empty()).then(|| (sha.to_string(), path.to_string()))
}

/// The commit and file the perf scripts want opened (`GITLANE_PERF_DIFF`), if any.
#[tauri::command]
pub fn perf_diff_target() -> Option<(String, String)> {
    parse_perf_diff(std::env::var("GITLANE_PERF_DIFF").ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitlane_core::testutil::{make_executable, process_env, TestRepo};
    use std::time::Duration;

    fn test_runner() -> GitRunner {
        let env = process_env();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn state(dir: &Path, open: &[PathBuf]) -> Arc<AppState> {
        state_with(dir, open, false)
    }

    fn state_with(dir: &Path, open: &[PathBuf], no_autofetch: bool) -> Arc<AppState> {
        Arc::new(AppState {
            saved: Mutex::new(SavedTabs { paths: open.to_vec(), active: Some(0) }),
            file: dir.join("tabs.json"),
            cli: Mutex::new(None),
            cache: Mutex::new(TabCache::default()),
            sessions: Sessions::new(dir.join("view-state.json"), Arc::new(|_| {})),
            ops: Mutex::new(HashMap::new()),
            background: Mutex::new(HashMap::new()),
            no_autofetch,
        })
    }

    #[test]
    fn commands_serialize_rewrite_types() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let sha = r.commit("second", &[("f", "2\n")]);
        let root = gitlane_core::testutil::canonical(r.path()).to_string_lossy().into_owned();
        let keys = |v: &serde_json::Value| {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let info = tauri::async_runtime::block_on(rewrite_info(root.clone(), sha.clone())).unwrap();
        let info = serde_json::to_value(info).unwrap();
        assert_eq!(
            keys(&info),
            ["branch", "children", "children_blocked", "edit_blocked", "is_head", "move_down_blocked", "onto_blocked"]
        );
        let plan = tauri::async_runtime::block_on(rebase_plan(root, None)).unwrap();
        let plan = serde_json::to_value(plan).unwrap();
        assert_eq!(keys(&plan), ["base", "branch", "commits", "head"]);
        assert_eq!(keys(&plan["commits"][0]), ["author", "message", "sha", "summary", "time"]);
    }

    #[test]
    fn commands_serialize_file_history_types() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.commit("second", &[("f", "1\n2\n")]);
        let root = gitlane_core::testutil::canonical(r.path()).to_string_lossy().into_owned();
        let keys = |v: &serde_json::Value| {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let hist = tauri::async_runtime::block_on(file_history(root.clone(), "f".into(), None, 0)).unwrap();
        let hist = serde_json::to_value(hist).unwrap();
        assert_eq!(keys(&hist), ["commits", "more"]);
        assert_eq!(keys(&hist["commits"][0]), ["author", "old_path", "path", "sha", "status", "summary", "time"]);
        let blame = tauri::async_runtime::block_on(file_blame(root, "f".into(), None)).unwrap();
        let blame = serde_json::to_value(blame).unwrap();
        assert_eq!(keys(&blame), ["binary", "chunks", "lines", "too_large"]);
        assert_eq!(
            keys(&blame["chunks"][0]),
            ["author", "boundary", "count", "path", "sha", "start", "summary", "time", "uncommitted"]
        );
    }

    #[test]
    fn commands_serialize_conflict_types() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.branch("other");
        r.commit("ours", &[("f", "ours\n")]);
        r.checkout("other");
        r.commit("theirs", &[("f", "theirs\n")]);
        r.checkout("main");
        assert!(r.try_git(&["merge", "other"]).is_err());
        let root = gitlane_core::testutil::canonical(r.path()).to_string_lossy().into_owned();
        let keys = |v: &serde_json::Value| {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let files = tauri::async_runtime::block_on(conflict_files(root.clone())).unwrap();
        let files = serde_json::to_value(files).unwrap();
        assert_eq!(keys(&files[0]), ["kind", "path", "submodule", "text"]);
        assert_eq!(files[0]["kind"], "BothModified");
        assert_eq!(files[0]["submodule"], false);
        let doc = tauri::async_runtime::block_on(conflict_doc(root, "f".into())).unwrap();
        let doc = serde_json::to_value(doc).unwrap();
        assert_eq!(keys(&doc), ["file", "ours", "output", "theirs"]);
        assert_eq!(keys(&doc["file"]), ["kind", "path", "submodule", "text"]);
        assert_eq!(doc["file"]["kind"], "BothModified");
    }

    #[test]
    fn run_op_streams_and_is_cancelled_by_id() {
        let repo = TestRepo::new();
        repo.commit("base", &[("a", "1")]);
        repo.write(&[("a", "2")]);
        repo.git(&["add", "a"]);
        let hooks = repo.path().join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho hook-start\nsleep 30\n").unwrap();
        make_executable(&hook);
        repo.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
        let root = gitlane_core::testutil::canonical(repo.path());
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path(), std::slice::from_ref(&root));

        let (tx, rx) = std::sync::mpsc::channel();
        let t = {
            let (st, root) = (st.clone(), root.clone());
            std::thread::spawn(move || {
                let op = Op::Commit { message: "m".into(), amend: false };
                st.run_op(&test_runner(), &root, 7, &op, &mut |l| {
                    let _ = tx.send(OpOutputEvent::new("r", 7, l));
                })
            })
        };
        let first = rx.recv_timeout(Duration::from_secs(10)).expect("no output from the hook");
        assert_eq!(first.line, "hook-start");
        assert!(!st.cancel_op(8), "unknown id");
        let cancelled_at = std::time::Instant::now();
        assert!(st.cancel_op(7));
        assert_eq!(t.join().unwrap(), Err(OpError::from("Cancelled".to_string())));
        // Not the hook's 30 s: the whole group (hook, sleep) was stopped.
        assert!(cancelled_at.elapsed() < Duration::from_secs(10), "{:?}", cancelled_at.elapsed());
        assert!(st.ops.lock().unwrap().is_empty(), "token not removed");
        assert!(!st.cancel_op(7));
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]), "1\n");
    }

    #[test]
    fn run_op_cancelled_after_head_moved_hands_back_the_restore_point() {
        let repo = TestRepo::new();
        let old = repo.commit("base", &[("a", "1")]);
        repo.write(&[("a", "2")]);
        repo.git(&["add", "a"]);
        let hooks = repo.path().join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("post-commit");
        std::fs::write(&hook, "#!/bin/sh\necho hook-start\nsleep 30\n").unwrap();
        make_executable(&hook);
        repo.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
        let root = gitlane_core::testutil::canonical(repo.path());
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path(), std::slice::from_ref(&root));

        let (tx, rx) = std::sync::mpsc::channel();
        let t = {
            let (st, root) = (st.clone(), root.clone());
            std::thread::spawn(move || {
                let op = Op::Commit { message: "m".into(), amend: false };
                st.run_op(&test_runner(), &root, 7, &op, &mut |l| {
                    if matches!(&l, StreamLine::Stdout(s) | StreamLine::Stderr(s) if s == "hook-start") {
                        let _ = tx.send(());
                    }
                })
            })
        };
        rx.recv_timeout(Duration::from_secs(10)).expect("hook never started");
        assert!(st.cancel_op(7));
        let err = t.join().unwrap().unwrap_err();
        let OpError::CancelledAfterMove { message, restore } = &err else { panic!("{err:?}") };
        assert_eq!(message, "Cancelled");
        assert_eq!((restore.before.as_str(), restore.after.as_str()), (old.as_str(), repo.head().as_str()));
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["message"], "Cancelled");
        assert_eq!(v["restore"]["before"], old.as_str());
        // Any other failure still reaches the UI as git's plain text.
        assert_eq!(serde_json::to_value(OpError::Message("boom".into())).unwrap(), serde_json::json!("boom"));
    }

    #[test]
    fn write_patch_writes_format_patch_output() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let sha = r.commit("second", &[("f", "2\n")]);
        let out = tempfile::TempDir::new().unwrap();
        let dest = out.path().join("second.patch").to_string_lossy().into_owned();
        write_patch(&test_runner(), r.path(), &sha, &dest).unwrap();
        let text = std::fs::read_to_string(&dest).unwrap();
        assert!(text.starts_with(&format!("From {sha} ")), "{text}");
        assert_eq!(r.git(&["status", "--porcelain"]), "");

        for bad in ["relative.patch", "/tmp/dir/"] {
            let e = write_patch(&test_runner(), r.path(), &sha, bad).unwrap_err();
            assert_eq!(e, format!("Invalid patch file path: {bad}"));
        }
        let e = write_patch(&test_runner(), r.path(), "-x", &dest).unwrap_err();
        assert!(e.starts_with("Invalid commit id"), "{e}");
    }

    #[test]
    fn run_op_refuses_a_closed_repo() {
        let repo = TestRepo::new();
        repo.commit("base", &[("a", "1")]);
        let root = gitlane_core::testutil::canonical(repo.path());
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path(), &[]);
        let res = st.run_op(&test_runner(), &root, 1, &Op::StageAll, &mut |_| {});
        assert_eq!(res, Err(OpError::from(format!("repository is not open: {}", root.display()))));
        assert!(st.ops.lock().unwrap().is_empty());
    }

    #[test]
    fn autofetch_disabled_only_by_1() {
        assert!(autofetch_disabled(Some("1")));
        for v in [None, Some("0"), Some(""), Some("true"), Some("yes")] {
            assert!(!autofetch_disabled(v), "{v:?}");
        }
    }

    #[test]
    fn perf_diff_target_parses_sha_and_path() {
        assert_eq!(
            parse_perf_diff(Some("abc123:package-lock.json")),
            Some(("abc123".to_string(), "package-lock.json".to_string()))
        );
        // Split at the first colon only.
        assert_eq!(parse_perf_diff(Some("abc:a:b")), Some(("abc".to_string(), "a:b".to_string())));
        for v in [None, Some(""), Some("abc"), Some(":path"), Some("abc:")] {
            assert_eq!(parse_perf_diff(v), None, "{v:?}");
        }
    }

    fn fetch_op(background: bool) -> Op {
        Op::Fetch { background }
    }

    /// A repo whose fetches fail at once (origin is a missing path): (repo, canonical root).
    fn repo_with_missing_remote() -> (TestRepo, PathBuf) {
        let repo = TestRepo::new();
        repo.commit("base", &[("a", "1")]);
        repo.git(&["remote", "add", "origin", "/nonexistent/gitlane-test-remote"]);
        let root = gitlane_core::testutil::canonical(repo.path());
        (repo, root)
    }

    #[test]
    fn no_autofetch_skips_background_fetch_without_running_git() {
        let (_repo, root) = repo_with_missing_remote();
        let dir = tempfile::tempdir().unwrap();
        let st = state_with(dir.path(), std::slice::from_ref(&root), true);
        let res = st.run_op(&test_runner(), &root, 1, &fetch_op(true), &mut |_| {}).unwrap();
        assert!(res.skipped);
        // A manual fetch still runs (and fails on the missing remote).
        let e = st.run_op(&test_runner(), &root, 2, &fetch_op(false), &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("gitlane-test-remote"), "{e}");
        // Auto-fetch on: the background fetch runs too.
        let st = state_with(dir.path(), std::slice::from_ref(&root), false);
        assert!(st.run_op(&test_runner(), &root, 3, &fetch_op(true), &mut |_| {}).is_err());
    }

    #[test]
    fn background_fetch_is_skipped_while_a_remote_op_runs() {
        let repo = TestRepo::new();
        repo.commit("base", &[("a", "1")]);
        repo.git(&["remote", "add", "origin", "ssh://example.invalid/x"]);
        repo.git(&["config", "core.sshCommand", "echo hung >&2; sleep 30 #"]);
        // Else git first probes the command with `-G` (output discarded) to detect the variant.
        repo.git(&["config", "ssh.variant", "ssh"]);
        let root = gitlane_core::testutil::canonical(repo.path());
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path(), std::slice::from_ref(&root));
        let (tx, rx) = std::sync::mpsc::channel();
        let t = {
            let (st, root) = (st.clone(), root.clone());
            std::thread::spawn(move || {
                st.run_op(&test_runner(), &root, 1, &fetch_op(false), &mut |l| {
                    let _ = tx.send(l);
                })
            })
        };
        let first = rx.recv_timeout(Duration::from_secs(10)).expect("fetch did not start");
        assert_eq!(first, StreamLine::Stderr("hung".into()));
        let res = st.run_op(&test_runner(), &root, 2, &fetch_op(true), &mut |_| {}).unwrap();
        assert!(res.skipped);
        let e = st.run_op(&test_runner(), &root, 3, &fetch_op(false), &mut |_| {}).unwrap_err();
        assert_eq!(e, OpError::from(BUSY.to_string()));
        assert!(st.cancel_op(1));
        assert_eq!(t.join().unwrap(), Err(OpError::from("Cancelled".to_string())));
    }

    #[test]
    fn user_remote_op_preempts_a_hung_background_fetch() {
        let origin = TestRepo::bare();
        let repo = TestRepo::clone_of(&origin);
        repo.commit("base", &[("a", "1")]);
        let root = gitlane_core::testutil::canonical(repo.path());
        // The background fetch hangs (its own remote); the user's push goes to origin.
        repo.git(&["remote", "add", "hang", "ssh://example.invalid/x"]);
        repo.git(&["config", "core.sshCommand", "echo hung >&2; sleep 30 #"]);
        repo.git(&["config", "ssh.variant", "ssh"]);
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path(), std::slice::from_ref(&root));
        let (tx, rx) = std::sync::mpsc::channel();
        let t = {
            let (st, root) = (st.clone(), root.clone());
            std::thread::spawn(move || {
                st.run_op(&test_runner(), &root, 1, &fetch_op(true), &mut |l| {
                    let _ = tx.send(l);
                })
            })
        };
        // `fetch --all` fetches origin first, then hangs on `hang`.
        while rx.recv_timeout(Duration::from_secs(10)).expect("background fetch did not hang")
            != StreamLine::Stderr("hung".into())
        {}
        let started = std::time::Instant::now();
        let res = st.run_op(&test_runner(), &root, 2, &Op::Push { force: false }, &mut |_| {});
        assert_eq!(res.unwrap().message.as_deref(), Some("Pushed main"));
        assert_eq!(origin.git(&["rev-parse", "refs/heads/main"]).trim(), repo.head());
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        assert_eq!(t.join().unwrap(), Err(OpError::from("Cancelled".to_string())));
        assert!(st.background.lock().unwrap().is_empty(), "background registration not removed");
    }

    #[test]
    fn busy_from_a_user_op_is_not_preempted() {
        let repo = TestRepo::new();
        repo.commit("base", &[("a", "1")]);
        repo.git(&["remote", "add", "origin", "ssh://example.invalid/x"]);
        repo.git(&["config", "core.sshCommand", "echo hung >&2; sleep 30 #"]);
        repo.git(&["config", "ssh.variant", "ssh"]);
        let root = gitlane_core::testutil::canonical(repo.path());
        let dir = tempfile::tempdir().unwrap();
        let st = state(dir.path(), std::slice::from_ref(&root));
        let (tx, rx) = std::sync::mpsc::channel();
        let t = {
            let (st, root) = (st.clone(), root.clone());
            std::thread::spawn(move || {
                st.run_op(&test_runner(), &root, 1, &fetch_op(false), &mut |l| {
                    let _ = tx.send(l);
                })
            })
        };
        rx.recv_timeout(Duration::from_secs(10)).expect("fetch did not start");
        let started = std::time::Instant::now();
        let e = st.run_op(&test_runner(), &root, 2, &Op::Pull { mode: gitlane_core::remote::PullMode::Default }, &mut |_| {});
        assert_eq!(e, Err(OpError::from(BUSY.to_string())));
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        assert!(st.cancel_op(1));
        assert_eq!(t.join().unwrap(), Err(OpError::from("Cancelled".to_string())));
    }
}
