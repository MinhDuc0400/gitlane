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
    vec![ConflictFile { path: path.into(), kind: ConflictKind::BothModified, text: true, submodule: false }]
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
    // git's own refusal, shown verbatim; not pinned to one git version's wording.
    assert!(!e.is_empty());
    assert!(e.contains("unmerged"), "{e}");
    assert!(e.ends_with("\nU\tf"), "{e:?}");
    assert_eq!(in_progress(&r).map(|o| o.kind), Some(OperationKind::Merge));
    assert_eq!(r.head(), before);
    assert_eq!(files(&r), both_modified_text("f"));
}

#[test]
fn take_side_deleted_by_us() {
    // `main` deletes f.txt, `other` modifies it.
    let setup = || {
        let r = TestRepo::new();
        r.commit("base", &[("f.txt", "base\n"), ("keep.txt", "k\n")]);
        r.branch("other");
        r.git(&["rm", "-q", "f.txt"]);
        r.git(&["commit", "-q", "-m", "ours"]);
        r.checkout("other");
        r.commit("theirs", &[("f.txt", "theirs\n")]);
        r.checkout("main");
        assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
        assert_eq!(files(&r)[0].kind, ConflictKind::DeletedByUsModifiedByThem);
        r
    };
    // Ours has no stage: the path goes.
    let r = setup();
    run(&r, take("f.txt", Side::Ours)).unwrap();
    assert!(!r.path().join("f.txt").exists());
    assert_eq!(unmerged(&r, "f.txt"), "");
    assert_eq!(r.git(&["ls-files", "--", "f.txt"]), "");
    // Theirs keeps the file, byte for byte.
    let r = setup();
    let want = stage_bytes(&r, 3, "f.txt");
    run(&r, take("f.txt", Side::Theirs)).unwrap();
    assert_eq!(std::fs::read(r.path().join("f.txt")).unwrap(), want);
    assert_eq!(want, b"theirs\n");
    assert_eq!(unmerged(&r, "f.txt"), "");
    assert_eq!(r.git(&["ls-files", "--", "f.txt"]), "f.txt\n");
}

#[test]
fn take_side_both_deleted_removes_path() {
    // Both sides rename f away (to g and to h): f is left with only a base stage.
    let r = TestRepo::new();
    r.commit("base", &[("f", "base\n")]);
    r.branch("other");
    r.git(&["mv", "f", "g"]);
    r.git(&["commit", "-q", "-m", "ours"]);
    r.checkout("other");
    r.git(&["mv", "f", "h"]);
    r.git(&["commit", "-q", "-m", "theirs"]);
    r.checkout("main");
    assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
    let f = files(&r).into_iter().find(|c| c.path == "f").expect("f conflicted");
    assert_eq!(f.kind, ConflictKind::BothDeleted);

    run(&r, take("f", Side::Ours)).unwrap();
    assert_eq!(unmerged(&r, "f"), "");
    assert_eq!(r.git(&["ls-files", "--", "f"]), "");
    assert!(!r.path().join("f").exists());
    assert_eq!(std::fs::read(r.path().join("g")).unwrap(), b"base\n", "g untouched");
}

#[test]
fn take_side_both_added_theirs() {
    let r = TestRepo::new();
    r.commit("base", &[("keep", "k\n")]);
    r.branch("other");
    r.commit("ours", &[("n.txt", "ours added\n")]);
    r.checkout("other");
    r.commit("theirs", &[("n.txt", "theirs added\r\n")]);
    r.checkout("main");
    assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
    assert_eq!(files(&r)[0].kind, ConflictKind::BothAdded);
    let want = stage_bytes(&r, 3, "n.txt");
    assert_eq!(want, b"theirs added\r\n");

    run(&r, take("n.txt", Side::Theirs)).unwrap();
    assert_eq!(std::fs::read(r.path().join("n.txt")).unwrap(), want);
    assert_eq!(unmerged(&r, "n.txt"), "");
    assert_eq!(r.git(&["status", "--porcelain", "--", "n.txt"]), "M  n.txt\n");
}

/// A submodule repo with commits c1 (base), c2 and c3 (c2 and c3 diverge from c1).
fn sub_repo() -> (TestRepo, [String; 3]) {
    let s = TestRepo::new();
    let c1 = s.commit("s1", &[("s", "1\n")]);
    s.branch("alt");
    let c2 = s.commit("s2", &[("s", "2\n")]);
    s.checkout("alt");
    let c3 = s.commit("s3", &[("s", "3\n")]);
    (s, [c1, c2, c3])
}

/// A repo with `sub` at c1 on base; `main` moves it to c2. `other` is set up by `theirs`.
fn super_repo(s: &TestRepo, c: &[String; 3], theirs: impl Fn(&TestRepo)) -> TestRepo {
    let r = TestRepo::new();
    r.commit("base", &[("keep", "k\n")]);
    let url = s.path().to_str().unwrap();
    r.git(&["-c", "protocol.file.allow=always", "submodule", "add", "-q", url, "sub"]);
    r.git(&["-C", "sub", "checkout", "-q", &c[0]]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "add sub"]);
    r.branch("other");
    r.git(&["-C", "sub", "checkout", "-q", &c[1]]);
    r.git(&["add", "sub"]);
    r.git(&["commit", "-q", "-m", "ours moves sub"]);
    r.checkout("other");
    theirs(&r);
    r.git(&["commit", "-q", "-m", "theirs"]);
    r.checkout("main");
    assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
    assert!(unmerged(&r, "sub").contains("\tsub"), "sub is unmerged");
    r
}

fn staged_sub(r: &TestRepo) -> String {
    r.git(&["ls-files", "-s", "--", "sub"])
}

#[test]
fn take_side_diverged_submodule_stages_that_sides_commit() {
    let (s, c) = sub_repo();
    let theirs = |r: &TestRepo| {
        r.git(&["-C", "sub", "checkout", "-q", &c[2]]);
        r.git(&["add", "sub"]);
    };
    // The submodule's own checkout is at c3 (theirs) after the merge; Ours must stage c2 anyway.
    let r = super_repo(&s, &c, theirs);
    r.git(&["-C", "sub", "checkout", "-q", &c[2]]);
    let f = &files(&r)[0];
    assert_eq!((f.path.as_str(), f.kind, f.submodule, f.text), ("sub", ConflictKind::Submodule, true, false));
    run(&r, take("sub", Side::Ours)).unwrap();
    assert_eq!(staged_sub(&r), format!("160000 {} 0\tsub\n", c[1]));
    assert_eq!(unmerged(&r, "sub"), "");

    // And Theirs stages c3 while the checkout sits at c1.
    let r = super_repo(&s, &c, theirs);
    r.git(&["-C", "sub", "checkout", "-q", &c[0]]);
    run(&r, take("sub", Side::Theirs)).unwrap();
    assert_eq!(staged_sub(&r), format!("160000 {} 0\tsub\n", c[2]));
    assert_eq!(unmerged(&r, "sub"), "");
}

#[test]
fn take_side_modified_vs_deleted_submodule() {
    let (s, c) = sub_repo();
    let theirs = |r: &TestRepo| {
        r.git(&["rm", "-q", "-f", "sub"]);
    };
    let r = super_repo(&s, &c, theirs);
    let f = files(&r).into_iter().find(|f| f.path == "sub").expect("sub conflicted");
    assert_eq!((f.kind, f.submodule, f.text), (ConflictKind::ModifiedByUsDeletedByThem, true, false));

    // Theirs deleted it: taking theirs removes the gitlink.
    run(&r, take("sub", Side::Theirs)).unwrap();
    assert_eq!(unmerged(&r, "sub"), "");
    assert_eq!(staged_sub(&r), "");

    // Ours modified it: taking ours stages c2.
    let r = super_repo(&s, &c, theirs);
    run(&r, take("sub", Side::Ours)).unwrap();
    assert_eq!(staged_sub(&r), format!("160000 {} 0\tsub\n", c[1]));
}

/// Both sides retarget `link`; ours points outside the repo at `victim`.
#[cfg(unix)]
fn symlink_conflict(victim: &std::path::Path) -> TestRepo {
    use std::os::unix::fs::symlink;
    let r = TestRepo::new();
    let set = |target: &std::path::Path, msg: &str| {
        let _ = std::fs::remove_file(r.path().join("link"));
        symlink(target, r.path().join("link")).unwrap();
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", msg]);
    };
    set(std::path::Path::new("a"), "base");
    r.branch("other");
    set(victim, "ours");
    r.checkout("other");
    set(std::path::Path::new("b"), "theirs");
    r.checkout("main");
    assert!(r.try_git(&["merge", "other"]).is_err(), "merge should conflict");
    r
}

#[cfg(unix)] // creating symlinks needs privileges on Windows
#[test]
fn symlink_conflict_is_pick_a_side_and_never_written_through() {
    use gitlane_core::conflicts::{conflict_doc, write_resolution, SYMLINK};
    let outside = TestRepo::new();
    let victim = outside.path().join("victim.txt");
    std::fs::write(&victim, "victim\n").unwrap();
    let r = symlink_conflict(&victim);
    assert!(std::fs::symlink_metadata(r.path().join("link")).unwrap().file_type().is_symlink());
    let f = &files(&r)[0];
    assert_eq!((f.path.as_str(), f.kind, f.text, f.submodule), ("link", ConflictKind::BothModified, false, false));

    let e = conflict_doc(&rn(), r.path(), "link").unwrap_err();
    assert_eq!(e.to_string(), SYMLINK);
    let e = write_resolution(&rn(), r.path(), "link", "pwned\n").unwrap_err();
    assert_eq!(e.to_string(), SYMLINK);
    let e = run(&r, Op::ResolveFile { path: "link".into(), content: "pwned\n".into() }).unwrap_err();
    assert_eq!(e.to_string(), SYMLINK);
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim\n");
    assert!(unmerged(&r, "link").contains("\tlink"), "still unmerged");

    // Picking a side handles the link itself.
    run(&r, take("link", Side::Theirs)).unwrap();
    assert_eq!(std::fs::read_link(r.path().join("link")).unwrap(), std::path::Path::new("b"));
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim\n");
    assert_eq!(unmerged(&r, "link"), "");
}
