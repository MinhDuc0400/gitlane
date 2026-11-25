//! One in-memory session per open repo: the commit index plus the filtered graph view.

use gitlane_core::index::{CommitIndex, Oid};
use gitlane_core::view::{GraphFilter, GraphView};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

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
    #[allow(dead_code)]
    pub root: PathBuf,
    pub graph: RwLock<Arc<GraphState>>,
    /// Serialises set_filter / rebuild so generations never skip or repeat.
    update: Mutex<()>,
}

/// Payload of the `repo-changed` event (emitted from Task 10 on).
#[derive(Serialize, Clone, Debug)]
pub struct RepoChangedEvent {
    pub root: PathBuf,
    pub generation: u64,
    pub refs: bool,
    pub worktree: bool,
}

type Slot = Mutex<Option<Arc<RepoSession>>>;

pub struct Sessions {
    slots: Mutex<HashMap<PathBuf, Arc<Slot>>>,
    filters_file: PathBuf,
    /// Serialises read-modify-write of the filters file.
    filters_lock: Mutex<()>,
    #[allow(dead_code)] // first caller arrives with the file watcher
    on_event: Arc<dyn Fn(RepoChangedEvent) + Send + Sync>,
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
            #[cfg(test)]
            builds: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Builds the session once per root, even under concurrent calls. The global map lock is
    /// not held during the build, so other roots are never blocked; a failed build is not cached.
    pub fn get_or_open(&self, root: &Path) -> Result<Arc<RepoSession>, String> {
        let slot = self
            .slots
            .lock()
            .unwrap()
            .entry(root.to_path_buf())
            .or_default()
            .clone();
        let mut guard = slot.lock().unwrap();
        if let Some(s) = &*guard {
            return Ok(s.clone());
        }
        #[cfg(test)]
        self.builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let index = Arc::new(CommitIndex::load(root).map_err(|e| e.to_string())?);
        let filter = {
            let _l = self.filters_lock.lock().unwrap();
            load_filters(&self.filters_file).remove(&key(root)).unwrap_or_default()
        };
        let view = GraphView::build(&index, &filter);
        let session = Arc::new(RepoSession {
            root: root.to_path_buf(),
            graph: RwLock::new(Arc::new(GraphState { index, view, filter, generation: 0 })),
            update: Mutex::new(()),
        });
        *guard = Some(session.clone());
        Ok(session)
    }

    pub fn close(&self, root: &Path) {
        self.slots.lock().unwrap().remove(root);
    }

    /// Rebuilds the view for `filter` (generation + 1) and persists it.
    pub fn set_filter(&self, root: &Path, filter: GraphFilter) -> Result<Arc<GraphState>, String> {
        let session = self.get_or_open(root)?;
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

    #[allow(dead_code)] // first caller arrives with the file watcher
    /// Reloads the index from disk, keeps the filter, generation + 1.
    pub fn rebuild(&self, root: &Path) -> Result<Arc<GraphState>, String> {
        let session = self.get_or_open(root)?;
        let _u = session.update.lock().unwrap();
        let cur = session.graph.read().unwrap().clone();
        let index = Arc::new(CommitIndex::load(root).map_err(|e| e.to_string())?);
        let view = GraphView::build(&index, &cur.filter);
        let next = Arc::new(GraphState {
            index,
            view,
            filter: cur.filter.clone(),
            generation: cur.generation + 1,
        });
        *session.graph.write().unwrap() = next.clone();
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
    use std::sync::atomic::Ordering;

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
            let t1 = std::thread::spawn(move || s1.get_or_open(&p1).unwrap());
            let t2 = std::thread::spawn(move || s2.get_or_open(&p2).unwrap());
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
        let sess = s.get_or_open(repo.path()).unwrap();
        assert_eq!(sess.graph.read().unwrap().generation, 0);
        let filter = GraphFilter { solo: vec![], hidden: vec!["refs/heads/nope".into()] };
        let g = s.set_filter(repo.path(), filter.clone()).unwrap();
        assert_eq!(g.generation, 1);

        let s2 = sessions(&file);
        let sess2 = s2.get_or_open(repo.path()).unwrap();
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
        let sess = s.get_or_open(repo.path()).unwrap();
        assert_eq!(sess.graph.read().unwrap().filter, GraphFilter::default());
    }

    #[test]
    fn close_drops_session() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        s.get_or_open(repo.path()).unwrap();
        s.close(repo.path());
        s.get_or_open(repo.path()).unwrap();
        assert_eq!(s.builds.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn open_of_non_repo_fails_with_message() {
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let err = s.get_or_open(dir.path()).err().unwrap();
        assert!(!err.is_empty());
        // a failure is not cached: the next call tries again
        assert!(s.get_or_open(dir.path()).is_err());
        assert_eq!(s.builds.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn rebuild_picks_up_new_commit() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let sess = s.get_or_open(repo.path()).unwrap();
        let g0 = sess.graph.read().unwrap().clone();
        let sha = repo.commit("two", &[("a", "2")]);
        let g1 = s.rebuild(repo.path()).unwrap();
        assert_eq!(g1.generation, g0.generation + 1);
        let rows = g1.view.rows(&g1.index, 0, 1);
        assert_eq!(rows[0].sha, sha);
    }

    #[test]
    fn row_of_accepts_full_sha_and_prefix() {
        let repo = TestRepo::new();
        let first = repo.commit("one", &[("a", "1")]);
        let second = repo.commit("two", &[("a", "2")]);
        let dir = tempfile::tempdir().unwrap();
        let s = sessions(&dir.path().join("view-state.json"));
        let sess = s.get_or_open(repo.path()).unwrap();
        let g = sess.graph.read().unwrap().clone();
        assert_eq!(g.row_of(&second), Some(0));
        assert_eq!(g.row_of(&first), Some(1));
        assert_eq!(g.row_of(&second[..7]), Some(0));
        assert_eq!(g.row_of("zzzz"), None);
        assert_eq!(g.row_of(&second[..3]), None);
        assert_eq!(g.row_of(&"0".repeat(40)), None);
    }
}
