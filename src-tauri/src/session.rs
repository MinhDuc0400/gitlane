//! One in-memory session per open repo: the commit index plus the filtered graph view, kept
//! current by a file watcher.

use gitlane_core::index::{CommitIndex, Oid};
use gitlane_core::ops::OpClass;
use gitlane_core::refs::refs_fingerprint;
use gitlane_core::runner::{Access, GitRunner};
use gitlane_core::view::{GraphFilter, GraphView};
use gitlane_core::watch::{watch_repo, Changes, RepoWatcher};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, TryLockError, Weak};

/// `write_op`'s error when the op's lock is taken by another op on the same repo.
pub const BUSY: &str = "Another operation is still running in this repository.";

pub struct GraphState {
    pub index: Arc<CommitIndex>,
    pub view: GraphView,
    pub filter: GraphFilter,
    pub generation: u64,
}

impl GraphState {
    /// View row of a full sha, or of the first row whose sha starts with a 4-39 digit prefix.
    pub fn row_of(&self, sha: &str) -> Option<u32> {
        let sha = sha.to_ascii_lowercase();
        if !(4..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if sha.len() == 40 {
            let oid = decode_oid(&sha)?;
            let commit = self.index.position(&oid)?;
            return self.view.row_of_commit(commit).map(|r| r as u32);
        }
        (0..self.index.len() as u32)
            .filter(|&i| self.index.hex(i).starts_with(&sha))
            .filter_map(|i| self.view.row_of_commit(i))
            .min()
            .map(|r| r as u32)
    }
}

fn decode_oid(hex: &str) -> Option<Oid> {
    let mut oid = [0u8; 20];
    for (i, byte) in oid.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(oid)
}

pub struct RepoSession {
    pub root: PathBuf,
    pub graph: RwLock<Arc<GraphState>>,
    /// Serialises set_filter / rebuild so generations never skip or repeat.
    update: Mutex<()>,
    /// Set by `Sessions::close`; a closed session emits nothing more.
    closed: AtomicBool,
    refresh: Mutex<Refresh>,
    /// Stops (and joins its thread) when taken by `close` or dropped with the session.
    watcher: Mutex<Option<RepoWatcher>>,
    /// Ops running now; while it is non-zero the watcher's callbacks are dropped (the op's
    /// own refresh covers them).
    busy: AtomicUsize,
    /// Held by a running local op (index, working copy, local refs)...
    local: Mutex<()>,
    /// ...and by a running remote op (fetch, push), so a fetch does not block staging.
    remote: Mutex<()>,
    /// `refs_fingerprint` the graph was last built from; `None` when unknown (rebuild). Held
    /// across a whole refresh (fingerprint, rebuild, emit), so refreshes from the watcher and
    /// from ops run one at a time and emit in generation order.
    fingerprint: Mutex<Option<u64>>,
}

impl RepoSession {
    /// Reloads the index from disk, keeps the filter, generation + 1.
    pub fn rebuild(&self) -> Result<Arc<GraphState>, String> {
        let _u = self.update.lock().unwrap();
        let cur = self.graph.read().unwrap().clone();
        let index = Arc::new(CommitIndex::load_with(&self.root, false).map_err(|e| e.to_string())?);
        let view = GraphView::build(&index, &cur.filter);
        let next = Arc::new(GraphState {
            index,
            view,
            filter: cur.filter.clone(),
            generation: cur.generation + 1,
        });
        *self.graph.write().unwrap() = next.clone();
        Ok(next)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let watcher = self.watcher.lock().unwrap().take();
        drop(watcher);
    }
}

type EventFn = Arc<dyn Fn(RepoChangedEvent) + Send + Sync>;
type RunnerFn = fn() -> Option<&'static GitRunner>;

/// Payload of the `repo-changed` event.
#[derive(Serialize, Clone, Debug)]
pub struct RepoChangedEvent {
    pub root: PathBuf,
    pub generation: u64,
    pub refs: bool,
    pub worktree: bool,
}

/// One refresh at a time per session; changes that arrive meanwhile queue exactly one more.
#[derive(Default)]
struct Refresh {
    running: bool,
    pending: Changes,
}

impl Refresh {
    /// Queues `c`; true when the caller must start the refresh loop (none is running).
    fn request(&mut self, c: Changes) -> bool {
        self.pending = self.pending.merge(c);
        !std::mem::replace(&mut self.running, true)
    }

    /// The queued changes to refresh for next; `None` (and idle again) when nothing is queued.
    fn next(&mut self) -> Option<Changes> {
        let c = std::mem::take(&mut self.pending);
        if c.is_empty() {
            self.running = false;
            None
        } else {
            Some(c)
        }
    }
}

/// Watcher callback (on the watcher's thread). Holds only a `Weak`, so a late event never keeps
/// a closed session alive or brings it back.
fn on_change(weak: &Weak<RepoSession>, on_event: &EventFn, runner: Option<RunnerFn>, c: Changes) {
    let Some(session) = weak.upgrade() else { return };
    if session.closed.load(Ordering::SeqCst) {
        return;
    }
    // Our own op is writing: its refresh afterwards picks this change up.
    if session.busy.load(Ordering::SeqCst) > 0 {
        return;
    }
    if c.refs {
        if session.refresh.lock().unwrap().request(c) {
            let (s, on_event) = (session.clone(), on_event.clone());
            let spawned = std::thread::Builder::new()
                .name("gitlane-refresh".into())
                .spawn(move || refresh(s, on_event, runner.and_then(|f| f())));
            if let Err(e) = spawned {
                log::warn!("could not refresh {}: {e}", session.root.display());
                *session.refresh.lock().unwrap() = Refresh::default();
            }
        }
    } else if c.worktree {
        let generation = session.graph.read().unwrap().generation;
        on_event(RepoChangedEvent { root: session.root.clone(), generation, refs: false, worktree: true });
    }
}

/// Refreshes until no more changes are queued.
fn refresh(session: Arc<RepoSession>, on_event: EventFn, runner: Option<&GitRunner>) {
    loop {
        // Own statement: the guard is dropped before the rebuild and the emit, so the watcher
        // can queue more changes meanwhile (and `close` never waits on a rebuild here).
        let next = session.refresh.lock().unwrap().next();
        let Some(c) = next else { break };
        refresh_once(&session, runner, &on_event, c);
    }
}

/// One refresh after `c`: rebuilds the graph (and emits `refs: true`) only when the refs
/// fingerprint changed; otherwise keeps the generation and emits `refs: false` if `c` says the
/// working copy changed. Without a runner (unit tests) it always rebuilds. A failed rebuild
/// (e.g. the repo was deleted) keeps the old state and emits nothing.
fn refresh_once(session: &RepoSession, runner: Option<&GitRunner>, on_event: &EventFn, c: Changes) {
    let mut stored = session.fingerprint.lock().unwrap_or_else(PoisonError::into_inner);
    if session.closed.load(Ordering::SeqCst) {
        return;
    }
    let now = match runner.map(|r| refs_fingerprint(r, &session.root)) {
        Some(Ok(fp)) => Some(fp),
        Some(Err(e)) => {
            log::warn!("could not read the refs of {}: {e}", session.root.display());
            None
        }
        None => None,
    };
    let event = if now.is_none() || now != *stored {
        match session.rebuild() {
            Ok(g) => {
                *stored = now;
                Some(RepoChangedEvent { root: session.root.clone(), generation: g.generation, refs: true, worktree: c.worktree })
            }
            Err(e) => {
                *stored = None;
                log::warn!("could not refresh {}: {e}", session.root.display());
                None
            }
        }
    } else if c.worktree {
        let generation = session.graph.read().unwrap().generation;
        Some(RepoChangedEvent { root: session.root.clone(), generation, refs: false, worktree: true })
    } else {
        None
    };
    if let Some(event) = event
        && !session.closed.load(Ordering::SeqCst)
    {
        // Still under `fingerprint`: events leave in generation order.
        on_event(event);
    }
}

/// Counts an op in `RepoSession::busy` for as long as it lives (even if the op panics).
struct Busy<'a>(&'a AtomicUsize);

impl<'a> Busy<'a> {
    fn enter(n: &'a AtomicUsize) -> Busy<'a> {
        n.fetch_add(1, Ordering::SeqCst);
        Busy(n)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// An op lock, or `BUSY` when another op holds it. A lock poisoned by a panicking op is free.
fn try_op_lock(lock: &Mutex<()>) -> Result<MutexGuard<'_, ()>, String> {
    match lock.try_lock() {
        Ok(g) => Ok(g),
        Err(TryLockError::Poisoned(p)) => Ok(p.into_inner()),
        Err(TryLockError::WouldBlock) => Err(BUSY.to_string()),
    }
}

type Slot = Mutex<Option<Arc<RepoSession>>>;

/// Lock order (a lock may only be taken while holding locks listed before it):
///
/// 1. `slot` (one root's build) → `slots` (the map) → `AppState.saved` (in `is_open`).
/// 2. `remote` → `local` (op locks; only ever `try_lock`ed, so no op waits on another) →
///    `fingerprint` (a refresh) → `update` (set_filter / rebuild) → `graph` (briefly) →
///    `AppState.cache` (the event callback, called under `fingerprint`).
/// 3. `refresh` (the watcher's queue), `watcher`, `filters_lock`, `AppState.ops` and
///    `AppState.background` (auto-fetch cancel tokens) are leaves.
///
/// Git runs under `slot` (the first build), under the op locks (the op itself) and under
/// `fingerprint` (fingerprint + index load). Of these, only `fingerprint` is ever waited for,
/// and only by another refresh of the same repo; `slots`, `saved`, `refresh`, `cache`, `ops`
/// and `background` are never held across a git call that a lock waiter needs.
pub struct Sessions {
    slots: Mutex<HashMap<PathBuf, Arc<Slot>>>,
    filters_file: PathBuf,
    /// Serialises read-modify-write of the filters file.
    filters_lock: Mutex<()>,
    on_event: EventFn,
    /// Set by `watching`: the runner for the watcher's git calls, once git has been found.
    runner: Option<RunnerFn>,
    #[cfg(test)]
    pub builds: std::sync::atomic::AtomicUsize,
}

type FilterMap = HashMap<String, GraphFilter>;

fn key(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

fn load_filters(file: &Path) -> FilterMap {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_filters(file: &Path, filters: &FilterMap) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(filters)?)?;
    std::fs::rename(&tmp, file)
}

impl Sessions {
    pub fn new(
        filters_file: PathBuf,
        on_event: Arc<dyn Fn(RepoChangedEvent) + Send + Sync>,
    ) -> Sessions {
        Sessions {
            slots: Mutex::new(HashMap::new()),
            filters_file,
            filters_lock: Mutex::new(()),
            on_event,
            runner: None,
            #[cfg(test)]
            builds: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Watch every repo opened from now on for outside changes (git run through `runner`).
    pub fn watching(mut self, runner: RunnerFn) -> Sessions {
        self.runner = Some(runner);
        self
    }

    /// Starts the session's watcher. `git_dir` and `common_dir` come from the same rev-parse
    /// `open_repo` uses for the tab's `RepoInfo.git_dir`.
    fn watch(&self, runner: &GitRunner, session: &Arc<RepoSession>) -> Result<RepoWatcher, String> {
        let root = &session.root;
        let out = runner
            .run(root, &["rev-parse", "--absolute-git-dir", "--git-common-dir"], Access::Read)
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines();
        let (Some(git_dir), Some(common_dir)) = (lines.next(), lines.next()) else {
            return Err(format!("unexpected rev-parse output: {text}"));
        };
        // The common dir may be printed relative to the working directory (the root).
        let (git_dir, common_dir) = (PathBuf::from(git_dir), root.join(common_dir));
        let (weak, on_event, runner_fn) = (Arc::downgrade(session), self.on_event.clone(), self.runner);
        watch_repo(runner, root, &git_dir, &common_dir, Box::new(move |c| on_change(&weak, &on_event, runner_fn, c)))
    }

    /// Builds the session once per root, even under concurrent calls. The global map lock is
    /// not held during the build, so other roots are never blocked; a failed build is not cached
    /// (its slot is removed). Only roots for which `is_open` holds get a session: a graph call
    /// that arrives after the tab was closed must not bring the session (and its watcher) back.
    /// `is_open` runs under the map lock, so it must not take a lock that is held while calling
    /// into `Sessions`.
    pub fn get_or_open(
        &self,
        root: &Path,
        is_open: &dyn Fn(&Path) -> bool,
    ) -> Result<Arc<RepoSession>, String> {
        loop {
            let slot = {
                let mut slots = self.slots.lock().unwrap();
                if !is_open(root) {
                    return Err(format!("repository is not open: {}", root.display()));
                }
                slots.entry(root.to_path_buf()).or_default().clone()
            };
            let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(s) = &*guard {
                return Ok(s.clone());
            }
            // A failed open or a close removed this slot while we waited for it: start over
            // rather than build into a slot nobody will close.
            let current = self.slots.lock().unwrap().get(root).is_some_and(|c| Arc::ptr_eq(c, &slot));
            if !current {
                continue;
            }
            return match self.build(root) {
                Ok(session) => {
                    *guard = Some(session.clone());
                    Ok(session)
                }
                Err(e) => {
                    // Only our own slot: a close and a new open may have replaced it meanwhile.
                    let mut slots = self.slots.lock().unwrap();
                    if slots.get(root).is_some_and(|c| Arc::ptr_eq(c, &slot)) {
                        slots.remove(root);
                    }
                    Err(e)
                }
            };
        }
    }

    fn build(&self, root: &Path) -> Result<Arc<RepoSession>, String> {
        #[cfg(test)]
        self.builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let runner = self.runner.and_then(|f| f());
        // Before the index, so a ref that moves meanwhile reads as a change later.
        let fingerprint = runner.and_then(|r| refs_fingerprint(r, root).ok());
        // First open of this session: warm the pack files (rebuilds don't).
        let index = Arc::new(CommitIndex::load_with(root, true).map_err(|e| e.to_string())?);
        let filter = {
            let _l = self.filters_lock.lock().unwrap();
            load_filters(&self.filters_file).remove(&key(root)).unwrap_or_default()
        };
        let view = GraphView::build(&index, &filter);
        let session = Arc::new(RepoSession {
            root: root.to_path_buf(),
            graph: RwLock::new(Arc::new(GraphState { index, view, filter, generation: 0 })),
            update: Mutex::new(()),
            closed: AtomicBool::new(false),
            refresh: Mutex::new(Refresh::default()),
            watcher: Mutex::new(None),
            busy: AtomicUsize::new(0),
            local: Mutex::new(()),
            remote: Mutex::new(()),
            fingerprint: Mutex::new(fingerprint),
        });
        if let Some(runner) = runner {
            match self.watch(runner, &session) {
                Ok(w) => *session.watcher.lock().unwrap() = Some(w),
                Err(e) => log::warn!("not watching {} for changes: {e}", root.display()),
            }
        }
        Ok(session)
    }

    /// Forgets the session and stops its watcher. Waits for a build in progress, so that build
    /// cannot complete into a slot nobody will close. Survives a slot poisoned by a panic during
    /// a build.
    pub fn close(&self, root: &Path) {
        let slot = self.slots.lock().unwrap().remove(root);
        let session =
            slot.and_then(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone());
        if let Some(session) = session {
            session.close();
        }
    }

    /// Runs `f` with the session's op lock(s) held (Local: `local`; Remote: `remote`; Both:
    /// `remote` then `local`; `try_lock`, else `Err(BUSY)`), watcher callbacks dropped
    /// meanwhile, then (even when `f` failed) one synchronous refresh with
    /// `Changes { refs: true, worktree: true }` before returning. Only open repos (`is_open`)
    /// get a session, as in `get_or_open`.
    ///
    /// The watcher is live again before that refresh, so an outside change during the refresh
    /// is not lost; late reports of the op's own writes then find the refs fingerprint
    /// unchanged and cause no second rebuild.
    pub fn write_op<T>(
        &self,
        root: &Path,
        is_open: &dyn Fn(&Path) -> bool,
        class: OpClass,
        f: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let session = self.get_or_open(root, is_open)?;
        let remote = matches!(class, OpClass::Remote | OpClass::Both);
        let local = matches!(class, OpClass::Local | OpClass::Both);
        let _remote = remote.then(|| try_op_lock(&session.remote)).transpose()?;
        let _local = local.then(|| try_op_lock(&session.local)).transpose()?;
        let result = {
            let _busy = Busy::enter(&session.busy);
            f()
        };
        let runner = self.runner.and_then(|f| f());
        refresh_once(&session, runner, &self.on_event, Changes { refs: true, worktree: true });
        result
    }

    /// Rebuilds the view for `filter` (generation + 1) and persists it.
    pub fn set_filter(
        &self,
        root: &Path,
        filter: GraphFilter,
        is_open: &dyn Fn(&Path) -> bool,
    ) -> Result<Arc<GraphState>, String> {
        let session = self.get_or_open(root, is_open)?;
        let _u = session.update.lock().unwrap();
        let cur = session.graph.read().unwrap().clone();
        let view = GraphView::build(&cur.index, &filter);
        let next = Arc::new(GraphState {
            index: cur.index.clone(),
            view,
            filter: filter.clone(),
            generation: cur.generation + 1,
        });
        *session.graph.write().unwrap() = next.clone();
        self.persist_filter(root, filter);
        Ok(next)
    }

    fn persist_filter(&self, root: &Path, filter: GraphFilter) {
        let _l = self.filters_lock.lock().unwrap();
        let mut all = load_filters(&self.filters_file);
        if filter == GraphFilter::default() {
            all.remove(&key(root));
        } else {
            all.insert(key(root), filter);
        }
        if let Err(e) = save_filters(&self.filters_file, &all) {
            log::warn!("could not save filters to {}: {e}", self.filters_file.display());
        }
    }
}

#[derive(Serialize, Debug)]
pub struct GraphSummary {
    pub generation: u64,
    pub len: u32,
    pub width: u16,
    pub filter: GraphFilter,
}

impl GraphSummary {
    pub fn of(g: &GraphState) -> GraphSummary {
        GraphSummary {
            generation: g.generation,
            len: g.view.len() as u32,
            width: g.view.width(),
            filter: g.filter.clone(),
        }
    }
}

#[derive(Serialize, Debug)]
pub struct RowsPage {
    pub generation: u64,
    pub start: u32,
    pub rows: Vec<gitlane_core::view::GraphRow>,
}

#[derive(Serialize, Debug)]
pub struct FindResult {
    pub generation: u64,
    pub rows: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitlane_core::ops::{self, Op};
    use gitlane_core::runner::CancelToken;
    use gitlane_core::testutil::{process_env, TestRepo};
    use std::time::{Duration, Instant};

    const ANY: &dyn Fn(&Path) -> bool = &|_| true;

    fn sessions(file: &Path) -> Sessions {
        Sessions::new(file.to_path_buf(), Arc::new(|_| {}))
    }

    #[test]
    fn open_builds_once_and_is_shared() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let s = Arc::new(sessions(&dir.path().join("view-state.json")));
        let (a, b) = {
            let (s1, s2) = (s.clone(), s.clone());
            let (p1, p2) = (repo.path().to_path_buf(), repo.path().to_path_buf());
            let t1 = std::thread::spawn(move || s1.get_or_open(&p1, ANY).unwrap());
            let t2 = std::thread::spawn(move || s2.get_or_open(&p2, ANY).unwrap());
            (t1.join().unwrap(), t2.join().unwrap())
        };
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(s.builds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn set_filter_bumps_generation_and_persists() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("view-state.json");
        let s = sessions(&file);
        let sess = s.get_or_open(repo.path(), ANY).unwrap();
        assert_eq!(sess.graph.read().unwrap().generation, 0);
        let filter = GraphFilter { solo: vec![], hidden: vec!["refs/heads/nope".into()] };
        let g = s.set_filter(repo.path(), filter.clone(), ANY).unwrap();
        assert_eq!(g.generation, 1);

        let s2 = sessions(&file);
        let sess2 = s2.get_or_open(repo.path(), ANY).unwrap();
        assert_eq!(sess2.graph.read().unwrap().filter, filter);
    }

    #[test]
    fn corrupt_filters_file_is_ignored() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("view-state.json");
        std::fs::write(&file, "{oops").unwrap();
        let s = sessions(&file);
        let sess = s.get_or_open(repo.path(), ANY).unwrap();
        assert_eq!(sess.graph.read().unwrap().filter, GraphFilter::default());
    }

    #[test]
    fn closed_root_is_not_reopened() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let (s, _rx) = watched(&dir.path().join("view-state.json"));
        let root = gitlane_core::testutil::canonical(repo.path());
        let open = std::sync::atomic::AtomicBool::new(true);
        let is_open = |_: &Path| open.load(Ordering::SeqCst);
        let weak = Arc::downgrade(&s.get_or_open(&root, &is_open).unwrap());
        // The command layer removes the tab first, then closes the session.
        open.store(false, Ordering::SeqCst);
        s.close(&root);
        assert!(weak.upgrade().is_none());
        // A late graph call (in-flight page fetch, row lookup) fails and starts nothing.
        let err = s.get_or_open(&root, &is_open).err().unwrap();
        assert_eq!(err, format!("repository is not open: {}", root.display()));
        assert!(s.set_filter(&root, GraphFilter::default(), &is_open).is_err());
        assert_eq!(s.builds.load(Ordering::SeqCst), 1);
        assert!(s.slots.lock().unwrap().is_empty());
    }

    #[test]
    fn close_survives_a_poisoned_slot() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let slot: Arc<Slot> = Arc::default();
        let p = slot.clone();
        let _ = std::thread::spawn(move || {
            let _g = p.lock().unwrap();
            panic!("load panicked");
        })
        .join();
        assert!(slot.is_poisoned());
        s.slots.lock().unwrap().insert(repo.path().to_path_buf(), slot);
        s.close(repo.path());
        assert!(s.slots.lock().unwrap().is_empty());
    }

    #[test]
    fn failed_open_leaves_no_slot() {
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        assert!(s.get_or_open(dir.path(), ANY).is_err());
        assert!(s.slots.lock().unwrap().is_empty());
    }

    #[test]
    fn open_of_non_repo_fails_with_message() {
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let err = s.get_or_open(dir.path(), ANY).err().unwrap();
        assert!(!err.is_empty());
        // a failure is not cached: the next call tries again
        assert!(s.get_or_open(dir.path(), ANY).is_err());
        assert_eq!(s.builds.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn rebuild_picks_up_new_commit() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let sess = s.get_or_open(repo.path(), ANY).unwrap();
        let g0 = sess.graph.read().unwrap().clone();
        let sha = repo.commit("two", &[("a", "2")]);
        let g1 = sess.rebuild().unwrap();
        assert_eq!(g1.generation, g0.generation + 1);
        let rows = g1.view.rows(&g1.index, 0, 1);
        assert_eq!(rows[0].sha, sha);
    }

    fn test_runner() -> Option<&'static GitRunner> {
        static RUNNER: std::sync::LazyLock<GitRunner> = std::sync::LazyLock::new(|| {
            let env = process_env();
            GitRunner::new(gitlane_core::git_bin::find_git(&env).expect("git"), env)
        });
        Some(&RUNNER)
    }

    /// Sessions that watch their repos and send every event to the returned channel.
    fn watched(file: &Path) -> (Sessions, std::sync::mpsc::Receiver<RepoChangedEvent>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let s = Sessions::new(file.to_path_buf(), Arc::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        }))
        .watching(test_runner);
        (s, rx)
    }

    /// FSEvents needs a moment before it delivers; drop anything seen while warming up.
    fn warm_up(rx: &std::sync::mpsc::Receiver<RepoChangedEvent>) {
        std::thread::sleep(Duration::from_millis(500));
        while rx.try_recv().is_ok() {}
    }

    fn next_event(
        rx: &std::sync::mpsc::Receiver<RepoChangedEvent>,
        timeout: Duration,
        pred: impl Fn(&RepoChangedEvent) -> bool,
    ) -> Option<RepoChangedEvent> {
        let end = Instant::now() + timeout;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(e) if pred(&e) => return Some(e),
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
        None
    }

    #[test]
    fn refs_change_triggers_rebuild() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let (s, rx) = watched(&dir.path().join("view-state.json"));
        let root = gitlane_core::testutil::canonical(repo.path());
        let sess = s.get_or_open(&root, ANY).unwrap();
        warm_up(&rx);
        let sha = repo.commit("two", &[("a", "2")]);
        let ev = next_event(&rx, Duration::from_secs(3), |e| e.refs).expect("no refs event");
        assert_eq!(ev.root, root);
        let g = sess.graph.read().unwrap().clone();
        assert!(g.generation > 0);
        assert_eq!(ev.generation, g.generation);
        assert_eq!(g.view.rows(&g.index, 0, 1)[0].sha, sha);
        assert_eq!(s.builds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn refresh_lock_is_free_while_the_event_is_emitted() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let me: Arc<std::sync::OnceLock<Weak<RepoSession>>> = Arc::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let seen = me.clone();
        // The emit runs on the refresh thread: the watcher must be able to queue a change now.
        let s = Sessions::new(dir.path().join("view-state.json"), Arc::new(move |e: RepoChangedEvent| {
            if !e.refs {
                return;
            }
            let free = seen.get().and_then(Weak::upgrade).map(|s| s.refresh.try_lock().is_ok());
            let _ = tx.lock().unwrap().send(free);
        }))
        .watching(test_runner);
        let root = gitlane_core::testutil::canonical(repo.path());
        let sess = s.get_or_open(&root, ANY).unwrap();
        me.set(Arc::downgrade(&sess)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        repo.branch("new");
        let free = rx.recv_timeout(Duration::from_secs(3)).expect("no refs event");
        assert_eq!(free, Some(true), "refresh lock held during rebuild/emit");
    }

    #[test]
    fn worktree_change_emits_without_rebuild() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let (s, rx) = watched(&dir.path().join("view-state.json"));
        let root = gitlane_core::testutil::canonical(repo.path());
        let sess = s.get_or_open(&root, ANY).unwrap();
        warm_up(&rx);
        std::fs::write(root.join("a"), "edited").unwrap();
        let ev = next_event(&rx, Duration::from_secs(3), |_| true).expect("no event");
        assert!(!ev.refs && ev.worktree, "{ev:?}");
        assert_eq!(ev.generation, 0);
        assert_eq!(sess.graph.read().unwrap().generation, 0);
    }

    #[test]
    fn closed_session_is_not_resurrected_by_the_watcher() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let (s, rx) = watched(&dir.path().join("view-state.json"));
        let root = gitlane_core::testutil::canonical(repo.path());
        let weak = Arc::downgrade(&s.get_or_open(&root, ANY).unwrap());
        warm_up(&rx);
        s.close(&root);
        // Closing frees the session (and with it the watcher).
        assert!(weak.upgrade().is_none());
        repo.commit("two", &[("a", "2")]);
        repo.branch("later");
        assert!(next_event(&rx, Duration::from_millis(1500), |_| true).is_none());
        assert_eq!(s.builds.load(Ordering::SeqCst), 1);
        assert!(s.slots.lock().unwrap().is_empty());
    }

    fn generation(s: &RepoSession) -> u64 {
        s.graph.read().unwrap().generation
    }

    /// A watched session on a one-commit repo, warmed up (FSEvents delivering, nothing queued).
    fn watched_repo() -> (TestRepo, tempfile::TempDir, Arc<Sessions>, std::sync::mpsc::Receiver<RepoChangedEvent>, PathBuf, Arc<RepoSession>) {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let (s, rx) = watched(&dir.path().join("view-state.json"));
        let s = Arc::new(s);
        let root = gitlane_core::testutil::canonical(repo.path());
        let sess = s.get_or_open(&root, ANY).unwrap();
        warm_up(&rx);
        (repo, dir, s, rx, root, sess)
    }

    #[test]
    fn write_op_suppresses_watcher_and_refreshes_once() {
        let (repo, _dir, s, rx, root, sess) = watched_repo();
        let (sha, during) = s
            .write_op(&root, ANY, OpClass::Local, || {
                for i in 0..20 {
                    repo.branch(&format!("b{i}"));
                }
                let sha = repo.commit("two", &[("a", "2")]);
                // Long enough for the watcher to report the burst (300 ms quiet) several times over.
                std::thread::sleep(Duration::from_secs(1));
                Ok((sha, rx.try_iter().collect::<Vec<_>>()))
            })
            .unwrap();
        assert!(during.is_empty(), "events while the op ran: {during:?}");
        let after: Vec<_> = rx.try_iter().collect();
        let refs: Vec<_> = after.iter().filter(|e| e.refs).collect();
        assert_eq!(refs.len(), 1, "{after:?}");
        assert!(refs[0].worktree);
        let g = sess.graph.read().unwrap().clone();
        assert_eq!(g.generation, 1);
        assert_eq!(refs[0].generation, 1);
        assert_eq!(g.view.rows(&g.index, 0, 1)[0].sha, sha);
        let late = next_event(&rx, Duration::from_secs(2), |e| e.refs);
        assert!(late.is_none(), "second refs event: {late:?}");
        assert_eq!(generation(&sess), 1);
        assert_eq!(s.builds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stage_op_emits_worktree_without_rebuild() {
        let (repo, _dir, s, rx, root, sess) = watched_repo();
        repo.write(&[("a", "2")]);
        next_event(&rx, Duration::from_secs(3), |e| e.worktree).expect("no worktree event for the edit");
        warm_up(&rx);
        let runner = test_runner().unwrap();
        let op = Op::StageFiles { paths: vec!["a".into()] };
        s.write_op(&root, ANY, op.class(), || {
            ops::run_op(runner, &root, &op, &CancelToken::new(), &mut |_| {}).map_err(|e| e.to_string())
        })
        .unwrap();
        let before: Vec<_> = rx.try_iter().collect();
        if cfg!(windows) {
            // The watcher is live again while the op's own refresh runs (see `write_op`). Git's
            // index write is reported 300 ms after its last change; a refresh that spans that
            // moment (several slow git calls on Windows) sees the report land first, so the
            // worktree-only event is sent twice. That costs one extra status read, never a wrong
            // state: both events are identical, worktree-only and carry the unchanged generation.
            assert!((1..=2).contains(&before.len()), "{before:?}");
            let same = |e: &RepoChangedEvent| e.root == before[0].root && e.generation == 0 && !e.refs && e.worktree;
            assert!(before.iter().all(same), "{before:?}");
        } else {
            assert_eq!(before.len(), 1, "{before:?}");
        }
        assert!(!before[0].refs && before[0].worktree, "{:?}", before[0]);
        assert_eq!(before[0].generation, 0);
        assert_eq!(generation(&sess), 0);
        // The watcher may still report the index write, but never as a refs change.
        let late = next_event(&rx, Duration::from_millis(1500), |e| e.refs);
        assert!(late.is_none(), "{late:?}");
        assert_eq!(generation(&sess), 0);
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "a\n");
    }

    /// Runs a `class` op on another thread that holds its lock(s) until the returned sender
    /// is dropped (or sent to). Returns once the op is running.
    fn hold_op(
        s: &Arc<Sessions>,
        root: &Path,
        class: OpClass,
    ) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<Result<(), String>>) {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (s, root) = (s.clone(), root.to_path_buf());
        let t = std::thread::spawn(move || {
            s.write_op(&root, ANY, class, || {
                started_tx.send(()).unwrap();
                let _ = release_rx.recv();
                Ok(())
            })
        });
        started_rx.recv_timeout(Duration::from_secs(10)).expect("op did not start");
        (release_tx, t)
    }

    #[test]
    fn second_local_op_is_refused_while_one_runs() {
        let (_repo, _dir, s, _rx, root, _sess) = watched_repo();
        let (release, t) = hold_op(&s, &root, OpClass::Local);
        let ran = AtomicBool::new(false);
        let second = s.write_op(&root, ANY, OpClass::Local, || {
            ran.store(true, Ordering::SeqCst);
            Ok(())
        });
        assert_eq!(second, Err(BUSY.to_string()));
        let both = s.write_op(&root, ANY, OpClass::Both, || Ok(()));
        assert_eq!(both, Err(BUSY.to_string()));
        assert!(!ran.load(Ordering::SeqCst));
        drop(release);
        assert_eq!(t.join().unwrap(), Ok(()));
        // Free again once the first op finished.
        assert_eq!(s.write_op(&root, ANY, OpClass::Local, || Ok(7)), Ok(7));
    }

    #[test]
    fn remote_op_does_not_block_local_op() {
        let (_repo, _dir, s, _rx, root, _sess) = watched_repo();
        let (release, t) = hold_op(&s, &root, OpClass::Remote);
        assert_eq!(s.write_op(&root, ANY, OpClass::Local, || Ok(1)), Ok(1));
        assert_eq!(s.write_op(&root, ANY, OpClass::Remote, || Ok(())), Err(BUSY.to_string()));
        assert_eq!(s.write_op(&root, ANY, OpClass::Both, || Ok(())), Err(BUSY.to_string()));
        drop(release);
        assert_eq!(t.join().unwrap(), Ok(()));
        // A local op holds back a `Both` op too, and leaves its remote lock free afterwards.
        let (release, t) = hold_op(&s, &root, OpClass::Local);
        assert_eq!(s.write_op(&root, ANY, OpClass::Both, || Ok(())), Err(BUSY.to_string()));
        assert_eq!(s.write_op(&root, ANY, OpClass::Remote, || Ok(2)), Ok(2));
        drop(release);
        assert_eq!(t.join().unwrap(), Ok(()));
        assert_eq!(s.write_op(&root, ANY, OpClass::Both, || Ok(3)), Ok(3));
    }

    #[test]
    fn failed_op_still_refreshes() {
        let (repo, _dir, s, rx, root, sess) = watched_repo();
        let res: Result<(), String> = s.write_op(&root, ANY, OpClass::Local, || {
            repo.commit("two", &[("a", "2")]);
            Err("boom".into())
        });
        assert_eq!(res, Err("boom".to_string()));
        let ev = rx.try_iter().find(|e| e.refs).expect("no refresh after the failed op");
        assert_eq!(ev.generation, 1);
        assert_eq!(generation(&sess), 1);
    }

    #[test]
    fn write_op_needs_an_open_tab() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let (s, rx) = watched(&dir.path().join("view-state.json"));
        let root = gitlane_core::testutil::canonical(repo.path());
        let closed: &dyn Fn(&Path) -> bool = &|_| false;
        let ran = AtomicBool::new(false);
        let res = s.write_op(&root, closed, OpClass::Local, || {
            ran.store(true, Ordering::SeqCst);
            Ok(())
        });
        assert_eq!(res, Err(format!("repository is not open: {}", root.display())));
        assert!(!ran.load(Ordering::SeqCst));
        assert_eq!(s.builds.load(Ordering::SeqCst), 0);
        assert!(s.slots.lock().unwrap().is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn external_change_after_op_is_seen() {
        let (repo, _dir, s, rx, root, sess) = watched_repo();
        s.write_op(&root, ANY, OpClass::Local, || {
            repo.commit("two", &[("a", "2")]);
            Ok(())
        })
        .unwrap();
        assert_eq!(generation(&sess), 1);
        std::thread::sleep(Duration::from_millis(500));
        repo.branch("y");
        let ev = next_event(&rx, Duration::from_secs(3), |e| e.refs && e.generation > 1)
            .expect("the outside change was missed");
        assert_eq!(ev.generation, generation(&sess));
    }

    #[test]
    fn dropping_a_lower_stash_emits_refs_event() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        for n in ["2", "3"] {
            repo.write(&[("a", n)]);
            repo.git(&["stash", "push", "-m", n]);
        }
        let dir = tempfile::tempdir().unwrap();
        let (s, rx) = watched(&dir.path().join("view-state.json"));
        let root = gitlane_core::testutil::canonical(repo.path());
        let _sess = s.get_or_open(&root, ANY).unwrap();
        warm_up(&rx);
        repo.git(&["stash", "drop", "stash@{1}"]);
        // The side panel reloads on refs events only; it lists stashes.
        next_event(&rx, Duration::from_secs(3), |e| e.refs).expect("no refs event for the dropped stash");
    }

    #[test]
    fn watcher_refresh_skips_rebuild_when_refs_unchanged() {
        let (repo, _dir, _s, rx, root, sess) = watched_repo();
        let head = root.join(".git/HEAD");
        let content = std::fs::read(&head).unwrap();
        std::fs::write(&head, &content).unwrap();
        let ev = next_event(&rx, Duration::from_millis(1500), |e| e.refs);
        assert!(ev.is_none(), "{ev:?}");
        assert_eq!(generation(&sess), 0);
        // The watcher is alive: a real ref change still rebuilds.
        repo.branch("z");
        let ev = next_event(&rx, Duration::from_secs(3), |e| e.refs).expect("no refs event");
        assert_eq!(ev.generation, 1);
        assert_eq!(generation(&sess), 1);
    }

    #[test]
    fn changes_during_a_refresh_cause_exactly_one_more() {
        let refs = Changes { refs: true, worktree: false };
        let wt = Changes { refs: true, worktree: true };
        let mut r = Refresh::default();
        assert!(r.request(refs), "idle: start a refresh");
        assert_eq!(r.next(), Some(refs));
        assert!(!r.request(refs), "running: only mark dirty");
        assert!(!r.request(wt));
        assert_eq!(r.next(), Some(wt), "the queued changes, merged");
        assert_eq!(r.next(), None, "nothing left: stop");
        assert!(r.request(refs), "idle again");
    }

    #[test]
    fn row_of_accepts_full_sha_and_prefix() {
        let repo = TestRepo::new();
        let first = repo.commit("one", &[("a", "1")]);
        let second = repo.commit("two", &[("a", "2")]);
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let sess = s.get_or_open(repo.path(), ANY).unwrap();
        let g = sess.graph.read().unwrap().clone();
        assert_eq!(g.row_of(&second), Some(0));
        assert_eq!(g.row_of(&first), Some(1));
        assert_eq!(g.row_of(&second[..7]), Some(0));
        assert_eq!(g.row_of("zzzz"), None);
        assert_eq!(g.row_of(&second[..3]), None);
        assert_eq!(g.row_of(&"0".repeat(40)), None);
    }
}
