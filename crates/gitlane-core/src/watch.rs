//! Live refresh: which file-system changes matter, debouncing bursts, and the repo watcher.
//!
//! The watcher runs FSEvents on the repo (recursive), classifies every reported path, and
//! calls back once per burst with what changed: refs (the graph must be rebuilt) or the
//! working copy (Phase 2's status). Ignored paths (`node_modules/`, build output) never count,
//! so they neither trigger nor prolong a burst.

use crate::runner::{Access, GitRunner};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::{EventKindMask, RecursiveMode, Watcher};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// A burst ends after this long without a relevant change...
pub const QUIET: Duration = Duration::from_millis(300);
/// ...or this long after its first change, whichever comes first.
pub const MAX: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub refs: bool,
    pub worktree: bool,
}

impl Changes {
    pub const REFS: Changes = Changes { refs: true, worktree: false };
    pub const WORKTREE: Changes = Changes { refs: false, worktree: true };

    pub fn merge(self, other: Changes) -> Changes {
        Changes { refs: self.refs || other.refs, worktree: self.worktree || other.worktree }
    }

    pub fn is_empty(self) -> bool {
        !self.refs && !self.worktree
    }
}

/// The repo's ignore rules: the root `.gitignore`, `info/exclude` and `core.excludesFile`.
/// Nested `.gitignore` files are not read in Phase 1.
pub struct IgnoreMatcher {
    root: PathBuf,
    rules: Gitignore,
}

/// `path` as git prints it (relative to `root` or absolute), made absolute.
fn absolute(root: &Path, out: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(out);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| root.join(line))
}

impl IgnoreMatcher {
    pub fn load(runner: &GitRunner, root: &Path, git_dir: &Path) -> IgnoreMatcher {
        let read = |args: &[&str]| runner.run(root, args, Access::Read).ok().and_then(|o| absolute(root, &o.stdout));
        // A linked worktree reads `info/exclude` from the common dir; git knows where.
        let exclude = read(&["rev-parse", "--git-path", "info/exclude"]).unwrap_or_else(|| git_dir.join("info/exclude"));
        let global = read(&["config", "--path", "--get", "core.excludesFile"]);

        let mut builder = GitignoreBuilder::new(root);
        for file in [Some(root.join(".gitignore")), Some(exclude), global].into_iter().flatten() {
            if file.is_file() {
                if let Some(e) = builder.add(&file) {
                    log::warn!("ignore rules in {}: {e}", file.display());
                }
            }
        }
        let rules = builder.build().unwrap_or_else(|e| {
            log::warn!("ignore rules for {}: {e}", root.display());
            Gitignore::empty()
        });
        IgnoreMatcher { root: root.to_path_buf(), rules }
    }

    /// Whether `path` (or a folder above it) is ignored. Paths outside the repo are not.
    pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        path.starts_with(&self.root) && self.rules.matched_path_or_any_parents(path, is_dir).is_ignore()
    }
}

/// A path inside the git dir or the common dir, relative to it.
fn classify_git(rel: &Path) -> Changes {
    if rel.extension().is_some_and(|e| e == "lock") {
        return Changes::default();
    }
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(p) => Some(p.to_str().unwrap_or("")),
            _ => None,
        })
        .collect();
    match parts.as_slice() {
        ["HEAD"] | ["packed-refs"] | ["refs", ..] | ["logs", "refs", "stash"] => Changes::REFS,
        // Another worktree's index changes on every `git status` there; nothing we show.
        ["worktrees", _, "index"] => Changes::default(),
        ["worktrees", ..] => Changes::REFS,
        ["index"] => Changes::WORKTREE,
        // An operation (merge, rebase, cherry-pick, revert) started or ended.
        ["MERGE_HEAD"] | ["CHERRY_PICK_HEAD"] | ["REVERT_HEAD"] | ["rebase-merge", ..]
        | ["rebase-apply", ..] | ["sequencer", ..] => Changes::WORKTREE,
        _ => Changes::default(),
    }
}

pub fn classify(root: &Path, git_dir: &Path, common_dir: &Path, path: &Path, ignore: &IgnoreMatcher) -> Changes {
    if let Ok(rel) = path.strip_prefix(git_dir) {
        return classify_git(rel);
    }
    if let Ok(rel) = path.strip_prefix(common_dir) {
        return classify_git(rel);
    }
    if path == root || !path.starts_with(root) {
        return Changes::default();
    }
    let ignored = match std::fs::metadata(path) {
        Ok(m) => ignore.is_ignored(path, m.is_dir()),
        // Gone (e.g. `rm -rf node_modules`): ignored if a rule matches it as a file or a folder.
        Err(_) => ignore.is_ignored(path, false) || ignore.is_ignored(path, true),
    };
    if ignored {
        Changes::default()
    } else {
        Changes::WORKTREE
    }
}

/// A burst is due `quiet` after its last change, or `max` after its first.
pub struct Debounce {
    quiet: Duration,
    max: Duration,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debounce {
    pub fn new(quiet: Duration, max: Duration) -> Debounce {
        Debounce { quiet, max, first: None, last: None }
    }

    pub fn push(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    pub fn due(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|at| now >= at)
    }

    /// Forget the burst (after reporting it).
    pub fn take(&mut self) {
        self.first = None;
        self.last = None;
    }

    /// When the current burst becomes due; `None` when there is none.
    fn deadline(&self) -> Option<Instant> {
        Some((self.last? + self.quiet).min(self.first? + self.max))
    }
}

enum Msg {
    Fs(notify::Result<notify::Event>),
    Stop,
}

/// Watches one repo until dropped. Dropping stops FSEvents and joins the watcher thread, so no
/// callback runs afterwards.
pub struct RepoWatcher {
    fs: Option<notify::RecommendedWatcher>,
    tx: mpsc::Sender<Msg>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for RepoWatcher {
    fn drop(&mut self) {
        drop(self.fs.take());
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            // Dropped from inside the callback: the thread ends on the Stop just sent.
            if t.thread().id() != thread::current().id() {
                let _ = t.join();
            }
        }
    }
}

struct Paths {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

/// Watch `root` (and the common dir / git dir when they live outside it). `on_change` runs on
/// the watcher's own thread, once per debounced burst of relevant changes.
pub fn watch_repo(
    runner: &GitRunner,
    root: &Path,
    git_dir: &Path,
    common_dir: &Path,
    on_change: Box<dyn Fn(Changes) + Send>,
) -> Result<RepoWatcher, String> {
    // FSEvents reports real paths (/private/var/..., not /var/...).
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let paths = Paths { root: canon(root), git_dir: canon(git_dir), common_dir: canon(common_dir) };
    let ignore = IgnoreMatcher::load(runner, &paths.root, &paths.git_dir);
    let mut extra = Vec::new();
    if !paths.common_dir.starts_with(&paths.root) {
        extra.push(paths.common_dir.clone());
    }
    if !paths.git_dir.starts_with(&paths.root) && !paths.git_dir.starts_with(&paths.common_dir) {
        extra.push(paths.git_dir.clone());
    }
    let watched = paths.root.clone();

    let (tx, rx) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("gitlane-watch".into())
        .spawn(move || run(rx, paths, ignore, on_change))
        .map_err(|e| e.to_string())?;
    // From here on, an early return drops `w`, which stops the thread.
    let mut w = RepoWatcher { fs: None, tx: tx.clone(), thread: Some(thread) };
    let config = notify::Config::default().with_event_kinds(EventKindMask::CORE);
    let mut fs = notify::RecommendedWatcher::new(
        move |res| {
            let _ = tx.send(Msg::Fs(res));
        },
        config,
    )
    .map_err(|e| e.to_string())?;
    for dir in std::iter::once(&watched).chain(&extra) {
        fs.watch(dir, RecursiveMode::Recursive).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    w.fs = Some(fs);
    Ok(w)
}

fn run(rx: mpsc::Receiver<Msg>, p: Paths, ignore: IgnoreMatcher, on_change: Box<dyn Fn(Changes) + Send>) {
    let mut debounce = Debounce::new(QUIET, MAX);
    let mut pending = Changes::default();
    loop {
        let msg = match debounce.deadline() {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Fs(Ok(event))) => {
                let c = if event.need_rescan() {
                    // The kernel dropped events: anything may have changed.
                    Changes { refs: true, worktree: true }
                } else {
                    event.paths.iter().fold(Changes::default(), |acc, path| {
                        acc.merge(classify(&p.root, &p.git_dir, &p.common_dir, path, &ignore))
                    })
                };
                if !c.is_empty() {
                    pending = pending.merge(c);
                    debounce.push(Instant::now());
                }
            }
            Ok(Msg::Fs(Err(e))) => log::warn!("file watcher on {}: {e}", p.root.display()),
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if debounce.due(Instant::now()) {
            debounce.take();
            on_change(std::mem::take(&mut pending));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::TestRepo;
    use std::path::PathBuf;
    use std::sync::mpsc;

    fn real_runner() -> GitRunner {
        let env: Env = std::env::vars().collect();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn canon(p: &Path) -> PathBuf {
        std::fs::canonicalize(p).unwrap()
    }

    const NONE: Changes = Changes { refs: false, worktree: false };
    const REFS: Changes = Changes { refs: true, worktree: false };
    const WORKTREE: Changes = Changes { refs: false, worktree: true };

    #[test]
    fn classify_table() {
        let repo = TestRepo::new_in("main");
        repo.commit("one", &[(".gitignore", "node_modules/\n")]);
        let root = canon(repo.path());
        let git = root.join(".git");
        let ignore = IgnoreMatcher::load(&real_runner(), &root, &git);
        let cases: &[(&str, Changes)] = &[
            (".git/HEAD", REFS),
            (".git/refs/heads/x", REFS),
            (".git/packed-refs", REFS),
            (".git/logs/refs/stash", REFS),
            (".git/worktrees/wt/HEAD", REFS),
            (".git/worktrees/wt/index", NONE), // another worktree's `git status`
            (".git/objects/ab/cd", NONE),
            (".git/refs/heads/x.lock", NONE),
            (".git/HEAD.lock", NONE),
            (".git/logs/HEAD", NONE),
            (".git/FETCH_HEAD", NONE),
            (".git/index", WORKTREE),
            (".git/MERGE_HEAD", WORKTREE),
            (".git/CHERRY_PICK_HEAD", WORKTREE),
            (".git/rebase-merge/msgnum", WORKTREE),
            (".git/sequencer/todo", WORKTREE),
            (".git/MERGE_HEAD.lock", NONE),
            ("src/a.ts", WORKTREE),
            (".gitignore", WORKTREE),
            ("node_modules/x/y.js", NONE),
            ("node_modules", NONE), // the folder itself, already deleted
        ];
        for (rel, want) in cases {
            let got = classify(&root, &git, &git, &root.join(rel), &ignore);
            assert_eq!(got, *want, "{rel}");
        }
        // Outside the repo entirely: nothing.
        assert_eq!(classify(&root, &git, &git, Path::new("/elsewhere/x"), &ignore), NONE);

        // A linked worktree: its own HEAD/index live in <common>/worktrees/<name>, refs in common.
        let wt_path = repo.dir.path().join("wt");
        repo.git(&["worktree", "add", "-b", "wt", wt_path.to_str().unwrap()]);
        let wt = canon(&wt_path);
        let wt_git = git.join("worktrees/wt");
        let wt_ignore = IgnoreMatcher::load(&real_runner(), &wt, &wt_git);
        let wt_cases: &[(PathBuf, Changes)] = &[
            (git.join("refs/heads/x"), REFS),
            (git.join("packed-refs"), REFS),
            (git.join("objects/ab/cd"), NONE),
            (wt_git.join("HEAD"), REFS),
            (wt_git.join("index"), WORKTREE),
            (wt.join("src/a.ts"), WORKTREE),
            (wt.join("node_modules/a.js"), NONE),
            (root.join("src/a.ts"), NONE), // the main worktree's files are not this tab's
        ];
        for (path, want) in wt_cases {
            assert_eq!(classify(&wt, &wt_git, &git, path, &wt_ignore), *want, "{}", path.display());
        }
    }

    #[test]
    fn ignore_matcher_reads_info_exclude() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let root = canon(repo.path());
        std::fs::write(root.join(".git/info/exclude"), "*.log\n").unwrap();
        let ignore = IgnoreMatcher::load(&real_runner(), &root, &root.join(".git"));
        assert!(ignore.is_ignored(&root.join("debug.log"), false));
        assert!(!ignore.is_ignored(&root.join("debug.txt"), false));
        assert!(!ignore.is_ignored(Path::new("/elsewhere/debug.txt"), false));
    }

    #[test]
    fn debounce_quiet_and_max() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut d = Debounce::new(Duration::from_millis(300), Duration::from_secs(2));
        assert!(!d.due(ms(0)));
        for t in [0, 100, 200] {
            d.push(ms(t));
        }
        assert!(!d.due(ms(450)));
        assert!(d.due(ms(500)));
        d.take();
        assert!(!d.due(ms(5000)));

        let base = 10_000;
        let mut t = 0;
        while t < 2000 {
            d.push(ms(base + t));
            assert!(!d.due(ms(base + t)), "due early at {t}");
            t += 100;
        }
        d.push(ms(base + 2000));
        assert!(d.due(ms(base + 2000)));
    }

    /// A watcher on `repo` whose callbacks arrive on the returned channel, warmed up so that
    /// FSEvents is delivering before the test mutates anything.
    fn watch(repo: &TestRepo) -> (RepoWatcher, mpsc::Receiver<Changes>) {
        let root = canon(repo.path());
        let git = root.join(".git");
        let (tx, rx) = mpsc::channel();
        let w = watch_repo(&real_runner(), &root, &git, &git, Box::new(move |c| {
            let _ = tx.send(c);
        }))
        .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        while rx.try_recv().is_ok() {}
        (w, rx)
    }

    /// Waits up to `timeout` for a callback matching `pred`.
    fn wait_for(rx: &mpsc::Receiver<Changes>, timeout: Duration, pred: impl Fn(Changes) -> bool) -> bool {
        let end = Instant::now() + timeout;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(c) if pred(c) => return true,
                Ok(_) => continue,
                Err(_) => return false,
            }
        }
        false
    }

    #[test]
    fn watcher_reports_branch_creation() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let (w, rx) = watch(&repo);
        repo.branch("new");
        assert!(wait_for(&rx, Duration::from_secs(3), |c| c.refs), "no refs change reported");
        drop(w);
    }

    #[test]
    fn watcher_ignores_gitignored_dirs() {
        let repo = TestRepo::new();
        repo.commit("one", &[(".gitignore", "node_modules/\n")]);
        let (w, rx) = watch(&repo);
        let nm = repo.path().join("node_modules");
        std::fs::create_dir_all(&nm).unwrap();
        std::fs::write(nm.join("a.js"), "x").unwrap();
        match rx.recv_timeout(Duration::from_secs(1)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            other => panic!("unexpected callback: {other:?}"),
        }
        drop(w);
    }

    #[test]
    fn burst_of_ref_changes_coalesces() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let (w, rx) = watch(&repo);
        for i in 0..20 {
            repo.branch(&format!("b{i}"));
        }
        let end = Instant::now() + Duration::from_secs(3);
        let mut calls = Vec::new();
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(c) => calls.push(c),
                Err(_) => break,
            }
        }
        assert!(calls.iter().any(|c| c.refs), "no refs change reported: {calls:?}");
        assert!(calls.len() <= 2, "{} callbacks: {calls:?}", calls.len());
        drop(w);
    }

    #[test]
    fn dropping_the_watcher_stops_callbacks() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a", "1")]);
        let (w, rx) = watch(&repo);
        drop(w);
        repo.branch("after");
        // The callback (and with it the sender) is gone once the watcher thread has stopped.
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }
}
