//! Resolving conflicts end to end through `run_op`: take a side, or write the editor's result.

use gitlane_core::conflicts::Side;
use gitlane_core::env::Env;
use gitlane_core::git_bin::find_git;
use gitlane_core::ops::{run_op, Op, OpResult};
use gitlane_core::runner::{Access, CancelToken, GitError, GitRunner};
use gitlane_core::testutil::TestRepo;

fn rn() -> GitRunner {
    let mut env: Env = std::env::vars().collect();
    env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
    env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    GitRunner::new(find_git(&env).expect("git"), env)
}

fn run(r: &TestRepo, op: Op) -> Result<OpResult, GitError> {
    run_op(&rn(), r.path(), &op, &CancelToken::new(), &mut |_| {})
}

fn take(path: &str, side: Side) -> Op {
    Op::TakeSide { path: path.into(), side }
}

fn unmerged(r: &TestRepo, path: &str) -> String {
    r.git(&["ls-files", "-u", "--", path])
}

fn stage_bytes(r: &TestRepo, n: u8, path: &str) -> Vec<u8> {
    rn().run(r.path(), &["show", &format!(":{n}:{path}")], Access::Read).expect("git show").stdout
}

/// `main` and `other` both change `path` from `base`; merging `other` into `main` conflicts.
fn conflicted(path: &str, base: &[u8], ours: &[u8], theirs: &[u8]) -> TestRepo {
    let r = TestRepo::new();
    let commit = |msg: &str, bytes: &[u8]| {
        r.write_bytes(path, bytes);
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", msg]);
    };
    commit("base", base);
    r.branch("other");
    commit("ours", ours);
    r.checkout("other");
    commit("theirs", theirs);
    r.checkout("main");
    assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
    r
}

/// `main` modifies `f.txt`, `other` deletes it; merging `other` into `main` conflicts.
fn modified_by_us_deleted_by_them() -> TestRepo {
    let r = TestRepo::new();
    r.commit("base", &[("f.txt", "base\n"), ("keep.txt", "k\n")]);
    r.branch("other");
    r.commit("ours", &[("f.txt", "ours\n")]);
    r.checkout("other");
    r.git(&["rm", "-q", "f.txt"]);
    r.git(&["commit", "-q", "-m", "theirs"]);
    r.checkout("main");
    assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
    assert!(unmerged(&r, "f.txt").contains("\tf.txt"), "f.txt is unmerged");
    r
}

#[test]
fn take_side_text_and_binary() {
    let r = conflicted("f.txt", b"base\n", b"ours\n", b"theirs\n");
    run(&r, take("f.txt", Side::Theirs)).unwrap();
    assert_eq!(std::fs::read(r.path().join("f.txt")).unwrap(), b"theirs\n");
    assert_eq!(unmerged(&r, "f.txt"), "");
    assert_eq!(r.git(&["status", "--porcelain", "--", "f.txt"]), "M  f.txt\n");

    let ours: &[u8] = &[0, 1, 2, 0xff, b'o', 0, b'\r', b'\n'];
    let r = conflicted("bin.dat", &[0, 0, b'b'], ours, &[0, 9, 9, b't']);
    // Stage 2 is gone once resolved, so read it first.
    let want = stage_bytes(&r, 2, "bin.dat");
    assert_eq!(want, ours);
    // Whatever the working copy holds is replaced by the ours blob, byte for byte.
    r.write_bytes("bin.dat", b"scribble");
    run(&r, take("bin.dat", Side::Ours)).unwrap();
    assert_eq!(std::fs::read(r.path().join("bin.dat")).unwrap(), want);
    assert_eq!(unmerged(&r, "bin.dat"), "");
}

#[test]
fn take_side_deleted_side_removes_path() {
    let r = modified_by_us_deleted_by_them();
    run(&r, take("f.txt", Side::Theirs)).unwrap();
    assert!(!r.path().join("f.txt").exists(), "f.txt removed from disk");
    assert_eq!(unmerged(&r, "f.txt"), "");
    let status = r.git(&["status", "--porcelain"]);
    assert!(
        status.lines().all(|l| !["UU", "AA", "DD", "UD", "DU", "AU", "UA"].contains(&&l[..2])),
        "no unmerged entry: {status}"
    );
    assert!(r.path().join("keep.txt").exists());
}

#[test]
fn take_side_keep_modified_side() {
    let r = modified_by_us_deleted_by_them();
    run(&r, take("f.txt", Side::Ours)).unwrap();
    assert_eq!(std::fs::read_to_string(r.path().join("f.txt")).unwrap(), "ours\n");
    assert_eq!(unmerged(&r, "f.txt"), "");
    assert_eq!(r.git(&["status", "--porcelain", "--", "f.txt"]), "");
}

#[test]
fn take_side_not_conflicted() {
    let r = TestRepo::new();
    r.commit("one", &[("f", "clean\n")]);
    let err = run(&r, take("f", Side::Ours)).unwrap_err();
    assert_eq!(err.to_string(), "f is not in conflict.");
    assert_eq!(std::fs::read_to_string(r.path().join("f")).unwrap(), "clean\n");
}

#[test]
fn resolve_file_through_run_op() {
    let r = conflicted("f.txt", b"base\n", b"ours\n", b"theirs\n");
    run(&r, Op::ResolveFile { path: "f.txt".into(), content: "both\n".into() }).unwrap();
    assert_eq!(std::fs::read_to_string(r.path().join("f.txt")).unwrap(), "both\n");
    assert_eq!(unmerged(&r, "f.txt"), "");
    assert_eq!(r.git(&["status", "--porcelain", "--", "f.txt"]), "M  f.txt\n");
}
