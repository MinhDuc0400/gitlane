//! Opening files in the user's editor and revealing them in Finder.

use crate::env::Env;
use std::path::Path;
use std::process::{Command, Stdio};

fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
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
/// for files and Explorer for folders on Windows. The Windows fallback is deliberately not
/// `explorer <file>`: that runs the file's shell association, so "open in editor" on a
/// `.bat`, `.cmd`, `.exe`, `.vbs` or `.js` file from an untrusted repo would execute it.
pub fn editor_argv(env: &Env, target: &Path) -> Vec<String> {
    let target_s = lossy(target);
    if let Some(editor) = env.get("GITLANE_EDITOR").filter(|e| !e.is_empty()) {
        return vec![editor.clone(), target_s];
    }
    if let Some(code) = code_on_path(env) {
        return vec![code, target_s];
    }
    match (cfg!(windows), target.is_dir()) {
        (true, true) => vec!["explorer".into(), target_s],
        (true, false) => vec!["notepad.exe".into(), target_s],
        (false, true) => vec!["open".into(), target_s],
        (false, false) => vec!["open".into(), "-t".into(), target_s],
    }
}

/// Command line that shows `target` selected in Finder (Explorer on Windows).
pub fn reveal_argv(target: &Path) -> Vec<String> {
    if cfg!(windows) {
        vec!["explorer".into(), format!("/select,{}", lossy(target))]
    } else {
        vec!["open".into(), "-R".into(), lossy(target)]
    }
}

/// Starts `argv` with exactly `env`, detached from our stdio and process group; the child is
/// reaped on a short-lived thread so it never lingers as a zombie.
pub fn spawn_detached(argv: &[String], env: &Env) -> std::io::Result<()> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty command"))?;
    let mut cmd = Command::new(program);
    cmd.args(args).env_clear().envs(env).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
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
        assert_eq!(editor_argv(&env, &file)[0], "notepad.exe");
        assert_eq!(editor_argv(&env, d.path())[0], "explorer");
        assert_eq!(reveal_argv(Path::new(r"C:\a\b.txt")), vec!["explorer", r"/select,C:\a\b.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn editor_prefers_env_override() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let code = d.path().join("code");
        std::fs::write(&code, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&code, std::fs::Permissions::from_mode(0o755)).unwrap();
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
        use std::os::unix::fs::PermissionsExt;
        let empty = tempfile::tempdir().unwrap();
        let d = tempfile::tempdir().unwrap();
        let code = d.path().join("code");
        std::fs::write(&code, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&code, std::fs::Permissions::from_mode(0o755)).unwrap();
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
