//! Working-copy and staged diffs. Raw patch bytes come from `git diff` with fixed
//! arguments so later tasks can cut hunk/line patches from them.

use crate::diff::{build_file_diff, DiffOptions, FileDiff, TooLarge, HUGE_DIFF_BYTES};
use crate::runner::{Access, GitError, GitRunner, RunOptions};
use serde::Serialize;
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

/// `git diff [--cached] <STAGING_DIFF_ARGS> -- <path>`: the raw patch bytes.
pub fn file_patch_bytes(runner: &GitRunner, root: &Path, path: &str, staged: bool) -> Result<Vec<u8>, GitError> {
    let mut args = vec!["--literal-pathspecs", "diff"];
    if staged {
        args.push("--cached");
    }
    args.extend_from_slice(STAGING_DIFF_ARGS);
    args.extend_from_slice(&["--", path]);
    Ok(runner.run(root, &args, Access::Read)?.stdout)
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
        Some(raw) if !opts.ignore_whitespace && !untracked && old_path.is_none() && !diff.binary => {
            Some(patch_hash(&raw))
        }
        _ => None,
    };
    Ok(WorkingDiff { diff, hash })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::HUGE_DIFF_BYTES;
    use crate::diff_parse::LineKind;
    use crate::env::Env;
    use crate::git_bin::find_git;
    use crate::testutil::TestRepo;

    fn runner() -> GitRunner {
        let env: Env = std::env::vars().collect();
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
        assert_eq!(d.hash, None);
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

    #[test]
    fn working_diff_path_with_tab() {
        let r = TestRepo::new();
        r.commit("base", &[("t\tab.txt", "1\n")]);
        r.write(&[("t\tab.txt", "2\n")]);
        let d = wd(&r, "t\tab.txt", false);
        assert!(body(&d).contains(&(LineKind::Add, "2".into())));
    }
}
