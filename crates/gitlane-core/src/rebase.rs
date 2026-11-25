//! History rewriting, read side: what can be rewritten, the rebase plan, and the todo builder
//! that Task 3 feeds to `git rebase -i`. Nothing here runs a rebase.

use crate::diff::check_sha;
use crate::ops::{head_ref, head_sha};
use crate::runner::{Access, GitError, GitRunner, RunOptions};
use crate::wip::plain_error;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DETACHED: &str = "HEAD is detached. Check out a branch to rewrite its history.";
/// Contains `{branch}`; use [`not_on_path`].
pub const NOT_ON_PATH: &str = "This commit is not on the first-parent history of {branch}.";
pub const MERGE_IN_RANGE: &str = "The range includes a merge commit. Gitlane never flattens merges.";
pub const NO_CHILDREN: &str = "No commits after this one.";
pub const OLDEST: &str = "This is the oldest commit.";
pub const NEWEST: &str = "This is the newest commit.";
pub const DIRTY: &str = "You have uncommitted changes. Commit or stash them first, or let Gitlane stash them during the rebase.";
pub const HEAD_MOVED: &str = "HEAD has moved since the rebase was planned; nothing was changed.";
pub const MISMATCH: &str = "The rebase list doesn't match the branch any more; nothing was changed.";
/// Contains `{operation}`.
pub const IN_PROGRESS: &str = "Finish or abort the {operation} in progress first.";
pub const FIRST_SQUASH: &str =
    "The oldest kept commit can't be squashed or fixed up: there is no commit before it to combine with.";
pub const MSG_ON_SQUASH: &str = "Only the first commit of a squash or fixup group carries the message.";
pub const EMPTY_MSG: &str = "A commit message can't be empty.";
pub const REWORD_MSG: &str = "Reword needs a commit message.";
pub const SQUASH_MSG: &str = "A squash needs the combined commit message.";

/// `NOT_ON_PATH` for the short branch name.
pub fn not_on_path(branch: &str) -> String {
    NOT_ON_PATH.replace("{branch}", branch)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TodoItem {
    pub sha: String,
    pub action: RebaseAction,
    pub message: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlanCommit {
    pub sha: String,
    pub summary: String,
    pub message: String,
    pub author: String,
    pub time: i64,
}

/// Oldest first. `base`: the commit the list starts after; None = from the root commit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RebasePlan {
    pub base: Option<String>,
    pub head: String,
    pub branch: String,
    pub commits: Vec<PlanCommit>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RewriteInfo {
    pub branch: Option<String>,
    pub is_head: bool,
    pub children: u32,
    pub edit_blocked: Option<String>,
    pub move_down_blocked: Option<String>,
    pub children_blocked: Option<String>,
    pub onto_blocked: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type")]
pub enum CommitEdit {
    Reword { message: String },
    Drop,
    MoveUp,
    MoveDown,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Todo {
    pub text: String,
    /// (full sha, message) for the editor helper.
    pub messages: Vec<(String, String)>,
}

fn read(runner: &GitRunner, root: &Path, args: &[&str]) -> Result<String, GitError> {
    let out = runner.run(root, args, Access::Read)?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn check(sha: &str) -> Result<(), GitError> {
    check_sha(sha).map_err(plain_error)
}

fn short_branch(full: &str) -> String {
    full.strip_prefix("refs/heads/").unwrap_or(full).to_string()
}

fn resolve_commit(runner: &GitRunner, root: &Path, sha: &str) -> Result<String, GitError> {
    let spec = format!("{sha}^{{commit}}");
    Ok(read(runner, root, &["rev-parse", "--verify", "--end-of-options", &spec])?.trim().to_string())
}

/// `rev-list --first-parent --parents`, newest first: (sha, parent count).
fn first_parent_path(runner: &GitRunner, root: &Path, exclude: Option<&str>) -> Result<Vec<(String, usize)>, GitError> {
    let mut args = vec!["rev-list", "--first-parent", "--parents", "HEAD"];
    let not;
    if let Some(ex) = exclude {
        not = ex.to_string();
        args.push("--not");
        args.push(&not);
    }
    Ok(read(runner, root, &args)?
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            it.next().map(|sha| (sha.to_string(), it.count()))
        })
        .collect())
}

pub fn rewrite_info(runner: &GitRunner, root: &Path, sha: &str) -> Result<RewriteInfo, GitError> {
    check(sha)?;
    let Some(full_ref) = head_ref(runner, root)? else {
        let d = Some(DETACHED.to_string());
        return Ok(RewriteInfo {
            branch: None,
            is_head: false,
            children: 0,
            edit_blocked: d.clone(),
            move_down_blocked: d.clone(),
            children_blocked: d.clone(),
            onto_blocked: d,
        });
    };
    let branch = short_branch(&full_ref);
    let full = resolve_commit(runner, root, sha)?;

    // `sha^@` is empty for a root commit, which leaves `HEAD` alone.
    let parents_spec = format!("{full}^@");
    let path = first_parent_path(runner, root, Some(&parents_spec))?;
    let on_path = path.last().is_some_and(|(s, _)| *s == full);

    let onto_blocked = {
        let range = format!("{full}..HEAD");
        let n = read(runner, root, &["rev-list", "--min-parents=2", "--count", &range])?;
        (n.trim().parse::<u32>().unwrap_or(0) > 0).then(|| MERGE_IN_RANGE.to_string())
    };

    if !on_path {
        let np = Some(not_on_path(&branch));
        return Ok(RewriteInfo {
            branch: Some(branch),
            is_head: false,
            children: 0,
            edit_blocked: np.clone(),
            move_down_blocked: np.clone(),
            children_blocked: np,
            onto_blocked,
        });
    }

    let is_merge = |(_, parents): &(String, usize)| *parents >= 2;
    let children = path.len() as u32 - 1;
    let edit_blocked = path.iter().any(is_merge).then(|| MERGE_IN_RANGE.to_string());
    let children_blocked = if path[..path.len() - 1].iter().any(is_merge) {
        Some(MERGE_IN_RANGE.to_string())
    } else if children == 0 {
        Some(NO_CHILDREN.to_string())
    } else {
        None
    };
    let move_down_blocked = if path[path.len() - 1].1 == 0 {
        Some(OLDEST.to_string())
    } else {
        let parent = format!("{full}^");
        let parent_parents = read(runner, root, &["rev-list", "--parents", "-n1", &parent])?;
        if parent_parents.split_whitespace().count() > 2 {
            Some(MERGE_IN_RANGE.to_string())
        } else {
            edit_blocked.clone()
        }
    };
    Ok(RewriteInfo {
        branch: Some(branch),
        is_head: path[0].0 == full,
        children,
        edit_blocked,
        move_down_blocked,
        children_blocked,
        onto_blocked,
    })
}

pub fn rebase_plan(runner: &GitRunner, root: &Path, base: Option<&str>) -> Result<RebasePlan, GitError> {
    let Some(full_ref) = head_ref(runner, root)? else {
        return Err(plain_error(DETACHED));
    };
    let branch = short_branch(&full_ref);
    let base_full = match base {
        Some(b) => {
            check(b)?;
            Some(resolve_commit(runner, root, b)?)
        }
        None => None,
    };
    let head = head_sha(runner, root)?;

    let mut args = vec![
        "-c",
        "log.showSignature=false",
        "log",
        "--first-parent",
        "--reverse",
        "--format=%H%x00%P%x00%an%x00%at%x00%B%x1e",
        "HEAD",
    ];
    let not;
    if let Some(b) = &base_full {
        not = format!("^{b}");
        args.push(&not);
    }
    let out = read(runner, root, &args)?;

    let mut commits = Vec::new();
    let mut parent_counts = Vec::new();
    let mut first_parent_of_oldest: Option<String> = None;
    for rec in out.split('\x1e') {
        let rec = rec.trim_start_matches('\n');
        if rec.trim().is_empty() {
            continue;
        }
        let mut f = rec.splitn(5, '\0');
        let (sha, parents, author, time, body) = (
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
        );
        let parents: Vec<&str> = parents.split_whitespace().collect();
        if commits.is_empty() {
            first_parent_of_oldest = parents.first().map(|p| p.to_string());
        }
        parent_counts.push(parents.len());
        let message = body.trim_end().to_string();
        commits.push(PlanCommit {
            sha: sha.to_string(),
            summary: message.lines().next().unwrap_or_default().to_string(),
            message,
            author: author.to_string(),
            time: time.parse().unwrap_or(0),
        });
    }

    if commits.is_empty() {
        return Err(plain_error(NO_CHILDREN));
    }
    if first_parent_of_oldest != base_full {
        return Err(plain_error(not_on_path(&branch)));
    }
    if parent_counts.iter().any(|n| *n >= 2) {
        return Err(plain_error(MERGE_IN_RANGE));
    }
    Ok(RebasePlan { base: base_full, head, branch, commits })
}

pub fn build_todo(
    commits: &[PlanCommit],
    items: &[TodoItem],
    update_refs: &[(String, String)],
) -> Result<Todo, GitError> {
    let mismatch = || plain_error(MISMATCH);
    let mut seen = std::collections::HashSet::new();
    if items.len() != commits.len()
        || !items.iter().all(|i| seen.insert(i.sha.as_str()))
        || !commits.iter().all(|c| seen.contains(c.sha.as_str()))
    {
        return Err(mismatch());
    }

    // Per-item validation, and the groups as lists of item indexes (drops excluded).
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        if let Some(m) = &it.message {
            if matches!(it.action, RebaseAction::Squash | RebaseAction::Fixup | RebaseAction::Drop) {
                return Err(plain_error(MSG_ON_SQUASH));
            }
            if m.trim().is_empty() {
                return Err(plain_error(EMPTY_MSG));
            }
        }
        match it.action {
            RebaseAction::Drop => {}
            RebaseAction::Pick | RebaseAction::Reword => {
                if it.action == RebaseAction::Reword && it.message.is_none() {
                    return Err(plain_error(REWORD_MSG));
                }
                groups.push(vec![idx]);
            }
            RebaseAction::Squash | RebaseAction::Fixup => match groups.last_mut() {
                Some(g) => g.push(idx),
                None => return Err(plain_error(FIRST_SQUASH)),
            },
        }
    }

    // How each head is written, and which sha carries its message.
    let mut cmd: Vec<&str> = items
        .iter()
        .map(|i| match i.action {
            RebaseAction::Pick => "pick",
            RebaseAction::Reword => "reword",
            RebaseAction::Squash => "squash",
            RebaseAction::Fixup => "fixup",
            RebaseAction::Drop => "drop",
        })
        .collect();
    let mut messages = Vec::new();
    for g in &groups {
        let head = &items[g[0]];
        let has_squash = g[1..].iter().any(|&i| items[i].action == RebaseAction::Squash);
        match (&head.message, has_squash) {
            (None, true) => return Err(plain_error(SQUASH_MSG)),
            (Some(m), true) => {
                cmd[g[0]] = "pick";
                messages.push((items[*g.last().unwrap_or(&g[0])].sha.clone(), m.clone()));
            }
            (Some(m), false) => {
                cmd[g[0]] = "reword";
                messages.push((head.sha.clone(), m.clone()));
            }
            (None, false) => {
                cmd[g[0]] = "pick";
            }
        }
    }

    let mut text = String::new();
    let mut pending: Vec<&str> = Vec::new();
    let flush = |text: &mut String, pending: &mut Vec<&str>| {
        pending.sort_unstable();
        for r in pending.drain(..) {
            text.push_str("update-ref ");
            text.push_str(r);
            text.push('\n');
        }
    };
    for (idx, it) in items.iter().enumerate() {
        if matches!(it.action, RebaseAction::Pick | RebaseAction::Reword) {
            flush(&mut text, &mut pending);
        }
        text.push_str(cmd[idx]);
        text.push(' ');
        text.push_str(&it.sha);
        text.push('\n');
        pending.extend(update_refs.iter().filter(|(_, s)| *s == it.sha).map(|(r, _)| r.as_str()));
    }
    flush(&mut text, &mut pending);
    Ok(Todo { text, messages })
}

pub fn edit_items(commits: &[PlanCommit], sha: &str, edit: &CommitEdit) -> Result<Vec<TodoItem>, GitError> {
    let pos = commits.iter().position(|c| c.sha == sha).ok_or_else(|| plain_error(MISMATCH))?;
    let mut items: Vec<TodoItem> = commits
        .iter()
        .map(|c| TodoItem { sha: c.sha.clone(), action: RebaseAction::Pick, message: None })
        .collect();
    match edit {
        CommitEdit::Reword { message } => {
            items[pos].action = RebaseAction::Reword;
            items[pos].message = Some(message.clone());
        }
        CommitEdit::Drop => items[pos].action = RebaseAction::Drop,
        CommitEdit::MoveUp => {
            if pos + 1 >= items.len() {
                return Err(plain_error(NEWEST));
            }
            items.swap(pos, pos + 1);
        }
        CommitEdit::MoveDown => {
            if pos == 0 {
                return Err(plain_error(OLDEST));
            }
            items.swap(pos, pos - 1);
        }
    }
    Ok(items)
}

/// Branches git's `rebase.updateRefs` would move: empty unless the setting is true.
#[allow(dead_code)] // used by the rebase runner (next task)
pub(crate) fn update_ref_targets(
    runner: &GitRunner,
    root: &Path,
    commits: &[PlanCommit],
) -> Result<Vec<(String, String)>, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let cfg = runner.run_with(root, &["config", "--type=bool", "--get", "rebase.updateRefs"], Access::Read, &ro, None)?;
    if String::from_utf8_lossy(&cfg.stdout).trim() != "true" {
        return Ok(Vec::new());
    }
    let out = read(
        runner,
        root,
        &["for-each-ref", "--format=%(refname)%00%(objectname)%00%(worktreepath)", "refs/heads"],
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\0');
            let (name, sha, wt) = (f.next()?, f.next()?, f.next().unwrap_or(""));
            (wt.is_empty() && commits.iter().any(|c| c.sha == sha)).then(|| (name.to_string(), sha.to_string()))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::TestRepo;

    fn rn() -> GitRunner {
        let mut env: Env = std::env::vars().collect();
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn info(r: &TestRepo, sha: &str) -> RewriteInfo {
        rewrite_info(&rn(), r.path(), sha).unwrap()
    }

    fn plan(r: &TestRepo, base: Option<&str>) -> Result<RebasePlan, GitError> {
        rebase_plan(&rn(), r.path(), base)
    }

    fn err(e: GitError) -> String {
        e.to_string()
    }

    /// main: A-B-C-D
    fn linear() -> (TestRepo, [String; 4]) {
        let r = TestRepo::new();
        let a = r.commit("A\n\nbody a", &[("a", "1")]);
        let b = r.commit("B", &[("b", "1")]);
        let c = r.commit("C", &[("c", "1")]);
        let d = r.commit("D", &[("d", "1")]);
        (r, [a, b, c, d])
    }

    fn pc(sha: &str) -> PlanCommit {
        PlanCommit { sha: sha.into(), summary: String::new(), message: String::new(), author: String::new(), time: 0 }
    }

    fn item(sha: &str, action: RebaseAction, msg: Option<&str>) -> TodoItem {
        TodoItem { sha: sha.into(), action, message: msg.map(str::to_string) }
    }

    fn shas() -> (Vec<PlanCommit>, [&'static str; 4]) {
        let s = ["a", "b", "c", "d"];
        (s.iter().map(|x| pc(x)).collect(), s)
    }

    fn todo_err(items: &[TodoItem]) -> String {
        let (commits, _) = shas();
        err(build_todo(&commits, items, &[]).unwrap_err())
    }

    #[test]
    fn info_linear_branch() {
        let (r, [a, b, _c, d]) = linear();
        let i = info(&r, &b);
        assert_eq!(i.branch.as_deref(), Some("main"));
        assert!(!i.is_head);
        assert_eq!(i.children, 2);
        assert_eq!(i.edit_blocked, None);
        assert_eq!(i.move_down_blocked, None);
        assert_eq!(i.children_blocked, None);
        assert_eq!(i.onto_blocked, None);
        let i = info(&r, &d);
        assert!(i.is_head);
        assert_eq!(i.children, 0);
        assert_eq!(i.children_blocked.as_deref(), Some(NO_CHILDREN));
        assert_eq!(i.edit_blocked, None);
        let i = info(&r, &a);
        assert_eq!(i.move_down_blocked.as_deref(), Some(OLDEST));
        assert_eq!(i.edit_blocked, None);
        assert_eq!(i.children, 3);
    }

    #[test]
    fn info_merge_in_range() {
        let r = TestRepo::new();
        let a = r.commit("A", &[("a", "1")]);
        r.git(&["checkout", "-b", "side"]);
        let s = r.commit("S", &[("s", "1")]);
        r.checkout("main");
        let m = r.merge("side", "M");
        let c = r.commit("C", &[("c", "1")]);
        let i = info(&r, &a);
        assert_eq!(i.edit_blocked.as_deref(), Some(MERGE_IN_RANGE));
        assert_eq!(i.children_blocked.as_deref(), Some(MERGE_IN_RANGE));
        assert_eq!(i.onto_blocked.as_deref(), Some(MERGE_IN_RANGE));
        let i = info(&r, &c);
        assert_eq!(i.edit_blocked, None);
        assert_eq!(i.children, 0);
        assert_eq!(i.children_blocked.as_deref(), Some(NO_CHILDREN));
        assert_eq!(i.move_down_blocked.as_deref(), Some(MERGE_IN_RANGE));
        assert_eq!(i.onto_blocked, None);
        let i = info(&r, &s);
        assert_eq!(i.edit_blocked, Some(not_on_path("main")));
        assert_eq!(i.move_down_blocked, Some(not_on_path("main")));
        assert_eq!(i.children_blocked, Some(not_on_path("main")));
        // the merge itself is a merge in its own range
        assert_eq!(info(&r, &m).edit_blocked.as_deref(), Some(MERGE_IN_RANGE));
    }

    #[test]
    fn info_detached() {
        let (r, [_a, b, ..]) = linear();
        r.git(&["checkout", "--detach"]);
        let i = info(&r, &b);
        assert_eq!(i.branch, None);
        assert!(!i.is_head);
        let d = Some(DETACHED.to_string());
        assert_eq!(i.edit_blocked, d);
        assert_eq!(i.move_down_blocked, d);
        assert_eq!(i.children_blocked, d);
        assert_eq!(i.onto_blocked, d);
    }

    #[test]
    fn plan_lists_children_oldest_first() {
        let (r, [a, b, c, d]) = linear();
        let p = plan(&r, Some(&a)).unwrap();
        assert_eq!(p.base.as_deref(), Some(a.as_str()));
        assert_eq!(p.head, d);
        assert_eq!(p.branch, "main");
        let got: Vec<&str> = p.commits.iter().map(|c| c.sha.as_str()).collect();
        assert_eq!(got, [b.as_str(), c.as_str(), d.as_str()]);
        assert_eq!(p.commits[0].summary, "B");
        assert_eq!(p.commits[0].message, "B");
        assert!(p.commits[0].time > 0);
        assert!(!p.commits[0].author.is_empty());
    }

    #[test]
    fn plan_from_root() {
        let (r, [a, ..]) = linear();
        let p = plan(&r, None).unwrap();
        assert_eq!(p.base, None);
        assert_eq!(p.commits.len(), 4);
        assert_eq!(p.commits[0].sha, a);
        assert_eq!(p.commits[0].summary, "A");
        assert_eq!(p.commits[0].message, "A\n\nbody a");
    }

    #[test]
    fn plan_refuses_merge_and_off_path() {
        let r = TestRepo::new();
        let a = r.commit("A", &[("a", "1")]);
        r.git(&["checkout", "-b", "side"]);
        let s = r.commit("S", &[("s", "1")]);
        r.checkout("main");
        r.merge("side", "M");
        let c = r.commit("C", &[("c", "1")]);
        assert_eq!(err(plan(&r, Some(&a)).unwrap_err()), MERGE_IN_RANGE);
        assert_eq!(err(plan(&r, None).unwrap_err()), MERGE_IN_RANGE);
        assert_eq!(err(plan(&r, Some(&s)).unwrap_err()), not_on_path("main"));
        assert_eq!(err(plan(&r, Some(&c)).unwrap_err()), NO_CHILDREN);
        r.git(&["checkout", "--detach"]);
        assert_eq!(err(plan(&r, Some(&a)).unwrap_err()), DETACHED);
    }

    #[test]
    fn todo_groups_and_messages() {
        let (commits, _) = shas();
        let items = [
            item("a", RebaseAction::Pick, Some("ab")),
            item("b", RebaseAction::Squash, None),
            item("c", RebaseAction::Fixup, None),
            item("d", RebaseAction::Reword, Some("d2")),
        ];
        let t = build_todo(&commits, &items, &[]).unwrap();
        assert_eq!(t.text, "pick a\nsquash b\nfixup c\nreword d\n");
        assert_eq!(t.messages, [("c".to_string(), "ab".to_string()), ("d".to_string(), "d2".to_string())]);
    }

    #[test]
    fn todo_message_on_head_without_squash_is_reword() {
        let (commits, _) = shas();
        let items = [
            item("a", RebaseAction::Pick, Some("new")),
            item("b", RebaseAction::Fixup, None),
            item("c", RebaseAction::Pick, None),
            item("d", RebaseAction::Drop, None),
        ];
        let t = build_todo(&commits, &items, &[]).unwrap();
        assert_eq!(t.text, "reword a\nfixup b\npick c\ndrop d\n");
        assert_eq!(t.messages, [("a".to_string(), "new".to_string())]);
    }

    #[test]
    fn todo_update_refs_after_group() {
        let (commits, _) = shas();
        let items = [
            item("a", RebaseAction::Pick, Some("ab")),
            item("b", RebaseAction::Squash, None),
            item("c", RebaseAction::Fixup, None),
            item("d", RebaseAction::Reword, Some("d2")),
        ];
        let refs = [("refs/heads/f".to_string(), "b".to_string())];
        let t = build_todo(&commits, &items, &refs).unwrap();
        assert_eq!(t.text, "pick a\nsquash b\nfixup c\nupdate-ref refs/heads/f\nreword d\n");
        // at the end, sorted
        let refs = [("refs/heads/z".to_string(), "d".to_string()), ("refs/heads/g".to_string(), "d".to_string())];
        let t = build_todo(&commits, &items, &refs).unwrap();
        assert!(t.text.ends_with("reword d\nupdate-ref refs/heads/g\nupdate-ref refs/heads/z\n"));
    }

    #[test]
    fn todo_drop_then_update_ref() {
        let commits: Vec<PlanCommit> = ["a", "b", "c"].iter().map(|x| pc(x)).collect();
        let items = [
            item("a", RebaseAction::Pick, None),
            item("b", RebaseAction::Drop, None),
            item("c", RebaseAction::Pick, None),
        ];
        let refs = [("refs/heads/f".to_string(), "b".to_string())];
        let t = build_todo(&commits, &items, &refs).unwrap();
        assert_eq!(t.text, "pick a\ndrop b\nupdate-ref refs/heads/f\npick c\n");
    }

    #[test]
    fn todo_drops_are_ignored_when_grouping() {
        let (commits, _) = shas();
        let items = [
            item("a", RebaseAction::Drop, None),
            item("b", RebaseAction::Pick, Some("m")),
            item("c", RebaseAction::Drop, None),
            item("d", RebaseAction::Squash, None),
        ];
        let t = build_todo(&commits, &items, &[]).unwrap();
        assert_eq!(t.text, "drop a\npick b\ndrop c\nsquash d\n");
        assert_eq!(t.messages, [("d".to_string(), "m".to_string())]);
    }

    #[test]
    fn todo_validation_errors() {
        use RebaseAction::*;
        let all = |a: [RebaseAction; 4], m: [Option<&str>; 4]| -> Vec<TodoItem> {
            ["a", "b", "c", "d"].iter().zip(a).zip(m).map(|((s, a), m)| item(s, a, m)).collect()
        };
        let none = [None; 4];
        // set mismatch, duplicate
        assert_eq!(todo_err(&all([Pick; 4], none)[..3]), MISMATCH);
        let mut dup = all([Pick; 4], none);
        dup[3].sha = "c".into();
        assert_eq!(todo_err(&dup), MISMATCH);
        let mut unk = all([Pick; 4], none);
        unk[3].sha = "zz".into();
        assert_eq!(todo_err(&unk), MISMATCH);
        // first kept squash/fixup (a drop before it does not count)
        assert_eq!(todo_err(&all([Squash, Pick, Pick, Pick], none)), FIRST_SQUASH);
        assert_eq!(todo_err(&all([Drop, Fixup, Pick, Pick], none)), FIRST_SQUASH);
        // message on squash/fixup/drop
        assert_eq!(todo_err(&all([Pick, Squash, Pick, Pick], [None, Some("x"), None, None])), MSG_ON_SQUASH);
        assert_eq!(todo_err(&all([Pick, Fixup, Pick, Pick], [None, Some("x"), None, None])), MSG_ON_SQUASH);
        assert_eq!(todo_err(&all([Pick, Drop, Pick, Pick], [None, Some("x"), None, None])), MSG_ON_SQUASH);
        // empty message
        assert_eq!(todo_err(&all([Pick, Pick, Pick, Pick], [None, Some("  \n"), None, None])), EMPTY_MSG);
        assert_eq!(todo_err(&all([Reword, Pick, Pick, Pick], [Some(""), None, None, None])), EMPTY_MSG);
        // reword without message
        assert_eq!(todo_err(&all([Reword, Pick, Pick, Pick], none)), REWORD_MSG);
        // squash group without combined message
        assert_eq!(todo_err(&all([Pick, Squash, Pick, Pick], none)), SQUASH_MSG);
    }

    #[test]
    fn edit_items_each_edit() {
        use RebaseAction::*;
        let (commits, _) = shas();
        let acts = |v: &[TodoItem]| v.iter().map(|i| (i.sha.clone(), i.action)).collect::<Vec<_>>();
        let order = |v: &[TodoItem]| v.iter().map(|i| i.sha.clone()).collect::<Vec<_>>().join("");

        let v = edit_items(&commits, "b", &CommitEdit::Reword { message: "new".into() }).unwrap();
        assert_eq!(acts(&v), [("a".into(), Pick), ("b".into(), Reword), ("c".into(), Pick), ("d".into(), Pick)]);
        assert_eq!(v[1].message.as_deref(), Some("new"));
        assert_eq!(v[0].message, None);

        let v = edit_items(&commits, "c", &CommitEdit::Drop).unwrap();
        assert_eq!(v[2].action, Drop);
        assert_eq!(order(&v), "abcd");

        let v = edit_items(&commits, "b", &CommitEdit::MoveUp).unwrap();
        assert_eq!(order(&v), "acbd");
        assert!(v.iter().all(|i| i.action == Pick));
        let v = edit_items(&commits, "c", &CommitEdit::MoveDown).unwrap();
        assert_eq!(order(&v), "acbd");

        assert_eq!(err(edit_items(&commits, "d", &CommitEdit::MoveUp).unwrap_err()), NEWEST);
        assert_eq!(err(edit_items(&commits, "a", &CommitEdit::MoveDown).unwrap_err()), OLDEST);
        assert_eq!(err(edit_items(&commits, "zz", &CommitEdit::Drop).unwrap_err()), MISMATCH);
    }

    #[test]
    fn commit_edit_json_shape() {
        let e: CommitEdit = serde_json::from_str(r#"{"type":"Reword","message":"m"}"#).unwrap();
        assert_eq!(e, CommitEdit::Reword { message: "m".into() });
        let e: CommitEdit = serde_json::from_str(r#"{"type":"MoveUp"}"#).unwrap();
        assert_eq!(e, CommitEdit::MoveUp);
    }

    #[test]
    fn update_ref_targets_respects_config_and_worktrees() {
        let (r, [_a, b, c, _d]) = linear();
        r.git(&["branch", "at-b", &b]);
        r.git(&["branch", "at-c", &c]);
        let wt = tempfile::tempdir().unwrap();
        let wt_path = wt.path().join("wt");
        r.git(&["worktree", "add", wt_path.to_str().unwrap(), "at-c"]);
        let p = plan(&r, None).unwrap();

        assert!(update_ref_targets(&rn(), r.path(), &p.commits).unwrap().is_empty());

        r.git(&["config", "rebase.updateRefs", "true"]);
        let got = update_ref_targets(&rn(), r.path(), &p.commits).unwrap();
        assert_eq!(got, [("refs/heads/at-b".to_string(), b)]);
    }
}
