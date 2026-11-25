//! Fetch, pull and push. Each runs streamed and cancellable; failures are git's own text.

use crate::runner::{Access, CancelToken, GitError, GitRunner, RunOptions, StreamLine};
use crate::wip::plain_error;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullMode {
    /// Whatever the repo's config says (`pull.rebase`, `pull.ff`).
    Default,
    Merge,
    Rebase,
    FfOnly,
}

/// Shown under git's error when it could not authenticate (prompts are off).
const AUTH_HINT: &str = "Git could not authenticate. Run the same command once in Terminal (it can ask for your passphrase or password), then try again.";

pub const FORCE_IF_INCLUDES_HINT: &str = "The remote branch has commits your local branch never included, so the force push was refused. Look at them in the graph; pull or rebase onto it to include them, then push again.";

/// Lower-case pieces of git/ssh errors that mean "could not authenticate".
const AUTH_PATTERNS: &[&str] = &[
    "permission denied (publickey",
    "terminal prompts disabled",
    "could not read username",
    "could not read password",
    "authentication failed",
    "host key verification failed",
    "passphrase",
];

/// Runs a long write (streamed, cancellable).
fn run_long(
    runner: &GitRunner,
    root: &Path,
    args: &[&str],
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    let opts = RunOptions { cancel: Some(cancel), ..RunOptions::default() };
    runner.run_with(root, args, Access::Write, &opts, Some(on_line)).map(|_| ())
}

/// One trimmed line of stdout; empty when git exits 1 (nothing found).
fn read_value(runner: &GitRunner, root: &Path, args: &[&str]) -> Result<String, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(root, args, Access::Read, &ro, None)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `git fetch --all --prune`.
pub fn fetch(
    runner: &GitRunner,
    root: &Path,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    run_long(runner, root, &["fetch", "--all", "--prune"], cancel, on_line)
}

pub fn pull(
    runner: &GitRunner,
    root: &Path,
    mode: PullMode,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    let args: &[&str] = match mode {
        PullMode::Default => &["pull"],
        PullMode::Merge => &["pull", "--no-rebase"],
        PullMode::Rebase => &["pull", "--rebase"],
        PullMode::FfOnly => &["pull", "--ff-only"],
    };
    run_long(runner, root, args, cancel, on_line)
}

/// The remote a branch without upstream is pushed to: `remote.pushDefault`, else `origin`
/// when it exists, else the only remote.
pub fn push_remote(runner: &GitRunner, root: &Path) -> Result<String, GitError> {
    let default = read_value(runner, root, &["config", "--get", "remote.pushDefault"])?;
    if !default.is_empty() {
        return Ok(default);
    }
    let list = read_value(runner, root, &["remote"])?;
    let remotes: Vec<&str> = list.lines().filter(|l| !l.is_empty()).collect();
    match remotes.as_slice() {
        [] => Err(plain_error("No remote to push to. Add one in the terminal (git remote add origin <url>).")),
        _ if remotes.contains(&"origin") => Ok("origin".into()),
        [only] => Ok(only.to_string()),
        _ => Err(plain_error("Several remotes and no origin; set remote.pushDefault in the terminal.")),
    }
}

/// Pushes the current branch (`--force-with-lease --force-if-includes` when `force`); returns
/// the toast text. When `--force-if-includes` refuses, git's error gets
/// [`FORCE_IF_INCLUDES_HINT`]. It matters because background fetch moves the remote-tracking ref the bare lease checks: without it, a colleague's push that we fetched
/// but never integrated would be overwritten.
/// A branch without upstream is pushed with `-u` to `push_remote`. A forced push with an
/// upstream names its refspec (`<branch.X.remote> refs/heads/X:<branch.X.merge>`).
pub fn push(
    runner: &GitRunner,
    root: &Path,
    force: bool,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<String, GitError> {
    let branch = read_value(runner, root, &["symbolic-ref", "-q", "--short", "HEAD"])?;
    if branch.is_empty() {
        return Err(plain_error("You are not on a branch. Create a branch first, then push."));
    }
    let full = format!("refs/heads/{branch}");
    let upstream = read_value(runner, root, &["for-each-ref", "--format=%(upstream)", &full])?;
    let mut args = vec!["push"];
    if force {
        args.extend(["--force-with-lease", "--force-if-includes"]);
    }
    if !upstream.is_empty() {
        // A forced push names only the branch the confirm named: a bare one would also force
        // whatever push.default=matching or a remote.<r>.push refspec selects.
        let (remote, refspec);
        if force {
            remote = read_value(runner, root, &["config", "--get", &format!("branch.{branch}.remote")])?;
            let merge = read_value(runner, root, &["config", "--get", &format!("branch.{branch}.merge")])?;
            refspec = format!("{full}:{merge}");
            args.extend([remote.as_str(), refspec.as_str()]);
        }
        run_long(runner, root, &args, cancel, on_line).map_err(|e| with_force_hint(force, e))?;
        return Ok(format!("Pushed {branch}"));
    }
    let remote = push_remote(runner, root)?;
    args.extend(["-u", &remote, &branch]);
    run_long(runner, root, &args, cancel, on_line).map_err(|e| with_force_hint(force, e))?;
    Ok(format!("Pushed {branch} to {remote} and set it as upstream"))
}

/// A forced push that `--force-if-includes` refused: git's error, a blank line and
/// [`FORCE_IF_INCLUDES_HINT`]. Anything else unchanged.
fn with_force_hint(force: bool, e: GitError) -> GitError {
    match e {
        GitError::Failed { code, stderr, args } if force && stderr.contains("remote ref updated since checkout") => {
            GitError::Failed { code, stderr: format!("{}\n\n{FORCE_IF_INCLUDES_HINT}", stderr.trim_end()), args }
        }
        other => other,
    }
}

/// The terminal hint when `stderr` looks like an authentication failure.
pub fn auth_hint(stderr: &str) -> Option<&'static str> {
    let lower = stderr.to_lowercase();
    AUTH_PATTERNS.iter().any(|p| lower.contains(p)).then_some(AUTH_HINT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::TestRepo;
    use std::time::{Duration, Instant};

    const HINT: &str = "Git could not authenticate. Run the same command once in Terminal (it can ask for your passphrase or password), then try again.";

    fn rn() -> GitRunner {
        let mut env: Env = std::env::vars().collect();
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn do_fetch(r: &TestRepo) -> Result<(), GitError> {
        fetch(&rn(), r.path(), &CancelToken::new(), &mut |_| {})
    }

    fn do_pull(r: &TestRepo, mode: PullMode) -> Result<(), GitError> {
        pull(&rn(), r.path(), mode, &CancelToken::new(), &mut |_| {})
    }

    fn do_push(r: &TestRepo, force: bool) -> Result<String, GitError> {
        push(&rn(), r.path(), force, &CancelToken::new(), &mut |_| {})
    }

    fn remote_head(origin: &TestRepo, branch: &str) -> String {
        origin.git(&["rev-parse", &format!("refs/heads/{branch}")]).trim().to_string()
    }

    #[test]
    fn fetch_prunes_deleted_remote_branch() {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        a.git(&["push", "-q", "origin", "main"]);
        a.branch("gone");
        a.git(&["push", "-q", "origin", "gone"]);
        let ours = TestRepo::clone_of(&origin);
        assert!(ours.try_git(&["rev-parse", "--verify", "refs/remotes/origin/gone"]).is_ok());
        a.git(&["push", "-q", "origin", "--delete", "gone"]);
        let mut lines = 0;
        fetch(&rn(), ours.path(), &CancelToken::new(), &mut |_| lines += 1).unwrap();
        assert!(ours.try_git(&["rev-parse", "--verify", "refs/remotes/origin/gone"]).is_err());
        assert!(ours.try_git(&["rev-parse", "--verify", "refs/remotes/origin/main"]).is_ok());
        assert!(lines > 0, "prune output is streamed");
    }

    /// `ours` has one local commit, origin one we lack: (origin, ours, their sha).
    fn diverged() -> (TestRepo, TestRepo, String) {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        a.git(&["push", "-q", "origin", "main"]);
        let ours = TestRepo::clone_of(&origin);
        let theirs = a.commit("theirs", &[("t", "t\n")]);
        a.git(&["push", "-q", "origin", "main"]);
        ours.commit("ours", &[("o", "o\n")]);
        (origin, ours, theirs)
    }

    fn merges(r: &TestRepo) -> String {
        r.git(&["rev-list", "--merges", "--count", "HEAD"]).trim().to_string()
    }

    #[test]
    fn pull_modes() {
        let (_o, ours, _) = diverged();
        let before = ours.head();
        let e = do_pull(&ours, PullMode::FfOnly).unwrap_err();
        assert!(e.to_string().contains("Not possible to fast-forward"), "{e}");
        assert_eq!(ours.head(), before);

        let (_o, ours, theirs) = diverged();
        do_pull(&ours, PullMode::Rebase).unwrap();
        assert_eq!(merges(&ours), "0");
        assert_eq!(ours.git(&["rev-parse", "HEAD~1"]).trim(), theirs);
        assert_eq!(ours.git(&["log", "-1", "--format=%s"]), "ours\n");

        let (_o, ours, theirs) = diverged();
        do_pull(&ours, PullMode::Merge).unwrap();
        assert_eq!(merges(&ours), "1");
        assert_eq!(ours.git(&["rev-parse", "HEAD^2"]).trim(), theirs);

        let (_o, ours, theirs) = diverged();
        ours.git(&["config", "pull.rebase", "true"]);
        do_pull(&ours, PullMode::Default).unwrap();
        assert_eq!(merges(&ours), "0");
        assert_eq!(ours.git(&["rev-parse", "HEAD~1"]).trim(), theirs);
    }

    #[test]
    fn push_sets_upstream_when_missing() {
        let origin = TestRepo::bare();
        let c = TestRepo::clone_of(&origin);
        c.commit("base", &[("f", "1\n")]);
        c.git(&["checkout", "-q", "-b", "feature"]);
        c.commit("feat", &[("g", "1\n")]);
        assert_eq!(do_push(&c, false).unwrap(), "Pushed feature to origin and set it as upstream");
        assert_eq!(c.git(&["config", "branch.feature.remote"]), "origin\n");
        assert_eq!(remote_head(&origin, "feature"), c.head());
        // With an upstream now: a plain push.
        c.commit("more", &[("g", "2\n")]);
        assert_eq!(do_push(&c, false).unwrap(), "Pushed feature");
        assert_eq!(remote_head(&origin, "feature"), c.head());
    }

    #[test]
    fn push_uses_only_remote_when_no_origin() {
        let up = TestRepo::bare();
        let c = TestRepo::new();
        c.commit("base", &[("f", "1\n")]);
        c.git(&["remote", "add", "upstream", &up.path().to_string_lossy()]);
        assert_eq!(push_remote(&rn(), c.path()).unwrap(), "upstream");
        assert_eq!(do_push(&c, false).unwrap(), "Pushed main to upstream and set it as upstream");
        assert_eq!(c.git(&["config", "branch.main.remote"]), "upstream\n");
        assert_eq!(remote_head(&up, "main"), c.head());
    }

    #[test]
    fn push_remote_order() {
        let c = TestRepo::new();
        c.commit("base", &[("f", "1\n")]);
        c.git(&["remote", "add", "a", "/nonexistent/a"]);
        c.git(&["remote", "add", "b", "/nonexistent/b"]);
        let e = push_remote(&rn(), c.path()).unwrap_err();
        assert_eq!(e.to_string(), "Several remotes and no origin; set remote.pushDefault in the terminal.");
        c.git(&["remote", "add", "origin", "/nonexistent/o"]);
        assert_eq!(push_remote(&rn(), c.path()).unwrap(), "origin");
        c.git(&["config", "remote.pushDefault", "b"]);
        assert_eq!(push_remote(&rn(), c.path()).unwrap(), "b");
    }

    #[test]
    fn push_without_remote_fails_clearly() {
        let c = TestRepo::new();
        c.commit("base", &[("f", "1\n")]);
        let e = do_push(&c, false).unwrap_err();
        assert_eq!(e.to_string(), "No remote to push to. Add one in the terminal (git remote add origin <url>).");
    }

    #[test]
    fn push_detached_head_fails_clearly() {
        let origin = TestRepo::bare();
        let c = TestRepo::clone_of(&origin);
        c.commit("base", &[("f", "1\n")]);
        c.git(&["checkout", "-q", "--detach"]);
        let e = do_push(&c, false).unwrap_err();
        assert_eq!(e.to_string(), "You are not on a branch. Create a branch first, then push.");
        assert!(origin.try_git(&["rev-parse", "--verify", "refs/heads/main"]).is_err());
    }

    #[test]
    fn force_push_with_lease_overwrites() {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        a.commit("two", &[("f", "2\n")]);
        do_push(&a, false).unwrap();
        a.git(&["reset", "-q", "--hard", "HEAD~1"]);
        a.commit("rewritten", &[("f", "3\n")]);
        let e = do_push(&a, false).unwrap_err().to_string();
        assert!(e.contains("[rejected]") && e.contains("non-fast-forward"), "{e}");
        assert_eq!(do_push(&a, true).unwrap(), "Pushed main");
        assert_eq!(remote_head(&origin, "main"), a.head());
    }

    #[test]
    fn force_push_names_only_the_current_branch() {
        // push.default=matching: a bare `git push --force-with-lease` would also force `other`.
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        do_push(&a, false).unwrap();
        a.git(&["checkout", "-q", "-b", "other"]);
        a.commit("other", &[("o", "1\n")]);
        do_push(&a, false).unwrap();
        let other_remote = remote_head(&origin, "other");
        a.git(&["reset", "-q", "--hard", "HEAD~1"]);
        a.git(&["checkout", "-q", "main"]);
        a.commit("two", &[("f", "2\n")]);
        do_push(&a, false).unwrap();
        a.git(&["reset", "-q", "--hard", "HEAD~1"]);
        a.commit("rewritten", &[("f", "3\n")]);
        a.git(&["config", "push.default", "matching"]);
        assert_eq!(do_push(&a, true).unwrap(), "Pushed main");
        assert_eq!(remote_head(&origin, "main"), a.head());
        assert_eq!(remote_head(&origin, "other"), other_remote);
    }

    #[test]
    fn force_with_lease_refuses_stale() {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        do_push(&a, false).unwrap();
        let ours = TestRepo::clone_of(&origin);
        a.commit("theirs", &[("t", "1\n")]);
        do_push(&a, false).unwrap();
        let theirs = a.head();
        ours.commit("ours", &[("o", "1\n")]);
        let e = do_push(&ours, false).unwrap_err().to_string();
        assert!(e.contains("[rejected]") && e.contains("fetch first"), "{e}");
        let e = do_push(&ours, true).unwrap_err().to_string();
        assert!(e.contains("stale info"), "{e}");
        assert_eq!(remote_head(&origin, "main"), theirs);
    }

    #[test]
    fn force_push_refuses_commits_seen_only_by_fetch() {
        // Background auto-fetch moves refs/remotes/origin/main to a colleague's push; a bare
        // lease would then pass. --force-if-includes refuses: we never integrated their commit.
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        do_push(&a, false).unwrap();
        let ours = TestRepo::clone_of(&origin);
        a.commit("theirs", &[("t", "1\n")]);
        do_push(&a, false).unwrap();
        let theirs = a.head();
        do_fetch(&ours).unwrap();
        ours.commit("ours", &[("o", "1\n")]);
        let e = do_push(&ours, false).unwrap_err().to_string();
        assert!(e.contains("[rejected]") && e.contains("non-fast-forward"), "{e}");
        let e = do_push(&ours, true).unwrap_err().to_string();
        assert!(e.contains("[rejected]") && e.contains("remote ref updated since checkout"), "{e}");
        assert_eq!(remote_head(&origin, "main"), theirs);
    }

    #[test]
    fn force_push_if_includes_hint() {
        let origin = TestRepo::bare();
        let a = TestRepo::clone_of(&origin);
        a.commit("base", &[("f", "1\n")]);
        a.commit("tip", &[("f", "2\n")]);
        do_push(&a, false).unwrap();
        let b = TestRepo::clone_of(&origin);
        b.commit("theirs", &[("t", "1\n")]);
        do_push(&b, false).unwrap();
        let theirs = b.head();
        do_fetch(&a).unwrap();
        a.git(&["commit", "-q", "--amend", "-m", "tip amended"]);
        let e = do_push(&a, true).unwrap_err().to_string();
        assert!(e.contains("remote ref updated since checkout"), "{e}");
        assert!(e.ends_with(&format!("\n\n{FORCE_IF_INCLUDES_HINT}")), "{e}");
        assert_eq!(remote_head(&origin, "main"), theirs);
        // Other push failures get no hint.
        let e = do_push(&a, false).unwrap_err().to_string();
        assert!(!e.contains(FORCE_IF_INCLUDES_HINT), "{e}");
    }

    #[test]
    fn auth_hint_patterns() {
        for stderr in [
            "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            "fatal: could not read Username for 'https://x': No such device or address",
            "fatal: could not read Password for 'https://me@x': No such device",
            "remote: Invalid username or password.\nfatal: Authentication failed for 'https://x/'",
            "Host key verification failed.\nfatal: Could not read from remote repository.",
            "Enter passphrase for key '/Users/me/.ssh/id_ed25519':",
            "TERMINAL PROMPTS DISABLED",
        ] {
            assert_eq!(auth_hint(stderr), Some(HINT), "{stderr}");
        }
        for stderr in ["fatal: '/x' does not appear to be a git repository", "Cancelled", ""] {
            assert_eq!(auth_hint(stderr), None, "{stderr}");
        }
    }

    #[test]
    fn fetch_failure_is_verbatim() {
        let c = TestRepo::new();
        c.commit("base", &[("f", "1\n")]);
        let missing = c.dir.path().join("no-such-remote.git");
        c.git(&["remote", "add", "origin", &missing.to_string_lossy()]);
        let e = do_fetch(&c).unwrap_err();
        assert!(matches!(e, GitError::Failed { .. }), "{e:?}");
        let s = e.to_string();
        assert!(s.contains("no-such-remote.git") && s.contains("does not appear to be a git repository"), "{s}");
    }

    #[test]
    fn cancel_stops_hung_fetch() {
        let c = TestRepo::new();
        c.commit("base", &[("f", "1\n")]);
        c.git(&["remote", "add", "origin", "ssh://example.invalid/x"]);
        c.git(&["config", "core.sshCommand", "sleep 30 #"]);
        let token = CancelToken::new();
        let t2 = token.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            t2.cancel();
        });
        let start = Instant::now();
        let res = fetch(&rn(), c.path(), &token, &mut |_| {});
        canceller.join().unwrap();
        assert!(matches!(res, Err(GitError::Cancelled)), "{res:?}");
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
    }
}
