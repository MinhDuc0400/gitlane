//! Branch, stash and tag operations. Names are validated before git runs; every sha goes
//! through `check_sha`; failures are git's own text.

use crate::diff::check_sha;
use crate::refs::stash_list;
use crate::runner::{Access, CancelToken, GitError, GitRunner, RunOptions, StreamLine};
use crate::wip::{plain_error, with_stdout};
use std::path::Path;

fn sha_ok(sha: &str) -> Result<(), GitError> {
    check_sha(sha).map_err(plain_error)
}

fn write(runner: &GitRunner, root: &Path, args: &[&str]) -> Result<(), GitError> {
    runner.run(root, args, Access::Write).map(|_| ())
}

/// A write that can run hooks (`post-checkout`), so it is cancellable. Shared with `history`.
pub(crate) fn write_cancellable(
    runner: &GitRunner,
    root: &Path,
    args: &[&str],
    cancel: &CancelToken,
) -> Result<(), GitError> {
    let ro = RunOptions { cancel: Some(cancel), ..RunOptions::default() };
    runner.run_with(root, args, Access::Write, &ro, None).map(|_| ())
}

fn validate(runner: &GitRunner, root: &Path, name: &str, what: &str, args: &[&str]) -> Result<(), GitError> {
    if name.is_empty() || name.starts_with('-') {
        return Err(plain_error(format!("Invalid {what} name: {name}")));
    }
    match runner.run(root, args, Access::Read) {
        Ok(_) => Ok(()),
        Err(GitError::Failed { .. }) => Err(plain_error(format!("Invalid {what} name: {name}"))),
        Err(e) => Err(e),
    }
}

/// Rejects an empty name, one starting with `-`, and anything `git check-ref-format --branch` refuses.
pub fn check_branch_name(runner: &GitRunner, root: &Path, name: &str) -> Result<(), GitError> {
    validate(runner, root, name, "branch", &["check-ref-format", "--branch", name])
}

/// Same for a tag, via `git check-ref-format refs/tags/<name>`.
pub fn check_tag_name(runner: &GitRunner, root: &Path, name: &str) -> Result<(), GitError> {
    if name.is_empty() || name.starts_with('-') {
        return Err(plain_error(format!("Invalid tag name: {name}")));
    }
    let full = format!("refs/tags/{name}");
    validate(runner, root, name, "tag", &["check-ref-format", &full])
}

/// The remote must be one `git remote` lists, so a URL or transport string never reaches git.
fn check_remote_name(runner: &GitRunner, root: &Path, remote: &str) -> Result<(), GitError> {
    let out = runner.run(root, &["remote"], Access::Read)?;
    let listed = String::from_utf8_lossy(&out.stdout).into_owned();
    if remote.is_empty() || !listed.lines().any(|l| l == remote) {
        return Err(plain_error(format!("No remote named {remote}.")));
    }
    Ok(())
}

pub fn checkout(runner: &GitRunner, root: &Path, name: &str, cancel: &CancelToken) -> Result<(), GitError> {
    check_branch_name(runner, root, name)?;
    write_cancellable(runner, root, &["switch", name], cancel)
}

/// Switches to the local branch that tracks `name` (`origin/feature/x`), else to the local
/// branch of the same short name, else creates it tracking `name`. Returns the toast text.
pub fn checkout_remote(
    runner: &GitRunner,
    root: &Path,
    remote: &str,
    name: &str,
    cancel: &CancelToken,
) -> Result<String, GitError> {
    check_remote_name(runner, root, remote)?;
    let branch = name
        .strip_prefix(remote)
        .and_then(|b| b.strip_prefix('/'))
        .ok_or_else(|| plain_error(format!("Invalid remote branch: {name}")))?;
    check_branch_name(runner, root, branch)?;
    let out = runner.run(
        root,
        &["for-each-ref", "--format=%(refname:short)%00%(upstream:short)", "refs/heads"],
        Access::Read,
    )?;
    let listing = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut tracking = None;
    let mut same_name = false;
    for line in listing.lines() {
        let (local, up) = line.split_once('\0').unwrap_or((line, ""));
        if up == name && tracking.is_none() {
            tracking = Some(local.to_string());
        }
        same_name |= local == branch;
    }
    let target = tracking.unwrap_or_else(|| branch.to_string());
    if target != branch || same_name {
        write_cancellable(runner, root, &["switch", &target], cancel)?;
    } else {
        write_cancellable(runner, root, &["switch", "-c", branch, "--track", name], cancel)?;
    }
    Ok(format!("Checked out {target}"))
}

pub fn create_branch(
    runner: &GitRunner,
    root: &Path,
    name: &str,
    start: Option<&str>,
    checkout: bool,
    cancel: &CancelToken,
) -> Result<(), GitError> {
    check_branch_name(runner, root, name)?;
    if let Some(s) = start {
        sha_ok(s)?;
    }
    let mut args = if checkout { vec!["switch", "-c", name] } else { vec!["branch", name] };
    args.extend(start);
    write_cancellable(runner, root, &args, cancel)
}

pub fn rename_branch(runner: &GitRunner, root: &Path, old: &str, new: &str) -> Result<(), GitError> {
    check_branch_name(runner, root, old)?;
    check_branch_name(runner, root, new)?;
    write(runner, root, &["branch", "-m", old, new])
}

pub fn delete_branch(runner: &GitRunner, root: &Path, name: &str, force: bool) -> Result<(), GitError> {
    check_branch_name(runner, root, name)?;
    write(runner, root, &["branch", if force { "-D" } else { "-d" }, name])
}

pub fn set_upstream(runner: &GitRunner, root: &Path, branch: &str, upstream: Option<&str>) -> Result<(), GitError> {
    check_branch_name(runner, root, branch)?;
    match upstream {
        Some(up) => {
            check_branch_name(runner, root, up)?;
            let arg = format!("--set-upstream-to={up}");
            write(runner, root, &["branch", &arg, branch])
        }
        None => write(runner, root, &["branch", "--unset-upstream", branch]),
    }
}

/// `git push <remote> --delete <branch>` (streamed, cancellable).
pub fn delete_remote_branch(
    runner: &GitRunner,
    root: &Path,
    remote: &str,
    branch: &str,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    check_remote_name(runner, root, remote)?;
    check_branch_name(runner, root, branch)?;
    let opts = RunOptions { cancel: Some(cancel), ..RunOptions::default() };
    runner
        .run_with(root, &["push", remote, "--delete", branch], Access::Write, &opts, Some(on_line))
        .map(|_| ())
}

/// Stashes tracked and untracked changes; returns the toast text.
pub fn stash_save(runner: &GitRunner, root: &Path, message: Option<&str>) -> Result<String, GitError> {
    let mut args = vec!["stash", "push", "-u"];
    if let Some(m) = message.filter(|m| !m.is_empty()) {
        args.extend(["-m", m]);
    }
    let out = runner.run(root, &args, Access::Write)?;
    if String::from_utf8_lossy(&out.stdout).contains("No local changes") {
        return Ok("No local changes to stash".into());
    }
    Ok("Stashed changes".into())
}

/// The current `stash@{n}` of the stash commit `sha`.
fn stash_name(runner: &GitRunner, root: &Path, sha: &str) -> Result<String, GitError> {
    sha_ok(sha)?;
    stash_list(runner, root)?
        .into_iter()
        .find(|s| s.sha == sha)
        .map(|s| s.name)
        .ok_or_else(|| plain_error("That stash no longer exists."))
}

/// `git stash apply|pop`: a conflict is reported on stdout only, so stdout joins the error.
fn stash_restore(runner: &GitRunner, root: &Path, cmd: &str, sha: &str) -> Result<(), GitError> {
    let name = stash_name(runner, root, sha)?;
    let mut stdout: Vec<String> = Vec::new();
    let mut keep = |l: StreamLine| {
        if let StreamLine::Stdout(s) = l {
            stdout.push(s);
        }
    };
    match runner.run_with(root, &["stash", cmd, &name], Access::Write, &RunOptions::default(), Some(&mut keep)) {
        Ok(_) => Ok(()),
        Err(GitError::Failed { code, stderr, args }) => {
            Err(GitError::Failed { code, stderr: with_stdout(stderr, stdout.join("\n")), args })
        }
        Err(e) => Err(e),
    }
}

pub fn stash_apply(runner: &GitRunner, root: &Path, sha: &str) -> Result<(), GitError> {
    stash_restore(runner, root, "apply", sha)
}

pub fn stash_pop(runner: &GitRunner, root: &Path, sha: &str) -> Result<(), GitError> {
    stash_restore(runner, root, "pop", sha)
}

pub fn stash_drop(runner: &GitRunner, root: &Path, sha: &str) -> Result<(), GitError> {
    let name = stash_name(runner, root, sha)?;
    write(runner, root, &["stash", "drop", &name])
}

/// A lightweight tag, or an annotated one when `message` is given (passed on stdin).
pub fn create_tag(
    runner: &GitRunner,
    root: &Path,
    name: &str,
    sha: &str,
    message: Option<&str>,
) -> Result<(), GitError> {
    check_tag_name(runner, root, name)?;
    sha_ok(sha)?;
    match message.filter(|m| !m.is_empty()) {
        None => write(runner, root, &["tag", name, sha]),
        Some(m) => {
            let opts = RunOptions { stdin: Some(m.as_bytes()), ..RunOptions::default() };
            runner
                .run_with(root, &["tag", "-a", name, "-F", "-", sha], Access::Write, &opts, None)
                .map(|_| ())
        }
    }
}

pub fn delete_tag(runner: &GitRunner, root: &Path, name: &str) -> Result<(), GitError> {
    check_tag_name(runner, root, name)?;
    write(runner, root, &["tag", "-d", name])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::ops::{run_op, Op};
    use crate::testutil::TestRepo;

    fn rn() -> GitRunner {
        let mut env: Env = std::env::vars().collect();
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn run(r: &TestRepo, op: Op) -> Result<crate::ops::OpResult, GitError> {
        run_op(&rn(), r.path(), &op, &CancelToken::new(), &mut |_| {})
    }

    fn cur(r: &TestRepo) -> String {
        r.git(&["symbolic-ref", "--short", "HEAD"]).trim().to_string()
    }

    fn branches(r: &TestRepo) -> String {
        r.git(&["for-each-ref", "--format=%(refname:short)", "refs/heads"])
    }

    /// A clone with a pushed `feature/x` on the remote that the clone has fetched but not checked out.
    fn clone_with_remote_feature() -> (TestRepo, TestRepo) {
        let origin = TestRepo::bare();
        let seed = TestRepo::clone_of(&origin);
        seed.commit("base", &[("f", "1\n")]);
        seed.git(&["push", "origin", "HEAD:main"]);
        seed.git(&["push", "origin", "HEAD:refs/heads/feature/x"]);
        let c = TestRepo::clone_of(&origin);
        c.git(&["fetch", "origin"]);
        (origin, c)
    }

    /// Runs `op` with a post-checkout hook that sleeps 30 s and cancels it after 300 ms.
    fn run_cancelled_with_slow_hook(r: &TestRepo, op: Op) -> (Result<crate::ops::OpResult, GitError>, std::time::Duration) {
        use std::os::unix::fs::PermissionsExt;
        let hook = r.path().join(".git/hooks/post-checkout");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cancel = CancelToken::new();
        let c = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            c.cancel();
        });
        let start = std::time::Instant::now();
        let res = run_op(&rn(), r.path(), &op, &cancel, &mut |_| {});
        canceller.join().unwrap();
        std::fs::remove_file(&hook).unwrap();
        (res, start.elapsed())
    }

    #[test]
    fn checkouts_with_hooks_are_cancellable() {
        let limit = std::time::Duration::from_secs(10);
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.branch("dev");
        let (res, took) = run_cancelled_with_slow_hook(&r, Op::Checkout { name: "dev".into() });
        assert!(matches!(res, Err(GitError::Cancelled)), "checkout: {res:?}");
        assert!(took < limit, "checkout took {took:?}");

        let op = Op::CreateBranch { name: "new".into(), start: None, checkout: true };
        let (res, took) = run_cancelled_with_slow_hook(&r, op);
        assert!(matches!(res, Err(GitError::Cancelled)), "create_branch: {res:?}");
        assert!(took < limit, "create_branch took {took:?}");

        let (_origin, c) = clone_with_remote_feature();
        let op = Op::CheckoutRemote { remote: "origin".into(), name: "origin/feature/x".into() };
        let (res, took) = run_cancelled_with_slow_hook(&c, op);
        assert!(matches!(res, Err(GitError::Cancelled)), "checkout_remote: {res:?}");
        assert!(took < limit, "checkout_remote took {took:?}");
    }

    #[test]
    fn checkout_local_branch() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.branch("dev");
        let res = run(&r, Op::Checkout { name: "dev".into() }).unwrap();
        assert_eq!(res.restore, None);
        assert_eq!(cur(&r), "dev");
    }

    #[test]
    fn checkout_dirty_conflict_fails_verbatim() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["checkout", "-q", "-b", "dev"]);
        r.commit("dev change", &[("f", "dev\n")]);
        r.git(&["checkout", "-q", "main"]);
        r.write(&[("f", "dirty\n")]);
        let e = run(&r, Op::Checkout { name: "dev".into() }).unwrap_err().to_string();
        assert!(e.contains("would be overwritten by checkout"), "{e}");
        assert_eq!(cur(&r), "main");
        assert_eq!(std::fs::read_to_string(r.path().join("f")).unwrap(), "dirty\n");
    }

    #[test]
    fn checkout_remote_creates_tracking_branch() {
        let (_o, c) = clone_with_remote_feature();
        let res = run(&c, Op::CheckoutRemote { remote: "origin".into(), name: "origin/feature/x".into() }).unwrap();
        assert_eq!(res.message.as_deref(), Some("Checked out feature/x"));
        assert_eq!(cur(&c), "feature/x");
        assert_eq!(c.git(&["rev-parse", "--abbrev-ref", "feature/x@{upstream}"]).trim(), "origin/feature/x");
    }

    #[test]
    fn checkout_remote_switches_to_existing_tracking_branch() {
        let (_o, c) = clone_with_remote_feature();
        c.git(&["branch", "fx", "--track", "origin/feature/x"]);
        let res = run(&c, Op::CheckoutRemote { remote: "origin".into(), name: "origin/feature/x".into() }).unwrap();
        assert_eq!(res.message.as_deref(), Some("Checked out fx"));
        assert_eq!(cur(&c), "fx");
        assert!(!branches(&c).contains("feature/x"), "{}", branches(&c));
    }

    #[test]
    fn checkout_remote_switches_to_same_name_local() {
        let (_o, c) = clone_with_remote_feature();
        c.git(&["branch", "feature/x", "main"]);
        run(&c, Op::CheckoutRemote { remote: "origin".into(), name: "origin/feature/x".into() }).unwrap();
        assert_eq!(cur(&c), "feature/x");
        // Not re-pointed or re-tracked.
        assert!(c.try_git(&["rev-parse", "--abbrev-ref", "feature/x@{upstream}"]).is_err());
    }

    #[test]
    fn create_branch_at_sha_with_and_without_checkout() {
        let r = TestRepo::new();
        let first = r.commit("one", &[("f", "1\n")]);
        r.commit("two", &[("f", "2\n")]);
        run(&r, Op::CreateBranch { name: "old".into(), start: Some(first.clone()), checkout: false }).unwrap();
        assert_eq!(cur(&r), "main");
        assert_eq!(r.git(&["rev-parse", "old"]).trim(), first);
        run(&r, Op::CreateBranch { name: "old2".into(), start: Some(first.clone()), checkout: true }).unwrap();
        assert_eq!(cur(&r), "old2");
        assert_eq!(r.head(), first);
        run(&r, Op::CreateBranch { name: "here".into(), start: None, checkout: false }).unwrap();
        assert!(branches(&r).contains("here"));
        let e = run(&r, Op::CreateBranch { name: "bad".into(), start: Some("main".into()), checkout: false });
        assert!(e.unwrap_err().to_string().contains("Invalid commit id"));
        assert!(!branches(&r).contains("bad"));
    }

    #[test]
    fn branch_name_starting_with_dash_rejected() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let e = run(&r, Op::CreateBranch { name: "-f".into(), start: None, checkout: false }).unwrap_err();
        assert_eq!(e.to_string(), "Invalid branch name: -f");
        assert_eq!(branches(&r), "main\n");
        for name in ["", "-"] {
            assert!(run(&r, Op::Checkout { name: name.into() }).is_err());
            assert!(run(&r, Op::DeleteBranch { name: name.into(), force: true }).is_err());
        }
        assert!(run(&r, Op::CreateTag { name: "-x".into(), sha: r.head(), message: None }).is_err());
        assert!(r.git(&["tag"]).is_empty());
    }

    #[test]
    fn invalid_branch_name_rejected() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let e = run(&r, Op::CreateBranch { name: "a..b".into(), start: None, checkout: false }).unwrap_err();
        assert_eq!(e.to_string(), "Invalid branch name: a..b");
        assert_eq!(branches(&r), "main\n");
        let e = run(&r, Op::CreateTag { name: "a b".into(), sha: r.head(), message: None }).unwrap_err();
        assert_eq!(e.to_string(), "Invalid tag name: a b");
    }

    #[test]
    fn rename_branch() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.branch("old");
        run(&r, Op::RenameBranch { old: "old".into(), new: "new".into() }).unwrap();
        assert_eq!(branches(&r), "main\nnew\n");
    }

    #[test]
    fn delete_unmerged_needs_force() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["checkout", "-q", "-b", "wip"]);
        r.commit("wip", &[("g", "1\n")]);
        r.git(&["checkout", "-q", "main"]);
        let e = run(&r, Op::DeleteBranch { name: "wip".into(), force: false }).unwrap_err().to_string();
        assert!(e.contains("not fully merged"), "{e}");
        assert!(branches(&r).contains("wip"));
        run(&r, Op::DeleteBranch { name: "wip".into(), force: true }).unwrap();
        assert_eq!(branches(&r), "main\n");
    }

    #[test]
    fn set_and_unset_upstream() {
        let (_o, c) = clone_with_remote_feature();
        c.branch("local");
        run(&c, Op::SetUpstream { branch: "local".into(), upstream: Some("origin/feature/x".into()) }).unwrap();
        assert_eq!(c.git(&["rev-parse", "--abbrev-ref", "local@{upstream}"]).trim(), "origin/feature/x");
        run(&c, Op::SetUpstream { branch: "local".into(), upstream: None }).unwrap();
        assert!(c.try_git(&["rev-parse", "--abbrev-ref", "local@{upstream}"]).is_err());
    }

    #[test]
    fn delete_remote_branch() {
        let (o, c) = clone_with_remote_feature();
        assert!(o.git(&["branch"]).contains("feature/x"));
        let op = Op::DeleteRemoteBranch { remote: "origin".into(), branch: "feature/x".into() };
        assert_eq!(op.class(), crate::ops::OpClass::Remote);
        run(&c, op).unwrap();
        assert!(!o.git(&["branch"]).contains("feature/x"));
    }

    #[test]
    fn stash_save_includes_untracked_and_apply_pop_drop_by_sha() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.write(&[("f", "one\n"), ("new", "n\n")]);
        run(&r, Op::StashSave { message: Some("first".into()) }).unwrap();
        assert_eq!(r.git(&["status", "--porcelain"]), "");
        r.write(&[("f", "two\n")]);
        run(&r, Op::StashSave { message: None }).unwrap();
        let list = stash_list(&rn(), r.path()).unwrap();
        assert_eq!(list.len(), 2);
        let (newer, older) = (list[0].sha.clone(), list[1].sha.clone());
        assert!(list[1].message.contains("first"));

        // Apply keeps the stash and brings back the untracked file.
        run(&r, Op::StashApply { sha: older.clone() }).unwrap();
        assert_eq!(std::fs::read_to_string(r.path().join("new")).unwrap(), "n\n");
        assert_eq!(stash_list(&rn(), r.path()).unwrap().len(), 2);
        r.git(&["reset", "-q", "--hard"]);
        r.git(&["clean", "-fdq"]);

        // Drop the older one by sha: the newer remains, now at stash@{0}.
        run(&r, Op::StashDrop { sha: older.clone() }).unwrap();
        let list = stash_list(&rn(), r.path()).unwrap();
        assert_eq!((list.len(), list[0].sha.as_str(), list[0].index), (1, newer.as_str(), 0));

        run(&r, Op::StashPop { sha: newer }).unwrap();
        assert!(stash_list(&rn(), r.path()).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(r.path().join("f")).unwrap(), "two\n");
    }

    #[test]
    fn stash_conflict_error_keeps_git_stdout() {
        // git prints a stash conflict to stdout only; stderr is empty.
        let r = TestRepo::new();
        r.commit("base", &[("f", "base\n")]);
        r.write(&[("f", "stashed\n")]);
        run(&r, Op::StashSave { message: None }).unwrap();
        let sha = stash_list(&rn(), r.path()).unwrap()[0].sha.clone();
        r.commit("moved on", &[("f", "committed\n")]);
        let e = run(&r, Op::StashApply { sha: sha.clone() }).unwrap_err().to_string();
        assert!(e.contains("CONFLICT (content): Merge conflict in f"), "{e}");
        r.git(&["reset", "-q", "--hard"]);
        let e = run(&r, Op::StashPop { sha }).unwrap_err().to_string();
        assert!(e.contains("CONFLICT (content): Merge conflict in f"), "{e}");
        assert!(e.ends_with("The stash entry is kept in case you need it again."), "{e}");
        assert_eq!(stash_list(&rn(), r.path()).unwrap().len(), 1);
    }

    #[test]
    fn stash_gone_is_reported() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.write(&[("f", "x\n")]);
        run(&r, Op::StashSave { message: None }).unwrap();
        let sha = stash_list(&rn(), r.path()).unwrap()[0].sha.clone();
        run(&r, Op::StashDrop { sha: sha.clone() }).unwrap();
        for op in [
            Op::StashApply { sha: sha.clone() },
            Op::StashPop { sha: sha.clone() },
            Op::StashDrop { sha },
        ] {
            assert_eq!(run(&r, op).unwrap_err().to_string(), "That stash no longer exists.");
        }
        let e = run(&r, Op::StashDrop { sha: "stash@{0}".into() }).unwrap_err();
        assert!(e.to_string().contains("Invalid commit id"));
    }

    #[test]
    fn create_plain_and_annotated_tags() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("f", "1\n")]);
        run(&r, Op::CreateTag { name: "v1".into(), sha: sha.clone(), message: None }).unwrap();
        assert_eq!(r.git(&["cat-file", "-t", "v1"]), "commit\n");
        let msg = "Release 2\n\n- thing -x \"quoted\" $HOME\n";
        run(&r, Op::CreateTag { name: "v2".into(), sha: sha.clone(), message: Some(msg.into()) }).unwrap();
        assert_eq!(r.git(&["cat-file", "-t", "v2"]), "tag\n");
        assert_eq!(r.git(&["tag", "-l", "--format=%(contents)", "v2"]).trim_end(), msg.trim_end());
        assert_eq!(r.git(&["rev-parse", "v2^{commit}"]).trim(), sha);
        assert!(run(&r, Op::CreateTag { name: "v3".into(), sha: "HEAD".into(), message: None }).is_err());
    }

    #[test]
    fn delete_tag() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("f", "1\n")]);
        run(&r, Op::CreateTag { name: "v1".into(), sha, message: None }).unwrap();
        run(&r, Op::DeleteTag { name: "v1".into() }).unwrap();
        assert_eq!(r.git(&["tag"]), "");
    }

    #[test]
    fn names_with_slashes_and_unicode() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("f", "1\n")]);
        run(&r, Op::CreateBranch { name: "feature/Ức-1".into(), start: None, checkout: true }).unwrap();
        assert_eq!(cur(&r), "feature/Ức-1");
        run(&r, Op::RenameBranch { old: "feature/Ức-1".into(), new: "feature/Ức-2".into() }).unwrap();
        assert_eq!(cur(&r), "feature/Ức-2");
        run(&r, Op::CreateTag { name: "rel/Ức-1".into(), sha, message: Some("Ức".into()) }).unwrap();
        assert_eq!(r.git(&["tag"]), "rel/Ức-1\n");
        run(&r, Op::DeleteTag { name: "rel/Ức-1".into() }).unwrap();
    }

    #[test]
    fn remote_must_be_a_configured_remote() {
        let (o, c) = clone_with_remote_feature();
        for remote in ["-x", "/tmp/x", "https://example.invalid/x", "ext::sh -c true", "nope", ""] {
            let op = Op::DeleteRemoteBranch { remote: remote.into(), branch: "feature/x".into() };
            assert_eq!(run(&c, op).unwrap_err().to_string(), format!("No remote named {remote}."));
        }
        let op = Op::CheckoutRemote { remote: "nope".into(), name: "nope/feature/x".into() };
        assert_eq!(run(&c, op).unwrap_err().to_string(), "No remote named nope.");
        assert!(o.git(&["branch"]).contains("feature/x"));
        assert_eq!(cur(&c), "main");
    }

    #[test]
    fn dashed_or_invalid_names_refused_before_git() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.branch("b");
        for (old, new) in [("-x", "n"), ("b", "-n"), ("b", "a..b")] {
            assert!(run(&r, Op::RenameBranch { old: old.into(), new: new.into() }).is_err());
        }
        for up in ["--x", "-", "a..b", ""] {
            let op = Op::SetUpstream { branch: "b".into(), upstream: Some(up.into()) };
            assert!(run(&r, op).unwrap_err().to_string().starts_with("Invalid branch name"));
        }
        assert_eq!(branches(&r), "b\nmain\n");
    }

    #[test]
    fn json_shape_and_classes() {
        let op: Op = serde_json::from_str(r#"{"kind":"CreateBranch","name":"a","start":null,"checkout":true}"#).unwrap();
        assert_eq!(op, Op::CreateBranch { name: "a".into(), start: None, checkout: true });
        let op: Op = serde_json::from_str(r#"{"kind":"StashSave","message":null}"#).unwrap();
        assert_eq!(op.class(), crate::ops::OpClass::Local);
    }
}
