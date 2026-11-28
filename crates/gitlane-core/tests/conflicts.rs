//! Resolving conflicts end to end through `run_op`: take a side, or write the editor's result.

use gitlane_core::conflicts::{conflict_files, ConflictFile, ConflictKind, Side};
use gitlane_core::env::Env;
use gitlane_core::git_bin::find_git;
use gitlane_core::ops::{run_op, Op, OpResult};
use gitlane_core::rebase::{rebase_plan, RebaseAction, TodoItem};
use gitlane_core::runner::{Access, CancelToken, GitError, GitRunner};
use gitlane_core::status::{git_dir, operation, Operation, OperationKind};
use gitlane_core::testutil::TestRepo;

/// With the editor helper, so a Gitlane interactive rebase can start and continue.
fn rn() -> GitRunner {
    let mut env: Env = std::env::vars().collect();
    env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
    env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    GitRunner::new(find_git(&env).expect("git"), env)
        .with_editor_helper(Some(env!("CARGO_BIN_EXE_gitlane-editor").into()))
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

fn in_progress(r: &TestRepo) -> Option<Operation> {
    operation(&git_dir(&rn(), r.path()).unwrap())
}

fn files(r: &TestRepo) -> Vec<ConflictFile> {
    conflict_files(&rn(), r.path()).unwrap()
}

fn both_modified_text(path: &str) -> Vec<ConflictFile> {
    vec![ConflictFile { path: path.into(), kind: ConflictKind::BothModified, text: true }]
}

/// `main` and `side` both change `f` from `base`; HEAD is `main`. Returns the `side` tip.
fn diverged(r: &TestRepo) -> String {
    r.commit("base", &[("f", "base\n"), ("keep", "k\n")]);
    r.branch("side");
    r.commit("main change", &[("f", "main\n")]);
    r.checkout("side");
    let tip = r.commit("side change", &[("f", "side\n")]);
    r.checkout("main");
    tip
}

#[test]
fn merge_conflict_resolved_then_continued() {
    let r = TestRepo::new();
    diverged(&r);
    let before = r.head();
    let e = run(&r, Op::Merge { name: "side".into(), branch: Some("refs/heads/main".into()) }).unwrap_err();
    assert!(e.to_string().contains("CONFLICT"), "{e}");
    assert_eq!(files(&r), both_modified_text("f"));

    run(&r, Op::ResolveFile { path: "f".into(), content: "main and side\n".into() }).unwrap();
    assert_eq!(files(&r), []);
    run(&r, Op::Continue).unwrap();

    assert_eq!(in_progress(&r), None);
    assert_eq!(r.git(&["rev-parse", "HEAD^1"]).trim(), before);
    assert_eq!(r.git(&["rev-parse", "HEAD^2"]).trim(), r.git(&["rev-parse", "side"]).trim());
    assert_eq!(r.git(&["show", "HEAD:f"]), "main and side\n");
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn rebase_conflict_resolved_then_continued() {
    let r = TestRepo::new();
    let a = r.commit("A", &[("f", "1\n")]);
    let b = r.commit("B", &[("f", "2\n")]);
    let c = r.commit("C", &[("f", "3\n")]);
    let p = rebase_plan(&rn(), r.path(), Some(&a)).unwrap();
    // C first: it expects f=2 but finds f=1, so it conflicts.
    let todo = vec![
        TodoItem { sha: c.clone(), action: RebaseAction::Pick, message: None },
        TodoItem { sha: b, action: RebaseAction::Drop, message: None },
    ];
    let e = run(&r, Op::Rebase { base: p.base, head: p.head, todo, autostash: false }).unwrap_err();
    assert!(e.to_string().contains("CONFLICT"), "{e}");
    assert!(r.path().join(".git/gitlane-rebase").exists(), "rebase marker");
    assert_eq!(files(&r), both_modified_text("f"));

    run(&r, take("f", Side::Theirs)).unwrap();
    let res = run(&r, Op::Continue).unwrap();

    assert_eq!(in_progress(&r), None);
    assert!(!r.path().join(".git/gitlane-rebase").exists());
    assert_eq!(r.git(&["log", "--format=%s"]), "C\nA\n");
    assert_eq!(r.git(&["show", "HEAD:f"]), "3\n");
    let rp = res.restore.expect("restore point");
    assert_eq!(rp.label, "interactive rebase");
    assert_eq!((rp.before.as_str(), rp.after.as_str()), (c.as_str(), r.head().as_str()));
}

#[test]
fn cherry_pick_conflict_take_side_then_continue() {
    let r = TestRepo::new();
    diverged(&r);
    // The picked commit also adds `g`, so taking ours for `f` still leaves a change to commit.
    r.checkout("side");
    let tip = r.commit("side change with g", &[("f", "side again\n"), ("g", "g\n")]);
    r.checkout("main");
    let before = r.head();
    let e = run(&r, Op::CherryPick { sha: tip }).unwrap_err();
    assert!(e.to_string().contains("CONFLICT"), "{e}");
    assert_eq!(files(&r), both_modified_text("f"));

    run(&r, take("f", Side::Ours)).unwrap();
    run(&r, Op::Continue).unwrap();

    assert_eq!(in_progress(&r), None);
    assert_eq!(r.git(&["rev-parse", "HEAD~1"]).trim(), before);
    assert_eq!(r.git(&["log", "-1", "--format=%s"]), "side change with g\n");
    assert_eq!(r.git(&["show", "HEAD:f"]), "main\n");
    assert_eq!(r.git(&["show", "HEAD:g"]), "g\n");
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn stash_pop_conflict_without_operation() {
    let r = TestRepo::new();
    r.commit("base", &[("f", "base\n")]);
    r.write(&[("f", "stashed\n")]);
    run(&r, Op::StashSave { message: Some("wip".into()) }).unwrap();
    let sha = r.git(&["rev-parse", "stash@{0}"]).trim().to_string();
    r.commit("moved on", &[("f", "committed\n")]);

    let e = run(&r, Op::StashPop { sha }).unwrap_err();
    assert!(e.to_string().contains("CONFLICT"), "{e}");
    assert_eq!(in_progress(&r), None);
    assert_eq!(files(&r), both_modified_text("f"));

    run(&r, Op::ResolveFile { path: "f".into(), content: "committed and stashed\n".into() }).unwrap();
    assert_eq!(files(&r), []);
    assert_eq!(std::fs::read_to_string(r.path().join("f")).unwrap(), "committed and stashed\n");
    // Pop keeps the entry when it conflicts.
    assert_eq!(r.git(&["stash", "list", "--format=%s"]), "On main: wip\n");
}

#[test]
fn continue_refused_while_unmerged() {
    let r = TestRepo::new();
    diverged(&r);
    let before = r.head();
    run(&r, Op::Merge { name: "side".into(), branch: None }).unwrap_err();
    let e = run(&r, Op::Continue).unwrap_err().to_string();
    // git's own text (git 2.51, macOS), stderr then stdout, as the error path shows it.
    assert_eq!(
        e,
        "error: Committing is not possible because you have unmerged files.\n\
         hint: Fix them up in the work tree, and then use 'git add/rm <file>'\n\
         hint: as appropriate to mark resolution and make a commit.\n\
         fatal: Exiting because of an unresolved conflict.\n\
         U\tf"
    );
    assert_eq!(in_progress(&r).map(|o| o.kind), Some(OperationKind::Merge));
    assert_eq!(r.head(), before);
    assert_eq!(files(&r), both_modified_text("f"));
}
