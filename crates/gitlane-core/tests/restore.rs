//! A HEAD-moving op cancelled after HEAD moved still hands back its restore point.

use gitlane_core::env::Env;
use gitlane_core::git_bin::find_git;
use gitlane_core::ops::{run_op, Op, OpResult, ResetMode};
use gitlane_core::runner::{CancelToken, GitError, GitRunner};
use gitlane_core::testutil::TestRepo;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

fn rn() -> GitRunner {
    let mut env: Env = std::env::vars().collect();
    env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
    env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    GitRunner::new(find_git(&env).expect("git"), env)
}

/// Installs hook `name`: it touches `<repo>/hook-ran`, then sleeps.
fn sleeping_hook(r: &TestRepo, name: &str) {
    let hooks = r.path().join(".hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join(name);
    let marker = r.path().join("hook-ran");
    std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\nsleep 30\n", marker.display())).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
    // Not part of what is committed.
    std::fs::write(r.path().join(".git/info/exclude"), ".hooks\nhook-ran\n").unwrap();
}

/// Runs `op` and cancels it once the hook has started.
fn run_cancelled_in_hook(r: &TestRepo, op: Op) -> Result<OpResult, GitError> {
    let cancel = CancelToken::new();
    let root = r.path().to_path_buf();
    let t = {
        let cancel = cancel.clone();
        std::thread::spawn(move || run_op(&rn(), &root, &op, &cancel, &mut |_| {}))
    };
    let marker = r.path().join("hook-ran");
    let start = Instant::now();
    while !Path::new(&marker).exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "hook never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
    cancel.cancel();
    t.join().unwrap()
}

#[test]
fn cancelled_commit_keeps_restore_point() {
    let r = TestRepo::new();
    let old = r.commit("base", &[("a", "1")]);
    r.write(&[("a", "2")]);
    r.git(&["add", "a"]);
    // post-commit runs after HEAD moved.
    sleeping_hook(&r, "post-commit");

    let err = run_cancelled_in_hook(&r, Op::Commit { message: "second".into(), amend: false }).unwrap_err();
    let new = r.head();
    assert_ne!(new, old, "the commit was made before the cancel");
    match &err {
        GitError::CancelledAfterMove { restore } => {
            assert_eq!(restore.before, old);
            assert_eq!(restore.after, new);
            assert_eq!(restore.branch.as_deref(), Some("refs/heads/main"));
            assert_eq!(restore.mode, ResetMode::Soft);
        }
        other => panic!("expected CancelledAfterMove, got {other:?}"),
    }
    assert_eq!(err.to_string(), "Cancelled");
}

#[test]
fn cancelled_amend_keeps_restore_point() {
    let r = TestRepo::new();
    r.commit("base", &[("a", "1")]);
    let old = r.commit("second", &[("a", "2")]);
    sleeping_hook(&r, "post-commit");

    let err = run_cancelled_in_hook(&r, Op::Commit { message: "reworded".into(), amend: true }).unwrap_err();
    let GitError::CancelledAfterMove { restore } = &err else { panic!("expected CancelledAfterMove, got {err:?}") };
    assert_eq!((restore.before.as_str(), restore.after.as_str()), (old.as_str(), r.head().as_str()));
    assert_ne!(restore.before, restore.after);
}

#[test]
fn cancelled_cherry_pick_keeps_restore_point() {
    let r = TestRepo::new();
    r.commit("base", &[("a", "1")]);
    r.branch("side");
    r.checkout("side");
    let pick = r.commit("on side", &[("b", "1")]);
    r.checkout("main");
    let old = r.head();
    sleeping_hook(&r, "post-commit");

    let err = run_cancelled_in_hook(&r, Op::CherryPick { sha: pick }).unwrap_err();
    let GitError::CancelledAfterMove { restore } = &err else { panic!("expected CancelledAfterMove, got {err:?}") };
    assert_eq!((restore.before.as_str(), restore.after.as_str()), (old.as_str(), r.head().as_str()));
    assert_eq!(restore.mode, ResetMode::Keep);
}

#[test]
fn cancelled_revert_keeps_restore_point() {
    let r = TestRepo::new();
    r.commit("base", &[("a", "1")]);
    let undo = r.commit("change", &[("a", "2")]);
    let old = r.head();
    sleeping_hook(&r, "post-commit");

    let err = run_cancelled_in_hook(&r, Op::Revert { sha: undo.clone() }).unwrap_err();
    let new = r.head();
    assert_ne!(new, old, "the revert commit was made before the cancel");
    let GitError::CancelledAfterMove { restore } = &err else { panic!("expected CancelledAfterMove, got {err:?}") };
    assert_eq!((restore.before.as_str(), restore.after.as_str()), (old.as_str(), new.as_str()));
    assert_eq!(restore.branch.as_deref(), Some("refs/heads/main"));
    assert_eq!(restore.mode, ResetMode::Keep);
    assert_eq!(restore.label, format!("revert of {}", &undo[..7]));
    assert_eq!(err.to_string(), "Cancelled");
}

#[test]
fn cancel_before_head_moved_stays_plain_cancelled() {
    let r = TestRepo::new();
    let old = r.commit("base", &[("a", "1")]);
    r.write(&[("a", "2")]);
    r.git(&["add", "a"]);
    // pre-commit runs before HEAD moves.
    sleeping_hook(&r, "pre-commit");

    let err = run_cancelled_in_hook(&r, Op::Commit { message: "second".into(), amend: false }).unwrap_err();
    assert!(matches!(err, GitError::Cancelled), "{err:?}");
    assert_eq!(r.head(), old);
}
