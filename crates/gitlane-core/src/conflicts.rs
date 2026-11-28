//! Conflicted files during a merge, rebase, cherry-pick or revert, read from index stages.

use crate::runner::{Access, GitError, GitRunner};
use crate::wip::plain_error;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Ours,
    Theirs,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    BothModified,
    BothAdded,
    BothDeleted,
    ModifiedByUsDeletedByThem,
    DeletedByUsModifiedByThem,
    AddedByUs,
    AddedByThem,
    Submodule,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ConflictFile {
    pub path: String,
    pub kind: ConflictKind,
    /// True only for a both-modified conflict of regular files (not a symlink or submodule)
    /// whose ours and theirs blobs are NUL-free UTF-8.
    pub text: bool,
    /// True when any stage is a gitlink (mode 160000).
    pub submodule: bool,
}

pub const REMAINING_MARKERS: &str = "The file still has conflict markers; nothing was changed.";
/// Contains `{path}`; use [`not_conflicted`].
pub const NOT_CONFLICTED: &str = "{path} is not in conflict.";
pub const NOT_TEXT: &str = "This conflict is not a text conflict; pick a side instead.";
pub const SYMLINK: &str = "This conflict is a symlink; pick a side instead.";

/// `NOT_CONFLICTED` for `path`.
pub fn not_conflicted(path: &str) -> String {
    NOT_CONFLICTED.replace("{path}", path)
}

/// A text conflict as the editor opens it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ConflictDoc {
    pub file: ConflictFile,
    /// Stage 2 text.
    pub ours: String,
    /// Stage 3 text.
    pub theirs: String,
    /// The working-tree file, byte-exact, with whatever markers or hand edits it holds.
    pub output: String,
}

const GITLINK_MODE: &str = "160000";
const SYMLINK_MODE: &str = "120000";

#[derive(Default)]
struct Stages {
    /// Blob sha per stage 1/2/3 (index 0..3).
    sha: [Option<String>; 3],
    submodule: bool,
    symlink: bool,
}

/// Every unmerged path in the index, sorted by path.
pub fn conflict_files(runner: &GitRunner, root: &Path) -> Result<Vec<ConflictFile>, GitError> {
    let out = runner.run(root, &["ls-files", "-u", "-z"], Access::Read)?;
    let mut by_path: BTreeMap<String, Stages> = BTreeMap::new();
    for rec in out.stdout.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        let rec = String::from_utf8_lossy(rec);
        let Some((head, path)) = rec.split_once('\t') else { continue };
        let mut parts = head.split(' ');
        let (Some(mode), Some(sha), Some(stage)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some(slot) = stage.parse::<usize>().ok().filter(|s| (1..=3).contains(s)) else {
            continue;
        };
        let entry = by_path.entry(path.to_string()).or_default();
        entry.sha[slot - 1] = Some(sha.to_string());
        entry.submodule |= mode == GITLINK_MODE;
        entry.symlink |= mode == SYMLINK_MODE;
    }

    let mut files = Vec::with_capacity(by_path.len());
    for (path, st) in by_path {
        let kind = kind_of(&st);
        let text = match (kind, &st.sha[1], &st.sha[2]) {
            _ if st.submodule || st.symlink => false,
            (ConflictKind::BothModified, Some(ours), Some(theirs)) => {
                is_text(runner, root, ours)? && is_text(runner, root, theirs)?
            }
            _ => false,
        };
        files.push(ConflictFile { path, kind, text, submodule: st.submodule });
    }
    Ok(files)
}

/// True when any line (split on `\n`, trailing `\r` removed) starts with `<<<<<<<` or
/// `>>>>>>>` followed by end of line or a space. `=======` and `|||||||` alone are not markers.
pub fn has_leftover_markers(text: &str) -> bool {
    text.split('\n').any(|line| {
        let line = line.strip_suffix('\r').unwrap_or(line);
        ["<<<<<<<", ">>>>>>>"].iter().any(|m| {
            line.strip_prefix(m).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
    })
}

/// The editor document for a text conflict at `path`.
pub fn conflict_doc(runner: &GitRunner, root: &Path, path: &str) -> Result<ConflictDoc, GitError> {
    let file = find_conflict(runner, root, path)?;
    refuse_symlink(root, path)?;
    if !file.text {
        return Err(plain_error(NOT_TEXT));
    }
    let ours = stage_text(runner, root, 2, path)?;
    let theirs = stage_text(runner, root, 3, path)?;
    let output = std::fs::read_to_string(root.join(path))
        .map_err(|e| plain_error(format!("Could not read {path}: {e}")))?;
    Ok(ConflictDoc { file, ours, theirs, output })
}

/// Write `content` to `path` and stage it, marking the conflict resolved.
/// Refuses, writing nothing, while `content` still has conflict markers.
pub fn write_resolution(runner: &GitRunner, root: &Path, path: &str, content: &str) -> Result<(), GitError> {
    find_conflict(runner, root, path)?;
    refuse_symlink(root, path)?;
    if has_leftover_markers(content) {
        return Err(plain_error(REMAINING_MARKERS));
    }
    std::fs::write(root.join(path), content.as_bytes())
        .map_err(|e| plain_error(format!("Could not write {path}: {e}")))?;
    runner.run(root, &["--literal-pathspecs", "add", "--", path], Access::Write)?;
    Ok(())
}

/// Resolve the conflict at `path` with one side's version. When that side has no stage (it
/// deleted the file), the path is removed from the index and the working copy. A submodule side
/// stages that side's commit as recorded in the index, whatever the submodule has checked out.
pub fn take_side(runner: &GitRunner, root: &Path, path: &str, side: Side) -> Result<(), GitError> {
    find_conflict(runner, root, path)?;
    let (stage, flag) = match side {
        Side::Ours => (2, "--ours"),
        Side::Theirs => (3, "--theirs"),
    };
    match stage_entry(runner, root, path, stage)? {
        Some((mode, sha)) if mode == GITLINK_MODE => {
            runner.run(root, &["update-index", "--cacheinfo", GITLINK_MODE, &sha, path], Access::Write)?;
        }
        Some(_) => {
            runner.run(root, &["--literal-pathspecs", "checkout", flag, "--", path], Access::Write)?;
            runner.run(root, &["--literal-pathspecs", "add", "--", path], Access::Write)?;
        }
        None => {
            runner.run(root, &["--literal-pathspecs", "rm", "-q", "-f", "--", path], Access::Write)?;
        }
    }
    Ok(())
}

/// The mode and sha of stage `n` of `path`, when the index holds it.
fn stage_entry(runner: &GitRunner, root: &Path, path: &str, n: u8) -> Result<Option<(String, String)>, GitError> {
    let out = runner.run(root, &["--literal-pathspecs", "ls-files", "-u", "-z", "--", path], Access::Read)?;
    let want = format!(" {n}\t{path}");
    Ok(out.stdout.split(|&b| b == 0).find_map(|rec| {
        let rec = String::from_utf8_lossy(rec);
        let head = rec.strip_suffix(&want)?;
        let (mode, sha) = head.split_once(' ')?;
        Some((mode.to_string(), sha.to_string()))
    }))
}

/// Refuses when the working-tree entry at `path` is a symlink, so nothing reads or writes
/// through it.
fn refuse_symlink(root: &Path, path: &str) -> Result<(), GitError> {
    match std::fs::symlink_metadata(root.join(path)) {
        Ok(m) if m.file_type().is_symlink() => Err(plain_error(SYMLINK)),
        _ => Ok(()),
    }
}

fn find_conflict(runner: &GitRunner, root: &Path, path: &str) -> Result<ConflictFile, GitError> {
    conflict_files(runner, root)?
        .into_iter()
        .find(|f| f.path == path)
        .ok_or_else(|| plain_error(not_conflicted(path)))
}

/// Stage `n` of `path` as UTF-8 (only called for files `conflict_files` marked as text).
fn stage_text(runner: &GitRunner, root: &Path, n: u8, path: &str) -> Result<String, GitError> {
    let out = runner.run(root, &["show", &format!(":{n}:{path}")], Access::Read)?;
    String::from_utf8(out.stdout).map_err(|_| plain_error(NOT_TEXT))
}

/// The stage pattern's kind. A submodule with both ours and theirs is `Submodule`; one missing a
/// side keeps the stage kind (with `submodule: true`), so the missing side reads as a delete.
fn kind_of(st: &Stages) -> ConflictKind {
    if st.submodule && st.sha[1].is_some() && st.sha[2].is_some() {
        return ConflictKind::Submodule;
    }
    match (st.sha[0].is_some(), st.sha[1].is_some(), st.sha[2].is_some()) {
        (true, true, true) => ConflictKind::BothModified,
        (false, true, true) => ConflictKind::BothAdded,
        (true, false, false) => ConflictKind::BothDeleted,
        (true, true, false) => ConflictKind::ModifiedByUsDeletedByThem,
        (true, false, true) => ConflictKind::DeletedByUsModifiedByThem,
        (false, true, false) => ConflictKind::AddedByUs,
        (false, false, true) => ConflictKind::AddedByThem,
        (false, false, false) => unreachable!("a path is only recorded with a stage"),
    }
}

fn is_text(runner: &GitRunner, root: &Path, sha: &str) -> Result<bool, GitError> {
    let out = runner.run(root, &["cat-file", "-p", sha], Access::Read)?;
    Ok(!out.stdout.contains(&0) && std::str::from_utf8(&out.stdout).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::runner::{Access, GitRunner, RunOptions};
    use crate::testutil::TestRepo;

    fn rn() -> GitRunner {
        let mut env: Env = std::env::vars().collect();
        env.insert("GIT_CONFIG_GLOBAL".into(), "/dev/null".into());
        env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        GitRunner::new(find_git(&env).expect("git"), env)
    }

    fn blob(repo: &TestRepo, bytes: &[u8]) -> String {
        let opts = RunOptions { stdin: Some(bytes), ..Default::default() };
        let out = rn()
            .run_with(repo.path(), &["hash-object", "-w", "--stdin"], Access::Write, &opts, None)
            .expect("hash-object");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn index_info(repo: &TestRepo, lines: &str) {
        let opts = RunOptions { stdin: Some(lines.as_bytes()), ..Default::default() };
        rn().run_with(repo.path(), &["update-index", "--index-info"], Access::Write, &opts, None)
            .expect("update-index --index-info");
    }

    fn cf(path: &str, kind: ConflictKind, text: bool) -> ConflictFile {
        ConflictFile { path: path.into(), kind, text, submodule: false }
    }

    fn sm(path: &str, kind: ConflictKind) -> ConflictFile {
        ConflictFile { path: path.into(), kind, text: false, submodule: true }
    }

    #[test]
    fn kinds_from_stages() {
        let repo = TestRepo::new();
        repo.commit("base", &[("both.txt", "base\n"), ("md.txt", "base\n"), ("dm.txt", "base\n")]);
        repo.branch("other");
        repo.write(&[("both.txt", "ours\n"), ("md.txt", "ours\n"), ("added.txt", "ours\n")]);
        repo.git(&["rm", "-q", "dm.txt"]);
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "ours"]);
        repo.checkout("other");
        repo.write(&[("both.txt", "theirs\n"), ("dm.txt", "theirs\n"), ("added.txt", "theirs\n")]);
        repo.git(&["rm", "-q", "md.txt"]);
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "theirs"]);
        repo.checkout("main");
        assert!(repo.try_git(&["merge", "other"]).is_err(), "merge should conflict");

        let a = blob(&repo, b"a\n");
        let b = blob(&repo, b"b\n");
        let c = blob(&repo, b"c\n");
        let sub1 = repo.head();
        index_info(
            &repo,
            &format!(
                "100644 {a} 2\tours-only.txt\n\
                 100644 {b} 3\ttheirs-only.txt\n\
                 100644 {c} 1\tgone.txt\n\
                 160000 {sub1} 1\tsub\n\
                 160000 {sub1} 2\tsub\n\
                 160000 {sub1} 3\tsub\n\
                 160000 {sub1} 1\tsub-md\n\
                 160000 {sub1} 2\tsub-md\n\
                 160000 {sub1} 1\tsub-dm\n\
                 160000 {sub1} 3\tsub-dm\n\
                 160000 {sub1} 2\tsub-aa\n\
                 160000 {sub1} 3\tsub-aa\n"
            ),
        );

        let got = conflict_files(&rn(), repo.path()).unwrap();
        assert_eq!(
            got,
            vec![
                cf("added.txt", ConflictKind::BothAdded, false),
                cf("both.txt", ConflictKind::BothModified, true),
                cf("dm.txt", ConflictKind::DeletedByUsModifiedByThem, false),
                cf("gone.txt", ConflictKind::BothDeleted, false),
                cf("md.txt", ConflictKind::ModifiedByUsDeletedByThem, false),
                cf("ours-only.txt", ConflictKind::AddedByUs, false),
                sm("sub", ConflictKind::Submodule),
                sm("sub-aa", ConflictKind::Submodule),
                sm("sub-dm", ConflictKind::DeletedByUsModifiedByThem),
                sm("sub-md", ConflictKind::ModifiedByUsDeletedByThem),
                cf("theirs-only.txt", ConflictKind::AddedByThem, false),
            ]
        );
    }

    #[test]
    fn binary_and_non_utf8_are_file_level() {
        let repo = TestRepo::new();
        let base = blob(&repo, b"base\n");
        let nul = blob(&repo, b"has\0nul\n");
        let bad = blob(&repo, &[0xff, 0x0a]);
        let ours = blob(&repo, b"ours\n");
        let theirs = blob(&repo, b"theirs\n");
        index_info(
            &repo,
            &format!(
                "100644 {base} 1\tbin.dat\n100644 {nul} 2\tbin.dat\n100644 {theirs} 3\tbin.dat\n\
                 100644 {base} 1\tlatin.txt\n100644 {bad} 2\tlatin.txt\n100644 {theirs} 3\tlatin.txt\n\
                 100644 {base} 1\tplain.txt\n100644 {ours} 2\tplain.txt\n100644 {theirs} 3\tplain.txt\n"
            ),
        );

        let got = conflict_files(&rn(), repo.path()).unwrap();
        assert_eq!(
            got,
            vec![
                cf("bin.dat", ConflictKind::BothModified, false),
                cf("latin.txt", ConflictKind::BothModified, false),
                cf("plain.txt", ConflictKind::BothModified, true),
            ]
        );
    }

    /// A both-modified conflict on `path` from a real merge of `other` into `main`.
    fn conflicted(path: &str, base: &str, ours: &str, theirs: &str) -> TestRepo {
        let repo = TestRepo::new();
        repo.commit("base", &[(path, base)]);
        repo.branch("other");
        repo.commit("ours", &[(path, ours)]);
        repo.checkout("other");
        repo.commit("theirs", &[(path, theirs)]);
        repo.checkout("main");
        assert!(repo.try_git(&["merge", "other"]).is_err(), "merge should conflict");
        repo
    }

    fn unmerged(repo: &TestRepo) -> String {
        repo.git(&["ls-files", "-u"])
    }

    #[test]
    fn editor_source_is_working_file() {
        let mid = "m1\nm2\nm3\nm4\nm5\n";
        let (base, ours, theirs) =
            (format!("a\n{mid}z\n"), format!("A\n{mid}Z1\n"), format!("B\n{mid}Z2\n"));
        let repo = conflicted("f.txt", &base, &ours, &theirs);
        let on_disk = std::fs::read_to_string(repo.path().join("f.txt")).unwrap();
        assert_eq!(on_disk.matches("<<<<<<<").count(), 2, "two marker blocks: {on_disk}");
        // The user resolves the first block by hand before opening Gitlane.
        let start = on_disk.find("<<<<<<<").unwrap();
        let end = on_disk.find(">>>>>>> other\n").unwrap() + ">>>>>>> other\n".len();
        let edited = format!("{}A\n{}", &on_disk[..start], &on_disk[end..]);
        repo.write(&[("f.txt", &edited)]);

        let doc = conflict_doc(&rn(), repo.path(), "f.txt").unwrap();
        assert_eq!(doc.file, cf("f.txt", ConflictKind::BothModified, true));
        assert_eq!(doc.output, edited);
        assert_eq!(doc.ours, ours);
        assert_eq!(doc.theirs, theirs);
    }

    #[test]
    fn resolve_keeps_crlf_and_no_final_newline() {
        let repo = conflicted("w.txt", "a\r\nb\r\nc", "A\r\nb\r\nc", "X\r\nb\r\nc");
        let resolved: &[u8] = b"A\r\nb\r\nX";
        repo.write_bytes("w.txt", resolved);

        let doc = conflict_doc(&rn(), repo.path(), "w.txt").unwrap();
        assert_eq!(doc.output.as_bytes(), resolved);
        write_resolution(&rn(), repo.path(), "w.txt", &doc.output).unwrap();

        assert_eq!(std::fs::read(repo.path().join("w.txt")).unwrap(), resolved);
        let want = blob(&repo, resolved);
        let staged = repo.git(&["ls-files", "-s", "--", "w.txt"]);
        assert_eq!(staged, format!("100644 {want} 0\tw.txt\n"));
        assert_eq!(unmerged(&repo), "");
    }

    #[test]
    fn markdown_underline_is_not_a_marker() {
        assert!(!has_leftover_markers("Title\n=======\n"));
        assert!(!has_leftover_markers("|||||||\r\n"));
        assert!(!has_leftover_markers("<<<<<<<<< eight\n>>>>>>>x\n"));
        assert!(has_leftover_markers("a\n<<<<<<< HEAD\r\nb\n"));
        assert!(has_leftover_markers(">>>>>>>\r\n"));
        assert!(has_leftover_markers("x\n>>>>>>>"));

        let repo = conflicted("t.md", "base\n", "ours\n", "theirs\n");
        write_resolution(&rn(), repo.path(), "t.md", "Title\n=======\n").unwrap();
        assert_eq!(std::fs::read_to_string(repo.path().join("t.md")).unwrap(), "Title\n=======\n");
        assert_eq!(unmerged(&repo), "");
    }

    #[test]
    fn leftover_marker_refused_and_nothing_written() {
        let repo = conflicted("f.txt", "base\n", "ours\n", "theirs\n");
        let before = std::fs::read(repo.path().join("f.txt")).unwrap();
        let err = write_resolution(&rn(), repo.path(), "f.txt", "ok\n<<<<<<< HEAD\nours\n").unwrap_err();
        assert_eq!(err.to_string(), REMAINING_MARKERS);
        assert_eq!(std::fs::read(repo.path().join("f.txt")).unwrap(), before);
        assert!(unmerged(&repo).contains("\tf.txt"), "still unmerged");
    }

    #[test]
    fn not_text_and_not_conflicted_errors() {
        let repo = TestRepo::new();
        repo.commit("one", &[("f", "clean\n")]);
        let base = blob(&repo, b"base\n");
        let nul = blob(&repo, b"has\0nul\n");
        let theirs = blob(&repo, b"theirs\n");
        index_info(
            &repo,
            &format!("100644 {base} 1\tbin.dat\n100644 {nul} 2\tbin.dat\n100644 {theirs} 3\tbin.dat\n"),
        );

        let err = conflict_doc(&rn(), repo.path(), "bin.dat").unwrap_err();
        assert_eq!(err.to_string(), NOT_TEXT);
        let err = write_resolution(&rn(), repo.path(), "f", "x\n").unwrap_err();
        assert_eq!(err.to_string(), "f is not in conflict.");
        let err = conflict_doc(&rn(), repo.path(), "f").unwrap_err();
        assert_eq!(err.to_string(), "f is not in conflict.");
        assert_eq!(std::fs::read_to_string(repo.path().join("f")).unwrap(), "clean\n");
    }

    #[test]
    fn no_conflicts_is_empty() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a\n")]);
        assert_eq!(conflict_files(&rn(), repo.path()).unwrap(), vec![]);
    }
}
