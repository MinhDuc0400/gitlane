//! History rewriting: what can be rewritten, the rebase plan, the todo builder, and running
//! `git rebase -i` with the todo and messages supplied by the editor helper.

use crate::diff::check_sha;
use crate::editor::{editor_command, NONCE_FILE};
use crate::history::{self, short};
use crate::ops::{head_ref, head_sha, with_restore, OpResult, ResetMode, RestorePoint};
use crate::runner::{Access, CancelToken, GitError, GitRunner, RunOptions, StreamLine};
use crate::status::{git_dir, operation, OperationKind};
use crate::wip::plain_error;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
pub const NO_HELPER: &str = "The message helper is unavailable; nothing was changed.";
pub const BRANCH_MOVED: &str = "HEAD has moved since this was offered; nothing was changed.";
/// Appended to the result when git could not re-apply the autostash cleanly.
pub const AUTOSTASH_CONFLICT: &str =
    "Your uncommitted changes conflicted when re-applied; they are also kept in the stash.";
pub const ALL_DROPPED_ROOT: &str =
    "Dropping every commit from the root would leave the branch with no commits; nothing was changed.";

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
        let n: u32 = n.trim().parse().map_err(|_| plain_error(format!("Unexpected merge count from git: {}", n.trim())))?;
        (n > 0).then(|| MERGE_IN_RANGE.to_string())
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
    // One snapshot: the commits are listed from this sha, not from a second read of HEAD.
    let head = head_sha(runner, root)?;
    if head.is_empty() {
        return Err(plain_error(NO_CHILDREN));
    }

    let mut args = vec![
        "-c",
        "log.showSignature=false",
        "log",
        "--first-parent",
        "--reverse",
        "--format=%H%x00%P%x00%an%x00%at%x00%B%x1e",
        &head,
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

/// Branches git's `rebase.updateRefs` would move for a rebase of `shas`: local branches, not
/// checked out in any worktree, pointing at one of them; empty unless the setting is true.
pub(crate) fn update_ref_targets(
    runner: &GitRunner,
    root: &Path,
    shas: &[&str],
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
            (wt.is_empty() && shas.contains(&sha)).then(|| (name.to_string(), sha.to_string()))
        })
        .collect())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RebaseRequest {
    pub base: Option<String>,
    pub head: String,
    pub todo: Vec<TodoItem>,
    pub autostash: bool,
}

/// What a rebase Gitlane started needs after git stops: `<git dir>/gitlane-rebase/` holds
/// `orig-head`, `branch` (full ref), `label`, `message` (the result text), `refs` (the
/// branches the rebase is expected to move through `rebase.updateRefs`, with their shas
/// before it), `nonce` (this marker's instance id), and for `rebase -i` the `todo` and
/// `msg/<sha>` files the editor helper reads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Marker {
    pub(crate) nonce: String,
    pub(crate) orig_head: String,
    pub(crate) branch: String,
    pub(crate) label: String,
    pub(crate) message: String,
    pub(crate) refs: Vec<(String, String)>,
}

/// A fresh id for one marker: process id, time in nanoseconds and a per-process counter.
/// Unique enough to tell one rebase from the next; it is not a secret.
pub(crate) fn new_nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// The (command, commit) pairs of a todo or `done` file. Assumes the files as git writes them
/// (`#` comment lines already stripped); comment and blank lines are skipped all the same,
/// commands normalised from their one-letter forms, lines without a commit (exec, break,
/// label, reset, merge, update-ref) left out. `fixup -C <sha>`: the flag is skipped.
fn todo_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let cmd = match words.next()? {
                "p" | "pick" => "pick",
                "r" | "reword" => "reword",
                "s" | "squash" => "squash",
                "f" | "fixup" => "fixup",
                "d" | "drop" => "drop",
                "e" | "edit" => "edit",
                "x" | "exec" | "b" | "break" | "l" | "label" | "t" | "reset" | "m" | "merge" | "u"
                | "update-ref" => return None,
                other => other,
            };
            let sha = words.find(|w| !w.starts_with('-'))?;
            Some((cmd.to_string(), sha.to_string()))
        })
        .collect()
}

fn io_error(path: &Path, e: std::io::Error) -> GitError {
    plain_error(format!("Can't prepare the rebase in {}: {e}", path.display()))
}

impl Marker {
    pub(crate) fn dir(git_dir: &Path) -> PathBuf {
        git_dir.join("gitlane-rebase")
    }

    /// Recreates the marker directory with this marker and, when given, the todo and messages.
    pub(crate) fn write(&self, git_dir: &Path, todo: Option<&Todo>) -> Result<(), GitError> {
        let dir = Self::dir(git_dir);
        Self::remove(git_dir);
        let put = |name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::write(&path, text).map_err(|e| io_error(&path, e))
        };
        std::fs::create_dir_all(dir.join("msg")).map_err(|e| io_error(&dir, e))?;
        put("nonce", &format!("{}\n", self.nonce))?;
        put("orig-head", &format!("{}\n", self.orig_head))?;
        put("branch", &format!("{}\n", self.branch))?;
        put("label", &format!("{}\n", self.label))?;
        put("message", &format!("{}\n", self.message))?;
        let refs: String = self.refs.iter().map(|(name, sha)| format!("{sha} {name}\n")).collect();
        put("refs", &refs)?;
        if let Some(todo) = todo {
            put("todo", &todo.text)?;
            for (sha, msg) in &todo.messages {
                put(&format!("msg/{sha}"), msg)?;
            }
        }
        Ok(())
    }

    /// None when there is no marker or it is incomplete. A missing `refs` file is an empty list.
    pub(crate) fn read(git_dir: &Path) -> Option<Marker> {
        let dir = Self::dir(git_dir);
        let line = |name: &str| -> Option<String> {
            let text = std::fs::read_to_string(dir.join(name)).ok()?;
            Some(text.trim_end_matches('\n').to_string()).filter(|t| !t.is_empty())
        };
        let refs = std::fs::read_to_string(dir.join("refs"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once(' ').map(|(sha, name)| (name.to_string(), sha.to_string())))
            .collect();
        Some(Marker {
            nonce: line("nonce")?,
            orig_head: line("orig-head")?,
            branch: line("branch")?,
            label: line("label")?,
            message: line("message")?,
            refs,
        })
    }

    /// Best effort: a marker left behind is harmless (it is stale for any later rebase).
    pub(crate) fn remove(git_dir: &Path) {
        let dir = Self::dir(git_dir);
        match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("cannot remove {}: {e}", dir.display());
            }
            _ => {}
        }
    }

    /// The marker belongs to the rebase in progress: same `orig-head` and, for a marker with
    /// a todo (`rebase -i`), the same rebase instance (the sequence helper copied this marker's
    /// nonce into `rebase-merge/gitlane-nonce`, which a terminal rebase never has) and every
    /// (command, commit) git has run or still has to run is one of the todo's.
    ///
    /// A `rebase --onto` marker has no todo and the helper never runs for it, so nothing ties
    /// git's rebase dir to it: orig-head alone is its check. It carries no messages to misapply.
    pub(crate) fn valid(&self, git_dir: &Path) -> bool {
        let rm = git_dir.join("rebase-merge");
        if !std::fs::read_to_string(rm.join("orig-head")).is_ok_and(|h| h.trim() == self.orig_head) {
            return false;
        }
        let Ok(todo) = std::fs::read_to_string(Self::dir(git_dir).join("todo")) else {
            return true;
        };
        if !std::fs::read_to_string(rm.join(NONCE_FILE)).is_ok_and(|n| n.trim() == self.nonce) {
            return false;
        }
        let mine = todo_pairs(&todo);
        ["done", "git-rebase-todo"].iter().all(|name| {
            let text = std::fs::read_to_string(rm.join(name)).unwrap_or_default();
            todo_pairs(&text)
                .iter()
                .all(|(cmd, sha)| mine.iter().any(|(c, full)| c == cmd && full.starts_with(sha.as_str())))
        })
    }

    /// The marker of the rebase in progress; a stale or incomplete one is removed.
    pub(crate) fn current(git_dir: &Path) -> Option<Marker> {
        if !Self::dir(git_dir).exists() {
            return None;
        }
        match Self::read(git_dir) {
            Some(m) if m.valid(git_dir) => Some(m),
            _ => {
                Self::remove(git_dir);
                None
            }
        }
    }

    /// Written with a todo (`rebase -i`): later rewords and squashes need the message helper.
    pub(crate) fn interactive(git_dir: &Path) -> bool {
        Self::dir(git_dir).join("todo").exists()
    }

    /// The rebase finished: removes the marker and returns the result message (plus the
    /// expected branches `rebase.updateRefs` moved) and a restore point unless HEAD is
    /// unchanged. Never an error: if the result can't be read, the bare message is returned.
    pub(crate) fn finish(&self, runner: &GitRunner, root: &Path, git_dir: &Path) -> OpResult {
        Self::remove(git_dir);
        let after = branch_snapshot(runner, root).and_then(|refs| Ok((refs, head_sha(runner, root)?)));
        let (after_refs, head) = match after {
            Ok(after) => after,
            Err(e) => {
                log::warn!("the {} finished, but reading its result failed: {e}", self.label);
                return OpResult { message: Some(self.message.clone()), ..OpResult::default() };
            }
        };
        let mut message = self.message.clone();
        let moved = moved_branches(&self.refs, &after_refs, &self.branch);
        if !moved.is_empty() {
            message.push_str(&format!(" Also moved {} (rebase.updateRefs).", moved.join(", ")));
        }
        let restore = (head != self.orig_head).then(|| RestorePoint {
            label: self.label.clone(),
            before: self.orig_head.clone(),
            after: head,
            branch: Some(self.branch.clone()),
            mode: ResetMode::Keep,
        });
        OpResult { message: Some(message), restore, ..OpResult::default() }
    }
}

/// `refs/heads`: (full ref, sha).
pub(crate) fn branch_snapshot(runner: &GitRunner, root: &Path) -> Result<Vec<(String, String)>, GitError> {
    Ok(read(runner, root, &["for-each-ref", "--format=%(refname)%00%(objectname)", "refs/heads"])?
        .lines()
        .filter_map(|l| l.split_once('\0').map(|(n, s)| (n.to_string(), s.to_string())))
        .collect())
}

/// Short names of the branches other than `current` (a full ref) that exist in both snapshots
/// and point elsewhere after; sorted.
pub(crate) fn moved_branches(before: &[(String, String)], after: &[(String, String)], current: &str) -> Vec<String> {
    let mut moved: Vec<String> = after
        .iter()
        .filter(|(name, sha)| name != current && before.iter().any(|(n, s)| n == name && s != sha))
        .map(|(name, _)| short_branch(name))
        .collect();
    moved.sort();
    moved
}

/// Staged or unstaged changes to tracked files (untracked files never count).
fn tracked_changes(runner: &GitRunner, root: &Path) -> Result<bool, GitError> {
    Ok(!read(runner, root, &["status", "--porcelain=v2", "--untracked-files=no"])?.trim().is_empty())
}

/// `IN_PROGRESS` when a merge, rebase, cherry-pick or revert is in progress.
fn refuse_in_progress(git_dir: &Path) -> Result<(), GitError> {
    match operation(git_dir) {
        Some(op) => Err(plain_error(IN_PROGRESS.replace("{operation}", history::command(op.kind)))),
        None => Ok(()),
    }
}

/// `BRANCH_MOVED` when the op was offered for `expected` (a full ref) and HEAD is not on it.
fn refuse_moved(head: Option<&str>, expected: Option<&str>) -> Result<(), GitError> {
    match expected {
        Some(e) if head != Some(e) => Err(plain_error(BRANCH_MOVED)),
        _ => Ok(()),
    }
}

/// The checks every rebase makes before anything changes: HEAD is on a branch (on `expected`,
/// when given), no operation is in progress, and tracked changes only with `autostash`.
/// Returns (branch ref, HEAD sha; empty on an unborn branch).
fn preflight(
    runner: &GitRunner,
    root: &Path,
    autostash: bool,
    expected: Option<&str>,
) -> Result<(String, String), GitError> {
    let head = head_ref(runner, root)?;
    let Some(branch_ref) = head else {
        refuse_moved(None, expected)?;
        return Err(plain_error(DETACHED));
    };
    refuse_in_progress(&git_dir(runner, root)?)?;
    refuse_moved(Some(&branch_ref), expected)?;
    if !autostash && tracked_changes(runner, root)? {
        return Err(plain_error(DIRTY));
    }
    Ok((branch_ref, head_sha(runner, root)?))
}

/// What git prints (and exits 0) when the autostash it re-applies after a rebase conflicts.
const AUTOSTASH_CONFLICT_GIT: &str = "Applying autostash resulted in conflicts";

/// Whether the autostash conflicted: git said so (its text counts on its own, which also covers
/// an autostash from `merge.autoStash` / `rebase.autoStash` that we did not start), or we started
/// the autostash and the stash list grew (git drops the autostash on a clean re-apply and keeps
/// it on a conflict, whatever language or stream its message came in).
fn autostash_conflicted(text_seen: bool, autostash: bool, stash_before: usize, stash_after: usize) -> bool {
    text_seen || (autostash && stash_after > stash_before)
}

/// How many entries `git stash list` shows; None when git can't say.
fn stash_count(runner: &GitRunner, root: &Path) -> Option<usize> {
    read(runner, root, &["stash", "list"]).ok().map(|out| out.lines().count())
}

/// Runs `f` with `on_line` teed; also returns whether the autostash (`autostash`: the operation
/// was started with one) conflicted. That is decided by git's message and, independently of its
/// wording and streams, by the stash list having grown while `f` ran.
pub(crate) fn watch_autostash<T>(
    runner: &GitRunner,
    root: &Path,
    autostash: bool,
    on_line: &mut dyn FnMut(StreamLine),
    f: impl FnOnce(&mut dyn FnMut(StreamLine)) -> T,
) -> (T, bool) {
    let before = if autostash { stash_count(runner, root) } else { None };
    let mut text_seen = false;
    let out = {
        let mut tee = |l: StreamLine| {
            let (StreamLine::Stdout(text) | StreamLine::Stderr(text)) = &l;
            text_seen |= text.contains(AUTOSTASH_CONFLICT_GIT);
            on_line(l);
        };
        f(&mut tee)
    };
    // When either count is unknown, only git's message counts.
    let (before, after) = match (before, if autostash { stash_count(runner, root) } else { None }) {
        (Some(b), Some(a)) => (b, a),
        _ => (0, 0),
    };
    (out, autostash_conflicted(text_seen, autostash, before, after))
}

/// Appends `AUTOSTASH_CONFLICT` to the result message when the autostash conflicted.
pub(crate) fn note_autostash(mut res: OpResult, conflict: bool) -> OpResult {
    if conflict {
        res.message = Some(match res.message.take() {
            Some(m) => format!("{m} {AUTOSTASH_CONFLICT}"),
            None => AUTOSTASH_CONFLICT.to_string(),
        });
    }
    res
}

/// Runs `git <args>` for the rebase `marker` (already written) describes. One that stops keeps
/// the marker for continue / abort, one that finishes returns its result, and one that fails
/// without stopping removes the marker.
#[allow(clippy::too_many_arguments)]
fn run_marked(
    runner: &GitRunner,
    root: &Path,
    git_dir: &Path,
    marker: &Marker,
    args: &[&str],
    env: &[(&str, &str)],
    autostash: bool,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    let (res, autostash_conflict) = watch_autostash(runner, root, autostash, on_line, |on_line| {
        history::write_streamed(runner, root, args, Some(cancel), env, on_line)
    });
    if operation(git_dir).is_some_and(|o| o.kind == OperationKind::Rebase) {
        // Stopped (conflict, empty commit, cancel): the marker stays for continue / abort.
        return res.map(|()| OpResult::default());
    }
    match res {
        Ok(()) => Ok(note_autostash(marker.finish(runner, root, git_dir), autostash_conflict)),
        Err(e) => {
            Marker::remove(git_dir);
            Err(e)
        }
    }
}

/// Interactive rebase with the todo the user built; label `interactive rebase`.
pub fn run_rebase(
    runner: &GitRunner,
    root: &Path,
    req: &RebaseRequest,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    rewrite(runner, root, req, "interactive rebase", None, cancel, on_line)
}

/// Runs `git rebase -i` for `req`. `message`: the result text (None: `Rebased {branch}.`).
/// Every check runs before anything changes.
fn rewrite(
    runner: &GitRunner,
    root: &Path,
    req: &RebaseRequest,
    label: &str,
    message: Option<String>,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    let (branch_ref, head) = preflight(runner, root, req.autostash, None)?;
    check(&req.head)?;
    if head != req.head {
        return Err(plain_error(HEAD_MOVED));
    }
    let plan = rebase_plan(runner, root, req.base.as_deref())?;
    if plan.head != req.head {
        return Err(plain_error(HEAD_MOVED));
    }
    let shas: Vec<&str> = plan.commits.iter().map(|c| c.sha.as_str()).collect();
    let targets = update_ref_targets(runner, root, &shas)?;
    let todo = build_todo(&plan.commits, &req.todo, &targets)?;
    // git drops comment lines from a message (unless `commit.cleanup` keeps them); one left
    // empty would stop the rebase.
    if !todo.messages.is_empty() && cleanup_strips_comments(runner, root)? {
        let comment = comment_prefix(runner, root)?;
        if todo.messages.iter().any(|(_, m)| only_comments(m, &comment)) {
            return Err(plain_error(EMPTY_MSG));
        }
    }
    // git would replace the branch with one empty, parentless commit.
    if plan.base.is_none() && req.todo.iter().all(|i| i.action == RebaseAction::Drop) {
        return Err(plain_error(ALL_DROPPED_ROOT));
    }
    let Some(helper) = runner.editor_helper() else {
        return Err(plain_error(NO_HELPER));
    };

    let git_dir = git_dir(runner, root)?;
    let marker = Marker {
        nonce: new_nonce(),
        orig_head: plan.head.clone(),
        branch: branch_ref,
        label: label.to_string(),
        message: message.unwrap_or_else(|| format!("Rebased {}.", plan.branch)),
        refs: targets,
    };
    marker.write(&git_dir, Some(&todo))?;
    let dir = Marker::dir(&git_dir);
    let sequence_editor = editor_command(helper, "sequence", &dir.join("todo"));
    let message_editor = editor_command(helper, "message", &dir);
    let env = [("GIT_SEQUENCE_EDITOR", sequence_editor.as_str()), ("GIT_EDITOR", message_editor.as_str())];
    let mut args = vec!["rebase", "-i"];
    if req.autostash {
        args.push("--autostash");
    }
    args.push(plan.base.as_deref().unwrap_or("--root"));
    run_marked(runner, root, &git_dir, &marker, &args, &env, req.autostash, cancel, on_line)
}

/// The comment prefix git strips from messages: `core.commentChar` (or `core.commentString`,
/// the last one set wins); `#` when unset or `auto`.
fn comment_prefix(runner: &GitRunner, root: &Path) -> Result<String, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(
        root,
        &["config", "--get-regexp", r"^core\.comment(char|string)$"],
        Access::Read,
        &ro,
        None,
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    let value = text.lines().last().and_then(|l| l.split_once(' ')).map(|(_, v)| v).unwrap_or("");
    Ok(if value.is_empty() || value == "auto" { "#".into() } else { value.to_string() })
}

/// Whether git strips comment lines from an edited message: false for `commit.cleanup`
/// `verbatim`, `whitespace` and `scissors` (which only cuts at the scissors line), true for
/// `strip`, `default` or unset.
fn cleanup_strips_comments(runner: &GitRunner, root: &Path) -> Result<bool, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(root, &["config", "--get", "commit.cleanup"], Access::Read, &ro, None)?;
    let value = String::from_utf8_lossy(&out.stdout);
    Ok(!matches!(value.trim(), "verbatim" | "whitespace" | "scissors"))
}

/// Every non-blank line starts with the comment prefix: git would leave the message empty.
pub(crate) fn only_comments(message: &str, comment: &str) -> bool {
    message.lines().filter(|l| !l.trim().is_empty()).all(|l| l.starts_with(comment))
}

/// Edit message / drop / move one commit: an interactive rebase from its parent (from its
/// grandparent to move it down), with every other commit picked as it is.
pub fn edit_commit(
    runner: &GitRunner,
    root: &Path,
    sha: &str,
    edit: &CommitEdit,
    autostash: bool,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    check(sha)?;
    let full = resolve_commit(runner, root, sha)?;
    let first_parent = |c: &str| -> Result<Option<String>, GitError> {
        let out = read(runner, root, &["rev-list", "--parents", "-n1", c, "--"])?;
        Ok(out.split_whitespace().nth(1).map(str::to_string))
    };
    let base = match edit {
        CommitEdit::MoveDown => match first_parent(&full)? {
            None => return Err(plain_error(OLDEST)),
            Some(parent) => first_parent(&parent)?,
        },
        _ => first_parent(&full)?,
    };
    let plan = rebase_plan(runner, root, base.as_deref())?;
    if !plan.commits.iter().any(|c| c.sha == full) {
        return Err(plain_error(not_on_path(&plan.branch)));
    }
    let todo = edit_items(&plan.commits, &full, edit)?;
    let s7 = short(&full);
    let (label, message) = match edit {
        CommitEdit::Reword { .. } => ("edit message", format!("Edited message of {s7}.")),
        CommitEdit::Drop => ("drop commit", format!("Dropped {s7}.")),
        CommitEdit::MoveUp => ("move commit", format!("Moved {s7} up.")),
        CommitEdit::MoveDown => ("move commit", format!("Moved {s7} down.")),
    };
    let req = RebaseRequest { base: plan.base, head: plan.head, todo, autostash };
    rewrite(runner, root, &req, label, Some(message), cancel, on_line)
}

/// A full sha is shown as sha7; anything else as given.
fn display_rev(rev: &str) -> &str {
    let full = matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| b.is_ascii_hexdigit());
    if full {
        short(rev)
    } else {
        rev
    }
}

/// Rebases the checked-out branch onto `onto` (a sha or a local / remote-tracking branch name)
/// with plain `git rebase`, which writes its own `update-ref`s. Label `rebase onto {onto}`.
pub fn rebase_onto(
    runner: &GitRunner,
    root: &Path,
    onto: &str,
    autostash: bool,
    expected: Option<&str>,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    let (branch_ref, head) = preflight(runner, root, autostash, expected)?;
    let not_found = || plain_error(format!("No commit or branch named {onto}."));
    if onto.is_empty() || onto.starts_with('-') {
        return Err(not_found());
    }
    let spec = format!("{onto}^{{commit}}");
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let onto_sha = match runner.run_with(
        root,
        &["rev-parse", "--verify", "-q", "--end-of-options", &spec],
        Access::Read,
        &ro,
        None,
    ) {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        Err(GitError::Failed { .. }) => String::new(),
        Err(e) => return Err(e),
    };
    if onto_sha.is_empty() {
        return Err(not_found());
    }
    if head.is_empty() {
        return Err(plain_error(NO_CHILDREN));
    }

    // The commits git will replay; plain `git rebase` would flatten a merge among them.
    let range = format!("{onto_sha}..{head}");
    let listed = read(runner, root, &["rev-list", "--parents", &range, "--"])?;
    let mut shas = Vec::new();
    for line in listed.lines() {
        let mut f = line.split_whitespace();
        let Some(sha) = f.next() else { continue };
        if f.count() >= 2 {
            return Err(plain_error(MERGE_IN_RANGE));
        }
        shas.push(sha);
    }
    let targets = update_ref_targets(runner, root, &shas)?;

    let git_dir = git_dir(runner, root)?;
    let shown = display_rev(onto);
    let marker = Marker {
        nonce: new_nonce(),
        orig_head: head,
        message: format!("Rebased {} onto {shown}.", short_branch(&branch_ref)),
        branch: branch_ref,
        label: format!("rebase onto {shown}"),
        refs: targets,
    };
    marker.write(&git_dir, None)?;
    // `--merge`: the backend Gitlane's marker and continue / abort expect, whatever
    // `rebase.backend` says.
    let mut args = vec!["rebase", "--merge"];
    if autostash {
        args.push("--autostash");
    }
    args.push(&onto_sha);
    run_marked(runner, root, &git_dir, &marker, &args, &[], autostash, cancel, on_line)
}

/// `git merge --no-edit <name>` (the repo's config decides fast-forward); `name` must be a
/// local or remote-tracking branch, and HEAD on `expected` (a full ref) when given. Label
/// `merge of {name}`. A conflict leaves the merge in progress and returns git's error.
pub fn merge(
    runner: &GitRunner,
    root: &Path,
    name: &str,
    expected: Option<&str>,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    refuse_in_progress(&git_dir(runner, root)?)?;
    refuse_moved(head_ref(runner, root)?.as_deref(), expected)?;
    let local = format!("refs/heads/{name}");
    let remote = format!("refs/remotes/{name}");
    let exists = !name.is_empty()
        && !name.starts_with('-')
        && read(runner, root, &["for-each-ref", "--format=%(refname)", &local, &remote])?
            .lines()
            .any(|r| r == local || r == remote);
    if !exists {
        return Err(plain_error(format!("No branch named {name}.")));
    }
    with_restore(runner, root, format!("merge of {name}"), ResetMode::Keep, || {
        history::write_streamed(runner, root, &["merge", "--no-edit", name], Some(cancel), &[], on_line)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::{process_env, TestRepo};

    fn rn() -> GitRunner {
        let mut env = process_env();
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
    fn finish_never_fails_after_the_rebase_finished() {
        let (r, [a, _b, _c, d]) = linear();
        let gd = r.path().join(".git");
        let m = Marker {
            nonce: new_nonce(),
            orig_head: a,
            branch: "refs/heads/main".into(),
            label: "interactive rebase".into(),
            message: "Rebased main.".into(),
            refs: vec![("refs/heads/f".into(), d)],
        };
        m.write(&gd, None).unwrap();
        // Every read fails: git can't even start.
        let bin = crate::git_bin::GitBinary { path: "/nonexistent/git".into(), version: (2, 51, 0) };
        let broken = GitRunner::new(bin, Env::new());
        let res = m.finish(&broken, r.path(), &gd);
        assert_eq!(res, OpResult { message: Some("Rebased main.".into()), ..OpResult::default() });
        assert!(!Marker::dir(&gd).exists());
    }

    #[test]
    fn autostash_conflict_decision() {
        // Git's message alone, or the stash list growing alone, is enough.
        assert!(autostash_conflicted(true, true, 0, 0));
        assert!(autostash_conflicted(false, true, 0, 1));
        assert!(autostash_conflicted(false, true, 2, 3));
        // A clean re-apply: nothing said, the list is as it was (or shorter).
        assert!(!autostash_conflicted(false, true, 0, 0));
        assert!(!autostash_conflicted(false, true, 2, 2));
        assert!(!autostash_conflicted(false, true, 2, 1));
        // We started no autostash and git said nothing: not a conflict, whatever the list does.
        assert!(!autostash_conflicted(false, false, 0, 1));
        assert!(!autostash_conflicted(false, false, 0, 0));
        // Git's own message alone counts even when we did not start the autostash
        // (`merge.autoStash` / `rebase.autoStash` in the user's config).
        assert!(autostash_conflicted(true, false, 0, 1));
        assert!(autostash_conflicted(true, false, 0, 0));
    }

    #[test]
    fn stash_count_counts_entries() {
        let r = TestRepo::new();
        r.commit("A", &[("a", "1")]);
        assert_eq!(stash_count(&rn(), r.path()), Some(0));
        r.write(&[("a", "2")]);
        r.git(&["stash"]);
        r.write(&[("a", "3")]);
        r.git(&["stash"]);
        assert_eq!(stash_count(&rn(), r.path()), Some(2));
        let bin = crate::git_bin::GitBinary { path: "/nonexistent/git".into(), version: (2, 51, 0) };
        assert_eq!(stash_count(&GitRunner::new(bin, Env::new()), r.path()), None);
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

        let shas: Vec<&str> = p.commits.iter().map(|c| c.sha.as_str()).collect();
        assert!(update_ref_targets(&rn(), r.path(), &shas).unwrap().is_empty());

        r.git(&["config", "rebase.updateRefs", "true"]);
        let got = update_ref_targets(&rn(), r.path(), &shas).unwrap();
        assert_eq!(got, [("refs/heads/at-b".to_string(), b)]);
    }
}
