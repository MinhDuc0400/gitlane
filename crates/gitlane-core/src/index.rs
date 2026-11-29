//! Compact in-memory index of every commit reachable from the repository's refs.

use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

pub type Oid = [u8; 20];

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch,
    Tag,
    DetachedHead,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct RefLabel {
    pub full: String,
    pub name: String,
    pub kind: RefKind,
    pub is_head: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("{0}")]
    Open(String),
    #[error("SHA-256 repositories aren't supported yet")]
    Sha256Unsupported,
    #[error("{0}")]
    Read(String),
}

/// Every commit reachable from the walked refs, in graph-row order.
///
/// Row `i` follows git's `--date-order`: no commit before all of its children,
/// otherwise newest committer time first, ties broken by `Oid` ascending.
pub struct CommitIndex {
    oids: Vec<Oid>,
    /// Parents of row `i` are `parents[parent_offsets[i]..parent_offsets[i + 1]]`.
    parent_offsets: Vec<u32>,
    parents: Vec<u32>,
    author_ids: Vec<u32>,
    authors: Vec<String>,
    /// Summary of row `i` is `summaries[summary_offsets[i]..summary_offsets[i + 1]]`.
    summary_offsets: Vec<u32>,
    summaries: String,
    author_times: Vec<i64>,
    /// Rows sorted by their oid, for `position`.
    by_oid: Vec<u32>,
    labels: HashMap<u32, Vec<RefLabel>>,
    ref_tips: Vec<(RefLabel, u32)>,
    head: Option<u32>,
}

impl CommitIndex {
    /// Read refs and all commits reachable from them. Never spawns `git`.
    pub fn load(repo_path: &Path) -> Result<CommitIndex, IndexError> {
        Self::load_with(repo_path, true)
    }

    /// Like `load`; `prefetch_packs` is the cold-start read-ahead of pack files, worth it only
    /// on a session's first open (a rebuild finds them in the OS cache).
    pub fn load_with(repo_path: &Path, prefetch_packs: bool) -> Result<CommitIndex, IndexError> {
        let repo = open(repo_path)?;
        if prefetch_packs {
            self::prefetch_packs(&repo);
        }
        let tips = collect_tips(&repo)?;
        let walk = walk(&repo, &tips.refs)?;
        Ok(build(walk, tips))
    }

    pub fn len(&self) -> usize {
        self.oids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.oids.is_empty()
    }

    pub fn oid(&self, i: u32) -> &Oid {
        &self.oids[i as usize]
    }

    /// 40 lowercase hex digits.
    pub fn hex(&self, i: u32) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(40);
        for b in self.oid(i) {
            out.push(DIGITS[(b >> 4) as usize] as char);
            out.push(DIGITS[(b & 0xf) as usize] as char);
        }
        out
    }

    /// Rows of the parents present in the index, in commit parent order.
    pub fn parents(&self, i: u32) -> &[u32] {
        let i = i as usize;
        &self.parents[self.parent_offsets[i] as usize..self.parent_offsets[i + 1] as usize]
    }

    /// First line of the message, decoded lossily.
    pub fn summary(&self, i: u32) -> &str {
        let i = i as usize;
        &self.summaries[self.summary_offsets[i] as usize..self.summary_offsets[i + 1] as usize]
    }

    pub fn author(&self, i: u32) -> &str {
        &self.authors[self.author_ids[i as usize] as usize]
    }

    /// Author time, unix seconds.
    pub fn author_time(&self, i: u32) -> i64 {
        self.author_times[i as usize]
    }

    /// Labels at row `i`: HEAD (branch or detached), other local branches,
    /// remote branches, tags; each group by name.
    pub fn refs(&self, i: u32) -> &[RefLabel] {
        self.labels.get(&i).map_or(&[], Vec::as_slice)
    }

    /// Every label with its row, ordered like `refs` (group, then name), then by row.
    pub fn ref_tips(&self) -> &[(RefLabel, u32)] {
        &self.ref_tips
    }

    /// Row HEAD points to; `None` when unborn or not a commit.
    pub fn head(&self) -> Option<u32> {
        self.head
    }

    pub fn position(&self, oid: &Oid) -> Option<u32> {
        self.by_oid
            .binary_search_by(|&row| self.oids[row as usize].cmp(oid))
            .ok()
            .map(|k| self.by_oid[k])
    }

    /// Estimated heap use: capacities of the owned vectors, strings and maps.
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        fn label_bytes(l: &RefLabel) -> usize {
            l.full.capacity() + l.name.capacity()
        }
        let labels: usize = self.labels.capacity()
            * (size_of::<u32>() + size_of::<Vec<RefLabel>>() + 1)
            + self
                .labels
                .values()
                .map(|v| {
                    v.capacity() * size_of::<RefLabel>() + v.iter().map(label_bytes).sum::<usize>()
                })
                .sum::<usize>();
        let tips = self.ref_tips.capacity() * size_of::<(RefLabel, u32)>()
            + self
                .ref_tips
                .iter()
                .map(|(l, _)| label_bytes(l))
                .sum::<usize>();
        let authors = self.authors.capacity() * size_of::<String>()
            + self.authors.iter().map(String::capacity).sum::<usize>();
        self.oids.capacity() * size_of::<Oid>()
            + (self.parent_offsets.capacity()
                + self.parents.capacity()
                + self.author_ids.capacity()
                + self.summary_offsets.capacity()
                + self.by_oid.capacity())
                * size_of::<u32>()
            + self.author_times.capacity() * size_of::<i64>()
            + self.summaries.capacity()
            + authors
            + labels
            + tips
    }
}

fn open(repo_path: &Path) -> Result<gix::Repository, IndexError> {
    let repo = gix::open(repo_path).map_err(|e| {
        let text = error_text(&e);
        // Built with SHA-1 only, gix rejects `extensions.objectFormat = sha256` while
        // loading the config.
        if text.contains("extensions.objectFormat") && text.to_ascii_lowercase().contains("sha256")
        {
            IndexError::Sha256Unsupported
        } else {
            IndexError::Open(text)
        }
    })?;
    // Reached if another crate in the build enables gix's `sha256` feature.
    if repo.object_hash() != gix::hash::Kind::Sha1 {
        return Err(IndexError::Sha256Unsupported);
    }
    Ok(repo)
}

/// `e` with its causes, outermost first, joined by ": ".
pub(crate) fn error_text(e: &gix::Error) -> String {
    let mut out = String::new();
    for cause in e.iter_errors() {
        let text = cause.to_string();
        if !text.is_empty() && !out.contains(&text) {
            if !out.is_empty() {
                out.push_str(": ");
            }
            out.push_str(&text);
        }
    }
    out
}

fn read_err(e: impl std::fmt::Display) -> IndexError {
    IndexError::Read(e.to_string())
}

struct Tips {
    /// Every label with the commit it peels to, unsorted.
    refs: Vec<(RefLabel, Oid)>,
    head: Option<Oid>,
}

fn to_oid(id: &gix::oid) -> Oid {
    id.as_bytes().try_into().expect("SHA-1 ids are 20 bytes")
}

/// `id` if it names a commit; otherwise `None` (missing objects are logged).
fn commit_id(repo: &gix::Repository, id: gix::ObjectId, what: &str) -> Option<Oid> {
    match repo.try_find_header(id) {
        Ok(Some(h)) if h.kind() == gix::objs::Kind::Commit => Some(to_oid(&id)),
        Ok(Some(_)) => None,
        Ok(None) => {
            log::warn!("skipping {what}: object {id} is missing");
            None
        }
        Err(e) => {
            log::warn!("skipping {what}: {e}");
            None
        }
    }
}

fn collect_tips(repo: &gix::Repository) -> Result<Tips, IndexError> {
    let mut refs = Vec::new();
    let (head_branch, head) = match repo.head() {
        Ok(mut h) => {
            let branch = h.referent_name().map(|n| n.as_bstr().to_string());
            let detached = h.is_detached();
            let head = match h.try_peel_to_id() {
                Ok(id) => id.and_then(|id| commit_id(repo, id.detach(), "HEAD")),
                Err(e) => {
                    log::warn!("skipping HEAD: {e}");
                    None
                }
            };
            if let (true, Some(oid)) = (detached, head) {
                let label = RefLabel {
                    full: "HEAD".into(),
                    name: "HEAD".into(),
                    kind: RefKind::DetachedHead,
                    is_head: true,
                };
                refs.push((label, oid));
            }
            (branch, head)
        }
        Err(e) => {
            log::warn!("can't read HEAD: {e}");
            (None, None)
        }
    };

    let platform = repo.references().map_err(read_err)?;
    for r in platform.all().map_err(read_err)? {
        let mut r = match r {
            Ok(r) => r,
            Err(e) => {
                log::warn!("skipping unreadable ref: {e}");
                continue;
            }
        };
        let full = r.name().as_bstr().to_string();
        let (kind, name) = if let Some(n) = full.strip_prefix("refs/heads/") {
            (RefKind::LocalBranch, n)
        } else if let Some(n) = full.strip_prefix("refs/remotes/") {
            let symbolic = matches!(r.target(), gix::refs::TargetRef::Symbolic(_));
            if symbolic && n.ends_with("/HEAD") {
                continue;
            }
            (RefKind::RemoteBranch, n)
        } else if let Some(n) = full.strip_prefix("refs/tags/") {
            (RefKind::Tag, n)
        } else {
            continue;
        };
        let oid = match r.peel_to_id() {
            Ok(id) => commit_id(repo, id.detach(), &full),
            Err(e) => {
                log::warn!("skipping {full}: {e}");
                None
            }
        };
        if let Some(oid) = oid {
            let label = RefLabel {
                name: name.to_string(),
                kind,
                is_head: kind == RefKind::LocalBranch && head_branch.as_deref() == Some(&full),
                full,
            };
            refs.push((label, oid));
        }
    }
    Ok(Tips { refs, head })
}

/// Commits in discovery order, identified by a temporary id.
#[derive(Default)]
struct Walk {
    ids: gix::hashtable::HashMap<gix::ObjectId, u32>,
    oids: Vec<Oid>,
    /// False for ids seen only as a parent whose object is missing (shallow clones).
    present: Vec<bool>,
    commit_times: Vec<i64>,
    author_times: Vec<i64>,
    author_ids: Vec<u32>,
    authors: Vec<String>,
    /// (start, len) into `parents`.
    parent_spans: Vec<(u32, u32)>,
    parents: Vec<u32>,
    /// (start, len) into `summaries`.
    summary_spans: Vec<(u32, u32)>,
    summaries: String,
}

impl Walk {
    /// Temporary id of `id`, and whether it was new.
    fn intern(&mut self, id: gix::ObjectId) -> (u32, bool) {
        let next = self.oids.len() as u32;
        let mut new = false;
        let t = *self.ids.entry(id).or_insert_with(|| {
            new = true;
            next
        });
        if new {
            self.oids.push(to_oid(&id));
            self.present.push(false);
            self.commit_times.push(0);
            self.author_times.push(0);
            self.author_ids.push(0);
            self.parent_spans.push((0, 0));
            self.summary_spans.push((0, 0));
        }
        (t, new)
    }

    fn parents(&self, t: u32) -> &[u32] {
        let (start, len) = self.parent_spans[t as usize];
        &self.parents[start as usize..(start + len) as usize]
    }
}

fn walk(repo: &gix::Repository, tips: &[(RefLabel, Oid)]) -> Result<Walk, IndexError> {
    use gix::prelude::Find;
    let hash_kind = repo.object_hash();
    let mut w = Walk::default();
    let mut author_lookup: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut stack = Vec::new();
    for (_, oid) in tips {
        let (t, new) = w.intern(gix::ObjectId::from_bytes_or_panic(oid));
        if new {
            stack.push(t);
        }
    }
    let mut buf = Vec::new();
    while let Some(t) = stack.pop() {
        let id = gix::oid::from_bytes_unchecked(&w.oids[t as usize]).to_owned();
        let Some(data) = repo.objects.try_find(&id, &mut buf).map_err(read_err)? else {
            continue;
        };
        if data.kind != gix::objs::Kind::Commit {
            log::warn!("skipping {id}: expected a commit, found a {}", data.kind);
            continue;
        }
        let commit = gix::objs::CommitRef::from_bytes(data.data, hash_kind)
            .map_err(|e| IndexError::Read(format!("commit {id}: {e}")))?;

        let start = w.parents.len() as u32;
        for p in commit.parents() {
            let (pt, new) = w.intern(p);
            if new {
                stack.push(pt);
            }
            w.parents.push(pt);
        }
        let ti = t as usize;
        w.parent_spans[ti] = (start, w.parents.len() as u32 - start);
        w.present[ti] = true;
        w.commit_times[ti] = commit.committer().map_or(0, |s| s.seconds());

        let (name, time) = match commit.author() {
            Ok(author) => (author.name.trim_ascii(), author.seconds()),
            Err(_) => (&b""[..], 0),
        };
        w.author_times[ti] = time;
        w.author_ids[ti] = match author_lookup.get(name) {
            Some(&a) => a,
            None => {
                let a = w.authors.len() as u32;
                w.authors.push(String::from_utf8_lossy(name).into_owned());
                author_lookup.insert(name.to_vec(), a);
                a
            }
        };

        let summary = String::from_utf8_lossy(first_line(commit.message));
        let s_start = w.summaries.len() as u32;
        w.summaries.push_str(&summary);
        w.summary_spans[ti] = (s_start, summary.len() as u32);
    }
    Ok(w)
}

/// First non-blank line of a commit message, without trailing whitespace.
fn first_line(msg: &[u8]) -> &[u8] {
    let msg = match msg.iter().position(|b| !b.is_ascii_whitespace()) {
        Some(start) => &msg[start..],
        None => return &[],
    };
    let end = msg.iter().position(|&b| b == b'\n').unwrap_or(msg.len());
    msg[..end].trim_ascii_end()
}

/// Kahn's algorithm over child -> parent edges, newest committer time first,
/// ties by oid ascending. Returns temporary ids in row order.
fn date_order(w: &Walk) -> Vec<u32> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let n = w.oids.len();
    let mut children = vec![0u32; n];
    for t in 0..n as u32 {
        if w.present[t as usize] {
            for &p in w.parents(t) {
                children[p as usize] += 1;
            }
        }
    }
    let key = |t: u32| (w.commit_times[t as usize], Reverse(w.oids[t as usize]), t);
    let mut ready: BinaryHeap<_> = (0..n as u32)
        .filter(|&t| w.present[t as usize] && children[t as usize] == 0)
        .map(key)
        .collect();
    let mut order = Vec::with_capacity(n);
    while let Some((_, _, t)) = ready.pop() {
        order.push(t);
        for &p in w.parents(t) {
            let c = &mut children[p as usize];
            *c -= 1;
            if *c == 0 && w.present[p as usize] {
                ready.push(key(p));
            }
        }
    }
    order
}

fn build(w: Walk, tips: Tips) -> CommitIndex {
    let order = date_order(&w);
    let n = order.len();
    let mut row_of = vec![u32::MAX; w.oids.len()];
    for (row, &t) in order.iter().enumerate() {
        row_of[t as usize] = row as u32;
    }

    let mut oids = Vec::with_capacity(n);
    let mut parent_offsets = Vec::with_capacity(n + 1);
    let mut parents = Vec::with_capacity(w.parents.len());
    let mut author_ids = Vec::with_capacity(n);
    let mut author_times = Vec::with_capacity(n);
    let mut summary_offsets = Vec::with_capacity(n + 1);
    let mut summaries = String::with_capacity(w.summaries.len());
    parent_offsets.push(0);
    summary_offsets.push(0);
    for &t in &order {
        let ti = t as usize;
        oids.push(w.oids[ti]);
        parents.extend(
            w.parents(t)
                .iter()
                .map(|&p| row_of[p as usize])
                .filter(|&r| r != u32::MAX),
        );
        parent_offsets.push(parents.len() as u32);
        author_ids.push(w.author_ids[ti]);
        author_times.push(w.author_times[ti]);
        let (start, len) = w.summary_spans[ti];
        summaries.push_str(&w.summaries[start as usize..(start + len) as usize]);
        summary_offsets.push(summaries.len() as u32);
    }
    let mut by_oid: Vec<u32> = (0..n as u32).collect();
    by_oid.sort_unstable_by(|&a, &b| oids[a as usize].cmp(&oids[b as usize]));

    let row = |oid: &Oid| {
        w.ids
            .get(gix::oid::from_bytes_unchecked(oid))
            .map(|&t| row_of[t as usize])
            .filter(|&r| r != u32::MAX)
    };
    let mut ref_tips: Vec<(RefLabel, u32)> = tips
        .refs
        .into_iter()
        .filter_map(|(label, oid)| row(&oid).map(|r| (label, r)))
        .collect();
    ref_tips.sort_by(|(a, ra), (b, rb)| {
        (label_group(a), &a.name, ra).cmp(&(label_group(b), &b.name, rb))
    });
    let mut labels: HashMap<u32, Vec<RefLabel>> = HashMap::new();
    for (label, r) in &ref_tips {
        labels.entry(*r).or_default().push(label.clone());
    }
    let head = tips.head.as_ref().and_then(row);

    let mut authors = w.authors;
    authors.shrink_to_fit();
    parents.shrink_to_fit();
    CommitIndex {
        oids,
        parent_offsets,
        parents,
        author_ids,
        authors,
        summary_offsets,
        summaries,
        author_times,
        by_oid,
        labels,
        ref_tips,
        head,
    }
}

/// Sort group: HEAD (branch or detached), other local, remote, tags.
fn label_group(l: &RefLabel) -> u8 {
    match l.kind {
        _ if l.is_head => 0,
        RefKind::DetachedHead => 0,
        RefKind::LocalBranch => 1,
        RefKind::RemoteBranch => 2,
        RefKind::Tag => 3,
    }
}

/// Reads the repository's pack files front to back so the walk below finds them in the OS
/// page cache. Cold, the walk faults them in page by page in object order, which on a 100k
/// history costs ~700 ms more than one sequential read (~66 MiB here). Best effort: errors are
/// ignored, and packs beyond `PREFETCH_LIMIT` are left to the walk.
fn prefetch_packs(repo: &gix::Repository) {
    use std::io::Read;
    const PREFETCH_LIMIT: u64 = 512 * 1024 * 1024;
    let Ok(dir) = std::fs::read_dir(repo.common_dir().join("objects/pack")) else { return };
    let mut files: Vec<_> = dir
        .flatten()
        .filter(|e| matches!(e.path().extension().and_then(|x| x.to_str()), Some("idx" | "pack")))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.len())))
        .collect();
    files.sort();
    let mut budget = PREFETCH_LIMIT;
    let mut buf = vec![0u8; 1 << 20];
    for (path, len) in files {
        if len > budget {
            continue;
        }
        budget -= len;
        let Ok(mut f) = std::fs::File::open(path) else { continue };
        while matches!(f.read(&mut buf), Ok(n) if n > 0) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TestRepo;

    fn oid_of(hex: &str) -> Oid {
        let hex = hex.trim();
        assert_eq!(hex.len(), 40, "not a sha1: {hex:?}");
        let mut out = [0u8; 20];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }

    fn row(idx: &CommitIndex, hex: &str) -> u32 {
        idx.position(&oid_of(hex))
            .unwrap_or_else(|| panic!("{hex} not indexed"))
    }

    fn load(repo: &TestRepo) -> CommitIndex {
        CommitIndex::load(repo.path()).expect("load")
    }

    /// (name, kind, is_head) of every label at row `i`.
    fn labels(idx: &CommitIndex, i: u32) -> Vec<(String, RefKind, bool)> {
        idx.refs(i)
            .iter()
            .map(|l| (l.name.clone(), l.kind, l.is_head))
            .collect()
    }

    fn all_label_names(idx: &CommitIndex) -> Vec<String> {
        idx.ref_tips().iter().map(|(l, _)| l.name.clone()).collect()
    }

    #[test]
    fn linear_history_in_date_order() {
        let r = TestRepo::new();
        let a = r.commit_at("first", &[("a", "1")], 100);
        let b = r.commit_at("second", &[("a", "2")], 200);
        let c = r.commit_at("third\n\nbody text", &[("a", "3")], 300);
        let idx = load(&r);
        assert_eq!(idx.len(), 3);
        assert_eq!(row(&idx, &c), 0);
        assert_eq!(row(&idx, &b), 1);
        assert_eq!(row(&idx, &a), 2);
        assert_eq!(idx.parents(0), &[1]);
        assert_eq!(idx.parents(1), &[2]);
        assert_eq!(idx.parents(2), &[] as &[u32]);
        assert_eq!(idx.summary(0), "third");
        assert_eq!(idx.summary(2), "first");
        assert_eq!(idx.author(0), "Test User");
        assert_eq!(idx.author_time(0), 300);
        assert_eq!(idx.author_time(2), 100);
        assert_eq!(idx.head(), Some(0));
    }

    #[test]
    fn children_before_parents_even_with_skewed_clock() {
        let r = TestRepo::new();
        let parent = r.commit_at("parent", &[("a", "1")], 500);
        let child = r.commit_at("child", &[("a", "2")], 100);
        let idx = load(&r);
        assert!(row(&idx, &child) < row(&idx, &parent));
    }

    #[test]
    fn merge_order_and_parents() {
        let r = TestRepo::new();
        let a = r.commit_at("A", &[("a", "1")], 100);
        r.git(&["checkout", "-b", "f"]);
        let f = r.commit_at("F", &[("f", "1")], 200);
        r.checkout("main");
        let b = r.commit_at("B", &[("b", "1")], 300);
        let m = r.merge_at("f", "M", 400);
        let idx = load(&r);
        let rows: Vec<u32> = [&m, &b, &f, &a].iter().map(|h| row(&idx, h)).collect();
        assert_eq!(rows, vec![0, 1, 2, 3]);
        assert_eq!(idx.parents(0), &[1, 2]);
        assert_eq!(idx.summary(0), "M");
    }

    #[test]
    fn equal_times_break_ties_by_oid() {
        let r = TestRepo::new();
        r.commit_at("base", &[("a", "1")], 100);
        r.git(&["checkout", "-b", "x"]);
        let x = r.commit_at("x", &[("x", "1")], 200);
        r.checkout("main");
        let y = r.commit_at("y", &[("y", "1")], 200);
        let idx = load(&r);
        let (first, second) = if oid_of(&x) < oid_of(&y) {
            (&x, &y)
        } else {
            (&y, &x)
        };
        assert_eq!(row(&idx, first), 0);
        assert_eq!(row(&idx, second), 1);
    }

    #[test]
    fn labels_for_branches_tags_and_head() {
        let r = TestRepo::new();
        r.commit_at("base", &[("a", "1")], 100);
        r.git(&["checkout", "-b", "feat"]);
        let feat = r.commit_at("feat", &[("f", "1")], 200);
        r.git(&["tag", "-a", "v2", "-m", "release 2"]);
        r.checkout("main");
        let main = r.commit_at("main", &[("m", "1")], 300);
        r.git(&["tag", "v1"]);
        r.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        r.git(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ]);
        let idx = load(&r);

        let m = row(&idx, &main);
        assert_eq!(
            labels(&idx, m),
            vec![
                ("main".into(), RefKind::LocalBranch, true),
                ("origin/main".into(), RefKind::RemoteBranch, false),
                ("v1".into(), RefKind::Tag, false),
            ]
        );
        let fulls: Vec<&str> = idx.refs(m).iter().map(|l| l.full.as_str()).collect();
        assert_eq!(
            fulls,
            vec![
                "refs/heads/main",
                "refs/remotes/origin/main",
                "refs/tags/v1"
            ]
        );

        let f = row(&idx, &feat);
        assert_eq!(
            labels(&idx, f),
            vec![
                ("feat".into(), RefKind::LocalBranch, false),
                ("v2".into(), RefKind::Tag, false),
            ]
        );
        assert_eq!(idx.refs(f)[1].full, "refs/tags/v2");
        assert_eq!(idx.head(), Some(m));

        let tips: Vec<(String, u32)> = idx
            .ref_tips()
            .iter()
            .map(|(l, i)| (l.name.clone(), *i))
            .collect();
        assert_eq!(
            tips,
            vec![
                ("main".into(), m),
                ("feat".into(), f),
                ("origin/main".into(), m),
                ("v1".into(), m),
                ("v2".into(), f),
            ]
        );
    }

    #[test]
    fn detached_head_label() {
        let r = TestRepo::new();
        let first = r.commit_at("one", &[("a", "1")], 100);
        r.commit_at("two", &[("a", "2")], 200);
        r.git(&["checkout", "--detach", "HEAD~1"]);
        let idx = load(&r);
        let i = row(&idx, &first);
        assert_eq!(idx.head(), Some(i));
        let at = idx.refs(i);
        assert_eq!(at.len(), 1);
        assert_eq!(at[0].kind, RefKind::DetachedHead);
        assert_eq!(at[0].full, "HEAD");
        assert_eq!(at[0].name, "HEAD");
        assert!(idx
            .ref_tips()
            .iter()
            .all(|(l, _)| !(l.kind == RefKind::LocalBranch && l.is_head)));
    }

    #[test]
    fn empty_repo_has_no_rows() {
        let r = TestRepo::new();
        let idx = load(&r);
        assert_eq!(idx.len(), 0);
        assert_eq!(idx.head(), None);
        assert!(idx.ref_tips().is_empty());
    }

    #[test]
    fn unborn_branch_with_other_refs() {
        let r = TestRepo::new();
        r.commit_at("one", &[("a", "1")], 100);
        r.git(&["checkout", "--orphan", "fresh"]);
        let idx = load(&r);
        assert_eq!(idx.len(), 1);
        assert_eq!(idx.head(), None);
        assert_eq!(
            labels(&idx, 0),
            vec![("main".into(), RefKind::LocalBranch, false)]
        );
    }

    #[test]
    fn shallow_clone_loads() {
        let src = TestRepo::new_in("src");
        for t in 1..=5 {
            src.commit_at(&format!("c{t}"), &[("a", &t.to_string())], t * 100);
        }
        let dest = src.dir.path().join("shallow");
        let url = format!("file://{}", src.path().display());
        src.git(&["clone", "--depth", "2", &url, dest.to_str().unwrap()]);
        let idx = CommitIndex::load(&dest).expect("load shallow");
        assert_eq!(idx.len(), 2);
        assert_eq!(idx.parents(0), &[1]);
        assert_eq!(idx.parents(1), &[] as &[u32]);
        assert_eq!(idx.summary(1), "c4");
    }

    #[test]
    fn broken_ref_is_skipped() {
        let r = TestRepo::new();
        let a = r.commit_at("one", &[("a", "1")], 100);
        std::fs::write(
            r.path().join(".git/refs/heads/broken"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        let idx = load(&r);
        assert_eq!(idx.len(), 1);
        assert_eq!(row(&idx, &a), 0);
        assert!(!all_label_names(&idx).contains(&"broken".to_string()));
        assert!(all_label_names(&idx).contains(&"main".to_string()));
    }

    #[test]
    fn tag_to_tree_is_ignored() {
        let r = TestRepo::new();
        r.commit_at("one", &[("a", "1")], 100);
        r.git(&["tag", "treetag", "HEAD^{tree}"]);
        r.git(&["tag", "-a", "annotree", "-m", "tree", "HEAD^{tree}"]);
        let idx = load(&r);
        assert_eq!(idx.len(), 1);
        assert_eq!(all_label_names(&idx), vec!["main".to_string()]);
    }

    #[test]
    fn linked_worktree_sees_all_refs() {
        let r = TestRepo::new_in("repo");
        r.commit_at("one", &[("a", "1")], 100);
        r.git(&["worktree", "add", "../wt", "-b", "wtb"]);
        let wt = r.dir.path().join("wt");
        let idx = CommitIndex::load(&wt).expect("load worktree");
        let names = all_label_names(&idx);
        assert!(names.contains(&"main".to_string()), "{names:?}");
        assert!(names.contains(&"wtb".to_string()), "{names:?}");
        let heads: Vec<&str> = idx
            .ref_tips()
            .iter()
            .filter(|(l, _)| l.is_head)
            .map(|(l, _)| l.name.as_str())
            .collect();
        assert_eq!(heads, vec!["wtb"]);
    }

    #[test]
    fn non_utf8_message_is_lossy() {
        let r = TestRepo::new();
        let msg = r.dir.path().join("msg.txt");
        std::fs::write(&msg, b"caf\xe9 au lait\n\nbody \xe9\n").unwrap();
        std::fs::write(r.path().join("a"), "1").unwrap();
        r.git(&["add", "-A"]);
        r.git(&[
            "-c",
            "i18n.commitEncoding=ISO-8859-1",
            "commit",
            "-F",
            msg.to_str().unwrap(),
        ]);
        let idx = load(&r);
        let s = idx.summary(0);
        assert!(s.contains('\u{FFFD}') || s.contains('é'), "{s:?}");
        assert!(s.starts_with("caf"));
    }

    #[test]
    fn position_and_hex_roundtrip() {
        let r = TestRepo::new();
        r.commit_at("A", &[("a", "1")], 100);
        r.git(&["checkout", "-b", "f"]);
        r.commit_at("F", &[("f", "1")], 200);
        r.checkout("main");
        r.commit_at("B", &[("b", "1")], 300);
        r.merge_at("f", "M", 400);
        let idx = load(&r);
        assert_eq!(idx.len(), 4);
        let listed = r.git(&["rev-list", "--all"]);
        for i in 0..idx.len() as u32 {
            assert_eq!(idx.position(idx.oid(i)), Some(i));
            let hex = idx.hex(i);
            assert_eq!(hex.len(), 40);
            assert_eq!(r.git(&["rev-parse", &hex]).trim(), hex);
            assert!(listed.contains(&hex));
        }
        assert_eq!(idx.position(&[0u8; 20]), None);
        assert!(idx.heap_bytes() > 0);
    }

    #[test]
    fn sha256_repo_is_unsupported() {
        let r = TestRepo::new_in("sha1");
        r.git(&["init", "--object-format=sha256", "../sha256"]);
        let err = CommitIndex::load(&r.dir.path().join("sha256"))
            .err()
            .expect("must fail");
        assert!(matches!(err, IndexError::Sha256Unsupported), "{err:?}");
        assert_eq!(err.to_string(), "SHA-256 repositories aren't supported yet");
    }

    #[test]
    fn not_a_repo_is_open_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let err = CommitIndex::load(dir.path()).err().expect("must fail");
        assert!(matches!(err, IndexError::Open(_)), "{err:?}");
        assert!(!err.to_string().is_empty());
    }

    #[test]
    #[ignore]
    fn perf_synthetic_100k() {
        let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
            eprintln!("HOME/USERPROFILE not set; skipping");
            return;
        };
        let path = Path::new(&home).join("code/.gitlane-fixtures/synthetic-100k");
        if !path.exists() {
            eprintln!("fixture missing at {}; skipping", path.display());
            return;
        }
        // One untimed warm-up load: this test guards the warm in-process cost. Cold first paint
        // (disk cache, system load) is guarded by the app measurement in docs/measurements.md.
        drop(CommitIndex::load(&path).expect("warm-up load"));
        let start = std::time::Instant::now();
        let idx = CommitIndex::load(&path).expect("load fixture");
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "perf_synthetic_100k: load {ms:.1} ms, len {}, refs {}, heap_bytes {} ({:.1} MiB)",
            idx.len(),
            idx.ref_tips().len(),
            idx.heap_bytes(),
            idx.heap_bytes() as f64 / (1024.0 * 1024.0)
        );
        assert_eq!(idx.len(), 100_000);
        if !cfg!(debug_assertions) {
            assert!(ms < 700.0, "load took {ms:.1} ms");
        }
    }
}
