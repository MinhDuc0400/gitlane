//! Commit-menu operations (detached checkout, worktree, cherry-pick, revert, reset), the
//! in-progress operation controls (continue / skip / abort) and restoring a previous HEAD.
//! Every sha goes through `check_sha` before git runs; failures are git's own text.

use crate::branch::{check_branch_name, write_cancellable};
use crate::diff::check_sha;
use crate::editor::editor_command;
use crate::ops::{head_ref, head_sha, OpResult, ResetMode, RestorePoint};
use crate::rebase::{note_autostash, watch_autostash, Marker, NO_HELPER};
use crate::runner::{Access, CancelToken, GitError, GitRunner, RunOptions, StreamLine};
use crate::status::{git_dir, operation, OperationKind};
use crate::wip::plain_error;
use std::path::{Component, Path};

fn sha_ok(sha: &str) -> Result<(), GitError> {
    check_sha(sha).map_err(plain_error)
}

/// The first seven characters of a sha (all of it when shorter), for labels and messages.
pub(crate) fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn write(runner: &GitRunner, root: &Path, args: &[&str]) -> Result<(), GitError> {
    runner.run(root, args, Access::Write).map(|_| ())
}

/// The git command (and the operation's name in messages) for an operation in progress.
pub(crate) fn command(kind: OperationKind) -> &'static str {
    match kind {
        OperationKind::Merge => "merge",
        OperationKind::Rebase => "rebase",
        OperationKind::CherryPick => "cherry-pick",
        OperationKind::Revert => "revert",
    }
}

/// A write whose output is streamed, with `env` applied over the write defaults. A failure
/// reports git's stderr and then its stdout (some failures, like unresolved conflicts or an
/// empty commit, are explained only on stdout).
pub(crate) fn write_streamed(
    runner: &GitRunner,
    root: &Path,
    args: &[&str],
    cancel: Option<&CancelToken>,
    env: &[(&str, &str)],
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    let ro = RunOptions { cancel, env, ..RunOptions::default() };
    let mut stdout_lines: Vec<String> = Vec::new();
    let mut tee = |l: StreamLine| {
        if let StreamLine::Stdout(s) = &l {
            stdout_lines.push(s.clone());
        }
        on_line(l);
    };
    match runner.run_with(root, args, Access::Write, &ro, Some(&mut tee)) {
        Ok(_) => Ok(()),
        Err(GitError::Failed { code, stderr, args }) => {
            let stdout = stdout_lines.join("\n");
            let text: Vec<&str> = [stderr.trim(), stdout.trim()].into_iter().filter(|t| !t.is_empty()).collect();
            Err(GitError::Failed { code, stderr: text.join("\n"), args })
        }
        Err(e) => Err(e),
    }
}

pub fn checkout_detached(runner: &GitRunner, root: &Path, sha: &str, cancel: &CancelToken) -> Result<(), GitError> {
    sha_ok(sha)?;
    write_cancellable(runner, root, &["switch", "--detach", sha], cancel)
}

/// `path` must be absolute, free of `..`, and missing or an empty directory.
fn check_worktree_path(path: &str) -> Result<(), GitError> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(plain_error(format!("The worktree path must be absolute: {path}")));
    }
    if p.components().any(|c| c == Component::ParentDir) {
        return Err(plain_error(format!("The worktree path must not contain \"..\": {path}")));
    }
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(plain_error(format!("Can't use {path} for a worktree: {e}"))),
        Ok(m) if m.is_dir() => {
            let mut entries =
                std::fs::read_dir(p).map_err(|e| plain_error(format!("Can't use {path} for a worktree: {e}")))?;
            if entries.next().is_some() {
                return Err(plain_error(format!("{path} already exists and is not empty.")));
            }
            Ok(())
        }
        Ok(_) => Err(plain_error(format!("{path} already exists and is not empty."))),
    }
}

/// `git worktree add` at `path` on `sha`: on a new `branch`, or detached when `None`.
pub fn create_worktree(
    runner: &GitRunner,
    root: &Path,
    path: &str,
    sha: &str,
    branch: Option<&str>,
    cancel: &CancelToken,
) -> Result<(), GitError> {
    check_worktree_path(path)?;
    sha_ok(sha)?;
    match branch {
        Some(b) => {
            check_branch_name(runner, root, b)?;
            write_cancellable(runner, root, &["worktree", "add", "-b", b, path, sha], cancel)
        }
        None => write_cancellable(runner, root, &["worktree", "add", "--detach", path, sha], cancel),
    }
}

/// How many parents `sha` has (it must already have passed `check_sha`).
fn parent_count(runner: &GitRunner, root: &Path, sha: &str) -> Result<usize, GitError> {
    let out = runner.run(root, &["rev-list", "-n", "1", "--parents", sha, "--"], Access::Read)?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split_whitespace().count().saturating_sub(1))
}

/// `git <cmd> [<flags>] [-m 1] <sha>`: a merge commit is taken relative to its first parent.
fn apply_commit(
    runner: &GitRunner,
    root: &Path,
    cmd: &[&str],
    sha: &str,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    sha_ok(sha)?;
    let mut args = cmd.to_vec();
    if parent_count(runner, root, sha)? >= 2 {
        args.extend(["-m", "1"]);
    }
    args.push(sha);
    write_streamed(runner, root, &args, Some(cancel), &[], on_line)
}

/// Stops with git's error (and the cherry-pick in progress) on a conflict. Cancellable: it
/// runs commit hooks.
pub fn cherry_pick(
    runner: &GitRunner,
    root: &Path,
    sha: &str,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    apply_commit(runner, root, &["cherry-pick"], sha, cancel, on_line)
}

/// Never opens an editor: the default `Revert "…"` message is used.
pub fn revert(
    runner: &GitRunner,
    root: &Path,
    sha: &str,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    apply_commit(runner, root, &["revert", "--no-edit"], sha, cancel, on_line)
}

/// `git reset --soft|--mixed|--hard <sha>`. `Keep` is only for restoring.
pub fn reset(runner: &GitRunner, root: &Path, sha: &str, mode: ResetMode) -> Result<(), GitError> {
    let flag = match mode {
        ResetMode::Soft => "--soft",
        ResetMode::Mixed => "--mixed",
        ResetMode::Hard => "--hard",
        ResetMode::Keep => return Err(plain_error("Reset with --keep is only used to restore a previous HEAD.")),
    };
    sha_ok(sha)?;
    write(runner, root, &["reset", flag, sha, "--"])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    Skip,
    Abort,
}

/// Continues, skips or aborts the merge, rebase, cherry-pick or revert in progress (whoever
/// started it). Continue and skip can run hooks, so they are cancellable.
///
/// A rebase Gitlane started (its marker matches the rebase's `orig-head`) continues with the
/// message helper as `GIT_EDITOR`, so later rewords and squashes still get their messages,
/// and finishing it returns its restore point and message. Any other marker is stale and is
/// removed first.
pub fn step_operation(
    runner: &GitRunner,
    root: &Path,
    step: Step,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<OpResult, GitError> {
    let dir = git_dir(runner, root)?;
    let kind = operation(&dir)
        .map(|o| o.kind)
        .ok_or_else(|| plain_error("No merge, rebase, cherry-pick or revert is in progress."))?;
    let cmd = command(kind);
    let (flag, cancel) = match step {
        Step::Continue => ("--continue", Some(cancel)),
        Step::Skip if kind == OperationKind::Merge => return Err(plain_error("A merge can't be skipped.")),
        Step::Skip => ("--skip", Some(cancel)),
        Step::Abort => ("--abort", None),
    };
    let marker = if kind == OperationKind::Rebase { Marker::current(&dir) } else { None };
    // A `rebase -i` Gitlane started needs the helper for the messages still to come.
    let editor = match (&marker, step) {
        (Some(_), Step::Continue | Step::Skip) if Marker::interactive(&dir) => match runner.editor_helper() {
            Some(helper) => Some(editor_command(helper, "message", &Marker::dir(&dir))),
            None => return Err(plain_error(NO_HELPER)),
        },
        _ => None,
    };
    let env: Vec<(&str, &str)> = editor.iter().map(|e| ("GIT_EDITOR", e.as_str())).collect();
    // A rebase started with an autostash keeps it in its state dir until it ends; this fresh git
    // process measures the stash list itself.
    let autostash = kind == OperationKind::Rebase
        && ["rebase-merge", "rebase-apply"].iter().any(|d| dir.join(d).join("autostash").is_file());
    let (res, autostash_conflict) = watch_autostash(runner, root, autostash, on_line, |on_line| {
        write_streamed(runner, root, &[cmd, flag], cancel, &env, on_line)
    });
    let Some(marker) = marker else {
        return res.map(|()| note_autostash(OpResult::default(), autostash_conflict));
    };
    if operation(&dir).is_some_and(|o| o.kind == OperationKind::Rebase) {
        // Stopped again (or the step failed): the marker stays for the next step.
        return res.map(|()| OpResult::default());
    }
    match res {
        Ok(()) if step != Step::Abort => Ok(note_autostash(marker.finish(runner, root, &dir), autostash_conflict)),
        other => {
            Marker::remove(&dir);
            other.map(|()| OpResult::default())
        }
    }
}

/// Undoes the op that made `point`, if no operation is in progress and HEAD is still exactly
/// where that op left it (same branch, same commit): `git reset --<mode> <before>`. Returns the
/// toast text.
pub fn restore(runner: &GitRunner, root: &Path, point: &RestorePoint) -> Result<String, GitError> {
    sha_ok(&point.before)?;
    sha_ok(&point.after)?;
    let flag = match point.mode {
        ResetMode::Soft => "--soft",
        ResetMode::Mixed => "--mixed",
        ResetMode::Keep => "--keep",
        // Restore points never carry Hard (a hard reset is undone with --keep), and restoring
        // must never throw uncommitted work away.
        ResetMode::Hard => return Err(plain_error("A previous HEAD is never restored with a hard reset.")),
    };
    // A reset would silently end the operation, dropping its conflict stages or pending commit.
    if let Some(op) = operation(&git_dir(runner, root)?) {
        let name = command(op.kind);
        return Err(plain_error(format!("Finish or abort the {name} in progress first; nothing was restored.")));
    }
    if head_ref(runner, root)? != point.branch || head_sha(runner, root)? != point.after {
        return Err(plain_error(format!("HEAD has moved since the {}; nothing was restored.", point.label)));
    }
    write(runner, root, &["reset", flag, &point.before, "--"])?;
    let name = match &point.branch {
        Some(b) => b.strip_prefix("refs/heads/").unwrap_or(b),
        None => "HEAD",
    };
    Ok(format!("Restored {name} to {}", short(&point.before)))
}

/// The commit as an mbox patch (`git format-patch -1 --stdout`).
pub fn format_patch(runner: &GitRunner, root: &Path, sha: &str) -> Result<Vec<u8>, GitError> {
    sha_ok(sha)?;
    let out = runner.run(root, &["format-patch", "-1", "--stdout", sha, "--"], Access::Read)?;
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_bin::find_git;
    use crate::ops::{run_op, Op, OpClass, OpResult, ResetMode, RestorePoint};
    use crate::runner::{CancelToken, GitError, GitRunner};
    use crate::status::{git_dir, operation, OperationKind};
    use crate::testutil::{process_env, TestRepo};

    fn rn() -> GitRunner {
        let mut env = process_env();
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn run(r: &TestRepo, op: Op) -> Result<OpResult, GitError> {
        run_op(&rn(), r.path(), &op, &CancelToken::new(), &mut |_| {})
    }

    fn op_kind(r: &TestRepo) -> Option<OperationKind> {
        operation(&git_dir(&rn(), r.path()).unwrap()).map(|o| o.kind)
    }

    fn read(r: &TestRepo, f: &str) -> Option<String> {
        std::fs::read_to_string(r.path().join(f)).ok()
    }

    fn cur(r: &TestRepo) -> Option<String> {
        r.try_git(&["symbolic-ref", "-q", "HEAD"]).ok().map(|s| s.trim().to_string())
    }

    /// The repo's whole observable state: HEAD, branch, index and worktree status.
    fn state(r: &TestRepo) -> (String, Option<String>, String, String) {
        (r.head(), cur(r), r.git(&["ls-files", "-s"]), r.git(&["status", "--porcelain", "-uall"]))
    }

    /// `main`: base (f=1, u=u) then tip (f=2, adds g). Returns (repo, base, tip).
    fn two_commits() -> (TestRepo, String, String) {
        let r = TestRepo::new();
        let base = r.commit("base", &[("f", "1\n"), ("u", "u\n")]);
        let tip = r.commit("tip", &[("f", "2\n"), ("g", "g\n")]);
        (r, base, tip)
    }

    /// `main` and `dev` both change `f` from base; returns (repo, main tip, dev tip), on `main`.
    fn diverged() -> (TestRepo, String, String) {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["checkout", "-q", "-b", "dev"]);
        let dev = r.commit("dev change", &[("f", "dev\n")]);
        r.git(&["checkout", "-q", "main"]);
        let main = r.commit("main change", &[("f", "main\n")]);
        (r, main, dev)
    }

    fn reset(sha: &str, mode: ResetMode) -> Op {
        Op::Reset { sha: sha.into(), mode }
    }

    #[test]
    fn op_json_shape_and_class() {
        let op: Op = serde_json::from_str(r#"{"kind":"Reset","sha":"abcd","mode":"Hard"}"#).unwrap();
        assert_eq!(op, reset("abcd", ResetMode::Hard));
        let op: Op = serde_json::from_str(r#"{"kind":"CreateWorktree","path":"/x","sha":"abcd","branch":null}"#).unwrap();
        assert_eq!(op, Op::CreateWorktree { path: "/x".into(), sha: "abcd".into(), branch: None });
        let op: Op = serde_json::from_str(
            r#"{"kind":"Restore","point":{"label":"amend","before":"aaaa","after":"bbbb","branch":null,"mode":"Keep"}}"#,
        )
        .unwrap();
        let point = RestorePoint {
            label: "amend".into(),
            before: "aaaa".into(),
            after: "bbbb".into(),
            branch: None,
            mode: ResetMode::Keep,
        };
        assert_eq!(op, Op::Restore { point: point.clone() });
        for op in [
            Op::CheckoutDetached { sha: "abcd".into() },
            Op::CreateWorktree { path: "/x".into(), sha: "abcd".into(), branch: None },
            Op::CherryPick { sha: "abcd".into() },
            Op::Revert { sha: "abcd".into() },
            reset("abcd", ResetMode::Soft),
            Op::Continue,
            Op::Skip,
            Op::Abort,
            Op::Restore { point },
        ] {
            assert_eq!(op.class(), OpClass::Local, "{op:?}");
            let json = serde_json::to_string(&op).unwrap();
            assert_eq!(serde_json::from_str::<Op>(&json).unwrap(), op);
        }
    }

    #[test]
    fn reset_soft_mixed_hard() {
        let main = Some("refs/heads/main".to_string());
        let undo = |mode, before: &str, after: &str| RestorePoint {
            label: format!("reset to {}", &after[..7]),
            before: before.into(),
            after: after.into(),
            branch: main.clone(),
            mode,
        };

        let (r, base, tip) = two_commits();
        let res = run(&r, reset(&base, ResetMode::Soft)).unwrap();
        assert_eq!(res.restore, Some(undo(ResetMode::Soft, &tip, &base)));
        assert_eq!(r.head(), base);
        assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "f\ng\n");
        assert_eq!(r.git(&["diff", "--name-only"]), "");
        assert_eq!(read(&r, "f").as_deref(), Some("2\n"));

        let (r, base, tip) = two_commits();
        let res = run(&r, reset(&base, ResetMode::Mixed)).unwrap();
        assert_eq!(res.restore, Some(undo(ResetMode::Mixed, &tip, &base)));
        assert_eq!(r.head(), base);
        assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "");
        assert_eq!(r.git(&["status", "--porcelain"]), " M f\n?? g\n");
        assert_eq!(read(&r, "f").as_deref(), Some("2\n"));

        let (r, base, tip) = two_commits();
        r.write(&[("u", "dirty\n")]);
        let res = run(&r, reset(&base, ResetMode::Hard)).unwrap();
        // Undoing a hard reset uses --keep, which never clobbers uncommitted work.
        assert_eq!(res.restore, Some(undo(ResetMode::Keep, &tip, &base)));
        assert_eq!(r.head(), base);
        assert_eq!(r.git(&["status", "--porcelain"]), "");
        assert_eq!(read(&r, "f").as_deref(), Some("1\n"));
        assert_eq!(read(&r, "g"), None);
        assert_eq!(read(&r, "u").as_deref(), Some("u\n"));

        // Keep is refused; so is a bad sha. Nothing moves.
        let (r, base, tip) = two_commits();
        let e = run(&r, reset(&base, ResetMode::Keep)).unwrap_err();
        assert!(!e.to_string().is_empty());
        let e = run(&r, reset("--hard", ResetMode::Soft)).unwrap_err();
        assert!(e.to_string().starts_with("Invalid commit id"), "{e}");
        assert_eq!(r.head(), tip);
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn restore_after_each_reset() {
        // Soft: staged and unstaged work survive the round trip exactly.
        let (r, base, _) = two_commits();
        r.write(&[("s", "staged\n"), ("u", "edited\n"), ("x", "untracked\n")]);
        r.git(&["add", "s"]);
        let before = state(&r);
        let rp = run(&r, reset(&base, ResetMode::Soft)).unwrap().restore.unwrap();
        let res = run(&r, Op::Restore { point: rp }).unwrap();
        assert_eq!(res.message, Some(format!("Restored main to {}", &before.0[..7])));
        assert_eq!(res.restore, None);
        assert_eq!(state(&r), before);

        // Mixed: unstaged and untracked work survive exactly.
        let (r, base, _) = two_commits();
        r.write(&[("u", "edited\n"), ("x", "untracked\n")]);
        let before = state(&r);
        let rp = run(&r, reset(&base, ResetMode::Mixed)).unwrap().restore.unwrap();
        run(&r, Op::Restore { point: rp }).unwrap();
        assert_eq!(state(&r), before);

        // Hard, then later work in files the reset didn't touch: --keep brings the commit back
        // and leaves that work alone.
        let (r, base, tip) = two_commits();
        let rp = run(&r, reset(&base, ResetMode::Hard)).unwrap().restore.unwrap();
        r.write(&[("u", "later\n"), ("x", "untracked\n")]);
        run(&r, Op::Restore { point: rp }).unwrap();
        assert_eq!(r.head(), tip);
        assert_eq!(read(&r, "f").as_deref(), Some("2\n"));
        assert_eq!(read(&r, "g").as_deref(), Some("g\n"));
        assert_eq!(read(&r, "u").as_deref(), Some("later\n"));
        assert_eq!(r.git(&["status", "--porcelain"]), " M u\n?? x\n");

        // Detached HEAD: the restore point has no branch and the message says HEAD.
        let (r, base, tip) = two_commits();
        r.git(&["checkout", "-q", "--detach"]);
        let rp = run(&r, reset(&base, ResetMode::Mixed)).unwrap().restore.unwrap();
        assert_eq!(rp.branch, None);
        let res = run(&r, Op::Restore { point: rp }).unwrap();
        assert_eq!(res.message, Some(format!("Restored HEAD to {}", &tip[..7])));
        assert_eq!(r.head(), tip);
    }

    #[test]
    fn restore_after_hard_reset_never_clobbers_changes() {
        let (r, base, _) = two_commits();
        let rp = run(&r, reset(&base, ResetMode::Hard)).unwrap().restore.unwrap();
        // `f` differs between base and the restore target, and now has uncommitted work.
        r.write(&[("f", "precious\n")]);
        let before = state(&r);
        let e = run(&r, Op::Restore { point: rp }).unwrap_err().to_string();
        assert!(e.contains("'f'") && e.contains("Could not reset index file"), "{e}");
        assert_eq!(state(&r), before);
        assert_eq!(read(&r, "f").as_deref(), Some("precious\n"));
    }

    #[test]
    fn restore_refused_after_head_moved() {
        let (r, base, _) = two_commits();
        let rp = run(&r, reset(&base, ResetMode::Soft)).unwrap().restore.unwrap();
        let moved = r.commit("from the terminal", &[]);
        let before = state(&r);
        let e = run(&r, Op::Restore { point: rp }).unwrap_err().to_string();
        assert_eq!(e, format!("HEAD has moved since the reset to {}; nothing was restored.", &base[..7]));
        assert_eq!(r.head(), moved);
        assert_eq!(state(&r), before);
    }

    #[test]
    fn restore_refused_after_branch_switch() {
        let (r, base, _) = two_commits();
        let rp = run(&r, reset(&base, ResetMode::Mixed)).unwrap().restore.unwrap();
        let msg = format!("HEAD has moved since the reset to {}; nothing was restored.", &base[..7]);
        // Same commit, different branch.
        r.git(&["checkout", "-q", "-b", "other"]);
        let e = run(&r, Op::Restore { point: rp.clone() }).unwrap_err().to_string();
        assert_eq!(e, msg);
        assert_eq!(r.head(), base);
        assert_eq!(r.git(&["rev-parse", "main"]).trim(), base);
        // Same commit, detached.
        r.git(&["checkout", "-q", "--detach"]);
        let e = run(&r, Op::Restore { point: rp.clone() }).unwrap_err().to_string();
        assert_eq!(e, msg);
        assert_eq!(r.head(), base);
        // A restore point with a malformed sha never reaches git.
        r.git(&["checkout", "-q", "main"]);
        let bad = RestorePoint { before: "--hard".into(), ..rp };
        let e = run(&r, Op::Restore { point: bad }).unwrap_err().to_string();
        assert!(e.starts_with("Invalid commit id"), "{e}");
        assert_eq!(r.head(), base);
    }

    #[test]
    fn cherry_pick_and_restore() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["checkout", "-q", "-b", "dev"]);
        let pick = r.commit("add h", &[("h", "h\n")]);
        r.git(&["checkout", "-q", "main"]);
        let main = r.commit("main change", &[("f", "2\n")]);

        let res = run(&r, Op::CherryPick { sha: pick.clone() }).unwrap();
        let head = r.head();
        assert_eq!(r.git(&["rev-parse", "HEAD~1"]).trim(), main);
        assert_eq!(r.git(&["log", "-1", "--format=%s"]), "add h\n");
        assert_eq!(read(&r, "h").as_deref(), Some("h\n"));
        assert_eq!(
            res.restore,
            Some(RestorePoint {
                label: format!("cherry-pick of {}", &pick[..7]),
                before: main.clone(),
                after: head,
                branch: Some("refs/heads/main".into()),
                mode: ResetMode::Keep,
            })
        );

        let res = run(&r, Op::Restore { point: res.restore.unwrap() }).unwrap();
        assert_eq!(res.message, Some(format!("Restored main to {}", &main[..7])));
        assert_eq!(r.head(), main);
        assert_eq!(read(&r, "h"), None);
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn cherry_pick_merge_uses_first_parent() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["checkout", "-q", "-b", "side"]);
        r.commit("side", &[("s", "s\n")]);
        r.git(&["checkout", "-q", "-b", "topic", "main"]);
        r.commit("topic", &[("t", "t\n")]);
        let merge = r.merge("side", "merge side");
        r.git(&["checkout", "-q", "main"]);

        run(&r, Op::CherryPick { sha: merge }).unwrap();
        // Relative to its first parent (topic), the merge only brought in `s`.
        assert_eq!(read(&r, "s").as_deref(), Some("s\n"));
        assert_eq!(read(&r, "t"), None);
        assert_eq!(r.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 1);
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn cherry_pick_conflict_leaves_operation_and_no_restore_point() {
        let (r, main, dev) = diverged();
        let e = run(&r, Op::CherryPick { sha: dev.clone() }).unwrap_err().to_string();
        assert!(e.contains("could not apply"), "{e}");
        assert_eq!(op_kind(&r), Some(OperationKind::CherryPick));
        assert_eq!(r.head(), main);
        // A malformed sha never reaches git.
        let e = run(&r, Op::CherryPick { sha: "-m".into() }).unwrap_err().to_string();
        assert!(e.starts_with("Invalid commit id"), "{e}");
    }

    #[test]
    fn continue_after_resolving_conflict() {
        let (r, main, dev) = diverged();
        // Any editor git opened would fail the command.
        r.git(&["config", "core.editor", "false"]);
        run(&r, Op::CherryPick { sha: dev }).unwrap_err();
        r.write(&[("f", "resolved\n")]);
        r.git(&["add", "f"]);
        let res = run(&r, Op::Continue).unwrap();
        assert_eq!(res, OpResult::default());
        assert_eq!(op_kind(&r), None);
        assert_eq!(r.git(&["rev-parse", "HEAD~1"]).trim(), main);
        assert_eq!(r.git(&["log", "-1", "--format=%s"]), "dev change\n");
        assert_eq!(r.git(&["show", "HEAD:f"]), "resolved\n");
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn step_errors_keep_stdout_and_stderr() {
        let (r, main, dev) = diverged();
        run(&r, Op::CherryPick { sha: dev }).unwrap_err();
        // Continuing without resolving: git explains on stderr and lists the file on stdout.
        let e = run(&r, Op::Continue).unwrap_err().to_string();
        assert!(e.contains("Committing is not possible because you have unmerged files."), "{e}");
        assert!(e.contains("U\tf"), "{e}");
        assert!(e.find("Committing").unwrap() < e.find("U\tf").unwrap(), "{e}");
        assert_eq!(op_kind(&r), Some(OperationKind::CherryPick));
        assert_eq!(r.head(), main);
    }

    #[test]
    fn skip_and_abort_cherry_pick() {
        let (r, main, dev) = diverged();
        run(&r, Op::CherryPick { sha: dev.clone() }).unwrap_err();
        run(&r, Op::Skip).unwrap();
        assert_eq!(op_kind(&r), None);
        assert_eq!(r.head(), main);
        assert_eq!(r.git(&["status", "--porcelain"]), "");

        run(&r, Op::CherryPick { sha: dev }).unwrap_err();
        assert_eq!(op_kind(&r), Some(OperationKind::CherryPick));
        run(&r, Op::Abort).unwrap();
        assert_eq!(op_kind(&r), None);
        assert_eq!(r.head(), main);
        assert_eq!(read(&r, "f").as_deref(), Some("main\n"));
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn revert_no_editor() {
        let r = TestRepo::new();
        r.git(&["config", "core.editor", "false"]);
        r.commit("base", &[("f", "1\n")]);
        let add = r.commit("Add g", &[("g", "g\n")]);
        let res = run(&r, Op::Revert { sha: add.clone() }).unwrap();
        assert_eq!(r.git(&["log", "-1", "--format=%s"]), "Revert \"Add g\"\n");
        assert_eq!(read(&r, "g"), None);
        let rp = res.restore.unwrap();
        assert_eq!(rp.label, format!("revert of {}", &add[..7]));
        assert_eq!(rp.before, add);
        assert_eq!(rp.after, r.head());
        assert_eq!(rp.mode, ResetMode::Keep);
        assert_eq!(rp.branch.as_deref(), Some("refs/heads/main"));

        // Reverting a merge uses its first parent.
        r.git(&["checkout", "-q", "-b", "side"]);
        r.commit("side", &[("s", "s\n")]);
        r.git(&["checkout", "-q", "main"]);
        let merge = r.merge("side", "merge side");
        run(&r, Op::Revert { sha: merge }).unwrap();
        assert_eq!(read(&r, "s"), None);
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn terminal_rebase_conflict_detected_and_aborted() {
        let (r, _, dev) = diverged();
        r.git(&["checkout", "-q", "dev"]);
        assert!(r.try_git(&["rebase", "main"]).is_err());
        assert_eq!(op_kind(&r), Some(OperationKind::Rebase));
        run(&r, Op::Abort).unwrap();
        assert_eq!(op_kind(&r), None);
        assert_eq!(cur(&r).as_deref(), Some("refs/heads/dev"));
        assert_eq!(r.head(), dev);
        assert_eq!(read(&r, "f").as_deref(), Some("dev\n"));
    }

    #[test]
    fn merge_skip_is_refused() {
        let (r, main, _) = diverged();
        assert!(r.try_git(&["merge", "dev"]).is_err());
        assert_eq!(op_kind(&r), Some(OperationKind::Merge));
        let e = run(&r, Op::Skip).unwrap_err().to_string();
        assert_eq!(e, "A merge can't be skipped.");
        assert_eq!(op_kind(&r), Some(OperationKind::Merge));
        run(&r, Op::Abort).unwrap();
        assert_eq!(op_kind(&r), None);
        assert_eq!(r.head(), main);
    }

    #[test]
    fn nothing_in_progress_is_refused() {
        let (r, _, tip) = two_commits();
        for op in [Op::Continue, Op::Skip, Op::Abort] {
            let e = run(&r, op).unwrap_err().to_string();
            assert_eq!(e, "No merge, rebase, cherry-pick or revert is in progress.");
        }
        assert_eq!(r.head(), tip);
    }

    fn worktrees(r: &TestRepo) -> usize {
        r.git(&["worktree", "list", "--porcelain"]).lines().filter(|l| l.starts_with("worktree ")).count()
    }

    #[test]
    fn create_worktree_with_branch_and_detached() {
        let (r, base, _) = two_commits();
        let dir = tempfile::TempDir::new().unwrap();
        let p1 = dir.path().join("wt1").to_string_lossy().into_owned();
        let op = Op::CreateWorktree { path: p1.clone(), sha: base.clone(), branch: Some("wt-branch".into()) };
        let res = run(&r, op).unwrap();
        assert_eq!(res.open_path.as_deref(), Some(p1.as_str()));
        assert_eq!(r.git(&["-C", &p1, "symbolic-ref", "--short", "HEAD"]), "wt-branch\n");
        assert_eq!(r.git(&["-C", &p1, "rev-parse", "HEAD"]).trim(), base);

        // An existing empty directory is fine too.
        let p2 = dir.path().join("wt2");
        std::fs::create_dir(&p2).unwrap();
        let p2 = p2.to_string_lossy().into_owned();
        let res = run(&r, Op::CreateWorktree { path: p2.clone(), sha: base.clone(), branch: None }).unwrap();
        assert_eq!(res.open_path.as_deref(), Some(p2.as_str()));
        assert!(r.try_git(&["-C", &p2, "symbolic-ref", "-q", "HEAD"]).is_err());
        assert_eq!(r.git(&["-C", &p2, "rev-parse", "HEAD"]).trim(), base);
        assert_eq!(worktrees(&r), 3);
    }

    #[test]
    fn create_worktree_existing_path_refused() {
        let (r, base, _) = two_commits();
        let dir = tempfile::TempDir::new().unwrap();
        let full = dir.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("keep"), "mine\n").unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "mine\n").unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let fresh = s(&dir.path().join("fresh"));
        let dotdot = format!("{}/full/../fresh", s(dir.path()));
        let cases: Vec<(String, Option<&str>, &str)> = vec![
            (s(&full), None, "not empty"),
            (s(&file), None, "not empty"),
            ("relative/wt".into(), None, "absolute"),
            (dotdot, None, ".."),
            (fresh.clone(), Some("-b"), "Invalid branch name"),
            (fresh.clone(), Some("bad..name"), "Invalid branch name"),
        ];
        for (path, branch, want) in cases {
            let op = Op::CreateWorktree { path: path.clone(), sha: base.clone(), branch: branch.map(Into::into) };
            let e = run(&r, op).unwrap_err().to_string();
            assert!(e.contains(want), "{path} {branch:?}: {e}");
        }
        let e = run(&r, Op::CreateWorktree { path: fresh.clone(), sha: "--detach".into(), branch: None })
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("Invalid commit id"), "{e}");
        assert_eq!(worktrees(&r), 1);
        assert_eq!(std::fs::read_to_string(full.join("keep")).unwrap(), "mine\n");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        assert!(!std::path::Path::new(&fresh).exists());
        assert_eq!(r.git(&["for-each-ref", "--format=%(refname)", "refs/heads"]), "refs/heads/main\n");
    }

    #[test]
    fn cherry_pick_hook_is_cancellable() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["checkout", "-q", "-b", "dev"]);
        let pick = r.commit("add h", &[("h", "h\n")]);
        r.git(&["checkout", "-q", "main"]);
        let hook = r.path().join(".git/hooks/post-commit");
        std::fs::write(&hook, "#!/bin/sh\nsleep 30\n").unwrap();
        crate::testutil::make_executable(&hook);

        let cancel = CancelToken::new();
        let c = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            c.cancel();
        });
        let start = std::time::Instant::now();
        let res = run_op(&rn(), r.path(), &Op::CherryPick { sha: pick }, &cancel, &mut |_| {});
        canceller.join().unwrap();
        // In the post-commit hook HEAD has moved, so it is `CancelledAfterMove` (tests/restore.rs).
        assert!(matches!(res, Err(GitError::Cancelled | GitError::CancelledAfterMove { .. })), "{res:?}");
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
    }

    #[test]
    fn restore_refused_during_an_operation() {
        let (r, main, dev) = diverged();
        // A restore point for the latest commit on main (as a reset to it would leave, if it
        // moved HEAD), then a conflicting cherry-pick.
        let rp = RestorePoint {
            label: format!("reset to {}", short(&main)),
            before: main.clone(),
            after: main.clone(),
            branch: Some("refs/heads/main".into()),
            mode: ResetMode::Soft,
        };
        run(&r, Op::CherryPick { sha: dev }).unwrap_err();
        let git_dir = r.path().join(".git");
        let pick_head = std::fs::read_to_string(git_dir.join("CHERRY_PICK_HEAD")).unwrap();
        let stages = r.git(&["ls-files", "-s"]);
        assert!(stages.contains(" 3\tf"), "{stages}");
        let worktree = read(&r, "f");
        for mode in [ResetMode::Soft, ResetMode::Mixed, ResetMode::Keep] {
            let point = RestorePoint { mode, ..rp.clone() };
            let e = run(&r, Op::Restore { point }).unwrap_err().to_string();
            assert_eq!(e, "Finish or abort the cherry-pick in progress first; nothing was restored.");
            assert_eq!(r.head(), main);
            assert_eq!(r.git(&["ls-files", "-s"]), stages);
            assert_eq!(std::fs::read_to_string(git_dir.join("CHERRY_PICK_HEAD")).unwrap(), pick_head);
            assert_eq!(read(&r, "f"), worktree);
            assert_eq!(op_kind(&r), Some(OperationKind::CherryPick));
        }
    }

    #[test]
    fn index_lock_is_reported_and_left_alone() {
        let (r, base, tip) = two_commits();
        let lock = r.path().join(".git/index.lock");
        std::fs::write(&lock, "").unwrap();
        let e = run(&r, reset(&base, ResetMode::Mixed)).unwrap_err().to_string();
        assert!(e.contains("index.lock"), "{e}");
        assert!(lock.exists());
        assert_eq!(r.head(), tip);
    }

    #[test]
    fn checkout_detached() {
        let (r, base, _) = two_commits();
        let res = run(&r, Op::CheckoutDetached { sha: base.clone() }).unwrap();
        assert_eq!(res, OpResult::default());
        assert_eq!(cur(&r), None);
        assert_eq!(r.head(), base);
        let e = run(&r, Op::CheckoutDetached { sha: "-c".into() }).unwrap_err().to_string();
        assert!(e.starts_with("Invalid commit id"), "{e}");
    }

    #[test]
    fn format_patch_starts_with_from_line() {
        let (r, _, tip) = two_commits();
        let bytes = format_patch(&rn(), r.path(), &tip).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with(&format!("From {tip} ")), "{text}");
        assert!(text.contains("Subject: [PATCH] tip"), "{text}");
        let e = format_patch(&rn(), r.path(), "--stdout").unwrap_err().to_string();
        assert!(e.starts_with("Invalid commit id"), "{e}");
    }
}
