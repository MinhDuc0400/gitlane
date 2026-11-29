//! Editor helper mode: the app's own binary, started by git as `GIT_SEQUENCE_EDITOR` /
//! `GIT_EDITOR`, supplies the rebase todo and commit messages prepared by the app.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const HELPER_FLAG: &str = "--gitlane-editor";

/// In git's `rebase-merge` dir: the nonce of the Gitlane marker this rebase belongs to.
pub(crate) const NONCE_FILE: &str = "gitlane-nonce";

const USAGE: &str = "usage: --gitlane-editor sequence <prepared todo> <git todo file>\n       --gitlane-editor message <marker dir> <git message file>";

/// `None` unless `args[1]` is [`HELPER_FLAG`]; otherwise runs the helper and returns its exit code.
pub fn helper_main(args: &[OsString]) -> Option<i32> {
    if args.get(1).map(|a| a.as_os_str()) != Some(std::ffi::OsStr::new(HELPER_FLAG)) {
        return None;
    }
    let mode = args.get(2).and_then(|m| m.to_str());
    let result = match (mode, args.len()) {
        (Some("sequence"), 5) => sequence(Path::new(&args[3]), Path::new(&args[4])),
        (Some("message"), 5) => message(Path::new(&args[3]), Path::new(&args[4])),
        _ => {
            eprintln!("{USAGE}");
            return Some(2);
        }
    };
    Some(match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("gitlane-editor: {e}");
            1
        }
    })
}

/// Copies the prepared todo over git's, then ties git's rebase dir to the marker: the
/// marker's `nonce` (next to the prepared todo) goes to `gitlane-nonce` next to git's todo.
/// Without a nonce nothing is tied, and the marker is never taken as this rebase's.
fn sequence(prepared: &Path, target: &Path) -> Result<(), String> {
    std::fs::copy(prepared, target)
        .map_err(|e| format!("cannot copy {} to {}: {e}", prepared.display(), target.display()))?;
    let (Some(marker), Some(rebase_dir)) = (prepared.parent(), target.parent()) else {
        return Ok(());
    };
    let nonce_path = marker.join("nonce");
    let nonce = match std::fs::read(&nonce_path) {
        Ok(n) => n,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("cannot read {}: {e}", nonce_path.display())),
    };
    let tied = rebase_dir.join(NONCE_FILE);
    std::fs::write(&tied, nonce).map_err(|e| format!("cannot write {}: {e}", tied.display()))
}

fn message(marker: &Path, target: &Path) -> Result<(), String> {
    let done_path = marker.join("..").join("rebase-merge").join("done");
    let done = std::fs::read_to_string(&done_path)
        .map_err(|e| format!("cannot read {}: {e}", done_path.display()))?;
    let Some(key) = done
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .and_then(|l| l.split_whitespace().nth(1))
    else {
        return Ok(());
    };
    let msg_dir = marker.join("msg");
    let entries = match std::fs::read_dir(&msg_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("cannot read {}: {e}", msg_dir.display())),
    };
    let mut matches: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", msg_dir.display()))?;
        if entry.file_name().to_string_lossy().starts_with(key) {
            matches.push(entry.path());
        }
    }
    match matches.len() {
        0 => Ok(()),
        1 => {
            let bytes = std::fs::read(&matches[0])
                .map_err(|e| format!("cannot read {}: {e}", matches[0].display()))?;
            std::fs::write(target, bytes)
                .map_err(|e| format!("cannot write {}: {e}", target.display()))
        }
        _ => Err(format!("{key} matches more than one prepared message")),
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `\` replaced by `/`. Git runs `GIT_EDITOR` through its bundled `sh` on Windows, which
/// would otherwise take the backslashes in the paths as escapes.
pub fn forward_slashes(s: &str) -> String {
    s.replace('\\', "/")
}

/// A shell command string running `helper` in `mode` with `arg`; git appends the file to edit.
pub fn editor_command(helper: &Path, mode: &str, arg: &Path) -> String {
    let path = |p: &Path| {
        let s = p.to_string_lossy();
        if cfg!(windows) {
            forward_slashes(&s)
        } else {
            s.into_owned()
        }
    };
    format!("{} {} {} {}", quote(&path(helper)), quote(HELPER_FLAG), quote(mode), quote(&path(arg)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    fn args(mode: &str, a: &Path, b: &Path) -> Vec<OsString> {
        vec!["gitlane".into(), HELPER_FLAG.into(), mode.into(), a.into(), b.into()]
    }

    /// `<git dir>/gitlane-rebase` marker dir plus `<git dir>/rebase-merge/done`.
    fn setup(done: &str, msgs: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("gitlane-rebase");
        std::fs::create_dir_all(marker.join("msg")).unwrap();
        std::fs::create_dir_all(d.path().join("rebase-merge")).unwrap();
        std::fs::write(d.path().join("rebase-merge/done"), done).unwrap();
        for (k, v) in msgs {
            std::fs::write(marker.join("msg").join(k), v).unwrap();
        }
        let file = d.path().join("COMMIT_EDITMSG");
        std::fs::write(&file, "original\n").unwrap();
        (d, marker, file)
    }

    #[test]
    fn helper_main_ignores_normal_args() {
        assert_eq!(helper_main(&os(&["gitlane"])), None);
        assert_eq!(helper_main(&os(&["gitlane", "/some/repo"])), None);
    }

    #[test]
    fn helper_main_rejects_bad_usage() {
        assert_eq!(helper_main(&os(&["gitlane", HELPER_FLAG])), Some(2));
        assert_eq!(helper_main(&os(&["gitlane", HELPER_FLAG, "bogus", "a", "b"])), Some(2));
    }

    #[test]
    fn sequence_mode_copies_todo() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("todo"), d.path().join("git-todo"));
        std::fs::write(&a, "pick abc one\n").unwrap();
        std::fs::write(&b, "old\n").unwrap();
        assert_eq!(helper_main(&args("sequence", &a, &b)), Some(0));
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "pick abc one\n");
    }

    #[test]
    fn sequence_mode_ties_git_rebase_to_the_marker() {
        let d = tempfile::tempdir().unwrap();
        let (marker, rm) = (d.path().join("gitlane-rebase"), d.path().join("rebase-merge"));
        std::fs::create_dir_all(&marker).unwrap();
        std::fs::create_dir_all(&rm).unwrap();
        std::fs::write(marker.join("todo"), "pick abc one\n").unwrap();
        std::fs::write(marker.join("nonce"), "n-123\n").unwrap();
        let target = rm.join("git-rebase-todo");
        assert_eq!(helper_main(&args("sequence", &marker.join("todo"), &target)), Some(0));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "pick abc one\n");
        assert_eq!(std::fs::read_to_string(rm.join("gitlane-nonce")).unwrap(), "n-123\n");
    }

    #[test]
    fn message_mode_fills_by_done_line() {
        let (_d, marker, file) = setup(
            "pick 1111111\n# c\nreword 2222222abc subject\n\n",
            &[("2222222abcdef0123", "new\n"), ("1111111aaaa", "other\n")],
        );
        assert_eq!(helper_main(&args("message", &marker, &file)), Some(0));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
    }

    #[test]
    fn message_mode_without_key_leaves_file() {
        let (_d, marker, file) = setup("pick 3333333 x\n", &[("2222222abcdef", "new\n")]);
        assert_eq!(helper_main(&args("message", &marker, &file)), Some(0));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original\n");
    }

    #[test]
    fn message_mode_ambiguous_prefix_fails() {
        let (_d, marker, file) =
            setup("reword 2222222 x\n", &[("2222222aaa", "a\n"), ("2222222bbb", "b\n")]);
        assert_eq!(helper_main(&args("message", &marker, &file)), Some(1));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original\n");
    }

    #[test]
    fn message_mode_missing_done_fails() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("m");
        std::fs::write(&file, "original\n").unwrap();
        assert_eq!(helper_main(&args("message", &d.path().join("gitlane-rebase"), &file)), Some(1));
    }

    #[test]
    fn forward_slashes_converts_backslashes() {
        assert_eq!(
            forward_slashes(r"C:\Users\Đức Nguyễn\g l.exe"),
            "C:/Users/Đức Nguyễn/g l.exe"
        );
        assert_eq!(forward_slashes("/a b/c"), "/a b/c");
    }

    #[cfg(windows)]
    #[test]
    fn editor_command_quotes_spaces_and_non_ascii() {
        let cmd = editor_command(
            Path::new(r"C:\Users\Đức Nguyễn\g l.exe"),
            "message",
            Path::new(r"C:\a b\marker"),
        );
        assert_eq!(cmd, "'C:/Users/Đức Nguyễn/g l.exe' '--gitlane-editor' 'message' 'C:/a b/marker'");
    }

    #[cfg(unix)]
    #[test]
    fn editor_command_quotes_paths() {
        let helper = Path::new("/A B/it's/gitlane");
        let cmd = editor_command(helper, "message", Path::new("/m d/x"));
        assert_eq!(cmd, "'/A B/it'\\''s/gitlane' '--gitlane-editor' 'message' '/m d/x'");

        // Run it the way git does: command string, then the file as the last argument.
        let d = tempfile::tempdir().unwrap();
        let script_dir = d.path().join("A B").join("it's");
        std::fs::create_dir_all(&script_dir).unwrap();
        let script = script_dir.join("gitlane");
        let out = d.path().join("out");
        std::fs::write(&script, format!("#!/bin/sh\nfor a in \"$@\"; do echo \"$a\"; done > '{}'\n", out.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = editor_command(&script, "message", Path::new("/m d/x"));
        let status = std::process::Command::new("sh")
            .args(["-c", &format!("{cmd} \"$@\""), "sh", "/f g"])
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "--gitlane-editor\nmessage\n/m d/x\n/f g\n"
        );
    }
}
