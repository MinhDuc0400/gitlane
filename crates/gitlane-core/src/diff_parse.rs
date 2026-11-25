//! Parser for unified diffs as printed by `git diff` / `git diff-tree -p`.
//!
//! Independent of where the patch came from, so working-copy diffs and hunk
//! staging can reuse it.

use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    /// Without the `+`/`-`/` ` prefix and the trailing newline; lossy UTF-8.
    pub text: String,
    /// Followed by `\ No newline at end of file`.
    pub no_eol: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Hunk {
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFile {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Decode git's C-style quoting (`"a\tb"`, `"\303\244"`): `None` unless `raw` starts with `"`.
/// Decodes `\a \b \t \n \v \f \r \" \\` and 3-digit octal up to the closing quote.
pub fn unquote_c(raw: &[u8]) -> Option<Vec<u8>> {
    unquote_prefix(raw).map(|(bytes, _)| bytes)
}

/// Like `unquote_c`, also returning how many input bytes the quoted string used.
fn unquote_prefix(raw: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut it = raw.strip_prefix(b"\"")?.iter().copied().enumerate();
    let mut out = Vec::new();
    while let Some((i, b)) = it.next() {
        match b {
            b'"' => return Some((out, i + 2)),
            b'\\' => {
                let (_, e) = it.next()?;
                out.push(match e {
                    b'a' => 7,
                    b'b' => 8,
                    b't' => b'\t',
                    b'n' => b'\n',
                    b'v' => 11,
                    b'f' => 12,
                    b'r' => b'\r',
                    b'"' | b'\\' => e,
                    b'0'..=b'3' => {
                        let (_, d2) = it.next()?;
                        let (_, d3) = it.next()?;
                        if !matches!(d2, b'0'..=b'7') || !matches!(d3, b'0'..=b'7') {
                            return None;
                        }
                        ((e - b'0') << 6) | ((d2 - b'0') << 3) | (d3 - b'0')
                    }
                    _ => return None,
                });
            }
            _ => out.push(b),
        }
    }
    None
}

/// `/dev/null` becomes `None`; quoting is decoded, then a `a/` or `b/` prefix and git's
/// trailing tab are removed.
fn clean_path(raw: &[u8], prefix: &[u8]) -> Option<String> {
    let bytes = match unquote_c(raw) {
        Some(b) => b,
        None => raw.strip_suffix(b"\t").unwrap_or(raw).to_vec(),
    };
    if bytes == b"/dev/null" {
        return None;
    }
    Some(lossy(bytes.strip_prefix(prefix).unwrap_or(&bytes)))
}

/// Split `X<sep>Y` where X or Y (or both) is C-quoted; `None` when neither is.
fn split_quoted_pair<'a>(rest: &'a [u8], sep: &[u8]) -> Option<(&'a [u8], &'a [u8])> {
    if rest.starts_with(b"\"") {
        let (_, n) = unquote_prefix(rest)?;
        return Some((&rest[..n], rest[n..].strip_prefix(sep)?));
    }
    if !rest.ends_with(b"\"") {
        return None;
    }
    (0..rest.len().saturating_sub(sep.len())).find_map(|i| {
        let tail = rest[i..].strip_prefix(sep)?;
        let (_, n) = unquote_prefix(tail)?;
        (n == tail.len()).then(|| (&rest[..i], tail))
    })
}

/// `-12,3` / `+4` (counts default to 1).
fn range(tok: &[u8]) -> Option<(u32, u32)> {
    let s = std::str::from_utf8(tok).ok()?;
    let s = &s[1..];
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

fn parse_hunk_header(line: &[u8]) -> Option<Hunk> {
    let rest = line.strip_prefix(b"@@ ")?;
    let mut parts = rest.split(|&b| b == b' ');
    let (old_start, old_lines) = range(parts.next()?)?;
    let (new_start, new_lines) = range(parts.next()?)?;
    Some(Hunk {
        header: lossy(line),
        old_start,
        old_lines,
        new_start,
        new_lines,
        lines: Vec::new(),
    })
}

/// Both paths of `diff --git a/X b/X` when unambiguous (same path on both sides, or either
/// side quoted).
fn git_header_paths(rest: &[u8]) -> (Option<String>, Option<String>) {
    if let Some((a, b)) = split_quoted_pair(rest, b" ") {
        return (clean_path(a, b"a/"), clean_path(b, b"b/"));
    }
    if rest.len() % 2 == 1 {
        let k = rest.len() / 2;
        if rest[k] == b' ' {
            if let (Some(a), Some(b)) = (
                rest[..k].strip_prefix(b"a/"),
                rest[k + 1..].strip_prefix(b"b/"),
            ) {
                if a == b {
                    return (Some(lossy(a)), Some(lossy(b)));
                }
            }
        }
    }
    (None, None)
}

pub fn parse_patch(bytes: &[u8]) -> Vec<ParsedFile> {
    let mut files: Vec<ParsedFile> = Vec::new();
    // Remaining old / new lines of the current hunk.
    let (mut old_left, mut new_left) = (0u32, 0u32);
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let mut in_hunk = false;
    let mut is_new = false;
    let mut is_deleted = false;
    let mut rename_from: Option<String> = None;
    let mut rename_to: Option<String> = None;
    let mut saw_paths = false;

    let mut body = bytes;
    while !body.is_empty() {
        let (line, rest) = match body.iter().position(|&b| b == b'\n') {
            Some(i) => (&body[..i], &body[i + 1..]),
            None => (body, &body[body.len()..]),
        };
        body = rest;

        if in_hunk && (old_left > 0 || new_left > 0) {
            let file = files.last_mut().expect("hunk implies file");
            let hunk = file.hunks.last_mut().expect("in_hunk implies hunk");
            let (kind, text) = match line.first() {
                Some(b'+') => (LineKind::Add, &line[1..]),
                Some(b'-') => (LineKind::Del, &line[1..]),
                Some(b' ') => (LineKind::Context, &line[1..]),
                // A context line whose leading space was stripped (empty line).
                None => (LineKind::Context, line),
                Some(b'\\') => {
                    if let Some(last) = hunk.lines.last_mut() {
                        last.no_eol = true;
                    }
                    continue;
                }
                Some(_) => (LineKind::Context, line),
            };
            let (o, n) = match kind {
                LineKind::Context => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    (Some(old_no), Some(new_no))
                }
                LineKind::Add => {
                    new_left = new_left.saturating_sub(1);
                    (None, Some(new_no))
                }
                LineKind::Del => {
                    old_left = old_left.saturating_sub(1);
                    (Some(old_no), None)
                }
            };
            if o.is_some() {
                old_no += 1;
            }
            if n.is_some() {
                new_no += 1;
            }
            hunk.lines.push(DiffLine {
                kind,
                old_no: o,
                new_no: n,
                text: lossy(text),
                no_eol: false,
            });
            continue;
        }
        if line.first() == Some(&b'\\') {
            if let Some(last) = files
                .last_mut()
                .and_then(|f| f.hunks.last_mut())
                .and_then(|h| h.lines.last_mut())
            {
                last.no_eol = true;
            }
            continue;
        }
        in_hunk = false;

        if let Some(rest) = line.strip_prefix(b"diff --git ") {
            let (old_path, new_path) = git_header_paths(rest);
            files.push(ParsedFile {
                old_path,
                new_path,
                binary: false,
                hunks: Vec::new(),
            });
            is_new = false;
            is_deleted = false;
            rename_from = None;
            rename_to = None;
            saw_paths = false;
            continue;
        }
        if files.is_empty() {
            // Plain `diff -u` style patch without a `diff --git` header.
            if line.starts_with(b"--- ") {
                files.push(ParsedFile {
                    old_path: None,
                    new_path: None,
                    binary: false,
                    hunks: Vec::new(),
                });
            } else {
                continue;
            }
        }
        let file = files.last_mut().expect("non-empty");

        if line.starts_with(b"@@ ") {
            if let Some(h) = parse_hunk_header(line) {
                old_left = h.old_lines;
                new_left = h.new_lines;
                old_no = h.old_start;
                new_no = h.new_start;
                in_hunk = true;
                file.hunks.push(h);
            }
        } else if let Some(p) = line.strip_prefix(b"--- ") {
            file.old_path = clean_path(p, b"a/");
            saw_paths = true;
        } else if let Some(p) = line.strip_prefix(b"+++ ") {
            file.new_path = clean_path(p, b"b/");
            saw_paths = true;
        } else if line.starts_with(b"new file mode") {
            is_new = true;
            file.old_path = None;
        } else if line.starts_with(b"deleted file mode") {
            is_deleted = true;
            file.new_path = None;
        } else if let Some(p) = line.strip_prefix(b"rename from ") {
            rename_from = Some(lossy(&unquote_c(p).unwrap_or_else(|| p.to_vec())));
        } else if let Some(p) = line.strip_prefix(b"rename to ") {
            rename_to = Some(lossy(&unquote_c(p).unwrap_or_else(|| p.to_vec())));
        } else if let Some(rest) = line.strip_prefix(b"Binary files ") {
            file.binary = true;
            let rest = rest.strip_suffix(b" differ").unwrap_or(rest);
            let sep: Vec<usize> = rest
                .windows(5)
                .enumerate()
                .filter(|(_, w)| *w == b" and ")
                .map(|(i, _)| i)
                .collect();
            if !saw_paths {
                if let Some((a, b)) = split_quoted_pair(rest, b" and ") {
                    file.old_path = clean_path(a, b"a/");
                    file.new_path = clean_path(b, b"b/");
                } else if sep.len() == 1 {
                    let i = sep[0];
                    file.old_path = clean_path(&rest[..i], b"a/");
                    file.new_path = clean_path(&rest[i + 5..], b"b/");
                }
            }
            if is_new {
                file.old_path = None;
            }
            if is_deleted {
                file.new_path = None;
            }
        }
        if let (Some(f), Some(t)) = (&rename_from, &rename_to) {
            if !saw_paths {
                file.old_path = Some(f.clone());
                file.new_path = Some(t.clone());
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nums(h: &Hunk) -> Vec<(LineKind, Option<u32>, Option<u32>, &str)> {
        h.lines
            .iter()
            .map(|l| (l.kind, l.old_no, l.new_no, l.text.as_str()))
            .collect()
    }

    #[test]
    fn two_hunk_modify() {
        let p = b"diff --git a/f.txt b/f.txt\nindex 1..2 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -10,2 +10,3 @@ fn main()\n x\n+y\n z\n";
        let f = parse_patch(p);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].old_path.as_deref(), Some("f.txt"));
        assert_eq!(f[0].new_path.as_deref(), Some("f.txt"));
        assert_eq!(f[0].hunks.len(), 2);
        assert_eq!(
            nums(&f[0].hunks[0]),
            vec![
                (LineKind::Context, Some(1), Some(1), "a"),
                (LineKind::Del, Some(2), None, "b"),
                (LineKind::Add, None, Some(2), "B"),
                (LineKind::Context, Some(3), Some(3), "c"),
            ]
        );
        let h = &f[0].hunks[1];
        assert_eq!(
            (h.old_start, h.old_lines, h.new_start, h.new_lines),
            (10, 2, 10, 3)
        );
        assert_eq!(h.header, "@@ -10,2 +10,3 @@ fn main()");
        assert_eq!(
            nums(h),
            vec![
                (LineKind::Context, Some(10), Some(10), "x"),
                (LineKind::Add, None, Some(11), "y"),
                (LineKind::Context, Some(11), Some(12), "z"),
            ]
        );
    }

    #[test]
    fn omitted_counts_default_to_one() {
        let p = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@ fn x\n-a\n+b\n";
        let f = parse_patch(p);
        let h = &f[0].hunks[0];
        assert_eq!(
            (h.old_start, h.old_lines, h.new_start, h.new_lines),
            (1, 1, 1, 1)
        );
        assert_eq!(h.header, "@@ -1 +1 @@ fn x");
        assert_eq!(h.lines.len(), 2);
    }

    #[test]
    fn added_and_deleted_files() {
        let p = b"diff --git a/n.txt b/n.txt\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/n.txt\n@@ -0,0 +1,2 @@\n+a\n+b\ndiff --git a/d.txt b/d.txt\ndeleted file mode 100644\nindex 1..0\n--- a/d.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
        let f = parse_patch(p);
        assert_eq!(f.len(), 2);
        assert_eq!(
            (f[0].old_path.clone(), f[0].new_path.clone()),
            (None, Some("n.txt".into()))
        );
        assert_eq!(f[0].hunks[0].lines.len(), 2);
        assert_eq!(
            (f[1].old_path.clone(), f[1].new_path.clone()),
            (Some("d.txt".into()), None)
        );
        assert_eq!(f[1].hunks[0].lines[0].old_no, Some(1));
    }

    #[test]
    fn pure_rename() {
        let p = b"diff --git a/old name.txt b/new/name.txt\nsimilarity index 100%\nrename from old name.txt\nrename to new/name.txt\n";
        let f = parse_patch(p);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].old_path.as_deref(), Some("old name.txt"));
        assert_eq!(f[0].new_path.as_deref(), Some("new/name.txt"));
        assert!(f[0].hunks.is_empty());
    }

    #[test]
    fn binary_files_differ() {
        let p = b"diff --git a/x b/x\nindex 1..2 100644\nBinary files a/x and b/x differ\n";
        let f = parse_patch(p);
        assert!(f[0].binary);
        assert_eq!(f[0].new_path.as_deref(), Some("x"));
        assert!(f[0].hunks.is_empty());
    }

    #[test]
    fn no_newline_markers() {
        let p = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n";
        let f = parse_patch(p);
        let l = &f[0].hunks[0].lines;
        assert_eq!(l.len(), 2);
        assert!(l[0].no_eol && l[1].no_eol);
    }

    #[test]
    fn content_that_looks_like_headers_stays_content() {
        let p = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n--- a\n+++ b\n c\n";
        let f = parse_patch(p);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].hunks[0].lines.len(), 3);
        assert_eq!(f[0].hunks[0].lines[0].text, "-- a");
    }

    #[test]
    fn crlf_is_kept_and_invalid_utf8_is_lossy() {
        let p = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -0,0 +1,2 @@\n+a\r\n+\xff\n";
        let f = parse_patch(p);
        assert_eq!(f[0].hunks[0].lines[0].text, "a\r");
        assert_eq!(f[0].hunks[0].lines[1].text, "\u{FFFD}");
    }

    #[test]
    fn unquote_c_cases() {
        assert_eq!(unquote_c(b"\"a\\tb\""), Some(b"a\tb".to_vec()));
        assert_eq!(unquote_c(b"\"q\\\"d\""), Some(b"q\"d".to_vec()));
        assert_eq!(unquote_c(b"\"\\303\\244.txt\""), Some("ä.txt".as_bytes().to_vec()));
        assert_eq!(unquote_c(b"plain"), None);
    }

    #[test]
    fn quoted_header_paths() {
        let p = b"diff --git \"a/t\\tab.txt\" \"b/t\\tab.txt\"\nnew file mode 100644\n--- /dev/null\n+++ \"b/t\\tab.txt\"\n@@ -0,0 +1 @@\n+x\n";
        let f = parse_patch(p);
        assert_eq!(f[0].new_path.as_deref(), Some("t\tab.txt"));
        let p = b"diff --git \"a/t\\tab.txt\" \"b/t\\tab.txt\"\n--- \"a/t\\tab.txt\"\n+++ \"b/t\\tab.txt\"\n@@ -1 +1 @@\n-a\n+b\n";
        let f = parse_patch(p);
        assert_eq!(f[0].old_path.as_deref(), Some("t\tab.txt"));
        assert_eq!(f[0].new_path.as_deref(), Some("t\tab.txt"));
        let p = b"diff --git \"a/x\\ny\" b/plain\nsimilarity index 100%\nrename from \"x\\ny\"\nrename to plain\n";
        let f = parse_patch(p);
        assert_eq!(f[0].old_path.as_deref(), Some("x\ny"));
        assert_eq!(f[0].new_path.as_deref(), Some("plain"));
        let p = b"diff --git a/plain \"b/x\\ny\"\nBinary files a/plain and \"b/x\\ny\" differ\n";
        let f = parse_patch(p);
        assert!(f[0].binary);
        assert_eq!(f[0].old_path.as_deref(), Some("plain"));
        assert_eq!(f[0].new_path.as_deref(), Some("x\ny"));
    }
}
