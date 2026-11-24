mod commands;
mod state;

use commands::{AppState, RUNNER};
use gitlane_core::tabs::load_tabs;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .plugin(tauri_plugin_dialog::init())
    .invoke_handler(tauri::generate_handler![
      commands::get_tabs,
      commands::open_repo_tab,
      commands::close_tab,
      commands::set_active_tab
    ])
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }
      let data_dir = match std::env::var_os("GITLANE_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => app.path().app_data_dir()?,
      };
      let file = data_dir.join("tabs.json");
      // Ignore flags (macOS may pass -psn_...); only a bare path is a repo to open.
      let cli = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
      app.manage(AppState {
        saved: Mutex::new(load_tabs(&file)),
        file,
        pending_cli: Mutex::new(cli),
        save_lock: Mutex::new(()),
      });
      // Resolve the login-shell env off the main thread so the window never waits on it.
      std::thread::spawn(|| {
        LazyLock::force(&RUNNER);
      });
      Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while building tauri application");
}
