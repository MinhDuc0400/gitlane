//! Graph view: solo/hide filtering of the commit index, lane layout over the
//! visible commits, rows by range, and commit search.

use crate::index::{CommitIndex, RefLabel};
use crate::layout::{Layout, Segment};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Most rows one `rows` call returns.
pub const MAX_ROWS: usize = 1000;

const NOT_VISIBLE: u32 = u32::MAX;

/// `RefLabel.full` values.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphFilter {
    pub solo: Vec<String>,
    pub hidden: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct GraphRow {
    pub row: u32,
    pub sha: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
    pub refs: Vec<RefLabel>,
    pub is_head: bool,
    pub lane: u16,
    pub color: u16,
    pub segments: Vec<Segment>,
}

/// The visible part of a `CommitIndex`. Holds no reference to it; every
/// method that needs commit data takes the index it was built from.
pub struct GraphView {
    /// Index position of the commit at each view row.
    commits: Vec<u32>,
    /// View row of each index position, `NOT_VISIBLE` when filtered out.
    row_of: Vec<u32>,
    layout: Layout,
    hidden: HashSet<String>,
}

impl GraphView {
    pub fn build(index: &CommitIndex, filter: &GraphFilter) -> GraphView {
        let n = index.len();
        let solo: HashSet<&str> = filter.solo.iter().map(String::as_str).collect();
        let hidden: HashSet<String> = filter.hidden.iter().cloned().collect();

        let mut visible = vec![false; n];
        for (label, commit) in index.ref_tips() {
            let wanted = solo.is_empty() || solo.contains(label.full.as_str());
            if wanted && !hidden.contains(&label.full) {
                visible[*commit as usize] = true;
            }
        }
        // Children come before parents in index order, so one pass reaches all ancestors.
        for i in 0..n {
            if visible[i] {
                for &p in index.parents(i as u32) {
                    visible[p as usize] = true;
                }
            }
        }

        let mut commits = Vec::new();
        let mut row_of = vec![NOT_VISIBLE; n];
        for (i, &v) in visible.iter().enumerate() {
            if v {
                row_of[i] = commits.len() as u32;
                commits.push(i as u32);
            }
        }

        let layout = Layout::compute(commits.len(), &mut |row, out| {
            for &p in index.parents(commits[row]) {
                let r = row_of[p as usize];
                if r != NOT_VISIBLE {
                    out.push(r as usize);
                }
            }
        });

        GraphView {
            commits,
            row_of,
            layout,
            hidden,
        }
    }

    pub fn len(&self) -> usize {
        self.commits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }

    pub fn width(&self) -> u16 {
        self.layout.width()
    }

    /// Up to `min(count, 1000)` rows starting at `start`; out-of-range yields fewer.
    pub fn rows(&self, index: &CommitIndex, start: usize, count: usize) -> Vec<GraphRow> {
        let end = start.saturating_add(count.min(MAX_ROWS)).min(self.len());
        if start >= end {
            return Vec::new();
        }
        let head = index.head();
        (start..end)
            .map(|row| {
                let c = self.commits[row];
                let (lane, color) = self.layout.node(row);
                GraphRow {
                    row: row as u32,
                    sha: index.hex(c),
                    summary: index.summary(c).to_string(),
                    author: index.author(c).to_string(),
                    time: index.author_time(c),
                    refs: index
                        .refs(c)
                        .iter()
                        .filter(|l| !self.hidden.contains(&l.full))
                        .cloned()
                        .collect(),
                    is_head: head == Some(c),
                    lane,
                    color,
                    segments: self.layout.segments(row).to_vec(),
                }
            })
            .collect()
    }

    /// View row of the commit at index position `commit`, if visible.
    pub fn row_of_commit(&self, commit: u32) -> Option<usize> {
        match self.row_of.get(commit as usize) {
            Some(&r) if r != NOT_VISIBLE => Some(r as usize),
            _ => None,
        }
    }

    /// Rows whose summary contains `query` (case-insensitive), or whose sha starts
    /// with it when it is 4-40 hex digits. Ascending, no duplicates.
    pub fn find(&self, index: &CommitIndex, query: &str) -> Vec<u32> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let by_sha = (4..=40).contains(&q.len()) && q.bytes().all(|b| b.is_ascii_hexdigit());
        self.commits
            .iter()
            .enumerate()
            .filter(|&(_, &c)| {
                index.summary(c).to_lowercase().contains(&q)
                    || (by_sha && index.hex(c).starts_with(&q))
            })
            .map(|(row, _)| row as u32)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TestRepo;

    fn load(repo: &TestRepo) -> CommitIndex {
        CommitIndex::load(repo.path()).expect("load index")
    }

    fn filter(solo: &[&str], hidden: &[&str]) -> GraphFilter {
        GraphFilter {
            solo: solo.iter().map(|s| s.to_string()).collect(),
            hidden: hidden.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn summaries(v: &GraphView, idx: &CommitIndex) -> Vec<String> {
        v.rows(idx, 0, 1000)
            .into_iter()
            .map(|r| r.summary)
            .collect()
    }

    /// main: A <- B (checked out), branch f from A: F1 <- F2.
    fn fork_repo() -> TestRepo {
        let r = TestRepo::new();
        r.commit_at("A", &[("a", "1")], 100);
        r.branch("f");
        r.commit_at("B", &[("b", "1")], 200);
        r.checkout("f");
        r.commit_at("F1", &[("f1", "1")], 300);
        r.commit_at("F2", &[("f2", "1")], 400);
        r.checkout("main");
        r
    }

    #[test]
    fn unfiltered_view_matches_index() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &GraphFilter::default());
        assert_eq!(v.len(), idx.len());
        let rows = v.rows(&idx, 0, 2);
        assert_eq!(rows.len(), 2);
        let layout = Layout::compute(idx.len(), &mut |row, out| {
            out.extend(idx.parents(row as u32).iter().map(|&p| p as usize));
        });
        for (i, row) in rows.iter().enumerate() {
            let c = i as u32;
            assert_eq!(row.row, c);
            assert_eq!(row.sha, idx.hex(c));
            assert_eq!(row.summary, idx.summary(c));
            assert_eq!(row.author, idx.author(c));
            assert_eq!(row.time, idx.author_time(c));
            assert_eq!(row.refs, idx.refs(c));
            assert_eq!(row.is_head, idx.head() == Some(c));
            assert_eq!((row.lane, row.color), layout.node(i));
            assert_eq!(row.segments, layout.segments(i));
        }
        assert_eq!(v.width(), layout.width());
        assert_eq!(
            rows.iter().filter(|r| r.is_head).count(),
            (idx.head().unwrap() < 2) as usize
        );
    }

    #[test]
    fn rows_range_is_clamped() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &GraphFilter::default());
        let n = v.len();
        assert_eq!(v.rows(&idx, n - 1, 50).len(), 1);
        assert!(v.rows(&idx, n + 5, 10).is_empty());
        assert!(v.rows(&idx, usize::MAX, usize::MAX).is_empty());
        assert!(v.rows(&idx, 0, 5000).len() <= MAX_ROWS);
    }

    #[test]
    fn row_cap_is_1000() {
        let r = TestRepo::new();
        for i in 0..1005 {
            r.commit_at(&format!("c{i}"), &[], 1000 + i);
        }
        let idx = load(&r);
        let v = GraphView::build(&idx, &GraphFilter::default());
        assert_eq!(v.rows(&idx, 0, 5000).len(), 1000);
        assert_eq!(v.rows(&idx, 1000, 5000).len(), 5);
    }

    #[test]
    fn solo_shows_only_reachable_commits() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &filter(&["refs/heads/f"], &[]));
        assert_eq!(summaries(&v, &idx), ["F2", "F1", "A"]);
        let rows = v.rows(&idx, 0, 10);
        assert!(rows
            .iter()
            .all(|row| row.refs.iter().all(|l| l.full != "refs/heads/main")));
        assert!(rows[0].refs.iter().any(|l| l.full == "refs/heads/f"));
        assert!(rows.iter().all(|row| !row.is_head));
    }

    #[test]
    fn hide_drops_only_exclusive_commits() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &filter(&[], &["refs/heads/f"]));
        assert_eq!(summaries(&v, &idx), ["B", "A"]);
        assert!(v
            .rows(&idx, 0, 10)
            .iter()
            .all(|row| row.refs.iter().all(|l| l.full != "refs/heads/f")));

        let v = GraphView::build(&idx, &filter(&[], &["refs/heads/main"]));
        assert_eq!(summaries(&v, &idx), ["F2", "F1", "A"]);
    }

    #[test]
    fn hidden_label_is_not_shown_on_visible_commit() {
        let r = TestRepo::new();
        r.commit_at("A", &[("a", "1")], 100);
        r.branch("twin");
        let idx = load(&r);
        let v = GraphView::build(&idx, &filter(&[], &["refs/heads/twin"]));
        let rows = v.rows(&idx, 0, 10);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].refs.iter().all(|l| l.full != "refs/heads/twin"));
        assert!(rows[0].refs.iter().any(|l| l.full == "refs/heads/main"));
    }

    #[test]
    fn solo_of_deleted_branch_gives_empty_view() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &filter(&["refs/heads/gone"], &[]));
        assert_eq!(v.len(), 0);
        assert!(v.rows(&idx, 0, 10).is_empty());
        // Unknown hidden names are ignored.
        let v = GraphView::build(&idx, &filter(&[], &["refs/heads/gone"]));
        assert_eq!(v.len(), idx.len());
    }

    #[test]
    fn find_by_message_case_insensitive() {
        let r = TestRepo::new();
        r.commit_at("Fix login", &[("a", "1")], 100);
        r.commit_at("add LOGIN test", &[("b", "1")], 200);
        r.commit_at("other", &[("c", "1")], 300);
        let idx = load(&r);
        let v = GraphView::build(&idx, &GraphFilter::default());
        assert_eq!(v.find(&idx, "login"), [1, 2]);
        assert_eq!(v.find(&idx, " LOGIN "), [1, 2]);
        assert!(v.find(&idx, "  ").is_empty());
        assert!(v.find(&idx, "").is_empty());
    }

    #[test]
    fn find_by_sha_prefix() {
        let r = TestRepo::new();
        r.commit_at("alpha", &[("a", "1")], 100);
        let sha = r.commit_at("beta", &[("b", "1")], 200);
        let idx = load(&r);
        let v = GraphView::build(&idx, &GraphFilter::default());
        assert_eq!(v.find(&idx, &sha[..7]), [0]);
        assert_eq!(v.find(&idx, &sha[..7].to_uppercase()), [0]);
        // 3 chars is not a sha prefix, and "beta" matches no sha.
        assert!(v
            .find(&idx, &sha[..3])
            .iter()
            .all(|&row| v.rows(&idx, row as usize, 1)[0].summary.contains(&sha[..3])));
        assert_eq!(v.find(&idx, "beta"), [0]);
    }

    #[test]
    fn find_unions_sha_and_message_without_duplicates() {
        let r = TestRepo::new();
        r.commit_at("first", &[("a", "1")], 100);
        let sha = r.commit_at("second", &[("b", "1")], 200);
        let idx = load(&r);
        // Message of the first commit (row 1) is exactly the sha prefix of the second (row 0).
        r.commit_at(&sha[..6], &[("c", "1")], 300);
        let idx2 = load(&r);
        let v = GraphView::build(&idx2, &GraphFilter::default());
        assert_eq!(v.find(&idx2, &sha[..6]), [0, 1]);
        drop(idx);
    }

    #[test]
    fn find_ignores_hidden_commits() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &filter(&[], &["refs/heads/f"]));
        assert!(v.find(&idx, "F1").is_empty());
        assert_eq!(v.find(&idx, "B").len(), 1);
    }

    #[test]
    fn row_of_commit_respects_filter() {
        let r = fork_repo();
        let idx = load(&r);
        let v = GraphView::build(&idx, &filter(&[], &["refs/heads/f"]));
        let hidden = (0..idx.len() as u32)
            .find(|&c| idx.summary(c) == "F2")
            .unwrap();
        let b = (0..idx.len() as u32)
            .find(|&c| idx.summary(c) == "B")
            .unwrap();
        assert_eq!(v.row_of_commit(hidden), None);
        assert_eq!(v.row_of_commit(b), Some(0));
        assert_eq!(v.row_of_commit(9999), None);
    }

    #[test]
    #[ignore]
    fn perf_synthetic_100k() {
        let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
            eprintln!("HOME/USERPROFILE not set; skipping");
            return;
        };
        let path = std::path::Path::new(&home).join("code/.gitlane-fixtures/synthetic-100k");
        if !path.exists() {
            eprintln!("fixture missing at {}; skipping", path.display());
            return;
        }
        let idx = CommitIndex::load(&path).expect("load fixture");
        let t = std::time::Instant::now();
        let v = GraphView::build(&idx, &GraphFilter::default());
        let ms_all = t.elapsed().as_secs_f64() * 1000.0;
        let solo = idx.ref_tips()[0].0.full.clone();
        let t = std::time::Instant::now();
        let s = GraphView::build(&idx, &filter(&[&solo], &[]));
        let ms_solo = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        let rows = v.rows(&idx, 0, 200);
        let ms_rows = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "perf_synthetic_100k: build unfiltered {ms_all:.1} ms (len {}, width {}), solo {solo} {ms_solo:.1} ms (len {}), rows(0,200) {ms_rows:.2} ms ({} rows)",
            v.len(), v.width(), s.len(), rows.len()
        );
    }
}
