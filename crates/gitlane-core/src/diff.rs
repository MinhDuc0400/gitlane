//! Commit details, changed-file lists and per-file diffs.
//!
//! Details come from `gix`; file lists and patches come from `git diff-tree`
//! so renames, whitespace handling and binary detection match terminal `git`.

use crate::index::error_text;
use crate::diff_parse::{parse_patch, Hunk};
use crate::runner::{Access, GitError, GitRunner};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub email: String,
    pub time: i64,
}

#[derive(Serialize, Debug)]
pub struct CommitDetails {
    pub sha: String,
    pub parents: Vec<String>,
    pub author: Person,
    pub committer: Person,
    pub message: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
}

#[derive(Serialize, Clone, Copy, Default)]
pub struct DiffOptions {
    pub ignore_whitespace: bool,
    pub force: bool,
}

#[derive(Serialize)]
pub struct TooLarge {
    pub lines: u32,
    pub bytes: u64,
}

#[derive(Serialize)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub binary: bool,
    pub too_large: Option<TooLarge>,
    pub hunks: Vec<Hunk>,
}

/// Additions + deletions above this collapse a file's diff.
pub const HUGE_DIFF_LINES: u32 = 5000;
/// Patch text above this many bytes collapses a file's diff.
pub const HUGE_DIFF_BYTES: u64 = 1 << 20;

fn valid_sha(sha: &str) -> bool {
    (4..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn bad(msg: String) -> GitError {
    GitError::Failed {
        code: None,
        stderr: msg,
        args: Vec::new(),
    }
}

pub(crate) fn check_sha(sha: &str) -> Result<(), String> {
    if valid_sha(sha) {
        Ok(())
    } else {
        Err(format!("Invalid commit id: {sha:?}"))
    }
}

fn person(sig: gix::actor::SignatureRef<'_>) -> Person {
    Person {
        name: String::from_utf8_lossy(sig.name).into_owned(),
        email: String::from_utf8_lossy(sig.email).into_owned(),
        time: sig.seconds(),
    }
}

/// Full or abbreviated (4+ hex) commit id to an object id; no ref names.
fn resolve(repo: &gix::Repository, sha: &str) -> Result<gix::ObjectId, String> {
    if sha.len() == 40 {
        return gix::ObjectId::from_hex(sha.as_bytes()).map_err(|e| e.to_string());
    }
    let prefix = gix::hash::Prefix::from_hex(sha).map_err(|e| e.to_string())?;
    match repo.objects.lookup_prefix(prefix, None) {
        Ok(Some(Ok(id))) => Ok(id),
        Ok(Some(Err(()))) => Err(format!("Commit id {sha} is ambiguous")),
        Ok(None) => Err(format!("Unknown commit {sha}")),
        Err(e) => Err(e.to_string()),
    }
}

pub fn commit_details(root: &Path, sha: &str) -> Result<CommitDetails, String> {
    check_sha(sha)?;
    let repo = gix::open(root).map_err(|e| error_text(&e))?;
    let id = resolve(&repo, sha)?;
    let commit = repo.find_commit(id).map_err(|e| error_text(&e))?;
    let author = commit.author().map_err(|e| error_text(&e))?;
    let committer = commit.committer().map_err(|e| error_text(&e))?;
    Ok(CommitDetails {
        sha: commit.id.to_string(),
        parents: commit.parent_ids().map(|p| p.to_string()).collect(),
        author: person(author),
        committer: person(committer),
        message: String::from_utf8_lossy(commit.message_raw_sloppy()).into_owned(),
    })
}

/// Arguments that select the tree comparison: `[--root] <parent> <sha>`.
fn range_args(root: &Path, sha: &str, parent: Option<u32>) -> Result<Vec<String>, GitError> {
    let details = commit_details(root, sha).map_err(bad)?;
    let full = details.sha;
    let short = &full[..7];
    match (parent, details.parents.as_slice()) {
        (None, []) => Ok(vec!["--root".into(), full]),
        (None, [first, ..]) => Ok(vec![first.clone(), full]),
        (Some(n), parents) => match n.checked_sub(1).and_then(|i| parents.get(i as usize)) {
            Some(p) => Ok(vec![p.clone(), full]),
            None => Err(bad(format!("Commit {short} has no parent {n}"))),
        },
    }
}

fn run_tree(
    runner: &GitRunner,
    root: &Path,
    format: &[&str],
    range: &[String],
    paths: &[&str],
) -> Result<Vec<u8>, GitError> {
    let mut args: Vec<&str> = vec![
        "--literal-pathspecs",
        "diff-tree",
        "-r",
        "-M",
        "--no-commit-id",
        "--no-ext-diff",
    ];
    args.extend_from_slice(format);
    args.extend(range.iter().map(String::as_str));
    if !paths.is_empty() {
        args.push("--");
        args.extend_from_slice(paths);
    }
    Ok(runner.run(root, &args, Access::Read)?.stdout)
}

/// `(additions, deletions, binary)` per entry, keyed by new path.
pub(crate) fn parse_numstat(out: &[u8]) -> HashMap<String, (u32, u32, bool)> {
    let mut map = HashMap::new();
    let mut it = out.split(|&b| b == 0);
    while let Some(rec) = it.next() {
        if rec.is_empty() {
            continue;
        }
        let rec = String::from_utf8_lossy(rec);
        let mut f = rec.splitn(3, '\t');
        let (Some(a), Some(d), Some(p)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let path = if p.is_empty() {
            // Rename or copy: the old and new paths follow as their own records.
            it.next(); // old path
            match it.next() {
                Some(n) => String::from_utf8_lossy(n).into_owned(),
                None => break,
            }
        } else {
            p.to_string()
        };
        let binary = a == "-" && d == "-";
        map.insert(
            path,
            (a.parse().unwrap_or(0), d.parse().unwrap_or(0), binary),
        );
    }
    map
}

pub fn commit_files(
    runner: &GitRunner,
    root: &Path,
    sha: &str,
    parent: Option<u32>,
) -> Result<Vec<FileChange>, GitError> {
    check_sha(sha).map_err(bad)?;
    let range = range_args(root, sha, parent)?;
    let raw = run_tree(runner, root, &["--raw", "-z"], &range, &[])?;
    let stats = parse_numstat(&run_tree(runner, root, &["--numstat", "-z"], &range, &[])?);

    let mut out = Vec::new();
    let mut it = raw.split(|&b| b == 0);
    while let Some(meta) = it.next() {
        let meta = String::from_utf8_lossy(meta);
        let Some(meta) = meta.strip_prefix(':') else {
            continue;
        };
        let code = meta.split(' ').nth(4).unwrap_or("");
        let status = match code.chars().next() {
            Some('A') => FileStatus::Added,
            Some('D') => FileStatus::Deleted,
            Some('R') => FileStatus::Renamed,
            Some('C') => FileStatus::Copied,
            Some('T') => FileStatus::TypeChanged,
            _ => FileStatus::Modified,
        };
        let first = it
            .next()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .unwrap_or_default();
        let (path, old_path) = if matches!(status, FileStatus::Renamed | FileStatus::Copied) {
            let new = it
                .next()
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .unwrap_or_default();
            (new, Some(first))
        } else {
            (first, None)
        };
        let (additions, deletions, binary) = stats.get(&path).copied().unwrap_or((0, 0, false));
        out.push(FileChange {
            path,
            old_path,
            status,
            additions,
            deletions,
            binary,
        });
    }
    Ok(out)
}

pub fn file_diff(
    runner: &GitRunner,
    root: &Path,
    sha: &str,
    parent: Option<u32>,
    path: &str,
    old_path: Option<&str>,
    opts: DiffOptions,
) -> Result<FileDiff, GitError> {
    check_sha(sha).map_err(bad)?;
    let range = range_args(root, sha, parent)?;
    let mut paths = vec![path];
    if let Some(o) = old_path.filter(|o| *o != path) {
        paths.push(o);
    }
    let ws: &[&str] = if opts.ignore_whitespace { &["-w"] } else { &[] };
    let (result, _) = build_file_diff(
        path,
        old_path,
        opts,
        || {
            let mut fmt = vec!["--numstat", "-z"];
            fmt.extend_from_slice(ws);
            run_tree(runner, root, &fmt, &range, &paths)
        },
        || {
            let mut fmt = vec!["-p", "-U3"];
            fmt.extend_from_slice(ws);
            run_tree(runner, root, &fmt, &range, &paths)
        },
    )?;
    Ok(result)
}

/// Shared by commit and working-copy diffs: numstat first (binary, line cap),
/// then the patch (byte cap), then parse. Also returns the raw patch bytes
/// when the diff was actually produced (not binary, not too large).
pub(crate) fn build_file_diff(
    path: &str,
    old_path: Option<&str>,
    opts: DiffOptions,
    numstat: impl FnOnce() -> Result<Vec<u8>, GitError>,
    patch: impl FnOnce() -> Result<Vec<u8>, GitError>,
) -> Result<(FileDiff, Option<Vec<u8>>), GitError> {
    let mut result = FileDiff {
        path: path.to_string(),
        old_path: old_path.map(str::to_string),
        binary: false,
        too_large: None,
        hunks: Vec::new(),
    };
    let stats = parse_numstat(&numstat()?);
    let (additions, deletions, binary) = stats.get(path).copied().unwrap_or((0, 0, false));
    if binary {
        result.binary = true;
        return Ok((result, None));
    }
    let lines = additions + deletions;
    if lines > HUGE_DIFF_LINES && !opts.force {
        result.too_large = Some(TooLarge { lines, bytes: 0 });
        return Ok((result, None));
    }
    let patch = patch()?;
    if patch.len() as u64 > HUGE_DIFF_BYTES && !opts.force {
        result.too_large = Some(TooLarge {
            lines,
            bytes: patch.len() as u64,
        });
        return Ok((result, None));
    }
    let mut parsed = parse_patch(&patch);
    // A deleted file has no new path; match it by its old one.
    if let Some(i) = parsed.iter().position(|f| match &f.new_path {
        Some(n) => n == path,
        None => f.old_path.as_deref() == Some(path),
    }) {
        let f = parsed.swap_remove(i);
        result.binary = f.binary;
        result.hunks = f.hunks;
        if f.old_path.is_some() {
            result.old_path = f.old_path.filter(|o| o != path).or(result.old_path);
        }
    }
    Ok((result, Some(patch)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff_parse::LineKind;
    use crate::git_bin::find_git;
    use crate::testutil::{process_env, TestRepo};

    fn runner() -> GitRunner {
        let env = process_env();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn files(r: &TestRepo, sha: &str, parent: Option<u32>) -> Vec<FileChange> {
        commit_files(&runner(), r.path(), sha, parent).unwrap()
    }

    fn diff(r: &TestRepo, sha: &str, path: &str, opts: DiffOptions) -> FileDiff {
        file_diff(&runner(), r.path(), sha, None, path, None, opts).unwrap()
    }

    #[test]
    fn details_of_commit() {
        let r = TestRepo::new();
        let first = r.commit_at("one", &[("a", "1\n")], 1000);
        let second = r.commit_at(
            "subject line\n\nbody text\nmore body",
            &[("a", "2\n")],
            2000,
        );
        let d = commit_details(r.path(), &second).unwrap();
        assert_eq!(d.sha, second);
        assert_eq!(d.parents, vec![first]);
        assert_eq!(
            d.author,
            Person {
                name: "Test User".into(),
                email: "test@example.com".into(),
                time: 2000
            }
        );
        assert_eq!(d.committer.time, 2000);
        assert_eq!(d.committer.name, "Test User");
        assert_eq!(d.message, "subject line\n\nbody text\nmore body\n");
    }

    #[test]
    fn files_modify_add_delete_rename() {
        let r = TestRepo::new();
        r.commit(
            "base",
            &[
                ("a.txt", "1\n2\n3\n"),
                ("c.txt", "x\ny\n"),
                ("d.txt", "same\ncontent\nhere\n"),
            ],
        );
        std::fs::write(r.path().join("a.txt"), "1\nTWO\n3\n4\n").unwrap();
        std::fs::write(r.path().join("b.txt"), "new\n").unwrap();
        std::fs::remove_file(r.path().join("c.txt")).unwrap();
        std::fs::create_dir(r.path().join("e")).unwrap();
        r.git(&["mv", "d.txt", "e/d2.txt"]);
        r.git(&["add", "-A"]);
        r.git(&["commit", "-m", "changes"]);
        let sha = r.git(&["rev-parse", "HEAD"]).trim().to_string();
        let mut f = files(&r, &sha, None);
        f.sort_by(|a, b| a.path.cmp(&b.path));
        let fc = |path: &str, old: Option<&str>, status, a, d| FileChange {
            path: path.into(),
            old_path: old.map(Into::into),
            status,
            additions: a,
            deletions: d,
            binary: false,
        };
        assert_eq!(
            f,
            vec![
                fc("a.txt", None, FileStatus::Modified, 2, 1),
                fc("b.txt", None, FileStatus::Added, 1, 0),
                fc("c.txt", None, FileStatus::Deleted, 0, 2),
                fc("e/d2.txt", Some("d.txt"), FileStatus::Renamed, 0, 0),
            ]
        );
    }

    #[test]
    fn merge_defaults_to_first_parent() {
        let r = TestRepo::new();
        r.commit_at("base", &[("base.txt", "b\n")], 100);
        r.branch("f");
        r.checkout("f");
        r.commit_at("f work", &[("f.txt", "f\n")], 200);
        r.checkout("main");
        r.commit_at("m work", &[("m.txt", "m\n")], 300);
        let merge = r.merge_at("f", "merge f", 400);
        let paths = |p| {
            files(&r, &merge, p)
                .into_iter()
                .map(|c| c.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(None), vec!["f.txt"]);
        assert_eq!(paths(Some(1)), vec!["f.txt"]);
        assert_eq!(paths(Some(2)), vec!["m.txt"]);
        let e = commit_files(&runner(), r.path(), &merge, Some(3)).unwrap_err();
        assert!(e.to_string().contains("has no parent 3"), "{e}");
        let e = commit_files(&runner(), r.path(), &merge, Some(0)).unwrap_err();
        assert!(e.to_string().contains("has no parent 0"), "{e}");
    }

    #[test]
    fn root_commit_lists_all_files() {
        let r = TestRepo::new();
        let sha = r.commit("root", &[("a", "1\n"), ("d/b", "2\n")]);
        let mut f = files(&r, &sha, None);
        f.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(f.len(), 2);
        assert!(f
            .iter()
            .all(|c| c.status == FileStatus::Added && c.additions == 1));
        assert_eq!(f[1].path, "d/b");
        let d = diff(&r, &sha, "a", DiffOptions::default());
        assert_eq!(d.hunks[0].lines[0].text, "1");
    }

    #[test]
    fn ignore_whitespace_hides_whitespace_only_change() {
        let r = TestRepo::new();
        r.commit("base", &[("a.txt", "fn x() {\nbody\n}\n")]);
        let sha = r.commit("indent", &[("a.txt", "fn x() {\n    body\n}\n")]);
        assert!(!diff(&r, &sha, "a.txt", DiffOptions::default())
            .hunks
            .is_empty());
        let d = diff(
            &r,
            &sha,
            "a.txt",
            DiffOptions {
                ignore_whitespace: true,
                force: false,
            },
        );
        assert!(d.hunks.is_empty());
        assert!(d.too_large.is_none());
    }

    #[test]
    fn big_change_is_too_large_unless_forced() {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        let content: String = (0..6000).map(|i| format!("line {i}\n")).collect();
        let sha = r.commit("big", &[("lock.txt", &content)]);
        let d = diff(&r, &sha, "lock.txt", DiffOptions::default());
        assert_eq!(d.too_large.as_ref().unwrap().lines, 6000);
        assert!(d.hunks.is_empty());
        let d = diff(
            &r,
            &sha,
            "lock.txt",
            DiffOptions {
                ignore_whitespace: false,
                force: true,
            },
        );
        assert!(d.too_large.is_none());
        let adds = d
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| l.kind == LineKind::Add)
            .count();
        assert_eq!(adds, 6000);
    }

    #[test]
    fn single_huge_line_hits_byte_cap() {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        let content = "x".repeat(2 << 20);
        let sha = r.commit("min", &[("app.min.js", &content)]);
        let d = diff(&r, &sha, "app.min.js", DiffOptions::default());
        let t = d.too_large.expect("too large");
        assert!(t.bytes > HUGE_DIFF_BYTES);
        assert_eq!(t.lines, 1);
        assert!(d.hunks.is_empty());
        let d = diff(
            &r,
            &sha,
            "app.min.js",
            DiffOptions {
                ignore_whitespace: false,
                force: true,
            },
        );
        assert!(d.too_large.is_none());
        assert_eq!(d.hunks.len(), 1);
    }

    #[test]
    fn binary_file_is_flagged() {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        std::fs::write(r.path().join("bin.dat"), b"ab\0cd").unwrap();
        r.git(&["add", "-A"]);
        r.git(&["commit", "-m", "bin"]);
        let sha = r.git(&["rev-parse", "HEAD"]).trim().to_string();
        let f = files(&r, &sha, None);
        assert_eq!(f.len(), 1);
        assert!(f[0].binary);
        assert_eq!((f[0].additions, f[0].deletions), (0, 0));
        let d = diff(&r, &sha, "bin.dat", DiffOptions::default());
        assert!(d.binary);
        assert!(d.hunks.is_empty());
        assert!(d.too_large.is_none());
    }

    fn check_diff_of_path(path: &str) {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        let sha = r.commit("add", &[(path, "hello\n")]);
        let f = files(&r, &sha, None);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].path, path);
        let d = diff(&r, &sha, path, DiffOptions::default());
        assert_eq!(d.path, path);
        assert_eq!(d.hunks[0].lines[0].text, "hello");
    }

    #[test]
    fn diff_of_path_with_spaces_unicode_and_symbols() {
        check_diff_of_path("dir with space/Ức 'q' #$&.txt");
    }

    // `"` is not a valid Windows file name character.
    #[cfg(unix)]
    #[test]
    fn diff_of_path_with_spaces_and_unicode() {
        check_diff_of_path("dir with space/Ức \"q\".txt");
    }

    #[test]
    fn renamed_file_diff_pairs_both_paths() {
        let r = TestRepo::new();
        r.commit("base", &[("old a.txt", "1\n2\n3\n4\n5\n")]);
        r.git(&["mv", "old a.txt", "new a.txt"]);
        std::fs::write(r.path().join("new a.txt"), "1\n2\nTHREE\n4\n5\n").unwrap();
        r.git(&["add", "-A"]);
        r.git(&["commit", "-m", "rename"]);
        let sha = r.git(&["rev-parse", "HEAD"]).trim().to_string();
        let f = files(&r, &sha, None);
        assert_eq!(f[0].status, FileStatus::Renamed);
        let d = file_diff(
            &runner(),
            r.path(),
            &sha,
            None,
            "new a.txt",
            Some("old a.txt"),
            DiffOptions::default(),
        )
        .unwrap();
        assert_eq!(d.old_path.as_deref(), Some("old a.txt"));
        assert_eq!(d.hunks.len(), 1);
    }

    #[test]
    fn crlf_and_invalid_utf8_lines() {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        std::fs::write(r.path().join("w.txt"), b"a\r\nb\xff\n").unwrap();
        r.git(&["add", "-A"]);
        r.git(&["commit", "-m", "win"]);
        let sha = r.git(&["rev-parse", "HEAD"]).trim().to_string();
        let d = diff(&r, &sha, "w.txt", DiffOptions::default());
        let lines = &d.hunks[0].lines;
        assert_eq!(lines[0].text, "a\r");
        assert_eq!(lines[1].text, "b\u{FFFD}");
    }

    fn check_file_diff_of_paths(names: &[&str]) {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        let sha = r.commit(
            "quoted",
            &names.iter().map(|n| (*n, "x\n")).collect::<Vec<_>>(),
        );
        let mut listed: Vec<String> = files(&r, &sha, None).into_iter().map(|f| f.path).collect();
        listed.sort();
        let mut want: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(listed, want);
        for n in names {
            let d = diff(&r, &sha, n, DiffOptions::default());
            assert_eq!(d.hunks.len(), 1, "{n:?}");
        }
    }

    // Tab, newline, backslash and `"` are all invalid in Windows file names.
    #[cfg(unix)]
    #[test]
    fn file_diff_of_paths_needing_quotes() {
        check_file_diff_of_paths(&["tab\there.txt", "new\nline.txt", "back\\slash.txt", "quo\"te.txt"]);
    }

    #[test]
    fn file_diff_of_paths_with_non_ascii_and_symbols() {
        check_file_diff_of_paths(&["Ức é.txt", "it's.txt", "a b#$&.txt"]);
    }

    #[test]
    fn bad_sha_is_rejected() {
        let r = TestRepo::new();
        r.commit("base", &[("z", "z\n")]);
        for bad in ["HEAD; rm", "", "abc", "xyz1234", &"a".repeat(41), "--help"] {
            assert!(commit_details(r.path(), bad).is_err(), "{bad}");
            assert!(
                commit_files(&runner(), r.path(), bad, None).is_err(),
                "{bad}"
            );
            assert!(
                file_diff(
                    &runner(),
                    r.path(),
                    bad,
                    None,
                    "z",
                    None,
                    DiffOptions::default()
                )
                .is_err(),
                "{bad}"
            );
        }
    }
}
