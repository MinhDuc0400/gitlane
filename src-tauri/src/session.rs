//! One in-memory session per open repo: the commit index plus the filtered graph view, kept
//! current by a file watcher.

use gitlane_core::index::{CommitIndex, Oid};
use gitlane_core::runner::{Access, GitRunner};
use gitlane_core::view::{GraphFilter, GraphView};
use gitlane_core::watch::{watch_repo, Changes, RepoWatcher};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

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
fn on_change(weak: &Weak<RepoSession>, on_event: &EventFn, c: Changes) {
    let Some(session) = weak.upgrade() else { return };
    if session.closed.load(Ordering::SeqCst) {
        return;
    }
    if c.refs {
        if session.refresh.lock().unwrap().request(c) {
            let (s, on_event) = (session.clone(), on_event.clone());
            let spawned = std::thread::Builder::new()
                .name("gitlane-refresh".into())
                .spawn(move || refresh(s, on_event));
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

/// Rebuilds until no more changes are queued. A failed rebuild (e.g. the repo was deleted)
/// keeps the old state and emits nothing.
fn refresh(session: Arc<RepoSession>, on_event: EventFn) {
    loop {
        // Own statement: the guard is dropped before the rebuild and the emit, so the watcher
        // can queue more changes meanwhile (and `close` never waits on a rebuild here).
        let next = session.refresh.lock().unwrap().next();
        let Some(c) = next else { break };
        if session.closed.load(Ordering::SeqCst) {
            continue;
        }
        match session.rebuild() {
            Ok(g) if !session.closed.load(Ordering::SeqCst) => on_event(RepoChangedEvent {
                root: session.root.clone(),
                generation: g.generation,
                refs: true,
                worktree: c.worktree,
            }),
            Ok(_) => {}
            Err(e) => log::warn!("could not refresh {}: {e}", session.root.display()),
        }
    }
}

type Slot = Mutex<Option<Arc<RepoSession>>>;

pub struct Sessions {
    slots: Mutex<HashMap<PathBuf, Arc<Slot>>>,
    filters_file: PathBuf,
    /// Serialises read-modify-write of the filters file.
    filters_lock: Mutex<()>,
    on_event: EventFn,
    /// Set by `watching`: the runner for the watcher's git calls, once git has been found.
    runner: Option<fn() -> Option<&'static GitRunner>>,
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
    pub fn watching(mut self, runner: fn() -> Option<&'static GitRunner>) -> Sessions {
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
        let (weak, on_event) = (Arc::downgrade(session), self.on_event.clone());
        watch_repo(runner, root, &git_dir, &common_dir, Box::new(move |c| on_change(&weak, &on_event, c)))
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
                    self.slots.lock().unwrap().remove(root);
                    Err(e)
                }
            };
        }
    }

    fn build(&self, root: &Path) -> Result<Arc<RepoSession>, String> {
        #[cfg(test)]
        self.builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
        });
        if let Some(runner) = self.runner.and_then(|f| f()) {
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
    use gitlane_core::testutil::TestRepo;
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
        let root = std::fs::canonicalize(repo.path()).unwrap();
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
            let env: gitlane_core::env::Env = std::env::vars().collect();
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
        let root = std::fs::canonicalize(repo.path()).unwrap();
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
        let root = std::fs::canonicalize(repo.path()).unwrap();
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
        let root = std::fs::canonicalize(repo.path()).unwrap();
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
        let root = std::fs::canonicalize(repo.path()).unwrap();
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
