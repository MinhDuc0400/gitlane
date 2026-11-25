// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
  let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
  if let Some(code) = gitlane_core::editor::helper_main(&args) {
    std::process::exit(code);
  }
  gitlane_lib::run();
}
