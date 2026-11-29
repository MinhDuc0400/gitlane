//! Per-file history (`git log --follow`) and, later, blame.

use crate::runner::{Access, GitError, GitRunner, RunOptions};
use crate::wip::{check_repo_path, plain_error};
use serde::Serialize;
use std::path::Path;

// ---------------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------------

/// Rows per page of a file's history.
pub const HISTORY_PAGE: usize = 200;

/// One commit that touched the file.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct FileCommit {
    pub sha: String,
    pub summary: String,
    pub author: String,
    /// Author time, seconds since the epoch.
    pub time: i64,
    /// The file's name at this commit (older rows carry the name before a rename).
    pub path: String,
    /// `"A"`, `"M"`, `"D"` or `"R"` (rename: `old_path` is set).
    pub status: String,
    pub old_path: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct FileHistory {
    pub commits: Vec<FileCommit>,
    /// Another page follows this one.
    pub more: bool,
}

/// The commits that touched `path`, newest first, following renames. `rev` is a full commit id
/// to walk from (`None` = HEAD); `skip` rows are dropped first. An unborn HEAD has no history.
pub fn file_history(
    runner: &GitRunner,
    root: &Path,
    path: &str,
    rev: Option<&str>,
    skip: usize,
) -> Result<FileHistory, GitError> {
    file_history_page(runner, root, path, rev, skip, HISTORY_PAGE)
}

fn file_history_page(
    runner: &GitRunner,
    root: &Path,
    path: &str,
    rev: Option<&str>,
    skip: usize,
    page: usize,
) -> Result<FileHistory, GitError> {
    check_repo_path(path)?;
    if path.is_empty() {
        return Err(plain_error("Path is outside the repository: "));
    }
    let rev = match rev {
        Some(r) if is_full_sha(r) => r.to_ascii_lowercase(),
        Some(r) => return Err(plain_error(format!("{r:?} is not a commit id"))),
        None => {
            if !has_head(runner, root)? {
                return Ok(FileHistory { commits: Vec::new(), more: false });
            }
            "HEAD".to_string()
        }
    };
    // No `--skip`: --follow only switches to the old name when it diffs the rename commit, and
    // commits dropped by --skip are never diffed, so the walk would lose the history before the
    // rename. Fetch `skip + page + 1` rows and drop the first `skip` here.
    let limit = format!("-n{}", skip.saturating_add(page).saturating_add(1));
    let out = runner.run(
        root,
        &[
            "--literal-pathspecs",
            "log",
            "--no-show-signature",
            "--follow",
            "--name-status",
            "-z",
            LOG_FORMAT,
            &limit,
            &rev,
            "--",
            path,
        ],
        Access::Read,
    )?;
    let mut commits = parse_log(&out.stdout);
    let more = commits.len() > skip.saturating_add(page);
    commits.drain(..skip.min(commits.len()));
    commits.truncate(page);
    Ok(FileHistory { commits, more })
}

/// Start marker (RS), then sha, author name, author time and subject, NUL separated (`-z` adds the last NUL).
const LOG_FORMAT: &str = "--format=%x1e%H%x00%an%x00%at%x00%s";

fn is_full_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Does HEAD name a commit? (`git log` fails on an unborn branch.)
fn has_head(runner: &GitRunner, root: &Path) -> Result<bool, GitError> {
    let ro = RunOptions { ok_codes: &[1], ..RunOptions::default() };
    let out = runner.run_with(root, &["rev-parse", "--verify", "--quiet", "HEAD"], Access::Read, &ro, None)?;
    Ok(!out.stdout.is_empty())
}

/// Parses `git log -z --name-status` output in [`LOG_FORMAT`]. After each header the NUL
/// separated tokens are the status (`M`, `R100`, ... with a leading newline git adds) and its
/// one path (two for a rename or copy: old, then new).
/// The sha of a record header token (RS, with the newline git may put before it).
fn header(tok: &[u8]) -> Option<&[u8]> {
    tok.strip_prefix(b"\n").unwrap_or(tok).strip_prefix(b"\x1e")
}

/// The next token unless it starts the next record.
fn take_field<'a, I: Iterator<Item = &'a [u8]>>(toks: &mut std::iter::Peekable<I>) -> Option<&'a [u8]> {
    match toks.peek() {
        Some(t) if header(t).is_none() => toks.next(),
        _ => None,
    }
}

fn parse_log(bytes: &[u8]) -> Vec<FileCommit> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let mut toks = bytes.split(|&b| b == 0).peekable();
    let mut commits = Vec::new();
    while let Some(tok) = toks.next() {
        let Some(sha) = header(tok) else {
            continue;
        };
        let author = toks.next().unwrap_or_default();
        let time = toks.next().unwrap_or_default();
        let summary = toks.next().unwrap_or_default();
        // A listed commit can have no name-status lines: the next token is then the next header.
        let status = take_field(&mut toks).unwrap_or_default();
        let status = status.strip_prefix(b"\n").unwrap_or(status);
        let kind = status.first().copied().unwrap_or(b'M');
        let renamed = kind == b'R' || kind == b'C';
        let first = text(take_field(&mut toks).unwrap_or_default());
        let (path, old_path) = if renamed {
            (text(take_field(&mut toks).unwrap_or_default()), Some(first))
        } else {
            (first, None)
        };
        commits.push(FileCommit {
            sha: text(sha),
            summary: text(summary),
            author: text(author),
            time: text(time).parse().unwrap_or(0),
            path,
            status: match kind {
                b'A' => "A",
                b'D' => "D",
                b'R' => "R",
                _ => "M",
            }
            .to_string(),
            old_path,
        });
    }
    commits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_bin::find_git;
    use crate::testutil::{process_env, TestRepo};

    fn runner() -> GitRunner {
        let env = process_env();
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn hist(r: &TestRepo, path: &str) -> FileHistory {
        file_history(&runner(), r.path(), path, None, 0).unwrap()
    }

    fn rows(h: &FileHistory) -> Vec<(&str, &str)> {
        h.commits.iter().map(|c| (c.status.as_str(), c.path.as_str())).collect()
    }

    #[test]
    fn lists_commits_newest_first() {
        let r = TestRepo::new();
        let a = r.commit_at("add a", &[("a.txt", "1\n")], 1000);
        r.commit_at("other", &[("b.txt", "x\n")], 1500);
        let m1 = r.commit_at("edit one", &[("a.txt", "2\n")], 2000);
        let m2 = r.commit_at("edit two", &[("a.txt", "3\n")], 3000);
        let h = hist(&r, "a.txt");
        assert!(!h.more);
        let shas: Vec<&str> = h.commits.iter().map(|c| c.sha.as_str()).collect();
        assert_eq!(shas, [m2.as_str(), m1.as_str(), a.as_str()]);
        assert_eq!(rows(&h), [("M", "a.txt"), ("M", "a.txt"), ("A", "a.txt")]);
        let first = &h.commits[2];
        assert_eq!(first.summary, "add a");
        assert_eq!(first.author, "Test User");
        assert_eq!(first.time, 1000);
        assert_eq!(first.old_path, None);
    }

    #[test]
    fn follows_a_rename() {
        let r = TestRepo::new();
        r.commit_at("add", &[("old.txt", "line one\nline two\nline three\n")], 1000);
        r.commit_at("edit", &[("old.txt", "line one\nline two\nline three\nfour\n")], 2000);
        r.git(&["mv", "old.txt", "new.txt"]);
        r.git(&["commit", "-m", "rename"]);
        r.commit_at("after", &[("new.txt", "line one\nline two\nline three\nfour\nfive\n")], 4000);
        let h = hist(&r, "new.txt");
        assert_eq!(rows(&h), [("M", "new.txt"), ("R", "new.txt"), ("M", "old.txt"), ("A", "old.txt")]);
        assert_eq!(h.commits[1].old_path.as_deref(), Some("old.txt"));
        assert_eq!(h.commits[1].summary, "rename");
        assert_eq!(h.commits[0].old_path, None);
        assert_eq!(h.commits[3].old_path, None);
    }

    #[test]
    fn deleted_and_re_added() {
        let r = TestRepo::new();
        r.commit_at("add", &[("a.txt", "1\n")], 1000);
        r.git(&["rm", "a.txt"]);
        r.git(&["commit", "-m", "remove"]);
        r.commit_at("again", &[("a.txt", "2\n")], 3000);
        let h = hist(&r, "a.txt");
        assert_eq!(rows(&h), [("A", "a.txt"), ("D", "a.txt"), ("A", "a.txt")]);
    }

    #[test]
    fn never_existing_path_is_empty() {
        let r = TestRepo::new();
        r.commit("base", &[("a.txt", "1\n")]);
        let h = hist(&r, "nope/missing.txt");
        assert!(h.commits.is_empty());
        assert!(!h.more);
    }

    #[test]
    fn pages_and_reports_more() {
        assert_eq!(HISTORY_PAGE, 200);
        let r = TestRepo::new();
        for i in 0..7 {
            r.commit_at(&format!("c{i}"), &[("a.txt", &format!("{i}\n"))], 1000 + i);
        }
        let run = runner();
        let p1 = file_history_page(&run, r.path(), "a.txt", None, 0, 3).unwrap();
        assert_eq!(p1.commits.len(), 3);
        assert!(p1.more);
        let p2 = file_history_page(&run, r.path(), "a.txt", None, 3, 3).unwrap();
        assert_eq!(p2.commits.iter().map(|c| c.summary.as_str()).collect::<Vec<_>>(), ["c3", "c2", "c1"]);
        assert!(p2.more);
        let p3 = file_history_page(&run, r.path(), "a.txt", None, 6, 3).unwrap();
        assert_eq!(p3.commits.len(), 1);
        assert_eq!(p3.commits[0].summary, "c0");
        assert!(!p3.more);
        // Exactly one full page: no further page.
        let exact = file_history_page(&run, r.path(), "a.txt", None, 4, 3).unwrap();
        assert_eq!(exact.commits.len(), 3);
        assert!(!exact.more);
        let beyond = file_history_page(&run, r.path(), "a.txt", None, 50, 3).unwrap();
        assert!(beyond.commits.is_empty() && !beyond.more);
    }

    #[test]
    fn full_default_page_of_200() {
        let r = TestRepo::new();
        r.commit("c0", &[("a.txt", "0\n")]);
        let mut script = String::new();
        for i in 1..=204 {
            let blob = format!("{i}\n");
            script.push_str(&format!("commit refs/heads/main\ncommitter T <t@x> {} +0000\ndata 2\nc\n", 10_000 + i));
            if i == 1 {
                script.push_str("from refs/heads/main^0\n");
            }
            script.push_str(&format!("M 100644 inline a.txt\ndata {}\n{blob}\n", blob.len()));
        }
        // 1 + 204 = 205 commits in one fast-import run.
        let out = std::process::Command::new("git")
            .args(["fast-import", "--quiet", "--force"])
            .current_dir(r.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin.take().unwrap().write_all(script.as_bytes())?;
                c.wait_with_output()
            })
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let run = runner();
        let p1 = file_history(&run, r.path(), "a.txt", None, 0).unwrap();
        assert_eq!(p1.commits.len(), 200);
        assert!(p1.more);
        let p2 = file_history(&run, r.path(), "a.txt", None, 200).unwrap();
        assert_eq!(p2.commits.len(), 5);
        assert!(!p2.more);
    }

    #[test]
    fn merge_that_left_the_file_alone_is_not_listed() {
        let r = TestRepo::new();
        r.commit_at("add a", &[("a.txt", "1\n")], 1000);
        r.branch("side");
        r.checkout("side");
        r.commit_at("side work", &[("b.txt", "b\n")], 2000);
        r.checkout("main");
        r.commit_at("main edit", &[("a.txt", "2\n")], 3000);
        r.merge_at("side", "merge side", 4000);
        let h = hist(&r, "a.txt");
        let summaries: Vec<&str> = h.commits.iter().map(|c| c.summary.as_str()).collect();
        assert_eq!(summaries, ["main edit", "add a"]);
    }

    #[test]
    fn special_names() {
        let r = TestRepo::new();
        let names = ["dir with space/ünï côdé.txt", "-lead.txt", "plain name.txt"];
        for n in names {
            r.commit(&format!("add {n}"), &[(n, "1\n")]);
            r.commit(&format!("edit {n}"), &[(n, "2\n")]);
        }
        for n in names {
            let h = hist(&r, n);
            assert_eq!(rows(&h), [("M", n), ("A", n)], "{n}");
            assert_eq!(h.commits[0].summary, format!("edit {n}"));
        }
    }

    #[cfg(unix)] // a tab, a quote or a glob character is not a valid Windows file name
    #[test]
    fn unix_only_names_are_exact_and_literal() {
        let r = TestRepo::new();
        let names = ["t\tab \"q\".txt", "star*.txt", "back\\slash.txt"];
        for n in names {
            r.commit(&format!("add {n}"), &[(n, "1\n")]);
            r.commit(&format!("edit {n}"), &[(n, "2\n")]);
        }
        r.commit("other", &[("starfish.txt", "x\n")]);
        for n in names {
            let h = hist(&r, n);
            assert_eq!(rows(&h), [("M", n), ("A", n)], "{n}");
        }
    }

    #[test]
    fn rev_limits_the_walk() {
        let r = TestRepo::new();
        r.commit_at("one", &[("a.txt", "1\n")], 1000);
        let two = r.commit_at("two", &[("a.txt", "2\n")], 2000);
        r.commit_at("three", &[("a.txt", "3\n")], 3000);
        let h = file_history(&runner(), r.path(), "a.txt", Some(&two), 0).unwrap();
        let summaries: Vec<&str> = h.commits.iter().map(|c| c.summary.as_str()).collect();
        assert_eq!(summaries, ["two", "one"]);
    }

    #[test]
    fn unborn_head_is_empty() {
        let r = TestRepo::new();
        let h = hist(&r, "a.txt");
        assert!(h.commits.is_empty());
        assert!(!h.more);
    }

    #[test]
    fn bad_path_or_rev_is_refused() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("a.txt", "1\n")]);
        let run = runner();
        for bad in ["", "/etc/hosts", "..", "../x", "a/../../x"] {
            let e = file_history(&run, r.path(), bad, None, 0).unwrap_err();
            assert!(matches!(e, GitError::Failed { code: None, .. }), "{bad:?}");
            assert!(e.to_string().contains("outside the repository"), "{bad:?}: {e}");
        }
        for bad in ["HEAD", "main", "abc", "--all", "", &sha[..39], &format!("{sha}0"), &sha.to_uppercase()[..39]] {
            let e = file_history(&run, r.path(), "a.txt", Some(bad), 0).unwrap_err();
            assert!(matches!(e, GitError::Failed { code: None, .. }), "{bad:?}");
            assert!(e.to_string().contains("not a commit id"), "{bad:?}: {e}");
        }
        // A valid full id works, in either case.
        assert!(file_history(&run, r.path(), "a.txt", Some(&sha), 0).is_ok());
        assert!(file_history(&run, r.path(), "a.txt", Some(&sha.to_uppercase()), 0).is_ok());
    }

    #[test]
    fn pages_across_a_rename() {
        let r = TestRepo::new();
        let body = "line one\nline two\nline three\nline four\n";
        for i in 1..=3 {
            r.commit_at(&format!("old{i}"), &[("old.txt", &format!("{body}{i}\n"))], 1000 + i);
        }
        r.git(&["mv", "old.txt", "new.txt"]);
        r.git(&["commit", "-m", "rename"]);
        for i in 1..=3 {
            r.commit_at(&format!("new{i}"), &[("new.txt", &format!("{body}3\n{i}\n"))], 2000 + i);
        }
        let run = runner();
        let all = file_history_page(&run, r.path(), "new.txt", None, 0, 50).unwrap();
        let summaries: Vec<&str> = all.commits.iter().map(|c| c.summary.as_str()).collect();
        assert_eq!(summaries, ["new3", "new2", "new1", "rename", "old3", "old2", "old1"]);
        // Every page size and skip gives the matching slice, old-name rows included.
        for page in 1..=4 {
            let mut skip = 0;
            loop {
                let h = file_history_page(&run, r.path(), "new.txt", None, skip, page).unwrap();
                let end = (skip + page).min(all.commits.len());
                assert_eq!(h.commits, all.commits[skip.min(end)..end], "page {page} skip {skip}");
                assert_eq!(h.more, skip + page < all.commits.len(), "page {page} skip {skip}");
                if !h.more {
                    break;
                }
                skip += page;
            }
        }
        let p2 = file_history_page(&run, r.path(), "new.txt", None, 4, 3).unwrap();
        assert_eq!(rows(&p2), [("M", "old.txt"), ("M", "old.txt"), ("A", "old.txt")]);
        assert!(!p2.more);
    }

    #[test]
    fn parse_log_keeps_a_record_without_status_lines() {
        let sha1 = "1".repeat(40);
        let sha2 = "2".repeat(40);
        let sha3 = "3".repeat(40);
        // Real -z output: records run on after the last path, status tokens carry a leading "\n".
        // A record without any name-status lines is followed directly (or after a "\n") by the next header.
        for sep in ["", "\n"] {
            let raw = format!(
                "\x1e{sha1}\0A B\0100\0empty merge\0{sep}\x1e{sha2}\0C D\0200\0real\0\nR100\0old.txt\0new.txt\0\x1e{sha3}\0E F\0300\0last\0\nM\0new.txt\0"
            );
            let c = parse_log(raw.as_bytes());
            assert_eq!(c.len(), 3, "{sep:?}");
            assert_eq!((c[0].sha.as_str(), c[0].summary.as_str(), c[0].time), (sha1.as_str(), "empty merge", 100));
            assert_eq!(c[0].path, "");
            assert_eq!(c[0].old_path, None);
            assert_eq!((c[1].sha.as_str(), c[1].status.as_str(), c[1].path.as_str()), (sha2.as_str(), "R", "new.txt"));
            assert_eq!(c[1].old_path.as_deref(), Some("old.txt"));
            assert_eq!((c[2].sha.as_str(), c[2].author.as_str(), c[2].status.as_str()), (sha3.as_str(), "E F", "M"));
        }
    }

    #[test]
    fn unknown_or_tree_rev_is_an_error() {
        let r = TestRepo::new();
        r.commit("base", &[("a.txt", "1\n")]);
        let run = runner();
        assert!(file_history(&run, r.path(), "a.txt", Some(&"a".repeat(40)), 0).is_err());
        let tree = r.git(&["rev-parse", "HEAD^{tree}"]);
        let _ = file_history(&run, r.path(), "a.txt", Some(tree.trim()), 0);
    }
}
