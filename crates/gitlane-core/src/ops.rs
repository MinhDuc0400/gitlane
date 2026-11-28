//! Repository operations the UI can request, as one serializable `Op` type.

use crate::branch;
use crate::conflicts::{self, Side};
use crate::history::{self, Step};
use crate::rebase::{self, CommitEdit, RebaseRequest, TodoItem};
use crate::remote::{self, PullMode};
use crate::runner::{Access, CancelToken, GitError, GitRunner, RunOptions, StreamLine};
use crate::wip::{self, PatchAction};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
    Keep,
}

/// Enough to undo an operation that moved a ref: `git reset --<mode> <before>` on `branch`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RestorePoint {
    pub label: String,
    pub before: String,
    pub after: String,
    /// Full ref name (`refs/heads/main`); `None` when HEAD was detached.
    pub branch: Option<String>,
    pub mode: ResetMode,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum Op {
    StageFiles { paths: Vec<String> },
    UnstageFiles { paths: Vec<String> },
    StageAll,
    UnstageAll,
    DiscardFiles { paths: Vec<String> },
    DiscardAll,
    Patch { action: PatchAction, path: String, hunk: u32, lines: Option<Vec<u32>>, hash: String },
    Commit { message: String, amend: bool },
    /// `background`: started by auto-fetch, not the user (skipped instead of failing when busy).
    Fetch { background: bool },
    Pull { mode: PullMode },
    Push { force: bool },
    Checkout { name: String },
    /// `name` is the remote-tracking name, e.g. `origin/feature/x`.
    CheckoutRemote { remote: String, name: String },
    /// `start` must be a commit sha.
    CreateBranch { name: String, start: Option<String>, checkout: bool },
    RenameBranch { old: String, new: String },
    DeleteBranch { name: String, force: bool },
    SetUpstream { branch: String, upstream: Option<String> },
    DeleteRemoteBranch { remote: String, branch: String },
    StashSave { message: Option<String> },
    StashApply { sha: String },
    StashPop { sha: String },
    StashDrop { sha: String },
    CreateTag { name: String, sha: String, message: Option<String> },
    DeleteTag { name: String },
    CheckoutDetached { sha: String },
    /// `path`: absolute, and missing or an empty directory. A new `branch`, or detached when `None`.
    CreateWorktree { path: String, sha: String, branch: Option<String> },
    CherryPick { sha: String },
    Revert { sha: String },
    /// `Keep` is refused (it is only for restoring).
    Reset { sha: String, mode: ResetMode },
    /// Continue / skip / abort the merge, rebase, cherry-pick or revert in progress.
    Continue,
    Skip,
    Abort,
    Restore { point: RestorePoint },
    /// Interactive rebase of the first-parent commits after `base` (None: from the root).
    Rebase { base: Option<String>, head: String, todo: Vec<TodoItem>, autostash: bool },
    /// Edit message / drop / move one commit on the first-parent path.
    EditCommit { sha: String, edit: CommitEdit, autostash: bool },
    /// Rebase the checked-out branch onto `onto`: a sha or a local / remote-tracking branch name.
    /// `branch`: the branch it was offered for (full ref); refused when HEAD is elsewhere.
    RebaseOnto { onto: String, autostash: bool, branch: Option<String> },
    /// `git merge --no-edit <name>`: a local or remote-tracking branch name. `branch`: the
    /// branch it was offered for (full ref); refused when HEAD is elsewhere.
    Merge { name: String, branch: Option<String> },
    /// Write the conflict editor's result to `path` and stage it (refused with markers left).
    ResolveFile { path: String, content: String },
    /// Resolve the conflict at `path` with one side, or remove it when that side deleted it.
    TakeSide { path: String, side: Side },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpClass {
    Local,
    Remote,
    Both,
}

impl Op {
    pub fn class(&self) -> OpClass {
        match self {
            Op::StageFiles { .. }
            | Op::UnstageFiles { .. }
            | Op::StageAll
            | Op::UnstageAll
            | Op::DiscardFiles { .. }
            | Op::DiscardAll
            | Op::Patch { .. }
            | Op::Commit { .. }
            | Op::Checkout { .. }
            | Op::CheckoutRemote { .. }
            | Op::CreateBranch { .. }
            | Op::RenameBranch { .. }
            | Op::DeleteBranch { .. }
            | Op::SetUpstream { .. }
            | Op::StashSave { .. }
            | Op::StashApply { .. }
            | Op::StashPop { .. }
            | Op::StashDrop { .. }
            | Op::CreateTag { .. }
            | Op::DeleteTag { .. }
            | Op::CheckoutDetached { .. }
            | Op::CreateWorktree { .. }
            | Op::CherryPick { .. }
            | Op::Revert { .. }
            | Op::Reset { .. }
            | Op::Continue
            | Op::Skip
            | Op::Abort
            | Op::Restore { .. }
            | Op::Rebase { .. }
            | Op::EditCommit { .. }
            | Op::RebaseOnto { .. }
            | Op::Merge { .. }
            | Op::ResolveFile { .. }
            | Op::TakeSide { .. } => OpClass::Local,
            Op::Fetch { .. } | Op::Push { .. } | Op::DeleteRemoteBranch { .. } => OpClass::Remote,
            Op::Pull { .. } => OpClass::Both,
        }
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct OpResult {
    pub message: Option<String>,
    pub restore: Option<RestorePoint>,
    pub open_path: Option<String>,
    pub skipped: bool,
}

/// The full name of the branch HEAD points at, or `None` when detached.
pub(crate) fn head_ref(runner: &GitRunner, root: &Path) -> Result<Option<String>, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(root, &["symbolic-ref", "-q", "HEAD"], Access::Read, &ro, None)?;
    let name = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    Ok(Some(name).filter(|n| !n.is_empty()))
}

/// HEAD's sha; empty on an unborn branch (where `commit --amend` then fails with git's error).
pub(crate) fn head_sha(runner: &GitRunner, root: &Path) -> Result<String, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(root, &["rev-parse", "-q", "--verify", "HEAD^{commit}"], Access::Read, &ro, None)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Runs `f` and returns a restore point that undoes it with `git reset --<mode> <before>`.
/// None when HEAD was unborn (there is nothing to go back to) or did not move (nothing to undo).
/// A cancel that lands after HEAD moved (a slow `post-commit` hook, say) fails with
/// `GitError::CancelledAfterMove` carrying that restore point.
pub(crate) fn with_restore(
    runner: &GitRunner,
    root: &Path,
    label: String,
    mode: ResetMode,
    f: impl FnOnce() -> Result<(), GitError>,
) -> Result<OpResult, GitError> {
    let before = head_sha(runner, root)?;
    let branch = head_ref(runner, root)?;
    let res = f();
    if let Err(e) = res {
        if !matches!(e, GitError::Cancelled) {
            return Err(e);
        }
        return Err(match head_sha(runner, root) {
            Ok(after) if !before.is_empty() && before != after => {
                GitError::CancelledAfterMove { restore: RestorePoint { label, before, after, branch, mode } }
            }
            _ => e,
        });
    }
    let after = head_sha(runner, root)?;
    let restore = (!before.is_empty() && before != after).then_some(RestorePoint { label, before, after, branch, mode });
    Ok(OpResult { restore, ..OpResult::default() })
}

/// Runs `op`. A failed remote op (one that talks to a remote) whose error looks like an
/// authentication problem gets the terminal hint appended (`remote::auth_hint`).
pub fn run_op(
    runner: &GitRunner,
    root: &Path,
    op: &Op,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    let res = dispatch(runner, root, op, cancel, on_line);
    if op.class() == OpClass::Local {
        return res;
    }
    res.map_err(with_auth_hint)
}

/// Git's error plus a blank line and the hint, when the hint applies; anything else unchanged.
fn with_auth_hint(e: GitError) -> GitError {
    match e {
        GitError::Failed { code, stderr, args } => match remote::auth_hint(&stderr) {
            Some(hint) => GitError::Failed { code, stderr: format!("{}\n\n{hint}", stderr.trim_end()), args },
            None => GitError::Failed { code, stderr, args },
        },
        other => other,
    }
}

fn dispatch(
    runner: &GitRunner,
    root: &Path,
    op: &Op,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    match op {
        Op::StageFiles { paths } => wip::stage_files(runner, root, paths)?,
        Op::UnstageFiles { paths } => wip::unstage_files(runner, root, paths)?,
        Op::StageAll => wip::stage_all(runner, root)?,
        Op::UnstageAll => wip::unstage_all(runner, root)?,
        Op::DiscardFiles { paths } => wip::discard_files(runner, root, paths)?,
        Op::DiscardAll => wip::discard_all(runner, root)?,
        Op::Patch { action, path, hunk, lines, hash } => {
            wip::apply_patch_action(runner, root, *action, path, *hunk, lines.as_deref(), hash)?
        }
        Op::Commit { message, amend: false } => {
            // A plain commit offers no undo, except when it was cancelled after HEAD moved.
            with_restore(runner, root, "commit".into(), ResetMode::Soft, || {
                wip::commit(runner, root, message, false, cancel, on_line)
            })?;
        }
        Op::Commit { message, amend: true } => {
            return with_restore(runner, root, "amend".into(), ResetMode::Soft, || {
                wip::commit(runner, root, message, true, cancel, on_line)
            });
        }
        Op::Fetch { .. } => remote::fetch(runner, root, cancel, on_line)?,
        Op::Pull { mode } => remote::pull(runner, root, *mode, cancel, on_line)?,
        Op::Push { force } => {
            let message = remote::push(runner, root, *force, cancel, on_line)?;
            return Ok(OpResult { message: Some(message), ..OpResult::default() });
        }
        Op::Checkout { name } => branch::checkout(runner, root, name, cancel)?,
        Op::CheckoutRemote { remote, name } => {
            let message = branch::checkout_remote(runner, root, remote, name, cancel)?;
            return Ok(OpResult { message: Some(message), ..OpResult::default() });
        }
        Op::CreateBranch { name, start, checkout } => {
            branch::create_branch(runner, root, name, start.as_deref(), *checkout, cancel)?
        }
        Op::RenameBranch { old, new } => branch::rename_branch(runner, root, old, new)?,
        Op::DeleteBranch { name, force } => branch::delete_branch(runner, root, name, *force)?,
        Op::SetUpstream { branch: b, upstream } => branch::set_upstream(runner, root, b, upstream.as_deref())?,
        Op::DeleteRemoteBranch { remote, branch: b } => {
            branch::delete_remote_branch(runner, root, remote, b, cancel, on_line)?
        }
        Op::StashSave { message } => {
            let message = branch::stash_save(runner, root, message.as_deref())?;
            return Ok(OpResult { message: Some(message), ..OpResult::default() });
        }
        Op::StashApply { sha } => branch::stash_apply(runner, root, sha)?,
        Op::StashPop { sha } => branch::stash_pop(runner, root, sha)?,
        Op::StashDrop { sha } => branch::stash_drop(runner, root, sha)?,
        Op::CreateTag { name, sha, message } => branch::create_tag(runner, root, name, sha, message.as_deref())?,
        Op::DeleteTag { name } => branch::delete_tag(runner, root, name)?,
        Op::CheckoutDetached { sha } => history::checkout_detached(runner, root, sha, cancel)?,
        Op::CreateWorktree { path, sha, branch: b } => {
            history::create_worktree(runner, root, path, sha, b.as_deref(), cancel)?;
            return Ok(OpResult { open_path: Some(path.clone()), ..OpResult::default() });
        }
        Op::CherryPick { sha } => {
            let label = format!("cherry-pick of {}", history::short(sha));
            return with_restore(runner, root, label, ResetMode::Keep, || {
                history::cherry_pick(runner, root, sha, cancel, on_line)
            });
        }
        Op::Revert { sha } => {
            let label = format!("revert of {}", history::short(sha));
            return with_restore(runner, root, label, ResetMode::Keep, || {
                history::revert(runner, root, sha, cancel, on_line)
            });
        }
        Op::Reset { sha, mode } => {
            // A hard reset is undone with --keep, which refuses to clobber uncommitted work.
            let undo = if *mode == ResetMode::Hard { ResetMode::Keep } else { *mode };
            let label = format!("reset to {}", history::short(sha));
            return with_restore(runner, root, label, undo, || history::reset(runner, root, sha, *mode));
        }
        Op::Continue => return history::step_operation(runner, root, Step::Continue, cancel, on_line),
        Op::Skip => return history::step_operation(runner, root, Step::Skip, cancel, on_line),
        Op::Abort => return history::step_operation(runner, root, Step::Abort, cancel, on_line),
        Op::Restore { point } => {
            let message = history::restore(runner, root, point)?;
            return Ok(OpResult { message: Some(message), ..OpResult::default() });
        }
        Op::Rebase { base, head, todo, autostash } => {
            let req = RebaseRequest { base: base.clone(), head: head.clone(), todo: todo.clone(), autostash: *autostash };
            return rebase::run_rebase(runner, root, &req, cancel, on_line);
        }
        Op::EditCommit { sha, edit, autostash } => {
            return rebase::edit_commit(runner, root, sha, edit, *autostash, cancel, on_line);
        }
        Op::RebaseOnto { onto, autostash, branch } => {
            return rebase::rebase_onto(runner, root, onto, *autostash, branch.as_deref(), cancel, on_line);
        }
        Op::Merge { name, branch } => return rebase::merge(runner, root, name, branch.as_deref(), cancel, on_line),
        Op::ResolveFile { path, content } => conflicts::write_resolution(runner, root, path, content)?,
        Op::TakeSide { path, side } => conflicts::take_side(runner, root, path, *side)?,
    }
    Ok(OpResult::default())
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

    fn run(r: &TestRepo, op: &Op) -> Result<OpResult, GitError> {
        run_op(&rn(), r.path(), op, &CancelToken::new(), &mut |_| {})
    }

    #[test]
    fn op_json_shape() {
        let op: Op = serde_json::from_str(
            r#"{"kind":"Patch","action":"Stage","path":"a","hunk":0,"lines":[1,2],"hash":"x"}"#,
        )
        .unwrap();
        assert_eq!(
            op,
            Op::Patch {
                action: PatchAction::Stage,
                path: "a".into(),
                hunk: 0,
                lines: Some(vec![1, 2]),
                hash: "x".into()
            }
        );
        let op: Op = serde_json::from_str(r#"{"kind":"StageAll"}"#).unwrap();
        assert_eq!(op, Op::StageAll);
        let op: Op = serde_json::from_str(r#"{"kind":"Commit","message":"m","amend":true}"#).unwrap();
        assert_eq!(op, Op::Commit { message: "m".into(), amend: true });
        let op: Op = serde_json::from_str(r#"{"kind":"DiscardFiles","paths":["a b"]}"#).unwrap();
        assert_eq!(op, Op::DiscardFiles { paths: vec!["a b".into()] });
        assert_eq!(
            serde_json::to_value(OpResult::default()).unwrap(),
            serde_json::json!({"message": null, "restore": null, "open_path": null, "skipped": false})
        );
        for op in [
            Op::StageAll,
            Op::UnstageAll,
            Op::DiscardAll,
            Op::StageFiles { paths: vec![] },
            Op::UnstageFiles { paths: vec![] },
            Op::DiscardFiles { paths: vec![] },
            Op::Commit { message: String::new(), amend: false },
        ] {
            assert_eq!(op.class(), OpClass::Local);
        }
        let op: Op = serde_json::from_str(r#"{"kind":"Fetch","background":true}"#).unwrap();
        assert_eq!(op, Op::Fetch { background: true });
        assert_eq!(op.class(), OpClass::Remote);
        let op: Op = serde_json::from_str(r#"{"kind":"Pull","mode":"FfOnly"}"#).unwrap();
        assert_eq!(op, Op::Pull { mode: PullMode::FfOnly });
        assert_eq!(op.class(), OpClass::Both);
        let op: Op = serde_json::from_str(r#"{"kind":"Push","force":true}"#).unwrap();
        assert_eq!(op, Op::Push { force: true });
        assert_eq!(op.class(), OpClass::Remote);
        let json = r#"{"kind":"Rebase","base":null,"head":"abcd","todo":[{"sha":"ef01","action":"Squash","message":null}],"autostash":false}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        let todo = vec![TodoItem { sha: "ef01".into(), action: rebase::RebaseAction::Squash, message: None }];
        assert_eq!(op, Op::Rebase { base: None, head: "abcd".into(), todo, autostash: false });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        assert_eq!(op.class(), OpClass::Local);
        let json = r#"{"kind":"EditCommit","sha":"abcd","edit":{"type":"Reword","message":"m"},"autostash":true}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        let edit = CommitEdit::Reword { message: "m".into() };
        assert_eq!(op, Op::EditCommit { sha: "abcd".into(), edit, autostash: true });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        assert_eq!(op.class(), OpClass::Local);
        let json = r#"{"kind":"RebaseOnto","onto":"origin/main","autostash":true,"branch":"refs/heads/main"}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        let branch = Some("refs/heads/main".to_string());
        assert_eq!(op, Op::RebaseOnto { onto: "origin/main".into(), autostash: true, branch: branch.clone() });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        assert_eq!(op.class(), OpClass::Local);
        let json = r#"{"kind":"Merge","name":"origin/side","branch":"refs/heads/main"}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        assert_eq!(op, Op::Merge { name: "origin/side".into(), branch });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        assert_eq!(op.class(), OpClass::Local);
        // Unknown branch: null.
        let json = r#"{"kind":"Merge","name":"side","branch":null}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        assert_eq!(op, Op::Merge { name: "side".into(), branch: None });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        let json = r#"{"kind":"RebaseOnto","onto":"main","autostash":false,"branch":null}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        assert_eq!(op, Op::RebaseOnto { onto: "main".into(), autostash: false, branch: None });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        let json = r#"{"kind":"ResolveFile","path":"f","content":"a\n"}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        assert_eq!(op, Op::ResolveFile { path: "f".into(), content: "a\n".into() });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        assert_eq!(op.class(), OpClass::Local);
        let json = r#"{"kind":"TakeSide","path":"f","side":"Ours"}"#;
        let op: Op = serde_json::from_str(json).unwrap();
        assert_eq!(op, Op::TakeSide { path: "f".into(), side: Side::Ours });
        assert_eq!(serde_json::to_string(&op).unwrap(), json);
        assert_eq!(op.class(), OpClass::Local);
        let op: Op = serde_json::from_str(r#"{"kind":"TakeSide","path":"f","side":"Theirs"}"#).unwrap();
        assert_eq!(op, Op::TakeSide { path: "f".into(), side: Side::Theirs });
    }

    #[test]
    fn remote_op_errors_get_the_auth_hint() {
        let hint = remote::auth_hint("permission denied (publickey").unwrap();
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["remote", "add", "origin", "ssh://example.invalid/x"]);
        r.git(&["config", "core.sshCommand", "echo 'git@x: Permission denied (publickey).' >&2; exit 255 #"]);
        for op in [Op::Fetch { background: false }, Op::Pull { mode: PullMode::Default }, Op::Push { force: false }] {
            let e = run(&r, &op).unwrap_err().to_string();
            assert!(e.contains("Permission denied (publickey)"), "{op:?}: {e}");
            assert!(e.ends_with(&format!("\n\n{hint}")), "{op:?}: {e}");
        }
        // Not an auth problem: git's error alone.
        r.git(&["remote", "set-url", "origin", "/nonexistent/x"]);
        let e = run(&r, &Op::Fetch { background: false }).unwrap_err().to_string();
        assert!(!e.contains(hint), "{e}");
        // A cancel stays exactly "Cancelled".
        let cancel = CancelToken::new();
        cancel.cancel();
        let e = run_op(&rn(), r.path(), &Op::Fetch { background: false }, &cancel, &mut |_| {}).unwrap_err();
        assert_eq!(e.to_string(), "Cancelled");
    }

    #[test]
    fn run_op_dispatches_staging() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n2\n")]);
        r.write(&[("f", "1\nTWO\n"), ("u", "u\n")]);
        let res = run(&r, &Op::StageFiles { paths: vec!["u".into()] }).unwrap();
        assert_eq!(res, OpResult::default());
        assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "u\n");
        let raw = crate::wip::file_patch_bytes(&rn(), r.path(), "f", false).unwrap();
        let hash = crate::wip::patch_hash(&raw);
        let op = Op::Patch { action: PatchAction::Stage, path: "f".into(), hunk: 0, lines: None, hash };
        run(&r, &op).unwrap();
        assert_eq!(r.git(&["show", ":f"]), "1\nTWO\n");
        run(&r, &Op::UnstageAll).unwrap();
        assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "");
        run(&r, &Op::DiscardAll).unwrap();
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn commit_and_amend() {
        let r = TestRepo::new();
        let base = r.commit("base", &[("f", "1\n")]);
        r.write(&[("f", "2\n")]);
        r.git(&["add", "f"]);
        let res = run(&r, &Op::Commit { message: "Sum\n\nBody".into(), amend: false }).unwrap();
        assert_eq!(res.restore, None);
        assert_eq!(r.git(&["log", "-1", "--format=%B"]), "Sum\n\nBody\n\n");
        let first = r.head();
        assert_ne!(first, base);

        r.write(&[("g", "new\n")]);
        r.git(&["add", "g"]);
        let res = run(&r, &Op::Commit { message: "Amended".into(), amend: true }).unwrap();
        let after = r.head();
        assert_eq!(
            res.restore,
            Some(RestorePoint {
                label: "amend".into(),
                before: first.clone(),
                after: after.clone(),
                branch: Some("refs/heads/main".into()),
                mode: ResetMode::Soft,
            })
        );
        assert_ne!(after, first);
        assert_eq!(r.git(&["rev-list", "--count", "HEAD"]), "2\n");
        assert_eq!(r.git(&["rev-parse", "HEAD~1"]).trim(), base);
        assert_eq!(r.git(&["log", "-1", "--format=%B"]), "Amended\n\n");
        assert_eq!(r.git(&["ls-tree", "--name-only", "HEAD"]), "f\ng\n");

        // Detached HEAD: no branch in the restore point.
        r.git(&["checkout", "-q", "--detach"]);
        let res = run(&r, &Op::Commit { message: "Again".into(), amend: true }).unwrap();
        let rp = res.restore.unwrap();
        assert_eq!(rp.branch, None);
        assert_eq!(rp.before, after);
        assert_eq!(rp.after, r.head());

        // Amend on an unborn branch: git's own error.
        let r = TestRepo::new();
        r.write(&[("a", "1\n")]);
        r.git(&["add", "a"]);
        let e = run(&r, &Op::Commit { message: "x".into(), amend: true }).unwrap_err();
        assert!(e.to_string().contains("nothing to amend"), "{e}");
    }

    #[test]
    fn no_restore_point_when_head_did_not_move() {
        let r = TestRepo::new();
        let base = r.commit("base", &[("f", "1\n")]);
        // A reset to HEAD itself changes nothing to restore.
        let res = run(&r, &Op::Reset { sha: base.clone(), mode: ResetMode::Mixed }).unwrap();
        assert_eq!(res.restore, None);
        assert_eq!(r.head(), base);
    }
}
