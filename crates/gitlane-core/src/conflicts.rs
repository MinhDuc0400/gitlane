//! Conflicted files during a merge, rebase, cherry-pick or revert, read from index stages.

use crate::runner::{Access, GitError, GitRunner};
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
    /// True only for a both-modified conflict whose ours and theirs blobs are NUL-free UTF-8.
    pub text: bool,
}

const GITLINK_MODE: &str = "160000";

#[derive(Default)]
struct Stages {
    /// Blob sha per stage 1/2/3 (index 0..3).
    sha: [Option<String>; 3],
    submodule: bool,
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
    }

    let mut files = Vec::with_capacity(by_path.len());
    for (path, st) in by_path {
        let kind = kind_of(&st);
        let text = match (kind, &st.sha[1], &st.sha[2]) {
            (ConflictKind::BothModified, Some(ours), Some(theirs)) => {
                is_text(runner, root, ours)? && is_text(runner, root, theirs)?
            }
            _ => false,
        };
        files.push(ConflictFile { path, kind, text });
    }
    Ok(files)
}

fn kind_of(st: &Stages) -> ConflictKind {
    if st.submodule {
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
        ConflictFile { path: path.into(), kind, text }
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
                 160000 {sub1} 3\tsub\n"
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
                cf("sub", ConflictKind::Submodule, false),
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

    #[test]
    fn no_conflicts_is_empty() {
        let repo = TestRepo::new();
        repo.commit("one", &[("a.txt", "a\n")]);
        assert_eq!(conflict_files(&rn(), repo.path()).unwrap(), vec![]);
    }
}
