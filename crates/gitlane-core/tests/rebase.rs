//! Running rewrites end to end: `git rebase -i` driven by the editor helper binary.

use gitlane_core::git_bin::find_git;
use gitlane_core::ops::{run_op, Op, OpResult, ResetMode, RestorePoint};
use gitlane_core::rebase::{
    rebase_plan, CommitEdit, RebaseAction, RebasePlan, TodoItem, ALL_DROPPED_ROOT, AUTOSTASH_CONFLICT, BRANCH_MOVED,
    DETACHED, DIRTY, EMPTY_MSG, HEAD_MOVED, MERGE_IN_RANGE, NEWEST, NO_HELPER, OLDEST,
};
use gitlane_core::runner::{CancelToken, GitError, GitRunner};
use gitlane_core::status::{git_dir, operation, OperationKind};
use gitlane_core::testutil::{process_env, TestRepo};
use RebaseAction::*;

fn rn() -> GitRunner {
    no_helper().with_editor_helper(Some(env!("CARGO_BIN_EXE_gitlane-editor").into()))
}

fn no_helper() -> GitRunner {
    let mut env = process_env();
    env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
    env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    GitRunner::new(find_git(&env).expect("git"), env)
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

/// Writes a Gitlane marker by hand: `orig-head`, the todo text and messages by sha.
fn fake_marker(r: &TestRepo, orig_head: &str, todo: &str, msgs: &[(&str, &str)]) {
    let m = r.path().join(".git/gitlane-rebase");
    std::fs::create_dir_all(m.join("msg")).unwrap();
    std::fs::write(m.join("orig-head"), format!("{orig_head}\n")).unwrap();
    std::fs::write(m.join("branch"), "refs/heads/main\n").unwrap();
    std::fs::write(m.join("label"), "interactive rebase\n").unwrap();
    std::fs::write(m.join("message"), "Rebased main.\n").unwrap();
    std::fs::write(m.join("nonce"), "fake-nonce\n").unwrap();
    std::fs::write(m.join("todo"), todo).unwrap();
    for (sha, msg) in msgs {
        std::fs::write(m.join("msg").join(sha), msg).unwrap();
    }
}

#[test]
fn stopped_rebase_marker_still_valid() {
    let (r, s) = conflict_repo();
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    // As git leaves them: the commands run so far in `done`, the rest in `git-rebase-todo`.
    let rm = r.path().join(".git/rebase-merge");
    let done = std::fs::read_to_string(rm.join("done")).unwrap();
    let rest = std::fs::read_to_string(rm.join("git-rebase-todo")).unwrap();
    assert!(done.contains(&s[2]) && !rest.contains(&s[2]), "{done:?} / {rest:?}");
    assert!(rest.contains(&s[3]), "{rest:?}");

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert_eq!(subjects(&r), ["EH", "R2", "C", "A"]);
    assert_eq!(res.message.as_deref(), Some("Rebased main."));
    assert!(res.restore.is_some());
    assert!(!marker(&r));
}

#[test]
fn stale_marker_with_changed_command_ignored() {
    let (r, s) = conflict_repo();
    // A terminal rebase from the same HEAD: drop B, then reword D (stops on C's conflict).
    let todo = r.dir.path().join("todo");
    let rest: String = s[4..].iter().map(|c| format!("pick {c}\n")).collect();
    std::fs::write(&todo, format!("drop {}\npick {}\nreword {}\n{rest}", s[1], s[2], s[3])).unwrap();
    let seq = format!("sequence.editor=cp '{}'", todo.display());
    assert!(r.try_git(&["-c", &seq, "rebase", "-i", &s[0]]).is_err());
    assert!(rebasing(&r));
    // A marker with the same orig-head, but D as a pick that carries a message.
    let mine: String = s[1..].iter().map(|c| format!("pick {c}\n")).collect();
    fake_marker(&r, &s[5], &mine, &[(&s[3], "WRONG\n")]);
    // Same instance as far as the nonce goes: only the command pairs differ.
    std::fs::write(r.path().join(".git/rebase-merge/gitlane-nonce"), "fake-nonce\n").unwrap();

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    // The stale marker is dropped: no result message or restore point, D keeps its message.
    let res = run(&r, Op::Continue).unwrap();
    assert_eq!(res, OpResult::default());
    assert!(!rebasing(&r));
    assert!(!marker(&r));
    assert_eq!(subjects(&r), ["H", "E", "D", "C", "A"]);
}

#[test]
fn stale_marker_from_aborted_rebase_not_reused() {
    let (r, s) = conflict_repo();
    let p = plan(&r, Some(&s[0]));
    // A Gitlane rebase (D reworded to R2, E+H squashed to EH) stops on C's conflict and is
    // aborted in the terminal: git's state goes, the marker stays.
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    r.git(&["rebase", "--abort"]);
    assert!(!rebasing(&r) && marker(&r));
    // A terminal rebase from the same HEAD with the very same commands.
    let todo = r.dir.path().join("todo");
    std::fs::write(
        &todo,
        format!("pick {}\ndrop {}\nreword {}\npick {}\nsquash {}\n", s[2], s[1], s[3], s[4], s[5]),
    )
    .unwrap();
    let seq = format!("sequence.editor=cp '{}'", todo.display());
    assert!(r.try_git(&["-c", &seq, "rebase", "-i", &s[0]]).is_err());
    assert!(rebasing(&r));

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert_eq!(res, OpResult::default());
    assert!(!rebasing(&r));
    assert!(!marker(&r));
    // git's own messages, not the old marker's R2 / EH.
    assert_eq!(subjects(&r), ["E", "D", "C", "A"]);
}

#[test]
fn gitlane_rebase_still_applies_its_messages() {
    let (r, s) = conflict_repo();
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    // The sequence helper tied git's rebase to this marker.
    let nonce = std::fs::read_to_string(r.path().join(".git/gitlane-rebase/nonce")).unwrap();
    let tied = std::fs::read_to_string(r.path().join(".git/rebase-merge/gitlane-nonce")).unwrap();
    assert!(!nonce.trim().is_empty());
    assert_eq!(tied.trim(), nonce.trim());

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert_eq!(subjects(&r), ["EH", "R2", "C", "A"]);
    assert_eq!(res.message.as_deref(), Some("Rebased main."));
    assert!(!marker(&r));
}

#[test]
fn abbreviated_commands_and_shas_match() {
    let (r, s) = conflict_repo();
    r.git(&["config", "rebase.abbreviateCommands", "true"]);
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    // The files as a git that abbreviates writes them: one-letter commands, 7-char shas.
    let rm = r.path().join(".git/rebase-merge");
    let short = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).unwrap();
        let out: String = text
            .lines()
            .map(|l| {
                let mut words: Vec<&str> = l.split(' ').collect();
                if words.len() >= 2 && words[1].len() == 40 {
                    words[0] = &words[0][..1];
                    words[1] = &words[1][..7];
                }
                format!("{}\n", words.join(" "))
            })
            .collect();
        std::fs::write(path, out).unwrap();
    };
    short(&rm.join("done"));
    short(&rm.join("git-rebase-todo"));
    let rest = std::fs::read_to_string(rm.join("git-rebase-todo")).unwrap();
    assert!(rest.contains(&format!("r {}\n", &s[3][..7])), "{rest:?}");

    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert_eq!(subjects(&r), ["EH", "R2", "C", "A"]);
    assert_eq!(res.message.as_deref(), Some("Rebased main."));
    assert!(!marker(&r));
}

#[test]
fn comment_only_message_allowed_with_verbatim_cleanup() {
    // `scissors` only cuts at the scissors line; it keeps `#` lines, so git accepts the message.
    for cleanup in ["verbatim", "whitespace", "scissors"] {
        let r = TestRepo::new();
        r.git(&["config", "commit.cleanup", cleanup]);
        let s = commits(&r, &["A", "B", "C"]);
        let p = plan(&r, Some(&s[0]));
        let todo = vec![item(&s[1], Reword, Some("#123 fix")), item(&s[2], Pick, None)];
        run(&r, rebase(&p, todo, false)).unwrap();
        assert_eq!(subjects(&r), ["C", "#123 fix", "A"], "{cleanup}");
    }
    // `strip` and `default` keep the refusal.
    for cleanup in ["strip", "default"] {
        let r = TestRepo::new();
        r.git(&["config", "commit.cleanup", cleanup]);
        let s = commits(&r, &["A", "B", "C"]);
        let p = plan(&r, Some(&s[0]));
        let todo = vec![item(&s[1], Reword, Some("#123 fix")), item(&s[2], Pick, None)];
        assert_eq!(err(&r, rebase(&p, todo, false)), EMPTY_MSG, "{cleanup}");
    }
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

#[test]
fn dropping_every_commit_from_the_root_is_refused() {
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B"]);
    let p = plan(&r, None);
    let todo = vec![item(&s[0], Drop, None), item(&s[1], Drop, None)];
    assert_eq!(err(&r, rebase(&p, todo, false)), ALL_DROPPED_ROOT);
    assert_eq!(r.head(), s[1]);
    assert!(!marker(&r));
    assert!(!rebasing(&r));
    // Dropping all but one from the root is fine.
    let todo = vec![item(&s[0], Drop, None), item(&s[1], Pick, None)];
    run(&r, rebase(&p, todo, false)).unwrap();
    assert_eq!(subjects(&r), ["B"]);

    // The lone root commit: edit_commit(Drop) is refused the same way.
    let r = TestRepo::new();
    let a = r.commit("A", &[("a", "1\n")]);
    assert_eq!(err(&r, edit(&a, CommitEdit::Drop)), ALL_DROPPED_ROOT);
    assert_eq!(r.head(), a);
    assert!(!marker(&r));
}

#[test]
fn moved_list_names_only_the_branches_the_rebase_moves() {
    let (r, s) = conflict_repo();
    r.git(&["config", "rebase.updateRefs", "true"]);
    r.git(&["branch", "f", &s[3]]);
    r.git(&["branch", "other", &s[0]]);
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    assert!(rebasing(&r));
    // Moved by something else while the rebase is stopped: not the rebase's doing.
    r.git(&["branch", "-f", "other", &s[1]]);
    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert!(!rebasing(&r));
    assert_eq!(res.message.as_deref(), Some("Rebased main. Also moved f (rebase.updateRefs)."));
    assert_eq!(r.git(&["log", "-1", "--format=%s", "refs/heads/f"]), "R2\n");
}

#[test]
fn continue_without_the_helper_is_refused() {
    let (r, s) = conflict_repo();
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, conflicting_todo(&s), false)).unwrap_err();
    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    for op in [Op::Continue, Op::Skip] {
        let e = run_op(&no_helper(), r.path(), &op, &CancelToken::new(), &mut |_| {}).unwrap_err();
        assert_eq!(e.to_string(), NO_HELPER, "{op:?}");
        assert!(rebasing(&r));
        assert!(marker(&r));
    }
    // With the helper it finishes with the prepared messages.
    run(&r, Op::Continue).unwrap();
    assert_eq!(subjects(&r), ["EH", "R2", "C", "A"]);
}

fn onto(name: &str) -> Op {
    Op::RebaseOnto { onto: name.into(), autostash: false, branch: None }
}

fn merge(name: &str) -> Op {
    Op::Merge { name: name.into(), branch: None }
}

/// main: base, M1; feature (checked out): base, F1, F2.
fn feature_repo() -> (TestRepo, String, Vec<String>) {
    let r = TestRepo::new();
    let base = r.commit("base", &[("f", "1\n")]);
    r.git(&["checkout", "-q", "-b", "feature"]);
    let f = commits(&r, &["F1", "F2"]);
    r.git(&["checkout", "-q", "main"]);
    r.commit("M1", &[("m", "m\n")]);
    r.git(&["checkout", "-q", "feature"]);
    assert_eq!(r.git(&["merge-base", "main", "feature"]).trim(), base);
    (r, base, f)
}

#[test]
fn rebase_onto_branch_and_sha() {
    let (r, _base, f) = feature_repo();
    let main = r.git(&["rev-parse", "main"]).trim().to_string();
    let res = run(&r, onto("main")).unwrap();
    assert_eq!(subjects(&r), ["F2", "F1", "M1", "base"]);
    assert_eq!(r.git(&["rev-parse", "HEAD~2"]).trim(), main);
    assert_eq!(r.git(&["symbolic-ref", "HEAD"]), "refs/heads/feature\n");
    assert_eq!(res.message.as_deref(), Some("Rebased feature onto main."));
    let feature = Some("refs/heads/feature".to_string());
    assert_eq!(
        res.restore,
        Some(RestorePoint {
            label: "rebase onto main".into(),
            before: f[1].clone(),
            after: r.head(),
            branch: feature.clone(),
            mode: ResetMode::Keep,
        })
    );
    assert!(!marker(&r));
    run(&r, Op::Restore { point: res.restore.unwrap() }).unwrap();
    assert_eq!(r.head(), f[1]);

    // By sha: shown as sha7.
    let res = run(&r, onto(&main)).unwrap();
    assert_eq!(subjects(&r), ["F2", "F1", "M1", "base"]);
    assert_eq!(res.message, Some(format!("Rebased feature onto {}.", &main[..7])));
    let rp = res.restore.unwrap();
    assert_eq!(rp.label, format!("rebase onto {}", &main[..7]));
    assert_eq!((rp.before.as_str(), rp.branch), (f[1].as_str(), feature));
}

#[test]
fn rebase_onto_refuses_merges_and_bad_names() {
    let (r, _base, f) = feature_repo();
    r.git(&["checkout", "-q", "-b", "side", "main"]);
    r.commit("S", &[("s", "s\n")]);
    r.git(&["checkout", "-q", "feature"]);
    r.merge("side", "merge side");
    let head = r.head();
    assert_eq!(err(&r, onto("main")), MERGE_IN_RANGE);
    assert_eq!(err(&r, onto("-x")), "No commit or branch named -x.");
    assert_eq!(err(&r, onto("nope")), "No commit or branch named nope.");
    assert_eq!(err(&r, onto("")), "No commit or branch named .");
    assert_eq!(r.head(), head);
    assert!(!marker(&r));

    // Dirty without autostash; detached.
    r.git(&["reset", "-q", "--hard", &f[1]]);
    r.write(&[("f", "dirty\n")]);
    assert_eq!(err(&r, onto("main")), DIRTY);
    let res = run(&r, Op::RebaseOnto { onto: "main".into(), autostash: true, branch: None }).unwrap();
    assert_eq!(subjects(&r), ["F2", "F1", "M1", "base"]);
    assert!(res.restore.is_some());
    assert_eq!(r.git(&["status", "--porcelain"]), " M f\n");
    r.git(&["checkout", "-q", "."]);
    r.git(&["checkout", "-q", "--detach"]);
    assert_eq!(err(&r, onto("main")), DETACHED);
    assert!(!marker(&r));
}

#[test]
fn rebase_onto_conflict_continue_restores() {
    let r = TestRepo::new();
    r.commit("base", &[("f", "1\n")]);
    r.git(&["checkout", "-q", "-b", "feature"]);
    let ours = r.commit("ours", &[("f", "ours\n")]);
    r.commit("later", &[("g", "g\n")]);
    let orig = r.head();
    r.git(&["checkout", "-q", "main"]);
    r.commit("theirs", &[("f", "theirs\n")]);
    r.git(&["checkout", "-q", "feature"]);
    let e = err(&r, onto("main"));
    assert!(e.contains("CONFLICT"), "{e}");
    assert!(rebasing(&r));
    assert!(marker(&r));
    assert_ne!(ours, r.head());

    r.write(&[("f", "both\n")]);
    r.git(&["add", "f"]);
    // A plain rebase supplies no messages: it continues without the helper.
    let res = run_op(&no_helper(), r.path(), &Op::Continue, &CancelToken::new(), &mut |_| {}).unwrap();
    assert!(!rebasing(&r));
    assert!(!marker(&r));
    assert_eq!(subjects(&r), ["later", "ours", "theirs", "base"]);
    assert_eq!(res.message.as_deref(), Some("Rebased feature onto main."));
    let rp = res.restore.unwrap();
    assert_eq!(rp.label, "rebase onto main");
    assert_eq!((rp.before.as_str(), rp.after.as_str()), (orig.as_str(), r.head().as_str()));
    assert_eq!((rp.branch.as_deref(), rp.mode), (Some("refs/heads/feature"), ResetMode::Keep));
}

#[test]
fn rebase_onto_reports_update_refs() {
    let (r, _base, f) = feature_repo();
    r.git(&["config", "rebase.updateRefs", "true"]);
    r.git(&["branch", "part", &f[0]]);
    // Not in main..HEAD: never a target, even though it moves meanwhile.
    r.git(&["branch", "elsewhere", "main"]);
    let res = run(&r, onto("main")).unwrap();
    assert_eq!(res.message.as_deref(), Some("Rebased feature onto main. Also moved part (rebase.updateRefs)."));
    assert_eq!(r.git(&["rev-parse", "part"]), r.git(&["rev-parse", "HEAD~1"]));
}

/// origin has main (base, M) and side (base, S); the clone is on main with origin/side fetched.
fn merge_repos() -> (TestRepo, TestRepo) {
    let origin = TestRepo::bare();
    let c = TestRepo::clone_of(&origin);
    c.commit("base", &[("f", "1\n")]);
    c.git(&["push", "-q", "origin", "main"]);
    c.git(&["checkout", "-q", "-b", "side"]);
    c.commit("S", &[("s", "s\n")]);
    c.git(&["push", "-q", "origin", "side"]);
    c.git(&["checkout", "-q", "main"]);
    c.commit("M", &[("m", "m\n")]);
    (origin, c)
}

#[test]
fn merge_local_and_remote() {
    let (_origin, c) = merge_repos();
    let before = c.head();
    let res = run(&c, merge("side")).unwrap();
    assert_eq!(subjects(&c)[0], "Merge branch 'side'");
    assert_eq!(c.git(&["rev-list", "--parents", "-n1", "HEAD"]).split_whitespace().count(), 3);
    assert_eq!(
        res.restore,
        Some(RestorePoint {
            label: "merge of side".into(),
            before: before.clone(),
            after: c.head(),
            branch: main_ref(),
            mode: ResetMode::Keep,
        })
    );
    run(&c, Op::Restore { point: res.restore.unwrap() }).unwrap();
    assert_eq!(c.head(), before);

    // A remote-tracking branch, with the local one gone.
    c.git(&["branch", "-q", "-D", "side"]);
    let res = run(&c, merge("origin/side")).unwrap();
    assert_eq!(subjects(&c)[0], "Merge remote-tracking branch 'origin/side'");
    assert_eq!(res.restore.unwrap().label, "merge of origin/side");
    c.git(&["reset", "-q", "--hard", &before]);

    for bad in ["--help", "-", "", "nope", "side", "origin/side^", "HEAD"] {
        assert_eq!(err(&c, merge(bad)), format!("No branch named {bad}."), "{bad}");
    }
    assert_eq!(c.head(), before);
}

#[test]
fn merge_conflict_leaves_merge_in_progress() {
    let r = TestRepo::new();
    r.commit("base", &[("f", "1\n")]);
    r.git(&["checkout", "-q", "-b", "side"]);
    r.commit("S", &[("f", "side\n")]);
    r.git(&["checkout", "-q", "main"]);
    let head = r.commit("M", &[("f", "main\n")]);
    let e = err(&r, merge("side"));
    assert!(e.contains("CONFLICT"), "{e}");
    let dir = git_dir(&rn(), r.path()).unwrap();
    assert_eq!(operation(&dir).map(|o| o.kind), Some(OperationKind::Merge));
    assert_eq!(r.head(), head);
    // Another merge (or rebase onto) while it is in progress is refused.
    assert_eq!(err(&r, merge("side")), "Finish or abort the merge in progress first.");
    assert_eq!(err(&r, onto("side")), "Finish or abort the merge in progress first.");
    run(&r, Op::Abort).unwrap();
    assert_eq!(operation(&dir), None);
    assert_eq!(r.head(), head);
}

/// An agent's messy branch, tidied through `run_op` alone and force-pushed.
#[test]
fn agent_tidy_up_workflow() {
    let origin = TestRepo::bare();
    let c = TestRepo::clone_of(&origin);
    c.commit("base", &[("base", "1\n")]);
    c.git(&["push", "-q", "origin", "main"]);
    c.git(&["checkout", "-q", "-b", "feature"]);
    let s = commits(&c, &["wip", "add parser", "fixup! add parser", "experiment"]);
    c.git(&["revert", "--no-edit", &s[3]]);
    commits(&c, &["fix tpyo"]);
    c.git(&["push", "-q", "-u", "origin", "feature"]);
    assert_eq!(subjects(&c).len(), 7);

    // Main advances on origin from another clone.
    let other = TestRepo::clone_of(&origin);
    let m = other.commit("M", &[("m", "m\n")]);
    other.git(&["push", "-q", "origin", "main"]);

    let points = std::cell::RefCell::new(Vec::<RestorePoint>::new());
    let step = |op: Op, label: &str| {
        let res = run(&c, op).unwrap_or_else(|e| panic!("{label}: {e}"));
        if let Some(p) = res.restore.clone() {
            points.borrow_mut().push(p);
        }
        res
    };

    // Fetch: no rewrite, so no restore point.
    assert!(step(Op::Fetch { background: false }, "fetch").restore.is_none());
    assert_eq!(c.git(&["rev-parse", "origin/main"]).trim(), m);

    step(onto("origin/main"), "rebase onto");
    assert_eq!(c.git(&["merge-base", "origin/main", "HEAD"]).trim(), m);

    // Interactive rebase of the 6 commits after origin/main.
    let p = plan(&c, Some(&m));
    let t: Vec<String> = p.commits.iter().map(|x| x.sha.clone()).collect();
    assert_eq!(t.len(), 6);
    let todo = vec![
        item(&t[5], Reword, Some("Fix typo")),
        item(&t[0], Pick, Some("Add parser")),
        item(&t[1], Squash, None),
        item(&t[2], Fixup, None),
        item(&t[3], Drop, None),
        item(&t[4], Drop, None),
    ];
    step(rebase(&p, todo, false), "interactive rebase");
    assert_eq!(subjects(&c)[..3], ["Add parser", "Fix typo", "M"]);

    // The typo fix is the older of the two; move it up past the parser.
    let typo = c.git(&["rev-parse", "HEAD~1"]).trim().to_string();
    step(edit(&typo, CommitEdit::MoveUp), "move up");
    assert_eq!(subjects(&c)[..3], ["Fix typo", "Add parser", "M"]);
    assert_eq!(files(&c, "HEAD"), "add parser\nbase\nfix tpyo\nfixup! add parser\nm\nwip\n");

    // Every rewrite gave a restore point; the experiment and its revert left nothing behind.
    assert_eq!(points.borrow().len(), 3);
    step(Op::Push { force: true }, "push");
    let local = c.head();
    assert_eq!(origin.git(&["rev-parse", "refs/heads/feature"]).trim(), local);
    assert_eq!(c.git(&["rev-list", "--merges", "origin/main..HEAD"]), "");
    assert_eq!(c.git(&["rev-list", "--count", "origin/main..HEAD"]).trim(), "2");
    assert_eq!(c.git(&["merge-base", "origin/main", &local]).trim(), m);

    // Restoring the last restore point undoes the move.
    let last = points.borrow_mut().pop().unwrap();
    run(&c, Op::Restore { point: last.clone() }).unwrap();
    assert_eq!(c.head(), last.before);
    assert_eq!(subjects(&c)[..3], ["Add parser", "Fix typo", "M"]);
}

/// State dump for the autostash failure messages: `git status --short`, `git stash list`,
/// `git log --oneline -5` and the debug-printed bytes of `files` in the work tree.
fn autostash_diag(r: &TestRepo, files: &[&str]) -> String {
    let mut out = format!(
        "git status --short:\n{}\ngit stash list:\n{}\ngit log --oneline -5:\n{}",
        r.git(&["status", "--short"]),
        r.git(&["stash", "list"]),
        r.git(&["log", "--oneline", "-5"]),
    );
    for f in files {
        out.push_str(&format!("\n{f}: {:?}", std::fs::read(r.path().join(f))));
    }
    out
}

// The `autostash_diag` output in the assertion messages is temporary: on Windows the stash
// re-applies without a conflict here (CI run 46224144936). Remove it once that is understood.
#[test]
fn autostash_conflict_is_reported() {
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    // The dirty change sits on `b`, which only B adds: dropping B makes the re-apply conflict.
    r.write(&[("b", "dirty\n")]);
    let op = Op::EditCommit { sha: s[1].clone(), edit: CommitEdit::Drop, autostash: true };
    let res = run(&r, op).unwrap();
    assert_eq!(subjects(&r), ["C", "A"]);
    let msg = res.message.unwrap();
    assert!(msg.starts_with(&format!("Dropped {}.", &s[1][..7])), "{msg}");
    assert!(msg.ends_with(&format!(" {AUTOSTASH_CONFLICT}")), "{msg}\n{}", autostash_diag(&r, &["b"]));
    assert!(res.restore.is_some());
    assert!(!r.git(&["stash", "list"]).trim().is_empty(), "{}", autostash_diag(&r, &["b"]));

    // A clean autostash re-apply says nothing extra.
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    r.write(&[("a", "dirty\n")]);
    let op = Op::EditCommit { sha: s[1].clone(), edit: CommitEdit::Drop, autostash: true };
    let res = run(&r, op).unwrap();
    assert_eq!(res.message, Some(format!("Dropped {}.", &s[1][..7])));
    assert_eq!(r.git(&["stash", "list"]), "");
}

// The `autostash_diag` output in the assertion messages is temporary: on Windows the stash
// re-applies without a conflict here (CI run 46224144936). Remove it once that is understood.
#[test]
fn autostash_conflict_after_continue_is_reported() {
    let (r, s) = conflict_repo();
    // Dirty `h`, which only H adds; H is dropped, so the re-apply conflicts after the continue.
    r.write(&[("h", "dirty\n")]);
    let p = plan(&r, Some(&s[0]));
    let todo = vec![
        item(&s[2], Pick, None),
        item(&s[1], Drop, None),
        item(&s[3], Pick, None),
        item(&s[4], Pick, None),
        item(&s[5], Drop, None),
    ];
    run(&r, rebase(&p, todo, true)).unwrap_err();
    assert!(rebasing(&r));
    r.write(&[("f", "3\n")]);
    r.git(&["add", "f"]);
    let res = run(&r, Op::Continue).unwrap();
    assert!(!rebasing(&r));
    assert_eq!(
        res.message,
        Some(format!("Rebased main. {AUTOSTASH_CONFLICT}")),
        "{}",
        autostash_diag(&r, &["f", "h"])
    );
    assert!(res.restore.is_some());
    assert!(!r.git(&["stash", "list"]).trim().is_empty(), "{}", autostash_diag(&r, &["f", "h"]));
}

#[test]
fn rebase_onto_and_merge_refuse_a_moved_branch() {
    let (r, _base, f) = feature_repo();
    let main = Some("refs/heads/main".to_string());
    let feature = Some("refs/heads/feature".to_string());
    let op = Op::RebaseOnto { onto: "main".into(), autostash: false, branch: main.clone() };
    assert_eq!(err(&r, op), BRANCH_MOVED);
    assert_eq!(r.head(), f[1]);
    assert_eq!(r.git(&["symbolic-ref", "HEAD"]), "refs/heads/feature\n");
    assert!(!marker(&r));
    // The expected branch: it runs.
    let res = run(&r, Op::RebaseOnto { onto: "main".into(), autostash: false, branch: feature.clone() }).unwrap();
    assert_eq!(subjects(&r), ["F2", "F1", "M1", "base"]);
    assert!(res.restore.is_some());
    let rebased = r.head();

    // Merge: on feature, a merge offered while main was checked out is refused.
    r.git(&["branch", "side", &f[0]]);
    r.git(&["checkout", "-q", "-b", "other", "main"]);
    r.commit("O", &[("o", "o\n")]);
    r.git(&["checkout", "-q", "feature"]);
    assert_eq!(err(&r, Op::Merge { name: "other".into(), branch: main }), BRANCH_MOVED);
    assert_eq!(r.head(), rebased);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
    let res = run(&r, Op::Merge { name: "other".into(), branch: feature }).unwrap();
    assert_eq!(subjects(&r)[0], "Merge branch 'other' into feature");
    assert!(res.restore.is_some());

    // Detached HEAD never matches an expected branch.
    r.git(&["checkout", "-q", "--detach"]);
    let op = Op::Merge { name: "side".into(), branch: Some("refs/heads/feature".into()) };
    assert_eq!(err(&r, op), BRANCH_MOVED);
}

#[test]
fn all_comment_messages_are_refused() {
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    let p = plan(&r, Some(&s[0]));
    let reword_b = |m: &str| rebase(&p, vec![item(&s[1], Reword, Some(m)), item(&s[2], Pick, None)], false);
    for m in ["#123 fix", "# a\n\n# b\n", "#"] {
        assert_eq!(err(&r, reword_b(m)), EMPTY_MSG, "{m:?}");
        assert_eq!(r.head(), s[2]);
        assert!(!marker(&r));
    }
    // A squash group's combined message too, and Edit message.
    let squash = vec![item(&s[1], Pick, Some("#1\n#2")), item(&s[2], Squash, None)];
    assert_eq!(err(&r, rebase(&p, squash, false)), EMPTY_MSG);
    let op = Op::EditCommit { sha: s[1].clone(), edit: CommitEdit::Reword { message: "#123 fix".into() }, autostash: false };
    assert_eq!(err(&r, op), EMPTY_MSG);
    assert_eq!(r.head(), s[2]);

    // `auto` is treated as `#`; another comment char lets `#` lines through and refuses its own.
    r.git(&["config", "core.commentChar", "auto"]);
    assert_eq!(err(&r, reword_b("#123 fix")), EMPTY_MSG);
    r.git(&["config", "core.commentChar", ";"]);
    assert_eq!(err(&r, reword_b("; only\n;")), EMPTY_MSG);
    run(&r, reword_b("#123 fix")).unwrap();
    assert_eq!(subjects(&r), ["C", "#123 fix", "A"]);

    // A comment line after real text, or an indented `#`, leaves a message: allowed.
    let r = TestRepo::new();
    let s = commits(&r, &["A", "B", "C"]);
    let p = plan(&r, Some(&s[0]));
    run(&r, rebase(&p, vec![item(&s[1], Reword, Some(" #1 indented")), item(&s[2], Pick, None)], false)).unwrap();
    assert_eq!(subjects(&r), ["C", " #1 indented", "A"]);
}

#[test]
fn no_op_merge_has_no_restore_point() {
    let (_origin, c) = merge_repos();
    run(&c, merge("side")).unwrap();
    let head = c.head();
    let res = run(&c, merge("side")).unwrap();
    assert_eq!(res.restore, None);
    assert_eq!(c.head(), head);
}
