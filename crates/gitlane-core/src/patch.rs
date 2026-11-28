//! Hunk and line patches cut from `git diff`'s raw bytes (never from the lossy parsed text).
//! The output is fed to `git apply --recount`, so counts in hunk headers are only advisory,
//! but they are recomputed anyway.

use crate::diff_parse::LineKind;

/// One hunk line without its prefix and without the trailing `\n`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawLine {
    pub kind: LineKind,
    pub bytes: Vec<u8>,
    /// Followed by `\ No newline at end of file`.
    pub no_eol: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawHunk {
    pub old_start: u32,
    pub new_start: u32,
    /// Everything after the closing `@@` of the header line (usually ` <function>` or empty).
    pub section: Vec<u8>,
    pub lines: Vec<RawLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePatch {
    /// Every line before the first `@@`, verbatim (with newlines).
    pub header: Vec<u8>,
    pub hunks: Vec<RawHunk>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Stage from the unstaged diff.
    Forward,
    /// Unstage from the staged diff, or discard from the unstaged diff (applied with `-R`).
    Reverse,
}

const NO_EOL_MARKER: &[u8] = b"\\ No newline at end of file\n";

fn err<T>(msg: &str) -> Result<T, String> {
    Err(msg.to_string())
}

/// `-12,3` / `+4` (a missing count means 1).
fn parse_range(tok: &[u8], sign: u8) -> Option<(u32, u32)> {
    let s = std::str::from_utf8(tok.strip_prefix(&[sign])?).ok()?;
    let (start, count) = match s.split_once(',') {
        Some((a, b)) => (a, b),
        None => (s, "1"),
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if !digits(start) || !digits(count) {
        return None;
    }
    Some((start.parse().ok()?, count.parse().ok()?))
}

/// `@@ -a[,b] +c[,d] @@<section>` → (old_start, old_count, new_start, new_count, section).
fn parse_hunk_header(line: &[u8]) -> Option<(u32, u32, u32, u32, &[u8])> {
    let rest = line.strip_prefix(b"@@ ")?;
    let sp = rest.iter().position(|&b| b == b' ')?;
    let (os, oc) = parse_range(&rest[..sp], b'-')?;
    let rest = &rest[sp + 1..];
    let sp = rest.iter().position(|&b| b == b' ')?;
    let (ns, nc) = parse_range(&rest[..sp], b'+')?;
    let section = rest[sp + 1..].strip_prefix(b"@@")?;
    Some((os, oc, ns, nc, section))
}

/// Split one file's `git diff` output into its header and hunks, keeping every byte.
/// Line kinds follow `diff_parse::parse_patch` exactly (a bare empty line is context, the
/// `\` marker is not a line); anything that does not fit git's format is an error.
pub fn split_file_patch(patch: &[u8]) -> Result<FilePatch, String> {
    let mut header = Vec::new();
    let mut hunks: Vec<RawHunk> = Vec::new();
    let (mut old_left, mut new_left) = (0u32, 0u32);
    let mut files = 0;
    let mut pos = 0;
    while pos < patch.len() {
        let end = patch[pos..].iter().position(|&b| b == b'\n').map_or(patch.len(), |i| pos + i + 1);
        let full = &patch[pos..end];
        let line = full.strip_suffix(b"\n").unwrap_or(full);
        pos = end;

        if line.first() == Some(&b'\\') {
            match hunks.last_mut().and_then(|h| h.lines.last_mut()) {
                Some(last) if !last.no_eol => last.no_eol = true,
                _ => return err("Unexpected \"\\ No newline\" line in the diff"),
            }
            continue;
        }
        if old_left > 0 || new_left > 0 {
            let (kind, bytes) = match line.first() {
                Some(b'+') => (LineKind::Add, &line[1..]),
                Some(b'-') => (LineKind::Del, &line[1..]),
                Some(b' ') => (LineKind::Context, &line[1..]),
                // A context line whose leading space was stripped (`diff.suppressBlankEmpty`).
                None => (LineKind::Context, line),
                Some(_) => return err("Unexpected line inside a hunk of the diff"),
            };
            let (o, n) = match kind {
                LineKind::Context => (1, 1),
                LineKind::Add => (0, 1),
                LineKind::Del => (1, 0),
            };
            if old_left < o || new_left < n {
                return err("A hunk of the diff is longer than its header says");
            }
            old_left -= o;
            new_left -= n;
            let h = hunks.last_mut().expect("counts imply a hunk");
            h.lines.push(RawLine { kind, bytes: bytes.to_vec(), no_eol: false });
            continue;
        }
        if line.starts_with(b"@@ ") {
            let (os, oc, ns, nc, section) =
                parse_hunk_header(line).ok_or_else(|| "Unreadable hunk header in the diff".to_string())?;
            if files != 1 {
                return err("Hunk before the file header in the diff");
            }
            hunks.push(RawHunk { old_start: os, new_start: ns, section: section.to_vec(), lines: Vec::new() });
            (old_left, new_left) = (oc, nc);
            continue;
        }
        if !hunks.is_empty() {
            return err("The diff has more than one file or unexpected lines after a hunk");
        }
        if line.starts_with(b"diff --git ") {
            files += 1;
            if files > 1 {
                return err("The diff has more than one file");
            }
        }
        header.extend_from_slice(full);
    }
    if old_left > 0 || new_left > 0 {
        return err("The diff ends in the middle of a hunk");
    }
    if files != 1 {
        return err("The diff has no file");
    }
    Ok(FilePatch { header, hunks })
}

pub fn touches_eof(h: &RawHunk) -> bool {
    h.lines.iter().any(|l| l.no_eol)
}

/// Git's hunk range: `start` when the count is 1, else `start,count`.
fn fmt_range(sign: char, start: u32, count: u32) -> String {
    if count == 1 {
        format!("{sign}{start}")
    } else {
        format!("{sign}{start},{count}")
    }
}

/// The hunk as git prints it, with counts computed from its lines.
fn hunk_bytes(h: &RawHunk) -> Vec<u8> {
    let old = h.lines.iter().filter(|l| l.kind != LineKind::Add).count() as u32;
    let new = h.lines.iter().filter(|l| l.kind != LineKind::Del).count() as u32;
    let mut out = format!("@@ {} {} @@", fmt_range('-', h.old_start, old), fmt_range('+', h.new_start, new))
        .into_bytes();
    out.extend_from_slice(&h.section);
    out.push(b'\n');
    for l in &h.lines {
        out.push(match l.kind {
            LineKind::Context => b' ',
            LineKind::Add => b'+',
            LineKind::Del => b'-',
        });
        out.extend_from_slice(&l.bytes);
        out.push(b'\n');
        if l.no_eol {
            out.extend_from_slice(NO_EOL_MARKER);
        }
    }
    out
}

fn get_hunk(fp: &FilePatch, hunk: usize) -> Result<&RawHunk, String> {
    fp.hunks.get(hunk).ok_or_else(|| format!("The diff has no hunk {hunk}"))
}

/// The file header for a hunk or lines patch: everything but `old mode` / `new mode`, so
/// one hunk never stages, unstages or discards a mode change (that moves only with the
/// whole file). Git prints the `index` line without a mode when the mode changes, which
/// `git apply` accepts on its own, keeping the file's current mode.
fn cut_header(fp: &FilePatch) -> Vec<u8> {
    fp.header
        .split_inclusive(|&b| b == b'\n')
        .filter(|l| !l.starts_with(b"old mode ") && !l.starts_with(b"new mode "))
        .flatten()
        .copied()
        .collect()
}

/// Header (without mode lines) plus one hunk, unchanged.
pub fn hunk_patch(fp: &FilePatch, hunk: usize) -> Result<Vec<u8>, String> {
    let h = get_hunk(fp, hunk)?;
    let mut out = cut_header(fp);
    out.extend(hunk_bytes(h));
    Ok(out)
}

/// Header (without mode lines) plus one hunk reduced to the `selected` lines (indices into `RawHunk.lines`).
/// Forward: unselected additions are dropped, unselected deletions become context.
/// Reverse (applied with `-R`): unselected deletions are dropped, unselected additions
/// become context.
pub fn lines_patch(fp: &FilePatch, hunk: usize, selected: &[u32], dir: Direction) -> Result<Vec<u8>, String> {
    let h = get_hunk(fp, hunk)?;
    if touches_eof(h) {
        return err("This hunk changes the end of the file; stage the whole hunk");
    }
    if let Some(bad) = selected.iter().find(|&&i| i as usize >= h.lines.len()) {
        return Err(format!("The hunk has no line {bad}"));
    }
    let is_sel = |i: usize| selected.contains(&(i as u32));
    if !(0..h.lines.len()).any(|i| is_sel(i) && h.lines[i].kind != LineKind::Context) {
        return err("No changed lines selected");
    }
    let (drop, to_context) = match dir {
        Direction::Forward => (LineKind::Add, LineKind::Del),
        Direction::Reverse => (LineKind::Del, LineKind::Add),
    };
    let mut lines = Vec::with_capacity(h.lines.len());
    for (i, l) in h.lines.iter().enumerate() {
        if l.kind == LineKind::Context || is_sel(i) {
            lines.push(l.clone());
        } else if l.kind == to_context {
            lines.push(RawLine { kind: LineKind::Context, ..l.clone() });
        } else {
            debug_assert_eq!(l.kind, drop);
        }
    }
    let mut cut = RawHunk { old_start: h.old_start, new_start: h.new_start, section: h.section.clone(), lines };
    let mut out = cut_header(fp);
    // A file created or deleted by the diff that keeps some unchosen lines exists on both
    // sides of the cut patch, so it is a modification (git refuses a creation that "depends
    // on old contents" and a deletion that "still has contents"). With no context left it
    // still creates or deletes the whole file, and the header stays.
    if cut.lines.iter().any(|l| l.kind == LineKind::Context) && creates_or_deletes(&out) {
        out = as_modification(&out)?;
        // `@@ -0,0` / `+0,0`: the empty side is no longer empty. `--recount` fixes only the
        // counts, so the start is made a real line number here.
        cut.old_start = cut.old_start.max(1);
        cut.new_start = cut.new_start.max(1);
    }
    out.extend(hunk_bytes(&cut));
    Ok(out)
}

const DEV_NULL_OLD: &[u8] = b"--- /dev/null";
const DEV_NULL_NEW: &[u8] = b"+++ /dev/null";

fn header_lines(header: &[u8]) -> impl Iterator<Item = &[u8]> {
    header.split_inclusive(|&b| b == b'\n')
}

fn creates_or_deletes(header: &[u8]) -> bool {
    header_lines(header).any(|l| {
        let l = l.strip_suffix(b"\n").unwrap_or(l);
        l == DEV_NULL_OLD || l == DEV_NULL_NEW
    })
}

/// `b/<path>` → `a/<path>` (or the reverse), quoted or not, as git writes `---` / `+++` names.
fn swap_prefix(name: &[u8], from: u8, to: u8) -> Option<Vec<u8>> {
    let (quote, rest) = match name.strip_prefix(b"\"") {
        Some(r) => (true, r),
        None => (false, name),
    };
    let rest = rest.strip_prefix(&[from, b'/'])?;
    let mut out = Vec::with_capacity(name.len());
    if quote {
        out.push(b'"');
    }
    out.extend_from_slice(&[to, b'/']);
    out.extend_from_slice(rest);
    Some(out)
}

/// The header of a creation or deletion rewritten as a modification of the same path, the
/// way `git add -p` hands a partly chosen addition or deletion to `git apply`: no
/// `new file mode` / `deleted file mode` line, and `/dev/null` replaced by the path.
fn as_modification(header: &[u8]) -> Result<Vec<u8>, String> {
    let name = |marker: &[u8]| {
        header_lines(header).find_map(|l| l.strip_prefix(marker)).map(|n| n.strip_suffix(b"\n").unwrap_or(n))
    };
    let unreadable = || "Unreadable file name in the diff header".to_string();
    let mut out = Vec::with_capacity(header.len());
    for l in header_lines(header) {
        let bare = l.strip_suffix(b"\n").unwrap_or(l);
        if l.starts_with(b"new file mode ") || l.starts_with(b"deleted file mode ") {
            continue;
        } else if bare == DEV_NULL_OLD {
            let new = name(b"+++ ").ok_or_else(unreadable)?;
            out.extend_from_slice(b"--- ");
            out.extend(swap_prefix(new, b'b', b'a').ok_or_else(unreadable)?);
            out.push(b'\n');
        } else if bare == DEV_NULL_NEW {
            let old = name(b"--- ").ok_or_else(unreadable)?;
            out.extend_from_slice(b"+++ ");
            out.extend(swap_prefix(old, b'a', b'b').ok_or_else(unreadable)?);
            out.push(b'\n');
        } else {
            out.extend_from_slice(l);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff_parse::parse_patch;

    const HDR: &[u8] = b"diff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n";

    fn with_header(body: &[u8]) -> Vec<u8> {
        [HDR, body].concat()
    }

    #[test]
    fn split_roundtrip() {
        let inputs: Vec<Vec<u8>> = vec![
            with_header(b"@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -10,2 +10,3 @@ fn main()\n x\n+y\n z\n"),
            with_header(b"@@ -1 +1 @@ fn x\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n"),
            with_header(b"@@ -1,2 +1,2 @@\n \n-\xff\r\n+ok\r\n"),
            b"diff --git a/n b/n\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/n\n@@ -0,0 +1,2 @@\n+a\n+b\n".to_vec(),
            b"diff --git \"a/t\\tab \\\"q\\\".txt\" \"b/t\\tab \\\"q\\\".txt\"\n--- \"a/t\\tab \\\"q\\\".txt\"\n+++ \"b/t\\tab \\\"q\\\".txt\"\n@@ -1 +1 @@\n-a\n+b\n".to_vec(),
        ];
        for input in inputs {
            let fp = split_file_patch(&input).unwrap();
            let mut out = fp.header.clone();
            for h in &fp.hunks {
                out.extend(hunk_bytes(h));
            }
            assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(&input));
            assert_eq!(out, input);
        }
        let fp = split_file_patch(&with_header(b"@@ -10,2 +10,3 @@ fn main()\n x\n+y\n z\n")).unwrap();
        assert_eq!(fp.header, HDR);
        assert_eq!((fp.hunks[0].old_start, fp.hunks[0].new_start), (10, 10));
        assert_eq!(fp.hunks[0].section, b" fn main()");
    }

    #[test]
    fn split_rejects_malformed_and_multi_file() {
        assert!(split_file_patch(b"").is_err());
        let two = [
            with_header(b"@@ -1 +1 @@\n-a\n+b\n"),
            with_header(b"@@ -1 +1 @@\n-a\n+b\n"),
        ]
        .concat();
        assert!(split_file_patch(&two).is_err());
        assert!(split_file_patch(&with_header(b"@@ -1,3 +1,3 @@\n a\n-b\n")).is_err(), "truncated");
        assert!(split_file_patch(&with_header(b"@@ -1 +1 @@\n-a\n+b\n+c\n")).is_err(), "too long");
        assert!(split_file_patch(&with_header(b"@@ -1,2 +1,2 @@\n a\n*b\n")).is_err(), "bad prefix");
    }

    #[test]
    fn line_indices_match_parser() {
        let input = with_header(
            b"@@ -1,5 +1,5 @@ sec\n a\n \n\n-b\n+B\n c\n@@ -20,2 +20,2 @@\n x\n-y\n\\ No newline at end of file\n+Y\n\\ No newline at end of file\n",
        );
        let fp = split_file_patch(&input).unwrap();
        let parsed = parse_patch(&input);
        assert_eq!(parsed.len(), 1);
        assert_eq!(fp.hunks.len(), parsed[0].hunks.len());
        for (raw, p) in fp.hunks.iter().zip(&parsed[0].hunks) {
            assert_eq!(raw.old_start, p.old_start);
            assert_eq!(raw.new_start, p.new_start);
            assert_eq!(raw.lines.len(), p.lines.len());
            for (r, l) in raw.lines.iter().zip(&p.lines) {
                assert_eq!(r.kind, l.kind);
                assert_eq!(r.no_eol, l.no_eol);
                assert_eq!(String::from_utf8_lossy(&r.bytes), l.text);
            }
        }
        // The empty context lines (` ` and a bare empty line) are lines; the marker is not.
        assert_eq!(fp.hunks[0].lines[1], RawLine { kind: LineKind::Context, bytes: vec![], no_eol: false });
        assert_eq!(fp.hunks[0].lines[2], RawLine { kind: LineKind::Context, bytes: vec![], no_eol: false });
        assert_eq!(fp.hunks[1].lines.len(), 3);
        assert!(fp.hunks[1].lines[1].no_eol && fp.hunks[1].lines[2].no_eol);
        assert!(!touches_eof(&fp.hunks[0]) && touches_eof(&fp.hunks[1]));
    }

    const SEL_HUNK: &[u8] = b"@@ -5,4 +5,4 @@ ctx\n a\n-b\n-c\n+B\n+C\n d\n";

    #[test]
    fn forward_line_selection() {
        let fp = split_file_patch(&with_header(SEL_HUNK)).unwrap();
        let out = lines_patch(&fp, 0, &[1, 3], Direction::Forward).unwrap();
        let want = with_header(b"@@ -5,4 +5,4 @@ ctx\n a\n-b\n c\n+B\n d\n");
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(&want));
        // Only additions selected.
        let out = lines_patch(&fp, 0, &[4], Direction::Forward).unwrap();
        let want = with_header(b"@@ -5,4 +5,5 @@ ctx\n a\n b\n c\n+C\n d\n");
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(&want));
    }

    #[test]
    fn reverse_line_selection() {
        let fp = split_file_patch(&with_header(SEL_HUNK)).unwrap();
        let out = lines_patch(&fp, 0, &[1, 3], Direction::Reverse).unwrap();
        let want = with_header(b"@@ -5,4 +5,4 @@ ctx\n a\n-b\n+B\n C\n d\n");
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(&want));
        let out = lines_patch(&fp, 0, &[2], Direction::Reverse).unwrap();
        let want = with_header(b"@@ -5,5 +5,4 @@ ctx\n a\n-c\n B\n C\n d\n");
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(&want));
    }

    #[test]
    fn hunk_patch_is_header_plus_hunk() {
        let input = with_header(b"@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -10 +10 @@ fn main()\n-x\n\\ No newline at end of file\n+y\n\\ No newline at end of file\n");
        let fp = split_file_patch(&input).unwrap();
        assert_eq!(hunk_patch(&fp, 0).unwrap(), with_header(b"@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n"));
        assert_eq!(
            hunk_patch(&fp, 1).unwrap(),
            with_header(b"@@ -10 +10 @@ fn main()\n-x\n\\ No newline at end of file\n+y\n\\ No newline at end of file\n")
        );
        assert!(hunk_patch(&fp, 2).is_err());
    }

    #[test]
    fn mode_lines_are_dropped_from_cut_patches() {
        let input = b"diff --git a/s.sh b/s.sh\nold mode 100644\nnew mode 100755\nindex 1111111..2222222\n--- a/s.sh\n+++ b/s.sh\n@@ -1,2 +1,2 @@\n a\n-b\n+B\n".to_vec();
        let fp = split_file_patch(&input).unwrap();
        let want_hdr: &[u8] = b"diff --git a/s.sh b/s.sh\nindex 1111111..2222222\n--- a/s.sh\n+++ b/s.sh\n";
        assert_eq!(hunk_patch(&fp, 0).unwrap(), [want_hdr, b"@@ -1,2 +1,2 @@\n a\n-b\n+B\n"].concat());
        assert_eq!(
            lines_patch(&fp, 0, &[1, 2], Direction::Forward).unwrap(),
            [want_hdr, b"@@ -1,2 +1,2 @@\n a\n-b\n+B\n"].concat()
        );
        // The split itself keeps every byte.
        assert!(fp.header.windows(9).any(|w| w == b"old mode "));
    }

    #[test]
    fn no_change_selected_is_error() {
        let fp = split_file_patch(&with_header(SEL_HUNK)).unwrap();
        for dir in [Direction::Forward, Direction::Reverse] {
            assert_eq!(lines_patch(&fp, 0, &[0, 5], dir), Err("No changed lines selected".to_string()));
            assert_eq!(lines_patch(&fp, 0, &[], dir), Err("No changed lines selected".to_string()));
            assert!(lines_patch(&fp, 0, &[1, 6], dir).is_err(), "out of range line");
            assert!(lines_patch(&fp, 1, &[1], dir).is_err(), "out of range hunk");
        }
    }

    #[test]
    fn eof_hunk_lines_rejected() {
        let fp = split_file_patch(&with_header(
            b"@@ -1,2 +1,3 @@\n a\n-b\n\\ No newline at end of file\n+b\n+c\n",
        ))
        .unwrap();
        assert!(touches_eof(&fp.hunks[0]));
        for dir in [Direction::Forward, Direction::Reverse] {
            assert_eq!(
                lines_patch(&fp, 0, &[3], dir),
                Err("This hunk changes the end of the file; stage the whole hunk".to_string())
            );
        }
        assert!(hunk_patch(&fp, 0).is_ok());
    }

    const NEW_HDR: &[u8] = b"diff --git a/n b/n\nnew file mode 100755\nindex 0000000..1111111\n--- /dev/null\n+++ b/n\n";
    const DEL_HDR: &[u8] = b"diff --git a/d b/d\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/d\n+++ /dev/null\n";

    #[test]
    fn new_file_lines_keep_the_new_file_header_forward() {
        let fp = split_file_patch(&[NEW_HDR, b"@@ -0,0 +1,4 @@\n+a\n+b\n+c\n+d\n"].concat()).unwrap();
        let out = lines_patch(&fp, 0, &[0, 2], Direction::Forward).unwrap();
        let want = [NEW_HDR, b"@@ -0,0 +1,2 @@\n+a\n+c\n"].concat();
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(&want));
    }

    #[test]
    fn new_file_lines_become_a_modification_in_reverse() {
        let fp = split_file_patch(&[NEW_HDR, b"@@ -0,0 +1,4 @@\n+a\n+b\n+c\n+d\n"].concat()).unwrap();
        let out = lines_patch(&fp, 0, &[1], Direction::Reverse).unwrap();
        let want = b"diff --git a/n b/n\nindex 0000000..1111111\n--- a/n\n+++ b/n\n@@ -1,3 +1,4 @@\n a\n+b\n c\n d\n";
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(want));
        // All lines: still the whole file.
        let out = lines_patch(&fp, 0, &[0, 1, 2, 3], Direction::Reverse).unwrap();
        assert_eq!(out, hunk_patch(&fp, 0).unwrap());
    }

    #[test]
    fn deleted_file_lines_become_a_modification_forward() {
        let fp = split_file_patch(&[DEL_HDR, b"@@ -1,4 +0,0 @@\n-a\n-b\n-c\n-d\n"].concat()).unwrap();
        let out = lines_patch(&fp, 0, &[1, 2], Direction::Forward).unwrap();
        let want = b"diff --git a/d b/d\nindex 1111111..0000000\n--- a/d\n+++ b/d\n@@ -1,4 +1,2 @@\n a\n-b\n-c\n d\n";
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(want));
        let out = lines_patch(&fp, 0, &[0, 1, 2, 3], Direction::Forward).unwrap();
        assert_eq!(out, hunk_patch(&fp, 0).unwrap());
        // Reverse keeps the deletion header: only the chosen lines come back.
        let out = lines_patch(&fp, 0, &[2], Direction::Reverse).unwrap();
        assert_eq!(out, [DEL_HDR, b"@@ -1 +0,0 @@\n-c\n"].concat());
    }

    #[test]
    fn rewritten_header_keeps_quoted_paths() {
        let hdr: &[u8] = b"diff --git \"a/t\\tq\" \"b/t\\tq\"\ndeleted file mode 100644\nindex 1111111..0000000\n--- \"a/t\\tq\"\n+++ /dev/null\n";
        let fp = split_file_patch(&[hdr, b"@@ -1,2 +0,0 @@\n-a\n-b\n"].concat()).unwrap();
        let out = lines_patch(&fp, 0, &[1], Direction::Forward).unwrap();
        let want = b"diff --git \"a/t\\tq\" \"b/t\\tq\"\nindex 1111111..0000000\n--- \"a/t\\tq\"\n+++ \"b/t\\tq\"\n@@ -1,2 +1 @@\n a\n-b\n";
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(want));

        let hdr: &[u8] = b"diff --git \"a/t\\tq\" \"b/t\\tq\"\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ \"b/t\\tq\"\n";
        let fp = split_file_patch(&[hdr, b"@@ -0,0 +1,2 @@\n+a\n+b\n"].concat()).unwrap();
        let out = lines_patch(&fp, 0, &[0], Direction::Reverse).unwrap();
        let want = b"diff --git \"a/t\\tq\" \"b/t\\tq\"\nindex 0000000..1111111\n--- \"a/t\\tq\"\n+++ \"b/t\\tq\"\n@@ -1 +1,2 @@\n+a\n b\n";
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(want));
    }
}
