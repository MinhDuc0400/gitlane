//! Working-copy status (`git status --porcelain=v2`) and in-progress operation detection.

use crate::runner::{Access, GitError, GitRunner};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum WipStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflicted,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WipFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: WipStatus,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Operation {
    pub kind: OperationKind,
    pub step: Option<u32>,
    pub total: Option<u32>,
    pub head_name: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WorkingStatus {
    /// HEAD sha; `None` on an unborn branch.
    pub head: Option<String>,
    /// Short branch name; `None` when detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<WipFile>,
    pub unstaged: Vec<WipFile>,
    pub conflicted: Vec<WipFile>,
    pub operation: Option<Operation>,
}

/// The worktree's own git dir (`.git`, or `.git/worktrees/<name>` for a linked worktree).
pub fn git_dir(runner: &GitRunner, root: &Path) -> Result<PathBuf, GitError> {
    let out = runner.run(root, &["rev-parse", "--absolute-git-dir"], Access::Read)?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(PathBuf::from(text.trim_end_matches('\n')))
}

fn read_num(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn read_head_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let name = text.trim();
    Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_string()).filter(|n| !n.is_empty() && n != "detached HEAD")
}

/// The first command of a sequencer todo list (`pick`, `revert`, ...).
fn sequencer_command(git_dir: &Path) -> Option<String> {
    let todo = std::fs::read_to_string(git_dir.join("sequencer/todo")).ok()?;
    let line = todo
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))?;
    line.split_whitespace().next().map(str::to_string)
}

/// A merge, rebase, cherry-pick or revert that git left half-done in `git_dir`.
pub fn operation(git_dir: &Path) -> Option<Operation> {
    let simple = |kind| Operation { kind, step: None, total: None, head_name: None };
    let merge = git_dir.join("rebase-merge");
    if merge.is_dir() {
        return Some(Operation {
            kind: OperationKind::Rebase,
            step: read_num(&merge.join("msgnum")),
            total: read_num(&merge.join("end")),
            head_name: read_head_name(&merge.join("head-name")),
        });
    }
    let apply = git_dir.join("rebase-apply");
    if apply.is_dir() && !apply.join("applying").exists() {
        return Some(Operation {
            kind: OperationKind::Rebase,
            step: read_num(&apply.join("next")),
            total: read_num(&apply.join("last")),
            head_name: read_head_name(&apply.join("head-name")),
        });
    }
    if git_dir.join("MERGE_HEAD").exists() {
        return Some(simple(OperationKind::Merge));
    }
    let seq = sequencer_command(git_dir);
    let is = |cmd: &str| seq.as_deref().is_some_and(|c| c == cmd || (cmd == "pick" && c == "p"));
    if git_dir.join("CHERRY_PICK_HEAD").exists() || is("pick") {
        return Some(simple(OperationKind::CherryPick));
    }
    if git_dir.join("REVERT_HEAD").exists() || seq.as_deref().is_some_and(|c| c == "revert") {
        return Some(simple(OperationKind::Revert));
    }
    None
}

fn code(c: u8) -> Option<WipStatus> {
    match c {
        b'A' => Some(WipStatus::Added),
        b'M' => Some(WipStatus::Modified),
        b'D' => Some(WipStatus::Deleted),
        b'R' => Some(WipStatus::Renamed),
        b'C' => Some(WipStatus::Copied),
        b'T' => Some(WipStatus::TypeChanged),
        _ => None,
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Everything after the first `n` space-separated fields (paths may hold spaces).
fn rest(rec: &[u8], n: usize) -> &[u8] {
    let mut seen = 0;
    for (i, &b) in rec.iter().enumerate() {
        if b == b' ' {
            seen += 1;
            if seen == n {
                return &rec[i + 1..];
            }
        }
    }
    &[]
}

fn parse_status(out: &[u8]) -> WorkingStatus {
    let mut s = WorkingStatus {
        head: None,
        branch: None,
        upstream: None,
        ahead: 0,
        behind: 0,
        staged: Vec::new(),
        unstaged: Vec::new(),
        conflicted: Vec::new(),
        operation: None,
    };
    let mut it = out.split(|&b| b == 0);
    while let Some(rec) = it.next() {
        if rec.len() < 2 {
            continue;
        }
        match rec[0] {
            b'#' => {
                let line = text(rec);
                if let Some(v) = line.strip_prefix("# branch.oid ") {
                    s.head = Some(v.to_string()).filter(|v| v != "(initial)");
                } else if let Some(v) = line.strip_prefix("# branch.head ") {
                    s.branch = Some(v.to_string()).filter(|v| v != "(detached)");
                } else if let Some(v) = line.strip_prefix("# branch.upstream ") {
                    s.upstream = Some(v.to_string());
                } else if let Some(v) = line.strip_prefix("# branch.ab ") {
                    let mut p = v.split(' ');
                    s.ahead = p.next().and_then(|a| a.trim_start_matches('+').parse().ok()).unwrap_or(0);
                    s.behind = p.next().and_then(|b| b.trim_start_matches('-').parse().ok()).unwrap_or(0);
                }
            }
            kind @ (b'1' | b'2') => {
                let (xy, path) = if kind == b'1' {
                    (&rec[2..4.min(rec.len())], rest(rec, 8))
                } else {
                    (&rec[2..4.min(rec.len())], rest(rec, 9))
                };
                let old_path = if kind == b'2' { it.next().map(text) } else { None };
                if xy.len() < 2 {
                    continue;
                }
                let path = text(path);
                for (c, list) in [(xy[0], &mut s.staged), (xy[1], &mut s.unstaged)] {
                    if let Some(status) = code(c) {
                        list.push(WipFile { path: path.clone(), old_path: old_path.clone(), status });
                    }
                }
            }
            b'u' => s.conflicted.push(WipFile {
                path: text(rest(rec, 10)),
                old_path: None,
                status: WipStatus::Conflicted,
            }),
            b'?' => s.unstaged.push(WipFile {
                path: text(&rec[2..]),
                old_path: None,
                status: WipStatus::Untracked,
            }),
            _ => {}
        }
    }
    s
}

pub fn working_status(runner: &GitRunner, root: &Path) -> Result<WorkingStatus, GitError> {
    let out = runner.run(
        root,
        &["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all"],
        Access::Read,
    )?;
    let mut status = parse_status(&out.stdout);
    status.operation = operation(&git_dir(runner, root)?);
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::TestRepo;

    fn runner() -> GitRunner {
        let env: Env = std::env::vars().collect();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn st(r: &TestRepo) -> WorkingStatus {
        working_status(&runner(), r.path()).unwrap()
    }

    fn f(path: &str, status: WipStatus) -> WipFile {
        WipFile { path: path.into(), old_path: None, status }
    }

    /// Two branches that change the same line differently.
    fn conflicting(r: &TestRepo) {
        r.commit("base", &[("f", "base\n")]);
        r.branch("other");
        r.commit("main change", &[("f", "main\n")]);
        r.checkout("other");
        r.commit("other change", &[("f", "other\n")]);
        r.checkout("main");
    }

    #[test]
    fn status_lists_staged_unstaged_untracked() {
        let r = TestRepo::new();
        r.commit("base", &[("m.txt", "1\n"), ("gone.txt", "x\n")]);
        r.write(&[("m.txt", "2\n"), ("d/u.txt", "u\n")]);
        r.write(&[("new.txt", "n\n")]);
        r.git(&["add", "new.txt"]);
        std::fs::remove_file(r.path().join("gone.txt")).unwrap();
        let s = st(&r);
        assert_eq!(s.staged, vec![f("new.txt", WipStatus::Added)]);
        assert_eq!(
            s.unstaged,
            vec![
                f("gone.txt", WipStatus::Deleted),
                f("m.txt", WipStatus::Modified),
                f("d/u.txt", WipStatus::Untracked),
            ]
        );
        assert!(s.conflicted.is_empty());
        assert_eq!(s.operation, None);
        assert_eq!(s.head, Some(r.head()));
        assert_eq!(s.branch.as_deref(), Some("main"));
    }

    #[test]
    fn status_rename_staged() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "some\nlonger\ncontent\nhere\n")]);
        r.git(&["mv", "a", "b"]);
        let s = st(&r);
        assert_eq!(
            s.staged,
            vec![WipFile { path: "b".into(), old_path: Some("a".into()), status: WipStatus::Renamed }]
        );
        assert!(s.unstaged.is_empty());
    }

    #[test]
    fn status_branch_and_ahead_behind() {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("one", &[("f", "1\n")]);
        a.git(&["push", "-u", "origin", "main"]);
        let b = TestRepo::clone_of(&origin);
        b.commit("remote", &[("g", "1\n")]);
        b.git(&["push", "origin", "main"]);
        a.git(&["fetch", "origin"]);
        a.git(&["reset", "--hard", "HEAD"]);
        // a: 2 local commits on top of "one"; origin/main has 1 new commit.
        a.commit("l1", &[("h", "1\n")]);
        a.commit("l2", &[("h", "2\n")]);
        let s = st(&a);
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (2, 1));

        a.git(&["checkout", "--detach"]);
        let s = st(&a);
        assert_eq!(s.branch, None);
        assert_eq!(s.head, Some(a.head()));
    }

    #[test]
    fn status_on_unborn_branch() {
        let r = TestRepo::new();
        r.write(&[("a.txt", "x\n")]);
        r.git(&["add", "a.txt"]);
        let s = st(&r);
        assert_eq!(s.head, None);
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.staged, vec![f("a.txt", WipStatus::Added)]);
    }

    #[test]
    fn status_conflicted_and_merge_operation() {
        let r = TestRepo::new();
        conflicting(&r);
        assert!(r.try_git(&["merge", "other"]).is_err());
        let s = st(&r);
        assert_eq!(s.conflicted, vec![f("f", WipStatus::Conflicted)]);
        assert!(s.staged.is_empty() && s.unstaged.is_empty());
        assert_eq!(s.operation.unwrap().kind, OperationKind::Merge);
    }

    #[test]
    fn operation_rebase_progress() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "base\n")]);
        r.git(&["checkout", "-b", "feature"]);
        r.commit("feat 1", &[("f", "feat\n")]);
        r.commit("feat 2", &[("g", "g\n")]);
        r.checkout("main");
        r.commit("main change", &[("f", "main\n")]);
        r.checkout("feature");
        assert!(r.try_git(&["rebase", "main"]).is_err());
        let op = st(&r).operation.unwrap();
        assert_eq!(op.kind, OperationKind::Rebase);
        assert_eq!((op.step, op.total), (Some(1), Some(2)));
        assert_eq!(op.head_name.as_deref(), Some("feature"));
    }

    #[test]
    fn operation_cherry_pick_and_revert() {
        let r = TestRepo::new();
        conflicting(&r);
        assert!(r.try_git(&["cherry-pick", "other"]).is_err());
        assert_eq!(st(&r).operation.unwrap().kind, OperationKind::CherryPick);
        r.git(&["cherry-pick", "--abort"]);
        assert_eq!(st(&r).operation, None);

        let r = TestRepo::new();
        r.commit("one", &[("f", "1\n")]);
        let two = r.commit("two", &[("f", "2\n")]);
        r.commit("three", &[("f", "3\n")]);
        assert!(r.try_git(&["revert", &two]).is_err());
        assert_eq!(st(&r).operation.unwrap().kind, OperationKind::Revert);
    }

    #[test]
    fn operation_in_linked_worktree() {
        let r = TestRepo::new_in("main");
        conflicting(&r);
        let wt = r.dir.path().join("wt");
        r.git(&["worktree", "add", "-b", "wtb", wt.to_str().unwrap()]);
        let out = std::process::Command::new("git")
            .args(["merge", "other"])
            .current_dir(&wt)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .output()
            .unwrap();
        assert!(!out.status.success());
        let in_wt = working_status(&runner(), &wt).unwrap();
        assert_eq!(in_wt.operation.unwrap().kind, OperationKind::Merge);
        assert_eq!(in_wt.conflicted.len(), 1);
        assert_eq!(st(&r).operation, None);
        let gd = git_dir(&runner(), &wt).unwrap();
        assert!(gd.ends_with("worktrees/wt"), "{gd:?}");
    }
}
