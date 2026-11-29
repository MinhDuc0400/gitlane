//! Working-copy and staged diffs. Raw patch bytes come from `git diff` with fixed
//! arguments so later tasks can cut hunk/line patches from them.

use crate::diff::{build_file_diff, DiffOptions, FileDiff, TooLarge, HUGE_DIFF_BYTES};
use crate::patch::{hunk_patch, lines_patch, split_file_patch, Direction};
use crate::runner::{Access, CancelToken, GitError, GitRunner, RunOptions, StreamLine};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const STAGING_DIFF_ARGS: &[&str] = &[
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-relative",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "-U3",
];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchAction {
    Stage,
    Unstage,
    Discard,
}

pub const STALE_DIFF: &str = "The diff changed since it was shown; reload it and try again.";

/// Refuse absolute paths and `..` components before anything runs git or touches files.
pub fn check_repo_path(path: &str) -> Result<(), GitError> {
    if is_outside_repo(path, cfg!(windows)) {
        return Err(plain_error(format!("Path is outside the repository: {path}")));
    }
    Ok(())
}

/// Purely lexical: does `path` (a repo-relative path as the UI sends it) name something outside
/// the repository? Always true for a leading `/` or a `..` component. With `windows`, `\` also
/// separates components, and a leading `\` or a drive prefix (`C:\x`, `C:x`, `\\?\C:\x`) counts as
/// absolute; on other platforms a backslash is an ordinary file name character. Git itself
/// reports absolute Windows paths with a raw "is outside repository" error, so this check has to
/// recognize them first.
fn is_outside_repo(path: &str, windows: bool) -> bool {
    let is_sep = |c: char| c == '/' || (windows && c == '\\');
    if path.starts_with(is_sep) {
        return true;
    }
    if windows {
        let b = path.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return true;
        }
    }
    path.split(is_sep).any(|c| c == "..")
}

fn check_repo_paths(paths: &[String]) -> Result<(), GitError> {
    paths.iter().try_for_each(|p| check_repo_path(p))
}

/// An error of our own, shown like git's (Display = the message).
pub(crate) fn plain_error(msg: impl Into<String>) -> GitError {
    GitError::Failed { code: None, stderr: msg.into(), args: Vec::new() }
}

#[derive(Serialize)]
pub struct WorkingDiff {
    #[serde(flatten)]
    pub diff: FileDiff,
    pub hash: Option<String>,
}

/// FNV-1a 64 as 16 lowercase hex digits.
pub fn patch_hash(patch: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in patch {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// `git diff [--cached] <STAGING_DIFF_ARGS> -- <path>`: the raw patch bytes. An untracked
/// file (unstaged side, not in the index) is diffed as `working_diff` shows it,
/// `git diff --no-index <STAGING_DIFF_ARGS> -- /dev/null <path>`: a new-file patch.
pub fn file_patch_bytes(runner: &GitRunner, root: &Path, path: &str, staged: bool) -> Result<Vec<u8>, GitError> {
    check_repo_path(path)?;
    let untracked = !staged && is_untracked(runner, root, path)?;
    let mut args = vec!["--literal-pathspecs", "diff"];
    if untracked {
        args.push("--no-index");
    } else if staged {
        args.push("--cached");
    }
    args.extend_from_slice(STAGING_DIFF_ARGS);
    args.push("--");
    if untracked {
        args.push("/dev/null");
    }
    args.push(path);
    // `--no-index` exits 1 when the files differ.
    let ok: &[i32] = if untracked { &[1] } else { &[] };
    let ro = RunOptions { ok_codes: ok, ..RunOptions::default() };
    Ok(runner.run_with(root, &args, Access::Read, &ro, None)?.stdout)
}

/// `path` is a file in the working copy that the index does not know.
fn is_untracked(runner: &GitRunner, root: &Path, path: &str) -> Result<bool, GitError> {
    let out = runner.run(root, &["--literal-pathspecs", "ls-files", "-z", "--others", "--", path], Access::Read)?.stdout;
    Ok(out.split(|&b| b == 0).any(|p| p == path.as_bytes()))
}

pub fn working_diff(
    runner: &GitRunner,
    root: &Path,
    path: &str,
    old_path: Option<&str>,
    staged: bool,
    untracked: bool,
    opts: DiffOptions,
) -> Result<WorkingDiff, GitError> {
    check_repo_path(path)?;
    if let Some(old) = old_path {
        check_repo_path(old)?;
    }
    if untracked {
        // Over the byte cap: say so without reading the file through git.
        if !opts.force {
            if let Ok(meta) = std::fs::metadata(root.join(path)) {
                if meta.len() > HUGE_DIFF_BYTES {
                    return Ok(WorkingDiff {
                        diff: FileDiff {
                            path: path.to_string(),
                            old_path: None,
                            binary: false,
                            too_large: Some(TooLarge { lines: 0, bytes: meta.len() }),
                            hunks: Vec::new(),
                        },
                        hash: None,
                    });
                }
            }
        }
    }
    let rename = staged && !untracked && old_path.is_some_and(|o| o != path);
    let run = |extra: &[&str]| -> Result<Vec<u8>, GitError> {
        let mut args = vec!["--literal-pathspecs", "diff"];
        if untracked {
            args.push("--no-index");
        } else if staged {
            args.push("--cached");
        }
        args.extend_from_slice(STAGING_DIFF_ARGS);
        if opts.ignore_whitespace {
            args.push("-w");
        }
        if rename {
            args.push("-M");
        }
        args.extend_from_slice(extra);
        args.push("--");
        if untracked {
            args.push("/dev/null");
        }
        if rename {
            args.extend(old_path);
        }
        args.push(path);
        // `--no-index` exits 1 when the files differ.
        let ok: &[i32] = if untracked { &[1] } else { &[] };
        let ro = RunOptions { ok_codes: ok, ..RunOptions::default() };
        Ok(runner.run_with(root, &args, Access::Read, &ro, None)?.stdout)
    };
    let (diff, raw) = build_file_diff(path, old_path, opts, || run(&["--numstat", "-z"]), || run(&[]))?;
    let hash = match raw {
        Some(raw) if !opts.ignore_whitespace && old_path.is_none() && !diff.binary => {
            Some(patch_hash(&raw))
        }
        _ => None,
    };
    Ok(WorkingDiff { diff, hash })
}

fn write(runner: &GitRunner, root: &Path, args: &[&str]) -> Result<(), GitError> {
    runner.run(root, args, Access::Write).map(|_| ())
}

/// `git <args…> -- <paths>` with literal pathspecs.
fn write_paths(runner: &GitRunner, root: &Path, args: &[&str], paths: &[String]) -> Result<(), GitError> {
    let mut all = vec!["--literal-pathspecs"];
    all.extend_from_slice(args);
    all.push("--");
    all.extend(paths.iter().map(String::as_str));
    write(runner, root, &all)
}

/// True when HEAD does not point at a commit yet (unborn branch).
fn head_is_unborn(runner: &GitRunner, root: &Path) -> Result<bool, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(root, &["rev-parse", "-q", "--verify", "HEAD^{commit}"], Access::Read, &ro, None)?;
    Ok(out.stdout.is_empty())
}

pub fn stage_files(runner: &GitRunner, root: &Path, paths: &[String]) -> Result<(), GitError> {
    check_repo_paths(paths)?;
    if paths.is_empty() {
        return Ok(());
    }
    write_paths(runner, root, &["add", "-A"], paths)
}

pub fn unstage_files(runner: &GitRunner, root: &Path, paths: &[String]) -> Result<(), GitError> {
    check_repo_paths(paths)?;
    if paths.is_empty() {
        return Ok(());
    }
    if head_is_unborn(runner, root)? {
        // `-f`: with `--cached` it only skips the "staged content differs" check; the
        // working tree is never touched.
        write_paths(runner, root, &["rm", "--cached", "-r", "-q", "-f"], paths)
    } else {
        write_paths(runner, root, &["restore", "--staged"], paths)
    }
}

pub fn stage_all(runner: &GitRunner, root: &Path) -> Result<(), GitError> {
    write(runner, root, &["add", "-A"])
}

pub fn unstage_all(runner: &GitRunner, root: &Path) -> Result<(), GitError> {
    if head_is_unborn(runner, root)? {
        // `--ignore-unmatch`: an empty index is not an error.
        write_paths(runner, root, &["rm", "--cached", "-r", "-q", "-f", "--ignore-unmatch"], &[".".to_string()])
    } else {
        write(runner, root, &["reset", "-q"])
    }
}

pub fn discard_files(runner: &GitRunner, root: &Path, paths: &[String]) -> Result<(), GitError> {
    check_repo_paths(paths)?;
    // Never let an empty list reach `git clean`, which would then clean everything.
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
    args.extend(paths.iter().map(String::as_str));
    let out = runner.run(root, &args, Access::Read)?.stdout;
    let in_index: std::collections::HashSet<&[u8]> = out.split(|&b| b == 0).filter(|p| !p.is_empty()).collect();
    let (tracked, untracked): (Vec<String>, Vec<String>) =
        paths.iter().cloned().partition(|p| in_index.contains(p.as_bytes()));
    if !tracked.is_empty() {
        write_paths(runner, root, &["restore", "--worktree"], &tracked)?;
    }
    if !untracked.is_empty() {
        write_paths(runner, root, &["clean", "-f", "-q"], &untracked)?;
    }
    Ok(())
}

pub fn discard_all(runner: &GitRunner, root: &Path) -> Result<(), GitError> {
    match write_paths(runner, root, &["restore", "--worktree"], &[".".to_string()]) {
        Ok(()) => {}
        // With nothing tracked (an unborn branch with only untracked files) `.` matches no
        // file git knows and restore fails: there is nothing to restore, so go on to clean.
        Err(e @ GitError::Failed { .. }) => {
            if !runner.run(root, &["ls-files", "-z"], Access::Read)?.stdout.is_empty() {
                return Err(e);
            }
        }
        Err(e) => return Err(e),
    }
    write(runner, root, &["clean", "-f", "-d", "-q"])
}

/// Stage, unstage or discard one hunk (or some of its lines) of `path`, but only if the
/// diff is still the one the user saw (`expected_hash`).
pub fn apply_patch_action(
    runner: &GitRunner,
    root: &Path,
    action: PatchAction,
    path: &str,
    hunk: u32,
    lines: Option<&[u32]>,
    expected_hash: &str,
) -> Result<(), GitError> {
    check_repo_path(path)?;
    let raw = file_patch_bytes(runner, root, path, action == PatchAction::Unstage)?;
    if patch_hash(&raw) != expected_hash {
        return Err(plain_error(STALE_DIFF));
    }
    let fp = split_file_patch(&raw).map_err(plain_error)?;
    let dir = match action {
        PatchAction::Stage => Direction::Forward,
        PatchAction::Unstage | PatchAction::Discard => Direction::Reverse,
    };
    let patch = match lines {
        None => hunk_patch(&fp, hunk as usize),
        Some(sel) => lines_patch(&fp, hunk as usize, sel, dir),
    }
    .map_err(plain_error)?;
    let args: &[&str] = match action {
        PatchAction::Stage => &["apply", "--cached", "--recount", "--whitespace=nowarn", "-"],
        PatchAction::Unstage => &["apply", "--cached", "-R", "--recount", "--whitespace=nowarn", "-"],
        PatchAction::Discard => &["apply", "-R", "--recount", "--whitespace=nowarn", "-"],
    };
    let ro = RunOptions { stdin: Some(&patch), ..RunOptions::default() };
    runner.run_with(root, args, Access::Write, &ro, None).map(|_| ())
}

/// `git commit -F - [--amend]`, message on stdin, hook output streamed, cancellable.
pub fn commit(
    runner: &GitRunner,
    root: &Path,
    message: &str,
    amend: bool,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(StreamLine),
) -> Result<(), GitError> {
    let mut args = vec!["commit", "-F", "-"];
    if amend {
        args.push("--amend");
    }
    let ro = RunOptions { stdin: Some(message.as_bytes()), cancel: Some(cancel), ..RunOptions::default() };
    let mut stdout_lines: Vec<String> = Vec::new();
    let mut tee = |l: StreamLine| {
        if let StreamLine::Stdout(s) = &l {
            stdout_lines.push(s.clone());
        }
        on_line(l);
    };
    match runner.run_with(root, &args, Access::Write, &ro, Some(&mut tee)) {
        Ok(_) => Ok(()),
        // "nothing to commit" / "no changes added to commit" go to stdout, so git's stdout is
        // part of the error too (after stderr, which holds hook output).
        Err(GitError::Failed { code, stderr, args }) => {
            Err(GitError::Failed { code, stderr: with_stdout(stderr, stdout_lines.join("\n")), args })
        }
        Err(e) => Err(e),
    }
}

/// A failed git's error text for commands that report the reason on stdout: stderr, then
/// stdout, whichever is not blank.
pub(crate) fn with_stdout(stderr: String, stdout: String) -> String {
    match (stderr.trim().is_empty(), stdout.trim().is_empty()) {
        (_, true) => stderr,
        (true, false) => stdout,
        (false, false) => format!("{}\n{stdout}", stderr.trim_end()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::HUGE_DIFF_BYTES;
    use crate::diff_parse::LineKind;
    use crate::git_bin::find_git;
    use crate::testutil::{process_env, TestRepo};

    fn runner() -> GitRunner {
        let env = process_env();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn wd(r: &TestRepo, path: &str, staged: bool) -> WorkingDiff {
        working_diff(&runner(), r.path(), path, None, staged, false, DiffOptions::default()).unwrap()
    }

    fn body(d: &WorkingDiff) -> Vec<(LineKind, String)> {
        d.diff
            .hunks
            .iter()
            .flat_map(|h| h.lines.iter().map(|l| (l.kind, l.text.clone())))
            .collect()
    }

    #[test]
    fn hash_is_fnv1a64() {
        assert_eq!(patch_hash(b""), "cbf29ce484222325");
        assert_eq!(patch_hash(b"a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn working_diff_unstaged_and_staged() {
        let r = TestRepo::new();
        r.commit("base", &[("f.txt", "1\n2\n3\n")]);
        r.write(&[("f.txt", "1\nTWO\n3\n")]);
        r.git(&["add", "f.txt"]);
        r.write(&[("f.txt", "1\nTWO\n3\nFOUR\n")]);
        let staged = wd(&r, "f.txt", true);
        let unstaged = wd(&r, "f.txt", false);
        assert!(body(&staged).contains(&(LineKind::Add, "TWO".into())));
        assert!(!body(&staged).contains(&(LineKind::Add, "FOUR".into())));
        assert!(body(&unstaged).contains(&(LineKind::Add, "FOUR".into())));
        assert_ne!(staged.hash, unstaged.hash);
        assert!(unstaged.hash.is_some());
        assert_eq!(unstaged.hash, wd(&r, "f.txt", false).hash);
        r.write(&[("f.txt", "1\nTWO\n3\nFIVE\n")]);
        assert_ne!(unstaged.hash, wd(&r, "f.txt", false).hash);
        let raw = file_patch_bytes(&runner(), r.path(), "f.txt", false).unwrap();
        assert!(raw.starts_with(b"diff --git a/f.txt b/f.txt"));
    }

    #[test]
    fn working_diff_staged_on_unborn_branch() {
        let r = TestRepo::new();
        r.write(&[("a.txt", "x\n")]);
        r.git(&["add", "a.txt"]);
        let d = wd(&r, "a.txt", true);
        assert_eq!(body(&d), vec![(LineKind::Add, "x".into())]);
    }

    #[test]
    fn working_diff_staged_rename_has_no_hash() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "some\nlonger\ncontent\nhere\n")]);
        r.git(&["mv", "a", "b"]);
        let d = working_diff(&runner(), r.path(), "b", Some("a"), true, false, DiffOptions::default()).unwrap();
        assert_eq!(d.diff.old_path.as_deref(), Some("a"));
        assert_eq!(d.hash, None);
    }

    #[test]
    fn working_diff_untracked_file() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.write(&[("d/u.txt", "a\nb\n")]);
        let d = working_diff(&runner(), r.path(), "d/u.txt", None, false, true, DiffOptions::default()).unwrap();
        assert_eq!(
            body(&d),
            vec![(LineKind::Add, "a".into()), (LineKind::Add, "b".into())]
        );
        // The stale-diff hash is the one hunk and line actions check (same raw bytes).
        let raw = file_patch_bytes(&runner(), r.path(), "d/u.txt", false).unwrap();
        assert!(raw.starts_with(b"diff --git a/d/u.txt b/d/u.txt\nnew file mode 100644\n"));
        assert_eq!(d.hash, Some(patch_hash(&raw)));
        assert_eq!(d.diff.path, "d/u.txt");
    }

    #[test]
    fn working_diff_ignore_whitespace_has_no_hash() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "a b\nc\n")]);
        r.write(&[("f", "a  b\nc\nd\n")]);
        let opts = DiffOptions { ignore_whitespace: true, force: false };
        let d = working_diff(&runner(), r.path(), "f", None, false, false, opts).unwrap();
        assert_eq!(d.hash, None);
        assert_eq!(body(&d).iter().filter(|(k, _)| *k == LineKind::Add).count(), 1);
    }

    #[test]
    fn working_diff_too_large_and_binary() {
        let r = TestRepo::new();
        r.commit("base", &[("big", "x\n"), ("bin", "x\n")]);
        let many: String = (0..6000).map(|i| format!("{i}\n")).collect();
        r.write(&[("big", &many)]);
        let d = wd(&r, "big", false);
        let tl = d.diff.too_large.as_ref().expect("too large");
        assert_eq!(tl.lines, 6000 + 1);
        assert_eq!(d.hash, None);
        let forced = working_diff(
            &runner(), r.path(), "big", None, false, false,
            DiffOptions { ignore_whitespace: false, force: true },
        )
        .unwrap();
        assert!(forced.diff.too_large.is_none() && !forced.diff.hunks.is_empty());

        r.write_bytes("bin", b"a\0b\n");
        let d = wd(&r, "bin", false);
        assert!(d.diff.binary);
        assert_eq!(d.hash, None);
    }

    #[test]
    fn working_diff_untracked_too_large_without_git() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.write_bytes("huge.bin", &vec![b'a'; HUGE_DIFF_BYTES as usize + 1]);
        let d = working_diff(&runner(), r.path(), "huge.bin", None, false, true, DiffOptions::default()).unwrap();
        assert_eq!(d.diff.too_large.as_ref().unwrap().bytes, HUGE_DIFF_BYTES + 1);
    }

    #[test]
    fn working_diff_ignores_hostile_config() {
        let r = TestRepo::new();
        r.commit("base", &[("f.txt", "one\ntwo\n")]);
        r.git(&["config", "diff.noprefix", "true"]);
        r.git(&["config", "diff.mnemonicPrefix", "true"]);
        r.git(&["config", "color.diff", "always"]);
        r.git(&["config", "diff.external", "false"]);
        r.git(&["config", "diff.upper.textconv", "tr a-z A-Z"]);
        r.write(&[(".gitattributes", "*.txt diff=upper\n"), ("f.txt", "one\nthree\n")]);
        for staged in [false, true] {
            if staged {
                r.git(&["add", "f.txt"]);
            }
            let raw = file_patch_bytes(&runner(), r.path(), "f.txt", staged).unwrap();
            assert!(!raw.contains(&0x1b), "ESC in patch");
            assert!(raw.starts_with(b"diff --git a/f.txt b/f.txt"), "{}", String::from_utf8_lossy(&raw));
            let text = String::from_utf8_lossy(&raw);
            assert!(text.contains("+three") && !text.contains("THREE"), "{text}");
            let d = wd(&r, "f.txt", staged);
            assert!(body(&d).contains(&(LineKind::Add, "three".into())));
            assert_eq!(d.diff.path, "f.txt");
        }
    }

    // A tab is not a valid character in a Windows file name.
    #[cfg(unix)]
    #[test]
    fn working_diff_path_with_tab() {
        let r = TestRepo::new();
        r.commit("base", &[("t\tab.txt", "1\n")]);
        r.write(&[("t\tab.txt", "2\n")]);
        let d = wd(&r, "t\tab.txt", false);
        assert!(body(&d).contains(&(LineKind::Add, "2".into())));
    }
}

#[cfg(test)]
mod staging_tests {
    use super::*;
    use crate::git_bin::find_git;
    use crate::testutil::{process_env, TestRepo};

    /// A runner that ignores the developer's global and system git config.
    fn rn() -> GitRunner {
        let mut env = process_env();
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn s(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn index(r: &TestRepo, path: &str) -> Vec<u8> {
        rn().run(r.path(), &["show", &format!(":{path}")], Access::Read).unwrap().stdout
    }

    fn wt(r: &TestRepo, path: &str) -> Vec<u8> {
        std::fs::read(r.path().join(path)).unwrap()
    }

    fn hash(r: &TestRepo, path: &str, staged: bool) -> String {
        patch_hash(&file_patch_bytes(&rn(), r.path(), path, staged).unwrap())
    }

    fn act(r: &TestRepo, action: PatchAction, path: &str, hunk: u32, lines: Option<&[u32]>) -> Result<(), GitError> {
        let staged = action == PatchAction::Unstage;
        let h = hash(r, path, staged);
        apply_patch_action(&rn(), r.path(), action, path, hunk, lines, &h)
    }

    fn names(r: &TestRepo, args: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = r
            .git(args)
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect();
        v.sort();
        v
    }

    fn cached(r: &TestRepo) -> Vec<String> {
        names(r, &["diff", "--cached", "--no-renames", "--name-only", "-z"])
    }

    fn unstaged(r: &TestRepo) -> Vec<String> {
        names(r, &["diff", "--name-only", "-z"])
    }

    fn untracked(r: &TestRepo) -> Vec<String> {
        names(r, &["ls-files", "-z", "--others", "--exclude-standard"])
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    fn thirty(edit: &[(usize, &str)]) -> String {
        (1..=30)
            .map(|i| match edit.iter().find(|(n, _)| *n == i) {
                Some((_, t)) => format!("{t}\n"),
                None => format!("l{i}\n"),
            })
            .collect()
    }

    #[test]
    fn check_repo_path_rules() {
        for ok in ["a", "a/b.txt", "a..b", ".hidden", "d/./e", "t\tab \"q\".txt", "-x.txt"] {
            assert!(check_repo_path(ok).is_ok(), "{ok}");
        }
        for bad in ["/etc/hosts", "..", "../x", "a/../../x", "a/..", "a/../b"] {
            let e = check_repo_path(bad).unwrap_err();
            assert!(matches!(e, GitError::Failed { code: None, .. }), "{bad}");
            assert!(e.to_string().contains(bad), "{e}");
        }
    }

    #[test]
    fn outside_repo_rules_per_platform() {
        for bad in ["/etc/hosts", "..", "../x", "a/../b", "a/.."] {
            assert!(is_outside_repo(bad, false), "{bad}");
            assert!(is_outside_repo(bad, true), "{bad}");
        }
        for bad in ["C:\\Users\\x", "c:/Users/x", "C:x", "\\x", "\\\\srv\\share\\f", "\\\\?\\C:\\x", "..\\x", "a\\..\\b", "a\\.."] {
            assert!(is_outside_repo(bad, true), "{bad}");
        }
        // Not Windows: a backslash is just a file name character.
        for ok in ["C:\\Users\\x", "\\x", "a\\..\\b", "back\\slash.txt"] {
            assert!(!is_outside_repo(ok, false), "{ok}");
        }
        for ok in ["a", "a/b.txt", "a..b", ".hidden", "d/./e", "-x.txt", "a\\b.txt"] {
            assert!(!is_outside_repo(ok, true), "{ok}");
            assert!(!is_outside_repo(ok, false), "{ok}");
        }
    }

    #[test]
    fn discard_rejects_paths_outside_repo() {
        let r = TestRepo::new_in("repo");
        r.commit("base", &[("f", "1\n")]);
        let outside = r.path().parent().unwrap().join("x");
        std::fs::write(&outside, "keep\n").unwrap();
        for bad in ["../x", "/etc/hosts", &outside.to_string_lossy()] {
            let e = discard_files(&rn(), r.path(), &s(&[bad])).unwrap_err();
            assert_eq!(e.to_string(), format!("Path is outside the repository: {bad}"));
            assert!(discard_files(&rn(), r.path(), &s(&["f", bad])).is_err(), "{bad}");
            assert!(stage_files(&rn(), r.path(), &s(&[bad])).is_err());
            assert!(unstage_files(&rn(), r.path(), &s(&[bad])).is_err());
            assert!(apply_patch_action(&rn(), r.path(), PatchAction::Discard, bad, 0, None, "x").is_err());
            assert!(file_patch_bytes(&rn(), r.path(), bad, false).is_err());
            assert!(working_diff(&rn(), r.path(), bad, None, false, true, DiffOptions::default()).is_err());
            assert!(working_diff(&rn(), r.path(), "f", Some(bad), true, false, DiffOptions::default()).is_err());
        }
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep\n");
        // `/etc/hosts` only exists on unix.
        #[cfg(unix)]
        assert!(std::path::Path::new("/etc/hosts").exists());
    }

    #[test]
    fn empty_path_list_is_noop() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.write(&[("f", "2\n"), ("u.txt", "u\n")]);
        stage_files(&rn(), r.path(), &[]).unwrap();
        assert!(cached(&r).is_empty());
        discard_files(&rn(), r.path(), &[]).unwrap();
        assert_eq!(wt(&r, "f"), b"2\n");
        assert!(r.path().join("u.txt").exists());
        r.git(&["add", "f"]);
        unstage_files(&rn(), r.path(), &[]).unwrap();
        assert_eq!(cached(&r), s(&["f"]));
    }

    #[test]
    fn stage_and_unstage_files() {
        let r = TestRepo::new();
        r.commit(
            "base",
            &[("mod.txt", "1\n"), ("del.txt", "d\n"), ("a b.txt", "x\n"), ("-x.txt", "y\n")],
        );
        r.write(&[("mod.txt", "2\n"), ("new.txt", "n\n"), ("a b.txt", "x2\n"), ("-x.txt", "y2\n")]);
        std::fs::remove_file(r.path().join("del.txt")).unwrap();
        let paths = s(&["mod.txt", "del.txt", "new.txt", "a b.txt", "-x.txt"]);
        stage_files(&rn(), r.path(), &paths).unwrap();
        assert_eq!(cached(&r), sorted(paths.clone()));
        assert!(unstaged(&r).is_empty() && untracked(&r).is_empty());
        assert_eq!(index(&r, "mod.txt"), b"2\n");
        assert_eq!(index(&r, "-x.txt"), b"y2\n");

        unstage_files(&rn(), r.path(), &paths).unwrap();
        assert!(cached(&r).is_empty());
        assert_eq!(untracked(&r), s(&["new.txt"]));
        assert_eq!(unstaged(&r), sorted(s(&["mod.txt", "del.txt", "a b.txt", "-x.txt"])));
        assert_eq!(wt(&r, "mod.txt"), b"2\n");
    }

    #[test]
    fn stage_all_and_unstage_all() {
        let r = TestRepo::new();
        r.commit("base", &[("m", "1\n"), ("d", "d\n")]);
        r.write(&[("m", "2\n"), ("sub/u", "u\n")]);
        std::fs::remove_file(r.path().join("d")).unwrap();
        stage_all(&rn(), r.path()).unwrap();
        assert_eq!(cached(&r), s(&["d", "m", "sub/u"]));
        assert!(unstaged(&r).is_empty() && untracked(&r).is_empty());
        unstage_all(&rn(), r.path()).unwrap();
        assert!(cached(&r).is_empty());
        assert_eq!(untracked(&r), s(&["sub/u"]));
        assert_eq!(unstaged(&r), s(&["d", "m"]));
    }

    #[test]
    fn unstage_staged_rename_both_paths() {
        let r = TestRepo::new();
        r.commit("base", &[("a", "some\nlonger\ncontent\nhere\n")]);
        r.git(&["mv", "a", "b"]);
        assert_eq!(cached(&r), s(&["a", "b"]));
        unstage_files(&rn(), r.path(), &s(&["b", "a"])).unwrap();
        assert!(cached(&r).is_empty());
        assert_eq!(r.git(&["status", "--porcelain"]), " D a\n?? b\n");
        assert_eq!(index(&r, "a"), b"some\nlonger\ncontent\nhere\n");
    }

    #[test]
    fn unstage_on_unborn_branch() {
        let r = TestRepo::new();
        r.write(&[("a", "1\n"), ("b", "b\n")]);
        r.git(&["add", "a", "b"]);
        // Staged content differs from the file: plain `git rm --cached` would refuse.
        r.write(&[("a", "2\n")]);
        unstage_files(&rn(), r.path(), &s(&["a"])).unwrap();
        assert_eq!(names(&r, &["ls-files", "-z"]), s(&["b"]));
        assert_eq!(wt(&r, "a"), b"2\n");
        r.git(&["add", "a"]);
        unstage_all(&rn(), r.path()).unwrap();
        assert!(names(&r, &["ls-files", "-z"]).is_empty());
        // Nothing staged at all: still fine.
        unstage_all(&rn(), r.path()).unwrap();
        assert_eq!(untracked(&r), s(&["a", "b"]));
    }

    #[test]
    fn stage_hunk_stages_only_that_hunk() {
        let r = TestRepo::new();
        let base = thirty(&[]);
        r.commit("base", &[("f.txt", &base)]);
        let both = thirty(&[(2, "L2"), (28, "L28")]);
        r.write(&[("f.txt", &both)]);
        act(&r, PatchAction::Stage, "f.txt", 0, None).unwrap();
        assert_eq!(index(&r, "f.txt"), thirty(&[(2, "L2")]).as_bytes());
        assert_eq!(wt(&r, "f.txt"), both.as_bytes());
        // The remaining unstaged diff has one hunk: the second edit.
        act(&r, PatchAction::Stage, "f.txt", 0, None).unwrap();
        assert_eq!(index(&r, "f.txt"), both.as_bytes());
        // Unstage the second hunk of the staged diff.
        act(&r, PatchAction::Unstage, "f.txt", 1, None).unwrap();
        assert_eq!(index(&r, "f.txt"), thirty(&[(2, "L2")]).as_bytes());
    }

    #[test]
    fn stage_selected_lines() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "a\nb\nc\nd\n")]);
        r.write(&[("f", "a\nB\nC\nd\n")]);
        act(&r, PatchAction::Stage, "f", 0, Some(&[1, 3])).unwrap();
        assert_eq!(index(&r, "f"), b"a\nc\nB\nd\n");
        assert_eq!(wt(&r, "f"), b"a\nB\nC\nd\n");

        let r = TestRepo::new();
        r.commit("base", &[("f", "a\nb\nc\nd\n")]);
        r.write(&[("f", "a\nB\nC\nd\n")]);
        act(&r, PatchAction::Stage, "f", 0, Some(&[1, 2, 3])).unwrap();
        assert_eq!(index(&r, "f"), b"a\nB\nd\n");
    }

    #[test]
    fn unstage_selected_lines() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "a\nb\nc\nd\n")]);
        r.write(&[("f", "a\nB\nC\nd\n")]);
        r.git(&["add", "f"]);
        act(&r, PatchAction::Unstage, "f", 0, Some(&[1, 3])).unwrap();
        assert_eq!(index(&r, "f"), b"a\nb\nC\nd\n");
        assert_eq!(wt(&r, "f"), b"a\nB\nC\nd\n");
    }

    #[test]
    fn discard_selected_lines() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "a\nb\nc\nd\n")]);
        r.write(&[("f", "a\nb\nc\nd\ne\n")]);
        r.git(&["add", "f"]);
        r.write(&[("f", "a\nB\nC\nd\ne\n")]);
        act(&r, PatchAction::Discard, "f", 0, Some(&[1, 3])).unwrap();
        assert_eq!(wt(&r, "f"), b"a\nb\nC\nd\ne\n");
        assert_eq!(index(&r, "f"), b"a\nb\nc\nd\ne\n");
    }

    #[test]
    fn discard_hunk() {
        let r = TestRepo::new();
        r.commit("base", &[("f.txt", &thirty(&[]))]);
        r.write(&[("f.txt", &thirty(&[(2, "L2"), (28, "L28")]))]);
        act(&r, PatchAction::Discard, "f.txt", 1, None).unwrap();
        assert_eq!(wt(&r, "f.txt"), thirty(&[(2, "L2")]).as_bytes());
        assert_eq!(index(&r, "f.txt"), thirty(&[]).as_bytes());
    }

    #[cfg(unix)]
    fn index_mode(r: &TestRepo, path: &str) -> String {
        r.git(&["ls-files", "-s", "--", path]).split(' ').next().unwrap_or_default().to_string()
    }

    #[cfg(unix)]
    fn executable(r: &TestRepo, path: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(r.path().join(path)).unwrap().permissions().mode() & 0o111 != 0
    }

    #[cfg(unix)]
    fn chmod_x(r: &TestRepo, path: &str) {
        crate::testutil::make_executable(&r.path().join(path));
    }

    #[cfg(unix)] // Windows files have no exec bit to change
    #[test]
    fn hunk_stage_leaves_mode_change_unstaged() {
        let r = TestRepo::new();
        r.commit("base", &[("s.sh", &thirty(&[]))]);
        r.write(&[("s.sh", &thirty(&[(2, "L2"), (28, "L28")]))]);
        chmod_x(&r, "s.sh");
        assert!(String::from_utf8_lossy(&file_patch_bytes(&rn(), r.path(), "s.sh", false).unwrap())
            .contains("new mode 100755"));
        act(&r, PatchAction::Stage, "s.sh", 0, None).unwrap();
        assert_eq!(index(&r, "s.sh"), thirty(&[(2, "L2")]).as_bytes());
        assert_eq!(index_mode(&r, "s.sh"), "100644");
        act(&r, PatchAction::Stage, "s.sh", 0, Some(&[3, 4])).unwrap();
        assert_eq!(index(&r, "s.sh"), thirty(&[(2, "L2"), (28, "L28")]).as_bytes());
        assert_eq!(index_mode(&r, "s.sh"), "100644");
        assert!(executable(&r, "s.sh"));

        // Unstaging a hunk of a staged mode change leaves the staged mode alone.
        r.git(&["add", "s.sh"]);
        assert_eq!(index_mode(&r, "s.sh"), "100755");
        act(&r, PatchAction::Unstage, "s.sh", 1, None).unwrap();
        assert_eq!(index(&r, "s.sh"), thirty(&[(2, "L2")]).as_bytes());
        assert_eq!(index_mode(&r, "s.sh"), "100755");
        // Whole-file unstage still moves the mode.
        unstage_files(&rn(), r.path(), &s(&["s.sh"])).unwrap();
        assert_eq!(index_mode(&r, "s.sh"), "100644");
    }

    #[cfg(unix)] // Windows files have no exec bit to change
    #[test]
    fn discard_hunk_keeps_exec_bit() {
        let r = TestRepo::new();
        r.commit("base", &[("s.sh", &thirty(&[]))]);
        r.write(&[("s.sh", &thirty(&[(2, "L2"), (28, "L28")]))]);
        chmod_x(&r, "s.sh");
        act(&r, PatchAction::Discard, "s.sh", 1, None).unwrap();
        assert_eq!(wt(&r, "s.sh"), thirty(&[(2, "L2")]).as_bytes());
        assert!(executable(&r, "s.sh"));
        act(&r, PatchAction::Discard, "s.sh", 0, Some(&[1, 2])).unwrap();
        assert_eq!(wt(&r, "s.sh"), thirty(&[]).as_bytes());
        assert!(executable(&r, "s.sh"));
        assert_eq!(index_mode(&r, "s.sh"), "100644");
        // Whole-file discard still reverts the mode.
        discard_files(&rn(), r.path(), &s(&["s.sh"])).unwrap();
        assert!(!executable(&r, "s.sh"));
    }

    /// Regression pin: a CRLF file keeps its `\r\n` bytes through line staging, on any
    /// platform and whatever the machine's `core.autocrlf` is.
    #[test]
    fn lines_patch_keeps_crlf_bytes() {
        use crate::patch::{lines_patch, split_file_patch, Direction};
        let r = TestRepo::new(); // testutil sets core.autocrlf=false
        r.write_bytes("a.txt", b"one\r\ntwo\r\nthree\r\n");
        r.git(&["add", "a.txt"]);
        r.git(&["commit", "-q", "-m", "base"]);
        r.write_bytes("a.txt", b"one\r\nTWO\r\nthree\r\n");

        // The hunk is [" one", "-two", "+TWO", " three"]; select the change (lines 1 and 2).
        let fp = split_file_patch(&file_patch_bytes(&rn(), r.path(), "a.txt", false).unwrap()).unwrap();
        let patch = lines_patch(&fp, 0, &[1, 2], Direction::Forward).unwrap();
        let patch = String::from_utf8(patch).unwrap();
        assert!(patch.contains("-two\r\n+TWO\r\n"), "{patch:?}");

        act(&r, PatchAction::Stage, "a.txt", 0, Some(&[1, 2])).unwrap();
        assert_eq!(index(&r, "a.txt"), b"one\r\nTWO\r\nthree\r\n");
        assert_eq!(wt(&r, "a.txt"), b"one\r\nTWO\r\nthree\r\n");
    }

    #[test]
    fn stage_lines_with_hostile_config() {
        let r = TestRepo::new();
        r.commit("base", &[("f.txt", "a\n\nb\nc\n")]);
        for (k, v) in [
            ("diff.noprefix", "true"),
            ("diff.mnemonicPrefix", "true"),
            ("color.diff", "always"),
            ("color.ui", "always"),
            ("apply.whitespace", "error"),
            ("core.whitespace", "trailing-space,space-before-tab"),
            ("diff.suppressBlankEmpty", "true"),
            ("diff.external", "false"),
        ] {
            r.git(&["config", k, v]);
        }
        r.write(&[("f.txt", "a\n\nb\nadd1  \nadd2\t\nc\n")]);
        let raw = file_patch_bytes(&rn(), r.path(), "f.txt", false).unwrap();
        assert!(raw.windows(6).any(|w| w == b" a\n\n b"), "suppressBlankEmpty not exercised");
        act(&r, PatchAction::Stage, "f.txt", 0, Some(&[3])).unwrap();
        assert_eq!(index(&r, "f.txt"), b"a\n\nb\nadd1  \nc\n");
        act(&r, PatchAction::Stage, "f.txt", 0, None).unwrap();
        assert_eq!(index(&r, "f.txt"), b"a\n\nb\nadd1  \nadd2\t\nc\n");
        act(&r, PatchAction::Unstage, "f.txt", 0, Some(&[3])).unwrap();
        assert_eq!(index(&r, "f.txt"), b"a\n\nb\nadd2\t\nc\n");
    }

    #[test]
    fn stage_hunk_crlf_and_invalid_utf8() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "x\n")]);
        r.write_bytes("f", b"one\r\ntwo\r\n\xff three\r\nfour\r\n");
        r.git(&["add", "f"]);
        r.git(&["commit", "-qm", "crlf"]);
        let new: &[u8] = b"one\r\nTWO\xff\r\n\xff three\r\nfour\r\nfive\xfe\r\n";
        r.write_bytes("f", new);
        // Lines: ` one`, `-two`, `+TWO\xff`, ` \xff three`, ` four`, `+five\xfe`.
        act(&r, PatchAction::Stage, "f", 0, Some(&[5])).unwrap();
        assert_eq!(index(&r, "f"), b"one\r\ntwo\r\n\xff three\r\nfour\r\nfive\xfe\r\n");
        act(&r, PatchAction::Stage, "f", 0, None).unwrap();
        assert_eq!(index(&r, "f"), new);
        assert_eq!(wt(&r, "f"), new);
    }

    fn check_stage_hunk_in_path(p: &str) {
        let r = TestRepo::new();
        r.commit("base", &[(p, "1\n2\n")]);
        r.write(&[(p, "1\nTWO\n")]);
        act(&r, PatchAction::Stage, p, 0, None).unwrap();
        assert_eq!(index(&r, p), b"1\nTWO\n");
        act(&r, PatchAction::Unstage, p, 0, Some(&[1, 2])).unwrap();
        assert_eq!(index(&r, p), b"1\n2\n");
        act(&r, PatchAction::Discard, p, 0, None).unwrap();
        assert_eq!(wt(&r, p), b"1\n2\n");
    }

    // Tab and `"` are not valid in Windows file names.
    #[cfg(unix)]
    #[test]
    fn stage_hunk_in_quoted_path() {
        check_stage_hunk_in_path("t\tab \"q\".txt");
    }

    #[test]
    fn stage_hunk_in_path_with_non_ascii_and_symbols() {
        check_stage_hunk_in_path("Ức 'q' #$&.txt");
    }

    #[test]
    fn stale_hash_is_rejected() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n2\n")]);
        r.write(&[("f", "1\nTWO\n")]);
        let h = hash(&r, "f", false);
        r.write(&[("f", "1\nTHREE\n")]);
        for action in [PatchAction::Stage, PatchAction::Discard] {
            let e = apply_patch_action(&rn(), r.path(), action, "f", 0, None, &h).unwrap_err();
            assert!(matches!(e, GitError::Failed { code: None, .. }));
            assert_eq!(e.to_string(), STALE_DIFF);
        }
        assert_eq!(index(&r, "f"), b"1\n2\n");
        assert_eq!(wt(&r, "f"), b"1\nTHREE\n");
    }

    #[test]
    fn no_eol_hunk_lines_rejected_hunk_ok() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "a\nb")]);
        r.write(&[("f", "a\nB")]);
        let e = act(&r, PatchAction::Stage, "f", 0, Some(&[1])).unwrap_err();
        assert_eq!(e.to_string(), "This hunk changes the end of the file; stage the whole hunk");
        assert_eq!(index(&r, "f"), b"a\nb");
        act(&r, PatchAction::Stage, "f", 0, None).unwrap();
        assert_eq!(index(&r, "f"), b"a\nB");

        let r = TestRepo::new();
        r.commit("base", &[("g", "a\nb\n")]);
        r.write(&[("g", "a\nb\nc")]);
        assert!(act(&r, PatchAction::Discard, "g", 0, Some(&[2])).is_err());
        act(&r, PatchAction::Stage, "g", 0, None).unwrap();
        assert_eq!(index(&r, "g"), b"a\nb\nc");
        act(&r, PatchAction::Unstage, "g", 0, None).unwrap();
        assert_eq!(index(&r, "g"), b"a\nb\n");
        act(&r, PatchAction::Discard, "g", 0, None).unwrap();
        assert_eq!(wt(&r, "g"), b"a\nb\n");
    }

    #[test]
    fn discard_untracked_and_tracked_files() {
        let r = TestRepo::new();
        r.commit("base", &[("t.txt", "1\n"), ("gone.txt", "g\n")]);
        r.write(&[("t.txt", "2\n"), ("u.txt", "u\n"), ("d/u2.txt", "u2\n"), ("keep.txt", "k\n")]);
        std::fs::remove_file(r.path().join("gone.txt")).unwrap();
        discard_files(&rn(), r.path(), &s(&["t.txt", "u.txt", "d/u2.txt", "gone.txt"])).unwrap();
        assert_eq!(wt(&r, "t.txt"), b"1\n");
        assert_eq!(wt(&r, "gone.txt"), b"g\n");
        assert!(!r.path().join("u.txt").exists());
        assert!(!r.path().join("d/u2.txt").exists());
        assert_eq!(wt(&r, "keep.txt"), b"k\n");
    }

    #[test]
    fn discard_all_keeps_staged() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n"), ("g", "g\n"), (".gitignore", "*.log\n")]);
        r.write(&[("f", "2\n")]);
        r.git(&["add", "f"]);
        r.write(&[("f", "3\n"), ("g", "G\n"), ("u.txt", "u\n"), ("dir/v.txt", "v\n"), ("x.log", "log\n")]);
        discard_all(&rn(), r.path()).unwrap();
        assert_eq!(wt(&r, "f"), b"2\n");
        assert_eq!(index(&r, "f"), b"2\n");
        assert_eq!(wt(&r, "g"), b"g\n");
        assert!(!r.path().join("u.txt").exists());
        assert!(!r.path().join("dir").exists());
        assert_eq!(wt(&r, "x.log"), b"log\n");
        assert_eq!(cached(&r), s(&["f"]));
        assert!(unstaged(&r).is_empty());
    }

    #[test]
    fn discard_all_on_unborn_branch_with_only_untracked_files() {
        let r = TestRepo::new();
        r.write(&[("u.txt", "u\n"), ("dir/v.txt", "v\n")]);
        discard_all(&rn(), r.path()).unwrap();
        assert!(!r.path().join("u.txt").exists());
        assert!(!r.path().join("dir").exists());
    }

    #[test]
    fn commit_failure_includes_hook_stdout() {
        // git sends a pre-commit hook's stdout to its stderr, so the hook's reason is kept.
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let hooks = r.path().join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        r.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho 'lint: 3 problems'\necho 'pre-commit failed' >&2\nexit 1\n").unwrap();
        crate::testutil::make_executable(&hook);
        r.write(&[("f", "2\n")]);
        r.git(&["add", "f"]);
        let head = r.head();
        let (res, _) = commit_msg(&r, "two", false);
        let msg = res.unwrap_err().to_string();
        assert!(msg.contains("pre-commit failed"), "{msg:?}");
        assert!(msg.contains("lint: 3 problems"), "{msg:?}");
        assert_eq!(r.head(), head);
    }

    #[test]
    fn commit_failure_keeps_git_stdout_when_stderr_is_not_empty() {
        // The hook passes and prints (git routes that to stderr); git then refuses on stdout
        // ("no changes added to commit"). Both must reach the user.
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let hooks = r.path().join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        r.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho 'lint ok'\n").unwrap();
        crate::testutil::make_executable(&hook);
        r.write(&[("f", "2\n")]);
        let head = r.head();
        let (res, _) = commit_msg(&r, "nothing staged", false);
        let msg = res.unwrap_err().to_string();
        assert!(msg.contains("lint ok"), "{msg:?}");
        assert!(msg.contains("no changes added to commit"), "{msg:?}");
        assert_eq!(r.head(), head);
    }

    #[test]
    fn commit_comment_char_auto_matches_git() {
        // git decides what is empty; Gitlane adds no check of its own. With `-F` and `auto`,
        // git picks a comment char the message does not use, so `#123 fix` is kept.
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.git(&["config", "core.commentChar", "auto"]);
        for cleanup in [None, Some("strip")] {
            if let Some(c) = cleanup {
                r.git(&["config", "commit.cleanup", c]);
            }
            r.write(&[("f", &format!("{cleanup:?}\n"))]);
            r.git(&["add", "f"]);
            let (res, _) = commit_msg(&r, "#123 fix", false);
            res.unwrap();
            assert_eq!(r.git(&["log", "-1", "--format=%B"]), "#123 fix\n\n", "{cleanup:?}");
        }
        // A blank message is still git's own refusal, verbatim.
        r.write(&[("f", "blank\n")]);
        r.git(&["add", "f"]);
        let msg = commit_msg(&r, "  \n", false).0.unwrap_err().to_string();
        assert!(msg.contains("Aborting commit due to empty commit message."), "{msg:?}");
    }

    fn commit_msg(r: &TestRepo, msg: &str, amend: bool) -> (Result<(), GitError>, Vec<StreamLine>) {
        let mut lines = Vec::new();
        let res = commit(&rn(), r.path(), msg, amend, &CancelToken::new(), &mut |l| lines.push(l));
        (res, lines)
    }

    fn texts(lines: &[StreamLine]) -> Vec<&str> {
        lines
            .iter()
            .map(|l| match l {
                StreamLine::Stdout(s) | StreamLine::Stderr(s) => s.as_str(),
            })
            .collect()
    }

    #[test]
    fn commit_streams_hook_output() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        let hooks = r.path().join(".git/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        r.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
        let hook = hooks.join("pre-commit");
        let write_hook = |body: &str| {
            std::fs::write(&hook, body).unwrap();
            crate::testutil::make_executable(&hook);
        };
        write_hook("#!/bin/sh\necho 'lint ok'\n");
        r.write(&[("f", "2\n")]);
        r.git(&["add", "f"]);
        let (res, lines) = commit_msg(&r, "two", false);
        res.unwrap();
        assert!(texts(&lines).contains(&"lint ok"), "{lines:?}");
        assert_eq!(r.git(&["log", "-1", "--format=%s"]), "two\n");

        write_hook("#!/bin/sh\necho 'lint failed'\nexit 1\n");
        let head = r.head();
        r.write(&[("f", "3\n")]);
        r.git(&["add", "f"]);
        let (res, lines) = commit_msg(&r, "three", false);
        let e = res.unwrap_err();
        assert!(e.to_string().contains("lint failed"), "{e}");
        assert!(texts(&lines).contains(&"lint failed"));
        assert_eq!(r.head(), head);
    }

    #[test]
    fn first_commit_on_unborn_branch() {
        let r = TestRepo::new();
        r.write(&[("a", "1\n")]);
        stage_files(&rn(), r.path(), &s(&["a"])).unwrap();
        let (res, _) = commit_msg(&r, "first", false);
        res.unwrap();
        assert_eq!(r.git(&["log", "--format=%s"]), "first\n");
        assert_eq!(r.git(&["ls-tree", "--name-only", "HEAD"]), "a\n");
    }

    #[test]
    fn commit_with_nothing_staged_fails_verbatim() {
        let r = TestRepo::new();
        r.commit("base", &[("f", "1\n")]);
        r.write(&[("f", "2\n")]);
        let head = r.head();
        let (res, _) = commit_msg(&r, "nothing", false);
        let e = res.unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("no changes added to commit"), "{msg:?}");
        assert_eq!(r.head(), head);
    }

    /// Line actions on added and deleted files, checked against the index real git builds
    /// from the same choices (`git add -p` with a scripted edit where git allows editing,
    /// else `git apply --recount` of a hand-written reference patch).
    mod patch_added_deleted {
        use super::*;
        use std::io::Write as _;
        use std::process::{Command, Stdio};

        const ABCD: &str = "a\nb\nc\nd\n";

        /// Two repos in the same state: one for Gitlane, one for the reference.
        fn twins(setup: impl Fn(&TestRepo)) -> (TestRepo, TestRepo) {
            let (a, b) = (TestRepo::new(), TestRepo::new());
            setup(&a);
            setup(&b);
            (a, b)
        }

        fn git_with(r: &TestRepo, args: &[&str], envs: &[(&str, &str)], stdin: &[u8]) {
            let mut child = Command::new("git")
                .args(args)
                .envs(envs.iter().copied())
                .current_dir(r.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn git");
            child.stdin.take().unwrap().write_all(stdin).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        }

        /// `git add -p <path>`, answering `e` and replacing the edit buffer with `hunk`.
        #[cfg(unix)] // runs a shell script as the editor
        fn add_p_edit(r: &TestRepo, path: &str, hunk: &str) {
            let want = r.path().join(".git/want.hunk");
            std::fs::write(&want, hunk).unwrap();
            let editor = r.path().join(".git/edit.sh");
            std::fs::write(&editor, format!("#!/bin/sh\ncat '{}' > \"$1\"\n", want.display())).unwrap();
            crate::testutil::make_executable(&editor);
            git_with(r, &["add", "-p", "--", path], &[("GIT_EDITOR", &editor.to_string_lossy())], b"e\n");
        }

        /// `git apply <args> --recount -` of a reference patch.
        fn apply_ref(r: &TestRepo, args: &[&str], patch: &str) {
            let mut all = vec!["apply"];
            all.extend_from_slice(args);
            all.extend_from_slice(&["--recount", "-"]);
            git_with(r, &all, &[], patch.as_bytes());
        }

        fn stage_entry(r: &TestRepo, path: &str) -> String {
            r.git(&["ls-files", "-s", "--", path])
        }

        fn assert_same_index(ours: &TestRepo, theirs: &TestRepo, path: &str) {
            assert_eq!(stage_entry(ours, path), stage_entry(theirs, path));
            assert_eq!(ours.git(&["diff", "--cached", "--", path]), theirs.git(&["diff", "--cached", "--", path]));
        }

        fn new_file_ita(r: &TestRepo) {
            r.commit("base", &[("keep", "k\n")]);
            r.write(&[("n", ABCD)]);
            r.git(&["add", "-N", "n"]);
        }

        fn deleted_file(r: &TestRepo) {
            r.commit("base", &[("f", ABCD)]);
            std::fs::remove_file(r.path().join("f")).unwrap();
        }

        #[cfg(unix)] // compares against `git add -p` driven by a shell-script editor
        #[test]
        fn add_p_line_on_new_file_matches_git() {
            let (ours, theirs) = twins(new_file_ita);
            act(&ours, PatchAction::Stage, "n", 0, Some(&[0, 2])).unwrap();
            add_p_edit(&theirs, "n", "@@ -0,0 +1,2 @@\n+a\n+c\n");
            assert_eq!(index(&ours, "n"), b"a\nc\n");
            assert_same_index(&ours, &theirs, "n");
            assert_eq!(wt(&ours, "n"), ABCD.as_bytes());

            // An executable new file keeps its mode.
            let (ours, theirs) = twins(|r| {
                r.commit("base", &[("keep", "k\n")]);
                r.write(&[("n", ABCD)]);
                crate::testutil::make_executable(&r.path().join("n"));
                r.git(&["add", "-N", "n"]);
            });
            act(&ours, PatchAction::Stage, "n", 0, Some(&[1, 2])).unwrap();
            add_p_edit(&theirs, "n", "@@ -0,0 +1,2 @@\n+b\n+c\n");
            assert!(stage_entry(&ours, "n").starts_with("100755 "), "{}", stage_entry(&ours, "n"));
            assert_same_index(&ours, &theirs, "n");

            // Discard one line of an intent-to-add file: the reverse cut keeps the other
            // lines as context, so the header is rewritten as a modification.
            let (ours, theirs) = twins(new_file_ita);
            act(&ours, PatchAction::Discard, "n", 0, Some(&[1])).unwrap();
            apply_ref(&theirs, &["-R"], "diff --git a/n b/n\n--- a/n\n+++ b/n\n@@ -1,3 +1,4 @@\n a\n+b\n c\n d\n");
            assert_eq!(wt(&ours, "n"), b"a\nc\nd\n");
            assert_eq!(wt(&ours, "n"), wt(&theirs, "n"));
            assert_same_index(&ours, &theirs, "n");
        }

        #[cfg(unix)] // compares against `git add -p` driven by a shell-script editor
        #[test]
        fn line_on_untracked_file_matches_git() {
            let untracked_new = |r: &TestRepo| {
                r.commit("base", &[("keep", "k\n")]);
                r.write(&[("d/u", ABCD)]);
            };
            let (ours, theirs) = twins(untracked_new);
            // Lines 2 and 3 of the file (b, c).
            act(&ours, PatchAction::Stage, "d/u", 0, Some(&[1, 2])).unwrap();
            theirs.git(&["add", "-N", "d/u"]);
            add_p_edit(&theirs, "d/u", "@@ -0,0 +1,2 @@\n+b\n+c\n");
            assert_eq!(index(&ours, "d/u"), b"b\nc\n");
            assert_same_index(&ours, &theirs, "d/u");
            assert_eq!(index(&ours, "d/u"), index(&theirs, "d/u"));
            assert_eq!(wt(&ours, "d/u"), ABCD.as_bytes());

            // The whole hunk of an untracked file stages the whole file.
            let r = TestRepo::new();
            untracked_new(&r);
            act(&r, PatchAction::Stage, "d/u", 0, None).unwrap();
            assert_eq!(index(&r, "d/u"), ABCD.as_bytes());
            assert!(unstaged(&r).is_empty() && untracked(&r).is_empty());

            // Discarding lines of an untracked file removes them from the working copy only.
            let r = TestRepo::new();
            untracked_new(&r);
            act(&r, PatchAction::Discard, "d/u", 0, Some(&[3])).unwrap();
            assert_eq!(wt(&r, "d/u"), b"a\nb\nc\n");
            assert_eq!(untracked(&r), s(&["d/u"]));
        }

        #[test]
        fn stale_hash_on_untracked_file_is_refused() {
            let r = TestRepo::new();
            r.commit("base", &[("keep", "k\n")]);
            r.write(&[("u", ABCD)]);
            let shown = working_diff(&rn(), r.path(), "u", None, false, true, DiffOptions::default()).unwrap();
            let h = shown.hash.expect("an untracked file has a hash");
            r.write(&[("u", "a\nB\nc\nd\n")]);
            for (action, lines) in [(PatchAction::Stage, Some(&[1u32, 2][..])), (PatchAction::Stage, None), (PatchAction::Discard, None)] {
                let e = apply_patch_action(&rn(), r.path(), action, "u", 0, lines, &h).unwrap_err();
                assert_eq!(e.to_string(), STALE_DIFF);
            }
            assert!(stage_entry(&r, "u").is_empty(), "nothing staged");
            assert_eq!(wt(&r, "u"), b"a\nB\nc\nd\n");
        }

        #[test]
        fn unstage_line_on_added_file_matches_git() {
            let added = |r: &TestRepo| {
                r.commit("base", &[("keep", "k\n")]);
                r.write(&[("n", ABCD)]);
                r.git(&["add", "n"]);
            };
            let (ours, theirs) = twins(added);
            act(&ours, PatchAction::Unstage, "n", 0, Some(&[1])).unwrap();
            apply_ref(
                &theirs,
                &["--cached", "-R"],
                "diff --git a/n b/n\n--- a/n\n+++ b/n\n@@ -1,3 +1,4 @@\n a\n+b\n c\n d\n",
            );
            assert_eq!(index(&ours, "n"), b"a\nc\nd\n");
            assert_same_index(&ours, &theirs, "n");
        }

        #[test]
        fn line_on_deleted_file_matches_git() {
            // Stage the deletion of b and c only.
            let (ours, theirs) = twins(deleted_file);
            act(&ours, PatchAction::Stage, "f", 0, Some(&[1, 2])).unwrap();
            apply_ref(&theirs, &["--cached"], "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,4 +1,2 @@\n a\n-b\n-c\n d\n");
            assert_eq!(index(&ours, "f"), b"a\nd\n");
            assert_same_index(&ours, &theirs, "f");
            assert!(!ours.path().join("f").exists());

            // Unstage the deletion of b from a staged deletion: the index gets b back.
            let staged_deletion = |r: &TestRepo| {
                deleted_file(r);
                r.git(&["rm", "-q", "--cached", "f"]);
            };
            let (ours, theirs) = twins(staged_deletion);
            act(&ours, PatchAction::Unstage, "f", 0, Some(&[1])).unwrap();
            apply_ref(
                &theirs,
                &["--cached", "-R"],
                "diff --git a/f b/f\ndeleted file mode 100644\n--- a/f\n+++ /dev/null\n@@ -1 +0,0 @@\n-b\n",
            );
            assert_eq!(index(&ours, "f"), b"b\n");
            assert_same_index(&ours, &theirs, "f");

            // Discard the deletion of c: the working copy gets c back.
            let (ours, theirs) = twins(deleted_file);
            act(&ours, PatchAction::Discard, "f", 0, Some(&[2])).unwrap();
            apply_ref(
                &theirs,
                &["-R"],
                "diff --git a/f b/f\ndeleted file mode 100644\n--- a/f\n+++ /dev/null\n@@ -1 +0,0 @@\n-c\n",
            );
            assert_eq!(wt(&ours, "f"), b"c\n");
            assert_eq!(wt(&ours, "f"), wt(&theirs, "f"));
            assert_same_index(&ours, &theirs, "f");
        }

        #[test]
        fn hunk_on_new_file_unchanged() {
            let r = TestRepo::new();
            new_file_ita(&r);
            act(&r, PatchAction::Stage, "n", 0, None).unwrap();
            assert_eq!(index(&r, "n"), ABCD.as_bytes());
            act(&r, PatchAction::Unstage, "n", 0, None).unwrap();
            assert!(stage_entry(&r, "n").is_empty(), "unstaging the whole new file leaves it untracked");
            assert_eq!(untracked(&r), s(&["n"]));

            // Every line selected is the whole file: the deletion is staged.
            let r = TestRepo::new();
            deleted_file(&r);
            act(&r, PatchAction::Stage, "f", 0, Some(&[0, 1, 2, 3])).unwrap();
            assert!(stage_entry(&r, "f").is_empty());
            assert_eq!(cached(&r), s(&["f"]));
        }
    }
}
