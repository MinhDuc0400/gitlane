//! Opening files in the user's editor and revealing them in Finder.

use crate::env::Env;
use std::path::Path;
use std::process::{Command, Stdio};

fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `s` with every `/` turned into `\`. The UI joins a repository root and a repo-relative
/// path with `/`, which leaves `C:\Users\x\repo/src/a.txt`; Explorer's `/select,` only works
/// with backslashes.
pub fn windows_path(s: &str) -> String {
    s.replace('/', "\\")
}

/// `target` as a string in the platform's own separators: backslashes only on Windows.
fn native_path(target: &Path) -> String {
    if cfg!(windows) {
        windows_path(&lossy(target))
    } else {
        lossy(target)
    }
}

/// Explorer's argument selecting `path`: `/select,"<path>"`. The quotes are part of the
/// argument and must reach Explorer unchanged (the caller passes it as a raw argument): Explorer
/// splits on commas, so a path containing one only works inside them, and Rust's own quoting of
/// an argument with spaces would wrap the whole `/select,...` instead.
pub fn select_arg(path: &str) -> String {
    format!("/select,\"{path}\"")
}

/// A program shipped in `%SystemRoot%` (`rel` below it, e.g. `explorer.exe` or
/// `System32\notepad.exe`), so it never depends on `PATH`; the bare name `bare` when
/// `SystemRoot` is unset or empty. `SystemRoot` is looked up ignoring case (Windows
/// environment variables are case-insensitive).
fn system_program(env: &Env, rel: &str, bare: &str) -> String {
    env.iter()
        .find(|(k, v)| k.eq_ignore_ascii_case("SystemRoot") && !v.is_empty())
        .map(|(_, root)| format!("{}\\{rel}", root.trim_end_matches(['\\', '/'])))
        .unwrap_or_else(|| bare.to_string())
}

/// Whether `meta` describes something we can run: an executable file on Unix, any file on
/// Windows (where the extension decides).
fn is_executable(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// First `PATH` entry holding an executable `code` launcher (`code.cmd` / `code.exe` on
/// Windows, where `code` itself is a batch file).
fn code_on_path(env: &Env) -> Option<String> {
    let names: &[&str] = if cfg!(windows) { &["code.cmd", "code.exe"] } else { &["code"] };
    let path = env.get("PATH")?;
    std::env::split_paths(path).filter(|d| !d.as_os_str().is_empty()).find_map(|d| {
        names.iter().find_map(|name| {
            let candidate = d.join(name);
            let meta = std::fs::metadata(&candidate).ok()?;
            is_executable(&meta).then(|| lossy(&candidate))
        })
    })
}

/// Command line that opens `target` in an editor: `$GITLANE_EDITOR` (one program path, no
/// argument splitting), else `code` on `PATH`, else a plain editor: `open` on macOS, Notepad
/// for files and Explorer for folders on Windows (both from `%SystemRoot%`, not `PATH`; the
/// target uses backslashes there). The Windows fallback is deliberately not
/// `explorer <file>`: that runs the file's shell association, so "open in editor" on a
/// `.bat`, `.cmd`, `.exe`, `.vbs` or `.js` file from an untrusted repo would execute it.
pub fn editor_argv(env: &Env, target: &Path) -> Vec<String> {
    let target_s = native_path(target);
    if let Some(editor) = env.get("GITLANE_EDITOR").filter(|e| !e.is_empty()) {
        return vec![editor.clone(), target_s];
    }
    if let Some(code) = code_on_path(env) {
        return vec![code, target_s];
    }
    match (cfg!(windows), target.is_dir()) {
        (true, true) => vec![system_program(env, "explorer.exe", "explorer"), target_s],
        (true, false) => vec![system_program(env, r"System32\notepad.exe", "notepad.exe"), target_s],
        (false, true) => vec!["open".into(), target_s],
        (false, false) => vec!["open".into(), "-t".into(), target_s],
    }
}

/// Command line that shows `target` selected in Finder (`open -R`). Windows does not use it:
/// [`reveal`] starts Explorer with a raw `/select,` argument instead.
pub fn reveal_argv(target: &Path) -> Vec<String> {
    vec!["open".into(), "-R".into(), lossy(target)]
}

/// Shows `target` selected in Finder, or in Explorer on Windows.
pub fn reveal(target: &Path, env: &Env) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new(system_program(env, "explorer.exe", "explorer"));
        cmd.raw_arg(select_arg(&native_path(target)));
        start_detached(cmd, env)
    }
    #[cfg(not(windows))]
    {
        spawn_detached(&reveal_argv(target), env)
    }
}

/// Starts `argv` with exactly `env`, detached from our stdio and process group; the child is
/// reaped on a short-lived thread so it never lingers as a zombie.
pub fn spawn_detached(argv: &[String], env: &Env) -> std::io::Result<()> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty command"))?;
    let mut cmd = Command::new(program);
    cmd.args(args);
    start_detached(cmd, env)
}

fn start_detached(mut cmd: Command, env: &Env) -> std::io::Result<()> {
    cmd.env_clear().envs(env).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::sys::detach(&mut cmd);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn env_with(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[cfg(windows)]
    #[test]
    fn windows_editor_and_reveal_argv() {
        let d = tempfile::tempdir().unwrap(); // no `code` in it
        let env = env_with(&[("PATH", d.path().to_str().unwrap())]);
        let file = d.path().join("f.bat");
        std::fs::write(&file, "x").unwrap();
        // No SystemRoot in this env: the bare names.
        assert_eq!(editor_argv(&env, &file)[0], "notepad.exe");
        assert_eq!(editor_argv(&env, d.path())[0], "explorer");
    }

    #[cfg(windows)]
    #[test]
    fn windows_editor_argv_uses_backslashes_and_system_root() {
        let env = env_with(&[("SystemRoot", r"C:\Windows"), ("PATH", "")]);
        // A mixed-separator path as the UI builds it; the folder case needs it to exist.
        let d = tempfile::tempdir().unwrap();
        let mixed = format!("{}/sub", d.path().display());
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let argv = editor_argv(&env, Path::new(&mixed));
        assert_eq!(argv[0], r"C:\Windows\explorer.exe");
        assert!(!argv[1].contains('/'), "{}", argv[1]);
        let file = d.path().join("f.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(editor_argv(&env, &file)[0], r"C:\Windows\System32\notepad.exe");
    }

    #[test]
    fn windows_path_turns_slashes_into_backslashes() {
        assert_eq!(windows_path(r"C:\Users\x\repo/src/a.txt"), r"C:\Users\x\repo\src\a.txt");
        assert_eq!(windows_path(r"C:\a\b"), r"C:\a\b");
        assert_eq!(windows_path(""), "");
    }

    #[test]
    fn select_arg_quotes_the_whole_path() {
        assert_eq!(select_arg(r"C:\r\sub\a.txt"), "/select,\"C:\\r\\sub\\a.txt\"");
        // Spaces and a comma stay inside the quotes, so Explorer does not split on the comma.
        assert_eq!(
            select_arg(r"C:\My Repo, v2\src dir\a b.txt"),
            "/select,\"C:\\My Repo, v2\\src dir\\a b.txt\""
        );
    }

    #[test]
    fn system_program_prefers_system_root_and_falls_back_to_the_bare_name() {
        let with = env_with(&[("SystemRoot", r"C:\Windows")]);
        assert_eq!(system_program(&with, "explorer.exe", "explorer"), r"C:\Windows\explorer.exe");
        assert_eq!(
            system_program(&with, r"System32\notepad.exe", "notepad.exe"),
            r"C:\Windows\System32\notepad.exe"
        );
        // Another spelling of the name, a trailing separator.
        let upper = env_with(&[("SYSTEMROOT", r"D:\WINNT\")]);
        assert_eq!(system_program(&upper, "explorer.exe", "explorer"), r"D:\WINNT\explorer.exe");
        // Unset or empty: the bare name.
        assert_eq!(system_program(&env_with(&[]), "explorer.exe", "explorer"), "explorer");
        assert_eq!(system_program(&env_with(&[("SystemRoot", "")]), "explorer.exe", "explorer"), "explorer");
    }

    #[cfg(unix)]
    #[test]
    fn editor_prefers_env_override() {
        let d = tempfile::tempdir().unwrap();
        let code = d.path().join("code");
        std::fs::write(&code, "#!/bin/sh\n").unwrap();
        crate::testutil::make_executable(&code);
        let env = env_with(&[
            ("GITLANE_EDITOR", "/usr/local/bin/my editor"),
            ("PATH", d.path().to_str().unwrap()),
        ]);
        assert_eq!(
            editor_argv(&env, Path::new("/repo/a.txt")),
            vec!["/usr/local/bin/my editor", "/repo/a.txt"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn editor_uses_code_on_path() {
        let empty = tempfile::tempdir().unwrap();
        let d = tempfile::tempdir().unwrap();
        let code = d.path().join("code");
        std::fs::write(&code, "#!/bin/sh\n").unwrap();
        crate::testutil::make_executable(&code);
        let path = format!("{}:{}", empty.path().display(), d.path().display());
        let env = env_with(&[("PATH", &path)]);
        assert_eq!(
            editor_argv(&env, Path::new("/repo/a.txt")),
            vec![code.to_str().unwrap().to_string(), "/repo/a.txt".to_string()]
        );
    }

    #[cfg(unix)]
    #[test]
    fn editor_falls_back_to_open_t_for_files_and_open_for_dirs() {
        let d = tempfile::tempdir().unwrap(); // no `code` in it
        let file = d.path().join("f.txt");
        std::fs::write(&file, "x").unwrap();
        let env = env_with(&[("PATH", d.path().to_str().unwrap())]);
        assert_eq!(
            editor_argv(&env, &file),
            vec!["open".to_string(), "-t".to_string(), file.to_str().unwrap().to_string()]
        );
        assert_eq!(
            editor_argv(&env, d.path()),
            vec!["open".to_string(), d.path().to_str().unwrap().to_string()]
        );
    }

    #[cfg(unix)]
    #[test]
    fn reveal_uses_open_r() {
        assert_eq!(reveal_argv(Path::new("/a/b")), vec!["open", "-R", "/a/b"]);
    }

    #[cfg(unix)]
    #[test]
    fn spawn_detached_runs_with_given_env() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        let env = env_with(&[("PATH", "/usr/bin:/bin"), ("PROBE", "42")]);
        let argv = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!("echo $PROBE > {}", out.display()),
        ];
        spawn_detached(&argv, &env).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::fs::read_to_string(&out).map_or(true, |s| s.is_empty()) {
            assert!(std::time::Instant::now() < deadline, "child never wrote");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), "42");
    }
}
