//! Side-panel data: branches with ahead/behind, remote branches, tags, stashes, worktrees.
//!
//! All from the `git` CLI (read-only), so upstream tracking and worktree state match
//! what terminal `git` reports.

use crate::runner::{Access, GitError, GitRunner, RunOptions};
use serde::Serialize;
use std::hash::{DefaultHasher, Hasher};
use std::path::Path;

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct LocalBranch {
    pub name: String,
    pub full: String,
    pub sha: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub gone: bool,
    pub is_head: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct RemoteBranch {
    pub name: String,
    pub full: String,
    pub remote: String,
    pub sha: String,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct TagRef {
    pub name: String,
    pub full: String,
    /// The tagged commit (annotated tags are peeled).
    pub sha: String,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    pub index: u32,
    pub name: String,
    pub sha: String,
    pub message: String,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    pub sha: Option<String>,
    pub is_current: bool,
    pub locked: bool,
    pub prunable: bool,
}

#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct SidePanelData {
    pub local: Vec<LocalBranch>,
    pub remote: Vec<RemoteBranch>,
    pub tags: Vec<TagRef>,
    pub stashes: Vec<StashEntry>,
    pub worktrees: Vec<Worktree>,
    /// One message per section that failed to load (that section is empty); empty when all loaded.
    pub errors: Vec<String>,
}

/// `%(upstream:track,nobracket)`: `"ahead 3, behind 2"` → (3, 2, false); `"gone"` → (0, 0, true).
pub fn parse_track(s: &str) -> (u32, u32, bool) {
    if s.trim() == "gone" {
        return (0, 0, true);
    }
    let (mut ahead, mut behind) = (0, 0);
    for part in s.split(',') {
        let mut words = part.split_whitespace();
        match (words.next(), words.next().and_then(|n| n.parse().ok())) {
            (Some("ahead"), Some(n)) => ahead = n,
            (Some("behind"), Some(n)) => behind = n,
            _ => {}
        }
    }
    (ahead, behind, false)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn opt(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

const REF_FORMAT: &str = "%(refname)%00%(objectname)%00%(*objectname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(HEAD)%1e";

/// Records of `for-each-ref` with [`REF_FORMAT`]: (full, sha, peeled, upstream, track, head).
fn for_each_ref(
    runner: &GitRunner,
    root: &Path,
    sort: &str,
    patterns: &[&str],
) -> Result<Vec<[String; 6]>, GitError> {
    let format = format!("--format={REF_FORMAT}");
    let sort = format!("--sort={sort}");
    let mut args = vec!["for-each-ref", format.as_str(), sort.as_str()];
    args.extend_from_slice(patterns);
    let out = runner.run(root, &args, Access::Read)?;
    let mut records = Vec::new();
    for rec in out.stdout.split(|&b| b == 0x1e) {
        let rec = text(rec);
        let f: Vec<&str> = rec.trim_start_matches('\n').split('\0').collect();
        if f.len() == 6 {
            records.push(std::array::from_fn(|i| f[i].to_string()));
        }
    }
    Ok(records)
}

pub fn stash_list(runner: &GitRunner, root: &Path) -> Result<Vec<StashEntry>, GitError> {
    let out = runner.run(
        root,
        &["stash", "list", "--format=%gd%x00%H%x00%gs%x1e"],
        Access::Read,
    )?;
    let mut list = Vec::new();
    for rec in out.stdout.split(|&b| b == 0x1e) {
        let rec = text(rec);
        let f: Vec<&str> = rec.trim_start_matches('\n').splitn(3, '\0').collect();
        if f.len() != 3 {
            continue;
        }
        let Some(index) = f[0]
            .strip_prefix("stash@{")
            .and_then(|s| s.strip_suffix('}'))
            .and_then(|s| s.parse().ok())
        else {
            continue;
        };
        list.push(StashEntry { index, name: f[0].to_string(), sha: f[1].to_string(), message: f[2].to_string() });
    }
    Ok(list)
}

fn worktrees(runner: &GitRunner, root: &Path) -> Result<Vec<Worktree>, GitError> {
    let out = runner.run(root, &["worktree", "list", "--porcelain", "-z"], Access::Read)?;
    let here = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    // Fields end with NUL; an empty field ends the record.
    for field in out.stdout.split(|&b| b == 0) {
        let field = text(field);
        if field.is_empty() {
            list.extend(cur.take());
            continue;
        }
        let (key, value) = field.split_once(' ').unwrap_or((field.as_str(), ""));
        if key == "worktree" {
            list.extend(cur.take());
            let is_current = std::fs::canonicalize(value).is_ok_and(|p| p == here);
            cur = Some(Worktree {
                path: value.to_string(),
                branch: None,
                sha: None,
                is_current,
                locked: false,
                prunable: false,
            });
        } else if let Some(w) = cur.as_mut() {
            match key {
                "HEAD" => w.sha = opt(value),
                "branch" => w.branch = opt(value.strip_prefix("refs/heads/").unwrap_or(value)),
                "locked" => w.locked = true,
                "prunable" => w.prunable = true,
                _ => {}
            }
        }
    }
    list.extend(cur);
    Ok(list)
}

/// Loads every section it can. A section whose git command fails is left empty and its error
/// (git's, verbatim, prefixed with the section) goes to `errors`, so one broken part of a repo
/// (a corrupt stash ref, an unreadable worktree) does not blank the rest of the panel.
pub fn side_panel(runner: &GitRunner, root: &Path) -> SidePanelData {
    let mut data = SidePanelData::default();
    let mut errors = Vec::new();
    let mut keep = |section: &str, r: Result<(), GitError>| {
        if let Err(e) = r {
            errors.push(format!("{section}: {e}"));
        }
    };
    keep("Branches", branches(runner, root, &mut data));
    keep("Tags", tags(runner, root, &mut data));
    keep("Stashes", stash_list(runner, root).map(|v| data.stashes = v));
    keep("Worktrees", worktrees(runner, root).map(|v| data.worktrees = v));
    data.errors = errors;
    data
}

fn branches(runner: &GitRunner, root: &Path, data: &mut SidePanelData) -> Result<(), GitError> {
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for [full, sha, _, upstream, track, head] in
        for_each_ref(runner, root, "refname", &["refs/heads", "refs/remotes"])?
    {
        if let Some(name) = full.strip_prefix("refs/heads/") {
            let (ahead, behind, gone) = parse_track(&track);
            local.push(LocalBranch {
                name: name.to_string(),
                sha,
                upstream: opt(&upstream),
                ahead,
                behind,
                gone,
                is_head: head == "*",
                full,
            });
        } else if let Some(name) = full.strip_prefix("refs/remotes/") {
            // `refs/remotes/<remote>/HEAD` is a pointer, not a branch.
            if name.ends_with("/HEAD") {
                continue;
            }
            let remote_name = name.split('/').next().unwrap_or(name).to_string();
            remote.push(RemoteBranch { name: name.to_string(), remote: remote_name, sha, full });
        }
    }
    data.local = local;
    data.remote = remote;
    Ok(())
}

fn tags(runner: &GitRunner, root: &Path, data: &mut SidePanelData) -> Result<(), GitError> {
    for [full, sha, peeled, ..] in for_each_ref(runner, root, "-creatordate", &["refs/tags"])? {
        let name = full.strip_prefix("refs/tags/").unwrap_or(&full).to_string();
        data.tags.push(TagRef { name, sha: if peeled.is_empty() { sha } else { peeled }, full });
    }
    Ok(())
}

/// A hash of every ref, of HEAD (what it names and the commit it resolves to), of the stash
/// list and of the linked worktrees: equal fingerprints mean neither the commit graph nor the
/// side panel needs a reload. Staging, the working copy and the object store do not change it.
/// (Dropping a stash other than the newest only rewrites the stash reflog, and a linked
/// worktree's HEAD is no ref here, so the ref listing alone would miss both.)
pub fn refs_fingerprint(runner: &GitRunner, root: &Path) -> Result<u64, GitError> {
    let refs = runner.run(root, &["for-each-ref", "--format=%(refname)%00%(objectname)"], Access::Read)?;
    // Exit 1 (with `-q`): HEAD does not resolve yet (unborn branch).
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let sha = runner.run_with(root, &["rev-parse", "-q", "--verify", "HEAD"], Access::Read, &ro, None)?;
    // `rev-parse --symbolic-full-name HEAD` fails on an unborn branch; `symbolic-ref` names
    // the branch to be born there.
    let name = if sha.stdout.is_empty() {
        runner.run_with(root, &["symbolic-ref", "-q", "HEAD"], Access::Read, &ro, None)?
    } else {
        runner.run(root, &["rev-parse", "--symbolic-full-name", "HEAD"], Access::Read)?
    };
    let stashes = runner.run(root, &["stash", "list", "--format=%H"], Access::Read)?;
    let worktrees = runner.run(root, &["worktree", "list", "--porcelain", "-z"], Access::Read)?;
    let mut h = DefaultHasher::new();
    for part in [&refs.stdout, &name.stdout, &sha.stdout, &stashes.stdout, &worktrees.stdout] {
        h.write_usize(part.len());
        h.write(part);
    }
    Ok(h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::runner::GitRunner;
    use crate::testutil::TestRepo;

    fn runner() -> GitRunner {
        let env: Env = std::env::vars().collect();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn panel(r: &TestRepo) -> SidePanelData {
        side_panel(&runner(), r.path())
    }

    #[test]
    fn parse_track_cases() {
        assert_eq!(parse_track("ahead 3, behind 2"), (3, 2, false));
        assert_eq!(parse_track("ahead 1"), (1, 0, false));
        assert_eq!(parse_track("behind 4"), (0, 4, false));
        assert_eq!(parse_track("gone"), (0, 0, true));
        assert_eq!(parse_track(""), (0, 0, false));
    }

    #[test]
    fn local_branches_with_ahead_behind() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "1")]);
        r.branch("feature");
        r.checkout("feature");
        r.commit("f1", &[("f", "1")]);
        r.commit("f2", &[("f", "2")]);
        r.checkout("main");
        let main_sha = r.commit("m1", &[("m", "1")]);
        r.git(&["branch", "-u", "main", "feature"]);

        let p = panel(&r);
        assert_eq!(p.local.len(), 2);
        let feature = p.local.iter().find(|b| b.name == "feature").unwrap();
        assert_eq!(feature.full, "refs/heads/feature");
        assert_eq!(feature.upstream.as_deref(), Some("main"));
        assert_eq!((feature.ahead, feature.behind), (2, 1));
        assert!(!feature.gone && !feature.is_head);
        let main = p.local.iter().find(|b| b.name == "main").unwrap();
        assert!(main.is_head);
        assert_eq!(main.sha, main_sha);
        assert_eq!(main.upstream, None);
        assert_eq!((main.ahead, main.behind, main.gone), (0, 0, false));
    }

    #[test]
    fn gone_upstream() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "1")]);
        r.branch("topic");
        r.git(&["remote", "add", "origin", "/nonexistent/remote"]);
        r.git(&["config", "branch.topic.remote", "origin"]);
        r.git(&["config", "branch.topic.merge", "refs/heads/missing"]);

        let p = panel(&r);
        let topic = p.local.iter().find(|b| b.name == "topic").unwrap();
        assert!(topic.gone);
        assert_eq!((topic.ahead, topic.behind), (0, 0));
    }

    #[test]
    fn remote_branches_skip_head() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("a", "1")]);
        r.git(&["update-ref", "refs/remotes/origin/main", &sha]);
        r.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);

        let p = panel(&r);
        assert_eq!(p.remote.len(), 1);
        let b = &p.remote[0];
        assert_eq!(b.name, "origin/main");
        assert_eq!(b.full, "refs/remotes/origin/main");
        assert_eq!(b.remote, "origin");
        assert_eq!(b.sha, sha);
    }

    #[test]
    fn a_failing_section_leaves_the_rest_loaded() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "1")]);
        r.git(&["tag", "v1"]);
        assert!(panel(&r).errors.is_empty());
        // A stash ref naming an object that does not exist makes `git stash list` fail.
        std::fs::write(
            r.path().join(".git/refs/stash"),
            "1111111111111111111111111111111111111111\n",
        )
        .unwrap();
        let p = panel(&r);
        assert_eq!(p.errors.len(), 1, "{:?}", p.errors);
        assert!(p.errors[0].starts_with("Stashes: "), "{:?}", p.errors);
        assert!(p.stashes.is_empty());
        assert_eq!(p.local.len(), 1);
        assert_eq!(p.tags.len(), 1);
        assert_eq!(p.worktrees.len(), 1);
    }

    #[test]
    fn annotated_tag_is_peeled() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("a", "1")]);
        r.git(&["tag", "-a", "v1", "-m", "release"]);
        r.git(&["tag", "light"]);

        let p = panel(&r);
        assert_eq!(p.tags.len(), 2);
        for t in &p.tags {
            assert_eq!(t.sha, sha, "tag {}", t.name);
        }
        let v1 = p.tags.iter().find(|t| t.name == "v1").unwrap();
        assert_eq!(v1.full, "refs/tags/v1");
    }

    #[test]
    fn stashes_listed_newest_first() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "1\n")]);
        assert!(panel(&r).stashes.is_empty());

        std::fs::write(r.path().join("a"), "2\n").unwrap();
        r.git(&["stash", "push", "-m", "first change"]);
        std::fs::write(r.path().join("a"), "3\n").unwrap();
        r.git(&["stash", "push", "-m", "second change"]);

        let s = panel(&r).stashes;
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].index, s[0].name.as_str()), (0, "stash@{0}"));
        assert!(s[0].message.contains("second change"));
        assert_eq!((s[1].index, s[1].name.as_str()), (1, "stash@{1}"));
        assert!(s[1].message.contains("first change"));
        assert_eq!(s[0].sha, r.git(&["rev-parse", "stash@{0}"]).trim());
    }

    #[test]
    fn worktrees_listed() {
        let r = TestRepo::new_in("repo");
        let sha = r.commit("base", &[("a", "1")]);
        r.git(&["worktree", "add", "../wt", "-b", "wtb"]);

        let p = panel(&r);
        assert_eq!(p.worktrees.len(), 2);
        let main = p.worktrees.iter().find(|w| w.is_current).unwrap();
        assert_eq!(main.branch.as_deref(), Some("main"));
        assert_eq!(
            std::fs::canonicalize(&main.path).unwrap(),
            std::fs::canonicalize(r.path()).unwrap()
        );
        let wt = p.worktrees.iter().find(|w| !w.is_current).unwrap();
        assert_eq!(wt.branch.as_deref(), Some("wtb"));
        assert_eq!(wt.sha.as_deref(), Some(sha.as_str()));
        assert!(!wt.locked && !wt.prunable);
        // From inside the linked worktree, its own branch is the HEAD one.
        let inner = side_panel(&runner(), Path::new(&wt.path));
        assert!(inner.local.iter().find(|b| b.name == "wtb").unwrap().is_head);
        assert!(!inner.local.iter().find(|b| b.name == "main").unwrap().is_head);
    }

    #[test]
    fn names_with_slashes_and_unicode() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "1")]);
        r.branch("feature/Ức-1");

        let p = panel(&r);
        let b = p.local.iter().find(|b| b.name == "feature/Ức-1").unwrap();
        assert_eq!(b.full, "refs/heads/feature/Ức-1");
    }

    #[test]
    fn fingerprint_changes_with_refs_and_head() {
        let r = TestRepo::new();
        let fp = || refs_fingerprint(&runner(), r.path()).unwrap();
        // An unborn branch has a fingerprint too (the first commit must change it).
        let unborn = fp();
        assert_eq!(fp(), unborn);
        r.commit("base", &[("a", "1")]);
        let base = fp();
        assert_ne!(base, unborn);
        assert_eq!(fp(), base, "equal on repeat");
        r.branch("x");
        let with_x = fp();
        assert_ne!(with_x, base, "new branch");
        r.checkout("x");
        let on_x = fp();
        assert_ne!(on_x, with_x, "HEAD moved to another branch at the same commit");
        r.git(&["checkout", "--detach"]);
        assert_ne!(fp(), on_x, "detached at the same commit");
        r.checkout("x");
        assert_eq!(fp(), on_x);
        r.write(&[("a", "2")]);
        r.git(&["add", "a"]);
        assert_eq!(fp(), on_x, "staging changes no ref");
    }

    #[test]
    fn fingerprint_changes_when_a_lower_stash_is_dropped() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "1\n")]);
        for n in ["2", "3", "4"] {
            r.write(&[("a", n)]);
            r.git(&["stash", "push", "-m", n]);
        }
        let fp = || refs_fingerprint(&runner(), r.path()).unwrap();
        let before = fp();
        // Only the stash reflog changes; refs/stash still names the same commit.
        r.git(&["stash", "drop", "stash@{1}"]);
        assert_ne!(fp(), before);
    }

    #[test]
    fn fingerprint_changes_with_linked_worktrees() {
        let r = TestRepo::new_in("repo");
        r.commit("base", &[("a", "1")]);
        r.branch("other");
        r.git(&["worktree", "add", "../wt", "-b", "wtb"]);
        let wt = r.path().parent().unwrap().join("wt");
        let fp = || refs_fingerprint(&runner(), r.path()).unwrap();
        let before = fp();
        let out = std::process::Command::new("git")
            .args(["checkout", "-q", "other"])
            .current_dir(&wt)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let switched = fp();
        assert_ne!(switched, before, "linked worktree switched branch");
        r.git(&["worktree", "remove", "../wt"]);
        assert_ne!(fp(), switched, "linked worktree removed");
    }

    /// Manual check: `cargo test -p gitlane-core team_repo_side_panel -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn team_repo_side_panel() {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap();
        let root = Path::new(&home).join("code/team-repo");
        let t = std::time::Instant::now();
        let p = side_panel(&runner(), &root);
        println!(
            "team-repo: local={} remote={} tags={} stashes={} worktrees={} in {:?}",
            p.local.len(), p.remote.len(), p.tags.len(), p.stashes.len(), p.worktrees.len(), t.elapsed()
        );
        assert!(!p.local.is_empty());
    }
}
