//! Standalone build of the editor helper (the app binary offers the same mode).

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    std::process::exit(gitlane_core::editor::helper_main(&args).unwrap_or(2));
}
