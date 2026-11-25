//! Running rewrites end to end: `git rebase -i` driven by the editor helper binary.

use gitlane_core::env::Env;
use gitlane_core::git_bin::find_git;
use gitlane_core::ops::{run_op, Op, OpResult, ResetMode, RestorePoint};
use gitlane_core::rebase::{
    rebase_plan, CommitEdit, RebaseAction, RebasePlan, TodoItem, DIRTY, HEAD_MOVED, NEWEST, OLDEST,
};
use gitlane_core::runner::{CancelToken, GitError, GitRunner};
use gitlane_core::status::{git_dir, operation, OperationKind};
use gitlane_core::testutil::TestRepo;
use RebaseAction::*;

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

fn err(r: &TestRepo, op: Op) -> String {
    run(r, op).unwrap_err().to_string()
}

fn plan(r: &TestRepo, base: Option<&str>) -> RebasePlan {
    rebase_plan(&rn(), r.path(), base).unwrap()
}

fn item(sha: &str, action: RebaseAction, message: Option<&str>) -> TodoItem {
    TodoItem { sha: sha.into(), action, message: message.map(str::to_string) }
}

fn rebase(p: &RebasePlan, todo: Vec<TodoItem>, autostash: bool) -> Op {
    Op::Rebase { base: p.base.clone(), head: p.head.clone(), todo, autostash }
}

fn edit(sha: &str, edit: CommitEdit) -> Op {
    Op::EditCommit { sha: sha.into(), edit, autostash: false }
}

fn subjects(r: &TestRepo) -> Vec<String> {
    r.git(&["log", "--format=%s"]).lines().map(str::to_string).collect()
}

fn files(r: &TestRepo, rev: &str) -> String {
    r.git(&["ls-tree", "--name-only", rev])
}

fn rebasing(r: &TestRepo) -> bool {
    operation(&git_dir(&rn(), r.path()).unwrap()).is_some_and(|o| o.kind == OperationKind::Rebase)
}

fn marker(r: &TestRepo) -> bool {
    r.path().join(".git/gitlane-rebase").exists()
}

fn main_ref() -> Option<String> {
    Some("refs/heads/main".into())
}

/// Each commit adds a file named after its lowercased subject.
fn commits(r: &TestRepo, names: &[&str]) -> Vec<String> {
    names.iter().map(|n| r.commit(n, &[(&n.to_lowercase(), &format!("{n}\n"))])).collect()
}

#[test]
fn squash_reword_drop_reorder() {
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C", "D", "E"]);
    let p = plan(&r, None);
    let todo = vec![
        item(&s[0], Pick, Some("AB")),
        item(&s[1], Squash, None),
        item(&s[3], Pick, None),
        item(&s[2], Drop, None),
        item(&s[4], Reword, Some("E2")),
    ];
    let res = run(&r, rebase(&p, todo, false)).unwrap();
    assert_eq!(subjects(&r), ["E2", "D", "AB"]);
    assert_eq!(r.git(&["log", "-1", "--format=%B", "HEAD~2"]), "AB\n\n");
    assert_eq!(files(&r, "HEAD~2"), "a\nb\n");
    assert_eq!(files(&r, "HEAD~1"), "a\nb\nd\n");
    assert_eq!(files(&r, "HEAD"), "a\nb\nd\ne\n");
    assert_eq!(res.message.as_deref(), Some("Rebased main."));
    assert_eq!(
        res.restore,
        Some(RestorePoint {
            label: "interactive rebase".into(),
            before: s[4].clone(),
            after: r.head(),
            branch: main_ref(),
            mode: ResetMode::Keep,
        })
    );
    assert!(!marker(&r));
    assert!(!rebasing(&r));
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn edit_commit_each() {
    let r = TestRepo::new();
    let s = commits(&r, &["R", "A", "B", "C", "D"]);
    let orig = r.head();
    let short = |i: usize| s[i][..7].to_string();
    let cases: Vec<(Op, &str, String, Vec<&str>)> = vec![
        (
            edit(&s[2], CommitEdit::Reword { message: "B2".into() }),
            "edit message",
            format!("Edited message of {}.", short(2)),
            vec!["D", "C", "B2", "A", "R"],
        ),
        (edit(&s[2], CommitEdit::Drop), "drop commit", format!("Dropped {}.", short(2)), vec!["D", "C", "A", "R"]),
        (edit(&s[2], CommitEdit::MoveUp), "move commit", format!("Moved {} up.", short(2)), vec!["D", "B", "C", "A", "R"]),
        (
            edit(&s[3], CommitEdit::MoveDown),
            "move commit",
            format!("Moved {} down.", short(3)),
            vec!["D", "B", "C", "A", "R"],
        ),
        // The parent is the root commit: the rebase runs from --root.
        (
            edit(&s[1], CommitEdit::MoveDown),
            "move commit",
            format!("Moved {} down.", short(1)),
            vec!["D", "C", "B", "R", "A"],
        ),
        // Abbreviated sha, newest commit dropped.
        (edit(&short(4), CommitEdit::Drop), "drop commit", format!("Dropped {}.", short(4)), vec!["C", "B", "A", "R"]),
    ];
    for (op, label, message, want) in cases {
        let res = run(&r, op.clone()).unwrap();
        assert_eq!(subjects(&r), want, "{op:?}");
        assert_eq!(res.message.as_deref(), Some(message.as_str()), "{op:?}");
        let rp = res.restore.clone().unwrap();
        assert_eq!(rp.label, label);
        assert_eq!((rp.before.as_str(), rp.after.as_str()), (orig.as_str(), r.head().as_str()));
        assert_eq!((rp.branch, rp.mode), (main_ref(), ResetMode::Keep));
        assert!(!marker(&r));
        run(&r, Op::Restore { point: res.restore.unwrap() }).unwrap();
        assert_eq!(r.head(), orig, "{op:?}");
        assert_eq!(r.git(&["status", "--porcelain"]), "");
    }
    assert_eq!(err(&r, edit(&s[0], CommitEdit::MoveDown)), OLDEST);
    assert_eq!(err(&r, edit(&s[4], CommitEdit::MoveUp)), NEWEST);
    assert!(err(&r, edit("--root", CommitEdit::Drop)).starts_with("Invalid commit id"));
    assert_eq!(r.head(), orig);
}

#[test]
fn reword_in_repo_path_with_quote_and_space() {
    let r = TestRepo::new_in("my repo's");
    let s = commits(&r, &["A", "B"]);
    let res = run(&r, edit(&s[0], CommitEdit::Reword { message: "A2\n\nwith a body".into() })).unwrap();
    assert_eq!(subjects(&r), ["B", "A2"]);
    assert_eq!(r.git(&["log", "-1", "--format=%B", "HEAD~1"]), "A2\n\nwith a body\n\n");
    assert_eq!(res.restore.unwrap().before, s[1]);
}

#[test]
fn stale_plan_is_refused() {
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    let p = plan(&r, Some(&s[0]));
    let moved = r.commit("from the terminal", &[("t", "t\n")]);
    let todo = vec![item(&s[1], Drop, None), item(&s[2], Pick, None)];
    assert_eq!(err(&r, rebase(&p, todo, false)), HEAD_MOVED);
    assert_eq!(r.head(), moved);
    assert!(!marker(&r));
}

#[test]
fn dirty_tree_refused_or_autostashed() {
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    let reword_b = |p: &RebasePlan, autostash| {
        rebase(p, vec![item(&s[1], Reword, Some("B2")), item(&s[2], Pick, None)], autostash)
    };

    // Unstaged change to a tracked file.
    r.write(&[("a", "edited\n")]);
    let p = plan(&r, Some(&s[0]));
    assert_eq!(err(&r, reword_b(&p, false)), DIRTY);
    assert_eq!(r.head(), s[2]);
    assert_eq!(r.git(&["status", "--porcelain"]), " M a\n");
    assert!(!marker(&r));

    // A staged new file counts too, even with rebase.autoStash in the config.
    r.git(&["config", "rebase.autoStash", "true"]);
    r.write(&[("n", "new\n")]);
    r.git(&["add", "n"]);
    assert_eq!(err(&r, reword_b(&p, false)), DIRTY);
    assert_eq!(r.head(), s[2]);
    r.git(&["config", "--unset", "rebase.autoStash"]);

    // With autostash: rewritten, and the changes are still there afterwards.
    let res = run(&r, reword_b(&p, true)).unwrap();
    assert_eq!(subjects(&r), ["C", "B2", "A"]);
    assert!(res.restore.is_some());
    assert_eq!(std::fs::read_to_string(r.path().join("a")).unwrap(), "edited\n");
    assert_eq!(std::fs::read_to_string(r.path().join("n")).unwrap(), "new\n");
    assert!(r.git(&["status", "--porcelain"]).contains(" M a\n"));

    // Untracked files never count.
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    r.write(&[("untracked", "u\n")]);
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, vec![item(&s[1], Reword, Some("B2")), item(&s[2], Pick, None)], false)).unwrap();
    assert_eq!(subjects(&r), ["C", "B2", "A"]);
    assert_eq!(r.git(&["status", "--porcelain"]), "?? untracked\n");
}

#[test]
fn in_progress_refused() {
    let r = TestRepo::new();
    r.commit("base", &[("f", "1\n")]);
    r.git(&["checkout", "-q", "-b", "dev"]);
    let dev = r.commit("dev", &[("f", "dev\n")]);
    r.git(&["checkout", "-q", "main"]);
    let s = commits(&r, &["A", "B"]);
    r.write(&[("f", "main\n")]);
    r.git(&["commit", "-qam", "main f"]);
    let head = r.head();
    let p = plan(&r, Some(&s[0]));
    assert!(r.try_git(&["cherry-pick", &dev]).is_err());
    let todo = vec![item(&s[1], Drop, None), item(&head, Pick, None)];
    assert_eq!(err(&r, rebase(&p, todo, false)), "Finish or abort the cherry-pick in progress first.");
    assert_eq!(r.head(), head);
    assert!(!marker(&r));
}

/// main: A (f=1), B (f=2), C (f=3), D, E, H. Returns (repo, shas).
fn conflict_repo() -> (TestRepo, Vec<String>) {
    let r = TestRepo::new();
    r.git(&["config", "core.editor", "false"]);
    let mut s = vec![r.commit("A", &[("f", "1\n")])];
    s.push(r.commit("B", &[("f", "2\n")]));
    s.push(r.commit("C", &[("f", "3\n")]));
    s.extend(commits(&r, &["D", "E", "H"]));
    (r, s)
}

/// C first (it conflicts: it expects f=2), B dropped, D reworded, E+H squashed.
fn conflicting_todo(s: &[String]) -> Vec<TodoItem> {
    vec![
        item(&s[2], Pick, None),
        item(&s[1], Drop, None),
        item(&s[3], Reword, Some("R2")),
        item(&s[4], Pick, Some("EH")),
        item(&s[5], Squash, None),
    ]
}

#[test]
fn conflict_then_continue_keeps_messages_and_restores() {
    let (r, s) = conflict_repo();
    let p = plan(&r, Some(&s[0]));
    let e = err(&r, rebase(&p, conflicting_todo(&s), false));
    assert!(e.contains("could not apply"), "{e}");
    assert!(e.contains("CONFLICT"), "{e}");
    assert!(rebasing(&r));
    assert!(marker(&r));

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert!(!rebasing(&r));
    assert!(!marker(&r));
    assert_eq!(subjects(&r), ["EH", "R2", "C", "A"]);
    assert_eq!(files(&r, "HEAD"), "d\ne\nf\nh\n");
    assert_eq!(r.git(&["show", "HEAD:f"]), "3\n");
    assert_eq!(res.message.as_deref(), Some("Rebased main."));
    let rp = res.restore.unwrap();
    assert_eq!(rp.label, "interactive rebase");
    assert_eq!((rp.before.as_str(), rp.after.as_str()), (s[5].as_str(), r.head().as_str()));
    assert_eq!((rp.branch, rp.mode), (main_ref(), ResetMode::Keep));
}

#[test]
fn abort_removes_marker() {
    let (r, s) = conflict_repo();
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    assert!(marker(&r));
    let res = run(&r, Op::Abort).unwrap();
    assert_eq!(res, OpResult::default());
    assert!(!rebasing(&r));
    assert!(!marker(&r));
    assert_eq!(r.head(), s[5]);
    assert_eq!(r.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn stale_marker_ignored() {
    let (r, s) = conflict_repo();
    // A terminal rebase that stops on a reword (C conflicts once B is dropped).
    let todo = r.dir.path().join("todo");
    let rest: String = s[3..].iter().map(|c| format!("pick {c}\n")).collect();
    std::fs::write(&todo, format!("drop {}\nreword {}\n{rest}", s[1], s[2])).unwrap();
    let seq = format!("sequence.editor=cp '{}'", todo.display());
    assert!(r.try_git(&["-c", &seq, "rebase", "-i", &s[0]]).is_err());
    assert!(rebasing(&r));
    // A marker left by some other rebase, with a message for C.
    let m = r.path().join(".git/gitlane-rebase");
    std::fs::create_dir_all(m.join("msg")).unwrap();
    std::fs::write(m.join("orig-head"), format!("{}\n", s[0])).unwrap();
    std::fs::write(m.join("branch"), "refs/heads/main\n").unwrap();
    std::fs::write(m.join("label"), "interactive rebase\n").unwrap();
    std::fs::write(m.join("message"), "Rebased main.\n").unwrap();
    std::fs::write(m.join("msg").join(&s[2]), "WRONG\n").unwrap();

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert_eq!(res, OpResult::default());
    assert!(!rebasing(&r));
    assert!(!marker(&r));
    assert_eq!(subjects(&r)[..3], ["H", "E", "D"]);
    assert_eq!(subjects(&r)[3..], ["C", "A"]);
}

#[test]
fn update_refs_moves_and_reports() {
    let r = TestRepo::new();
    r.git(&["config", "rebase.updateRefs", "true"]);
    let s = commits(&r, &["R", "A", "B", "C"]);
    r.git(&["branch", "f", &s[2]]);
    let p = plan(&r, Some(&s[0]));
    let todo = vec![item(&s[1], Drop, None), item(&s[2], Pick, None), item(&s[3], Pick, None)];
    let res = run(&r, rebase(&p, todo, false)).unwrap();
    assert_eq!(subjects(&r), ["C", "B", "R"]);
    let new_b = r.git(&["rev-parse", "HEAD~1"]).trim().to_string();
    assert_ne!(new_b, s[2]);
    assert_eq!(r.git(&["rev-parse", "f"]).trim(), new_b);
    assert_eq!(res.message.as_deref(), Some("Rebased main. Also moved f (rebase.updateRefs)."));
    // Restore covers the current branch only.
    run(&r, Op::Restore { point: res.restore.unwrap() }).unwrap();
    assert_eq!(r.head(), s[3]);
    assert_eq!(r.git(&["rev-parse", "f"]).trim(), new_b);
}

#[test]
fn hostile_rebase_config() {
    let r = TestRepo::new();
    for (k, v) in [
        ("rebase.autoSquash", "true"),
        ("rebase.autoStash", "true"),
        ("rebase.missingCommitsCheck", "error"),
        ("rebase.abbreviateCommands", "true"),
        ("core.commentChar", ";"),
        ("sequence.editor", "false"),
        ("core.editor", "false"),
    ] {
        r.git(&["config", k, v]);
    }
    let root = r.commit("R", &[("r", "r\n")]);
    let a = r.commit("A", &[("a", "a\n")]);
    let fx = r.commit("fixup! A", &[("fa", "fa\n")]);
    let b = r.commit("B", &[("b", "b\n")]);
    let c = r.commit("C", &[("c", "c\n")]);
    let p = plan(&r, Some(&root));
    let todo = vec![
        item(&b, Reword, Some("B2\n\n#kept")),
        item(&a, Pick, None),
        item(&c, Drop, None),
        item(&fx, Pick, None),
    ];
    let res = run(&r, rebase(&p, todo, false)).unwrap();
    assert_eq!(subjects(&r), ["fixup! A", "A", "B2", "R"]);
    assert_eq!(r.git(&["log", "-1", "--format=%B", "HEAD~2"]), "B2\n\n#kept\n\n");
    assert_eq!(files(&r, "HEAD"), "a\nb\nfa\nr\n");
    assert_eq!(res.restore.unwrap().before, c);
    assert!(!marker(&r));
}
