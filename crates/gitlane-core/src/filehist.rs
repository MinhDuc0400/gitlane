//! Per-file history (`git log --follow`) and blame.

use crate::runner::{Access, GitError, GitRunner, RunOptions};
use crate::wip::{check_repo_path, plain_error};
use serde::Serialize;
use std::collections::HashMap;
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

// ---------------------------------------------------------------------------------------------
// Blame
// ---------------------------------------------------------------------------------------------

/// Largest file (bytes) that is blamed.
pub const BLAME_MAX_BYTES: usize = 5 * 1024 * 1024;
/// Largest file (lines) that is blamed.
pub const BLAME_MAX_LINES: usize = 50_000;

/// Consecutive final lines `start..start + count` (1-based) from one commit and consecutive
/// original lines.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BlameChunk {
    /// 40 zeros for lines that are not committed yet.
    pub sha: String,
    pub start: u32,
    pub count: u32,
    pub author: String,
    /// Author time, seconds since the epoch.
    pub time: i64,
    pub summary: String,
    /// The file's name in that commit.
    pub path: String,
    /// Git marks the commit as a boundary (the root of the walk, e.g. the first commit).
    pub boundary: bool,
    pub uncommitted: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Blame {
    pub chunks: Vec<BlameChunk>,
    /// The file's lines at the blamed state, lossily decoded, without the final `\n` (a `\r` stays).
    pub lines: Vec<String>,
    /// Over [`BLAME_MAX_BYTES`] or [`BLAME_MAX_LINES`]; `chunks` and `lines` are empty.
    pub too_large: bool,
    /// The content has a NUL byte; `chunks` and `lines` are empty.
    pub binary: bool,
}

impl Blame {
    fn empty(too_large: bool, binary: bool) -> Blame {
        Blame { chunks: Vec::new(), lines: Vec::new(), too_large, binary }
    }
}

/// Blames `path` in the working copy (`rev` None: staged and unstaged edits show as not
/// committed) or at the full commit id `rev`.
pub fn blame(runner: &GitRunner, root: &Path, path: &str, rev: Option<&str>) -> Result<Blame, GitError> {
    blame_capped(runner, root, path, rev, BLAME_MAX_BYTES, BLAME_MAX_LINES)
}

fn blame_capped(
    runner: &GitRunner,
    root: &Path,
    path: &str,
    rev: Option<&str>,
    max_bytes: usize,
    max_lines: usize,
) -> Result<Blame, GitError> {
    check_repo_path(path)?;
    if path.is_empty() {
        return Err(plain_error("Path is outside the repository: "));
    }
    let rev = match rev {
        Some(r) if is_full_sha(r) => Some(r.to_ascii_lowercase()),
        Some(r) => return Err(plain_error(format!("{r:?} is not a commit id"))),
        None => None,
    };
    let missing = || match &rev {
        Some(_) => plain_error(format!("{path} does not exist at that commit.")),
        None => plain_error(format!("{path} does not exist in the working copy.")),
    };
    // The content is read first (bounded by the byte cap) to refuse a huge, binary or very long
    // file before git emits a header block for every line.
    let content = match &rev {
        Some(rev) => {
            let Some((oid, size)) = blob_at(runner, root, rev, path)? else {
                return Err(missing());
            };
            if size > max_bytes {
                return Ok(Blame::empty(true, false));
            }
            runner.run(root, &["cat-file", "blob", &oid], Access::Read)?.stdout
        }
        None => {
            if !has_head(runner, root)? {
                return Err(plain_error("Nothing is committed yet, so there is nothing to blame."));
            }
            let file = root.join(path);
            // Not following links: git blames the link's own text (a tiny line), whatever it
            // points at, so a link to a huge file, a binary or a directory is still blamed.
            let meta = std::fs::symlink_metadata(&file).map_err(|_| missing())?;
            if meta.file_type().is_symlink() {
                Vec::new()
            } else if !meta.is_file() {
                return Err(missing());
            } else if meta.len() > max_bytes as u64 {
                return Ok(Blame::empty(true, false));
            } else {
                std::fs::read(&file).map_err(|_| missing())?
            }
        }
    };
    if content.len() > max_bytes {
        return Ok(Blame::empty(true, false));
    }
    if content.contains(&0) {
        return Ok(Blame::empty(false, true));
    }
    if count_lines(&content) > max_lines {
        return Ok(Blame::empty(true, false));
    }
    let mut args = vec!["--literal-pathspecs", "blame", "--porcelain"];
    if let Some(rev) = &rev {
        args.push(rev);
    }
    args.extend(["--", path]);
    let out = match runner.run(root, &args, Access::Read) {
        Ok(o) => o,
        // An untracked file exists on disk but git has nothing to blame.
        Err(GitError::Failed { stderr, .. }) if stderr.contains("no such path") => return Err(missing()),
        Err(e) => return Err(e),
    };
    let (chunks, lines) = parse_blame(&out.stdout);
    Ok(Blame { chunks, lines, too_large: false, binary: false })
}

/// The blob id and size of `path` at `rev`, or `None` when the path is absent or not a blob.
fn blob_at(runner: &GitRunner, root: &Path, rev: &str, path: &str) -> Result<Option<(String, usize)>, GitError> {
    let out = runner.run(root, &["--literal-pathspecs", "ls-tree", "-l", "-z", rev, "--", path], Access::Read)?;
    for rec in out.stdout.split(|&b| b == 0) {
        let Some(tab) = rec.iter().position(|&b| b == b'\t') else {
            continue;
        };
        if &rec[tab + 1..] != path.as_bytes() {
            continue;
        }
        let head = String::from_utf8_lossy(&rec[..tab]).into_owned();
        let mut f = head.split_whitespace();
        let (_mode, kind, oid, size) = (f.next(), f.next(), f.next(), f.next());
        if let (Some("blob"), Some(oid), Some(size)) = (kind, oid, size) {
            return Ok(Some((oid.to_string(), size.parse().unwrap_or(usize::MAX))));
        }
        return Ok(None);
    }
    Ok(None)
}

/// Lines in `bytes`; a last line without a terminator counts.
fn count_lines(bytes: &[u8]) -> usize {
    let n = bytes.iter().filter(|&&b| b == b'\n').count();
    n + usize::from(bytes.last().is_some_and(|&b| b != b'\n'))
}

/// Git C-quotes a `filename` value whose name has a tab, a quote, a backslash, a newline or
/// another control byte (`"t\tab \"q\".txt"`; escapes are `\n`-style or three-digit octal).
/// Returns the real name; a value that is not quoted, or is malformed, comes back as it is.
fn c_unquote(value: &[u8]) -> String {
    let raw = || String::from_utf8_lossy(value).into_owned();
    let Some(inner) = value.strip_prefix(b"\"").and_then(|v| v.strip_suffix(b"\"")) else {
        return raw();
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        let b = inner[i];
        i += 1;
        match b {
            b'\\' => {
                let Some(&e) = inner.get(i) else {
                    return raw();
                };
                i += 1;
                match e {
                    b'a' => out.push(7),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'v' => out.push(11),
                    b'"' | b'\\' => out.push(e),
                    b'0'..=b'3' => {
                        // Exactly three octal digits.
                        let digits = inner.get(i - 1..i + 2).filter(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)));
                        let Some(d) = digits else {
                            return raw();
                        };
                        out.push((d[0] - b'0') << 6 | (d[1] - b'0') << 3 | (d[2] - b'0'));
                        i += 2;
                    }
                    _ => return raw(),
                }
            }
            // A bare quote inside the quotes means this was not a single quoted name.
            b'"' => return raw(),
            _ => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the first appearance of a commit in `--porcelain` output tells.
struct CommitInfo {
    author: String,
    time: i64,
    summary: String,
    path: String,
    boundary: bool,
}

fn is_object_id(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parses `git blame --porcelain`: per line a header `<sha> <orig> <final> [<group size>]`, then
/// (only the first time the sha appears in the output) `author`, `author-time`, `summary`,
/// `boundary`, `filename`, ... lines, then the content as `\t<text>`. Lines of one group have no
/// metadata and no group size; the metadata is cached by sha. Consecutive lines of the same
/// commit with consecutive original lines become one chunk.
fn parse_blame(bytes: &[u8]) -> (Vec<BlameChunk>, Vec<String>) {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let mut commits: HashMap<String, CommitInfo> = HashMap::new();
    let mut chunks: Vec<BlameChunk> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    // The original line of the last row of the last chunk.
    let mut last_orig = 0u32;
    let mut it = bytes.split(|&b| b == b'\n');
    while let Some(head) = it.next() {
        let head = String::from_utf8_lossy(head);
        let mut f = head.split(' ');
        let (Some(sha), Some(orig), Some(fin)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let (Ok(orig), Ok(fin)) = (orig.parse::<u32>(), fin.parse::<u32>()) else {
            continue;
        };
        if !is_object_id(sha) {
            continue;
        }
        let mut info = CommitInfo { author: String::new(), time: 0, summary: String::new(), path: String::new(), boundary: false };
        let mut content = None;
        for l in it.by_ref() {
            if let Some(c) = l.strip_prefix(b"\t") {
                content = Some(c);
                break;
            }
            let (key, value) = match l.iter().position(|&b| b == b' ') {
                Some(i) => (&l[..i], &l[i + 1..]),
                None => (l, &l[l.len()..]),
            };
            match key {
                b"author" => info.author = text(value),
                b"author-time" => info.time = text(value).parse().unwrap_or(0),
                b"summary" => info.summary = text(value),
                b"filename" => info.path = c_unquote(value),
                b"boundary" => info.boundary = true,
                _ => {}
            }
        }
        let Some(content) = content else {
            break;
        };
        commits.entry(sha.to_string()).or_insert(info);
        lines.push(text(content));
        if let Some(c) = chunks.last_mut() {
            if c.sha == sha && orig == last_orig + 1 && fin == c.start + c.count {
                c.count += 1;
                last_orig = orig;
                continue;
            }
        }
        let info = &commits[sha];
        chunks.push(BlameChunk {
            sha: sha.to_string(),
            start: fin,
            count: 1,
            author: info.author.clone(),
            time: info.time,
            summary: info.summary.clone(),
            path: info.path.clone(),
            boundary: info.boundary,
            uncommitted: sha.bytes().all(|b| b == b'0'),
        });
        last_orig = orig;
    }
    (chunks, lines)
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

    // ----- blame -----

    fn bl(r: &TestRepo, path: &str, rev: Option<&str>) -> Blame {
        blame(&runner(), r.path(), path, rev).unwrap()
    }

    fn spans(b: &Blame) -> Vec<(u32, u32, &str)> {
        b.chunks.iter().map(|c| (c.start, c.count, c.summary.as_str())).collect()
    }

    const ZEROS: &str = "0000000000000000000000000000000000000000";

    #[test]
    fn blame_attributes_lines_to_their_commits() {
        let r = TestRepo::new();
        let one = r.commit_at("first commit", &[("f.txt", "a\nb\nc\n")], 1000);
        let two = r.commit_at("second", &[("f.txt", "a\nB\nc\nd\n")], 2000);
        let b = bl(&r, "f.txt", Some(&two));
        assert!(!b.too_large && !b.binary);
        assert_eq!(b.lines, ["a", "B", "c", "d"]);
        assert_eq!(spans(&b), [(1, 1, "first commit"), (2, 1, "second"), (3, 1, "first commit"), (4, 1, "second")]);
        let shas: Vec<&str> = b.chunks.iter().map(|c| c.sha.as_str()).collect();
        assert_eq!(shas, [one.as_str(), two.as_str(), one.as_str(), two.as_str()]);
        assert_eq!((b.chunks[0].author.as_str(), b.chunks[0].time, b.chunks[1].time), ("Test User", 1000, 2000));
        assert!(b.chunks.iter().all(|c| !c.uncommitted && c.path == "f.txt"));
        // The working copy, clean, blames the same.
        assert_eq!(bl(&r, "f.txt", None), b);
    }

    #[test]
    fn blame_groups_consecutive_lines_and_keeps_metadata_for_later_groups() {
        let r = TestRepo::new();
        r.commit_at("base", &[("g.txt", "a\nB\nc\nd\ne\nf\n")], 3000);
        r.commit_at("edit", &[("g.txt", "a\nB\nc\nZ\nZ2\nf\n")], 4000);
        let b = bl(&r, "g.txt", None);
        assert_eq!(spans(&b), [(1, 3, "base"), (4, 2, "edit"), (6, 1, "base")]);
        // The third chunk's commit showed its metadata only in the first group.
        assert_eq!(b.chunks[2].author, "Test User");
        assert_eq!(b.chunks[2].time, 3000);
        assert_eq!(b.chunks[2].path, "g.txt");
    }

    #[test]
    fn blame_marks_unstaged_and_staged_edits_as_uncommitted() {
        let r = TestRepo::new();
        r.commit_at("base", &[("f.txt", "a\nb\nc\n")], 1000);
        let head = r.head();
        // Unstaged edit.
        r.write(&[("f.txt", "a\nX\nc\n")]);
        let b = bl(&r, "f.txt", None);
        assert_eq!(b.lines, ["a", "X", "c"]);
        assert_eq!(spans(&b), [(1, 1, "base"), (2, 1, "Version of f.txt from f.txt"), (3, 1, "base")]);
        assert!(b.chunks[1].uncommitted && b.chunks[1].sha == ZEROS);
        assert_eq!(b.chunks[1].author, "Not Committed Yet");
        assert!(!b.chunks[0].uncommitted && !b.chunks[2].uncommitted);
        // The same edit staged: still not committed. Two adjacent edited lines form one chunk.
        r.write(&[("f.txt", "a\nX\nY\n")]);
        r.git(&["add", "f.txt"]);
        let staged = bl(&r, "f.txt", None);
        assert_eq!(staged.lines, ["a", "X", "Y"]);
        assert_eq!(staged.chunks.len(), 2);
        assert_eq!((staged.chunks[1].start, staged.chunks[1].count), (2, 2));
        assert!(staged.chunks[1].uncommitted && staged.chunks[1].sha == ZEROS);
        // A staged then edited-again file, and a file that was never committed.
        r.write(&[("new.txt", "n1\nn2\n")]);
        r.git(&["add", "new.txt"]);
        let n = bl(&r, "new.txt", None);
        assert_eq!(n.chunks.len(), 1);
        assert_eq!((n.chunks[0].start, n.chunks[0].count, n.chunks[0].uncommitted), (1, 2, true));
        // At HEAD nothing is uncommitted.
        let at = bl(&r, "f.txt", Some(&head));
        assert_eq!(at.lines, ["a", "b", "c"]);
        assert!(at.chunks.iter().all(|c| !c.uncommitted && c.sha != ZEROS));
    }

    #[test]
    fn blame_follows_a_rename_and_reports_the_old_name() {
        let r = TestRepo::new();
        let add = r.commit_at("add", &[("old.txt", "one\ntwo\nthree\nfour\n")], 1000);
        r.git(&["mv", "old.txt", "new.txt"]);
        r.git(&["commit", "-m", "rename"]);
        let edit = r.commit_at("edit", &[("new.txt", "one\ntwo\nthree\nFOUR\n")], 3000);
        let b = bl(&r, "new.txt", None);
        assert_eq!(spans(&b), [(1, 3, "add"), (4, 1, "edit")]);
        assert_eq!(b.chunks[0].sha, add);
        assert_eq!(b.chunks[0].path, "old.txt");
        assert_eq!(b.chunks[1].sha, edit);
        assert_eq!(b.chunks[1].path, "new.txt");
        // The commit that only renamed owns no line; the rename commit's own view blames the same.
        let rename_sha = r.git(&["rev-parse", "HEAD~1"]);
        let at_rename = bl(&r, "new.txt", Some(rename_sha.trim()));
        assert_eq!(spans(&at_rename), [(1, 4, "add")]);
        assert_eq!(at_rename.chunks[0].path, "old.txt");
    }

    #[test]
    fn blame_boundary_is_what_git_reports() {
        let r = TestRepo::new();
        let root = r.commit_at("root", &[("f.txt", "a\nb\n")], 1000);
        r.commit_at("next", &[("f.txt", "a\nb\nc\n")], 2000);
        let b = bl(&r, "f.txt", None);
        assert_eq!(spans(&b), [(1, 2, "root"), (3, 1, "next")]);
        assert_eq!(b.chunks[0].sha, root);
        assert!(b.chunks[0].boundary);
        assert!(!b.chunks[1].boundary);
        // Uncommitted lines are never boundary.
        r.write(&[("f.txt", "a\nb\nc\nd\n")]);
        let w = bl(&r, "f.txt", None);
        assert!(w.chunks[2].uncommitted && !w.chunks[2].boundary);
    }

    #[test]
    fn blame_of_an_empty_file_is_empty() {
        let r = TestRepo::new();
        let sha = r.commit("empty", &[("e.txt", "")]);
        for rev in [None, Some(sha.as_str())] {
            let b = bl(&r, "e.txt", rev);
            assert_eq!(b, Blame { chunks: vec![], lines: vec![], too_large: false, binary: false }, "{rev:?}");
        }
    }

    #[test]
    fn blame_last_line_without_a_newline() {
        let r = TestRepo::new();
        let sha = r.commit("nonl", &[("f.txt", "a\nb\nlast")]);
        for rev in [None, Some(sha.as_str())] {
            let b = bl(&r, "f.txt", rev);
            assert_eq!(b.lines, ["a", "b", "last"], "{rev:?}");
            assert_eq!(spans(&b), [(1, 3, "nonl")]);
        }
    }

    #[test]
    fn blame_keeps_the_carriage_return_of_crlf_lines() {
        let r = TestRepo::new();
        let sha = r.commit("crlf", &[("c.txt", "one\r\ntwo\r\nthree")]);
        let b = bl(&r, "c.txt", Some(&sha));
        assert_eq!(b.lines, ["one\r", "two\r", "three"]);
        assert_eq!(spans(&b), [(1, 3, "crlf")]);
    }

    #[test]
    fn blame_survives_invalid_utf8() {
        let r = TestRepo::new();
        r.write_bytes("b.txt", b"ok\n\xff\xfebad\nend\n");
        r.git(&["add", "b.txt"]);
        r.git(&["commit", "-m", "latin"]);
        for rev in [None, Some(r.head())] {
            let b = bl(&r, "b.txt", rev.as_deref());
            assert!(!b.binary && !b.too_large);
            assert_eq!(b.lines, ["ok", "\u{fffd}\u{fffd}bad", "end"]);
            assert_eq!(spans(&b), [(1, 3, "latin")]);
        }
    }

    #[test]
    fn blame_of_a_binary_file_is_flagged() {
        let r = TestRepo::new();
        r.write_bytes("bin.dat", b"a\0b\nc\n");
        r.git(&["add", "bin.dat"]);
        r.git(&["commit", "-m", "bin"]);
        for rev in [None, Some(r.head())] {
            let b = bl(&r, "bin.dat", rev.as_deref());
            assert_eq!(b, Blame { chunks: vec![], lines: vec![], too_large: false, binary: true }, "{rev:?}");
        }
    }

    #[test]
    fn blame_refuses_files_over_the_caps() {
        assert_eq!((BLAME_MAX_BYTES, BLAME_MAX_LINES), (5 * 1024 * 1024, 50_000));
        let r = TestRepo::new();
        let sha = r.commit("lines", &[("four.txt", "1\n2\n3\n4\n"), ("no-eol.txt", "1\n2\n3\n4")]);
        let run = runner();
        let too_large = Blame { chunks: vec![], lines: vec![], too_large: true, binary: false };
        for rev in [None, Some(sha.as_str())] {
            // 4 lines against a cap of 3 (a last line without a newline counts too).
            for f in ["four.txt", "no-eol.txt"] {
                assert_eq!(blame_capped(&run, r.path(), f, rev, 1000, 3).unwrap(), too_large, "{f} {rev:?}");
                let ok = blame_capped(&run, r.path(), f, rev, 1000, 4).unwrap();
                assert_eq!(ok.lines.len(), 4, "{f} {rev:?}");
            }
            // 8 bytes against a cap of 7 bytes; the exact size passes.
            assert_eq!(blame_capped(&run, r.path(), "four.txt", rev, 7, 100).unwrap(), too_large, "{rev:?}");
            assert!(blame_capped(&run, r.path(), "four.txt", rev, 8, 100).unwrap().lines.len() == 4);
        }
    }

    #[test]
    fn blame_reports_a_missing_path_in_plain_words() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("a.txt", "1\n"), ("d/x.txt", "x\n")]);
        let run = runner();
        let at = |p: &str, rev: Option<&str>| blame(&run, r.path(), p, rev).unwrap_err();
        for p in ["nope.txt", "d", "d/", "d/nope"] {
            let e = at(p, Some(&sha));
            assert!(matches!(e, GitError::Failed { code: None, .. }), "{p}");
            assert_eq!(e.to_string(), format!("{p} does not exist at that commit."));
            let e = at(p, None);
            assert!(matches!(e, GitError::Failed { code: None, .. }), "{p}");
            assert_eq!(e.to_string(), format!("{p} does not exist in the working copy."));
        }
        // On disk but untracked, and tracked but deleted from the working copy.
        r.write(&[("untracked.txt", "u\n")]);
        assert_eq!(at("untracked.txt", None).to_string(), "untracked.txt does not exist in the working copy.");
        assert_eq!(at("untracked.txt", Some(&sha)).to_string(), "untracked.txt does not exist at that commit.");
        std::fs::remove_file(r.path().join("a.txt")).unwrap();
        assert_eq!(at("a.txt", None).to_string(), "a.txt does not exist in the working copy.");
        assert_eq!(bl(&r, "a.txt", Some(&sha)).lines, ["1"]);
        // A commit that is not in the repository.
        assert!(blame(&run, r.path(), "a.txt", Some(&"a".repeat(40))).is_err());
    }

    #[test]
    fn blame_with_an_unborn_head_says_nothing_is_committed() {
        let r = TestRepo::new();
        r.write(&[("a.txt", "1\n")]);
        let e = blame(&runner(), r.path(), "a.txt", None).unwrap_err();
        assert_eq!(e.to_string(), "Nothing is committed yet, so there is nothing to blame.");
    }

    #[test]
    fn blame_special_names() {
        let r = TestRepo::new();
        let names = ["dir with space/ünï côdé.txt", "-lead.txt", "plain name.txt"];
        for n in names {
            r.commit(&format!("add {n}"), &[(n, "1\n2\n")]);
        }
        for n in names {
            for rev in [None, Some(r.head())] {
                let b = bl(&r, n, rev.as_deref());
                assert_eq!(spans(&b), [(1, 2, format!("add {n}").as_str())], "{n}");
                assert_eq!(b.chunks[0].path, n);
            }
        }
    }

    #[cfg(unix)] // creating symlinks needs a privilege on Windows
    #[test]
    fn blame_of_a_symlink_blames_the_link_not_its_target() {
        let r = TestRepo::new();
        r.commit("base", &[("big.txt", "0123456789\n0123456789\n"), ("d/x.txt", "x\n")]);
        std::os::unix::fs::symlink("big.txt", r.path().join("link")).unwrap();
        std::os::unix::fs::symlink("d", r.path().join("dlink")).unwrap();
        r.git(&["add", "-A"]);
        r.git(&["commit", "-m", "links"]);
        let run = runner();
        // 8 bytes against a cap of 22 bytes: the target is over it, the link text is not.
        for rev in [None, Some(r.head())] {
            let big = blame_capped(&run, r.path(), "big.txt", rev.as_deref(), 10, 100).unwrap();
            assert!(big.too_large, "the target itself is refused: {rev:?}");
            let link = blame_capped(&run, r.path(), "link", rev.as_deref(), 10, 100).unwrap();
            assert!(!link.too_large && !link.binary, "{rev:?}");
            assert_eq!(link.lines, ["big.txt"], "{rev:?}");
            assert_eq!(spans(&link), [(1, 1, "links")], "{rev:?}");
            // A link to a directory is a one-line file as far as git is concerned.
            let dir = blame_capped(&run, r.path(), "dlink", rev.as_deref(), 10, 100).unwrap();
            assert_eq!(dir.lines, ["d"], "{rev:?}");
        }
    }

    #[cfg(unix)] // a tab, a quote or a glob character is not a valid Windows file name
    #[test]
    fn blame_unix_only_names_are_exact_and_literal() {
        let r = TestRepo::new();
        let names = ["t\tab \"q\".txt", "star*.txt", "back\\slash.txt"];
        for n in names {
            r.commit(&format!("add {n}"), &[(n, "1\n")]);
        }
        r.commit("other", &[("starfish.txt", "x\n")]);
        for n in names {
            for rev in [None, Some(r.head())] {
                let b = bl(&r, n, rev.as_deref());
                assert_eq!(spans(&b), [(1, 1, format!("add {n}").as_str())], "{n}");
                assert_eq!(b.chunks[0].path, n, "{n}");
            }
        }
        // A glob matches nothing.
        assert!(blame(&runner(), r.path(), "star?.txt", None).is_err());
        assert!(blame(&runner(), r.path(), "star?.txt", Some(&r.head())).is_err());
    }

    #[test]
    fn blame_bad_path_or_rev_is_refused() {
        let r = TestRepo::new();
        let sha = r.commit("base", &[("a.txt", "1\n")]);
        let run = runner();
        for bad in ["", "/etc/hosts", "..", "../x", "a/../../x"] {
            for rev in [None, Some(sha.as_str())] {
                let e = blame(&run, r.path(), bad, rev).unwrap_err();
                assert!(matches!(e, GitError::Failed { code: None, .. }), "{bad:?}");
                assert!(e.to_string().contains("outside the repository"), "{bad:?}: {e}");
            }
        }
        for bad in ["HEAD", "main", "abc", "--all", "", &sha[..39], &format!("{sha}0"), &sha.to_uppercase()[..39]] {
            let e = blame(&run, r.path(), "a.txt", Some(bad)).unwrap_err();
            assert!(matches!(e, GitError::Failed { code: None, .. }), "{bad:?}");
            assert!(e.to_string().contains("not a commit id"), "{bad:?}: {e}");
        }
        assert!(blame(&run, r.path(), "a.txt", Some(&sha)).is_ok());
        assert!(blame(&run, r.path(), "a.txt", Some(&sha.to_uppercase())).is_ok());
    }

    #[test]
    fn parse_blame_handles_group_continuations_and_cached_metadata() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let meta = |name: &str, t: i64, sum: &str, extra: &str| {
            format!("author {name}\nauthor-mail <x@y>\nauthor-time {t}\nauthor-tz +0000\nsummary {sum}\n{extra}filename f.txt\n")
        };
        let raw = format!(
            "{a} 1 1 2\n{}\tone\n{a} 2 2\n\ttwo\n{b} 7 3 1\n{}\tthree\n{a} 3 4 1\n\tfour\n{a} 4 5\n\tfive\n",
            meta("A", 10, "first", "boundary\n"),
            meta("B", 20, "second", "previous 1234 f.txt\n"),
        );
        let (chunks, lines) = parse_blame(raw.as_bytes());
        assert_eq!(lines, ["one", "two", "three", "four", "five"]);
        let got: Vec<(&str, u32, u32, &str, i64, bool)> =
            chunks.iter().map(|c| (&c.sha[..1], c.start, c.count, c.author.as_str(), c.time, c.boundary)).collect();
        // Orig lines 3,4 after the "b" row do not continue the earlier "a" group: a new chunk.
        assert_eq!(got, [("a", 1, 2, "A", 10, true), ("b", 3, 1, "B", 20, false), ("a", 4, 2, "A", 10, true)]);
        assert_eq!(parse_blame(b""), (vec![], vec![]));
    }

    #[test]
    fn c_unquote_restores_quoted_names() {
        let u = |s: &str| c_unquote(s.as_bytes());
        assert_eq!(u("plain name.txt"), "plain name.txt");
        assert_eq!(u("dir/ünï.txt"), "dir/ünï.txt");
        assert_eq!(u(r#""a\tb""#), "a\tb");
        assert_eq!(u(r#""q\"x""#), "q\"x");
        assert_eq!(u(r#""back\\slash""#), "back\\slash");
        assert_eq!(u(r#""nl\nname""#), "nl\nname");
        assert_eq!(u(r#""d/\303\251.txt""#), "d/é.txt");
        assert_eq!(u(r#""\a\b\f\r\v""#), "\u{7}\u{8}\u{c}\r\u{b}");
        // Malformed input falls back to the raw text instead of panicking.
        for bad in [r#""unterminated"#, r#"""#, r#""trailing\""#, r#""bad\q""#, r#""\30""#, r#""\389""#, r#""in"ner""#, r#""\4""#] {
            assert_eq!(u(bad), bad, "{bad}");
        }
        assert_eq!(u(""), "");
        // Lossy for bytes that are not UTF-8.
        assert_eq!(u(r#""\377x""#), "\u{fffd}x");
    }
}
