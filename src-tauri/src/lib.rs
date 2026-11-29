mod commands;
mod session;
mod state;

use commands::{AppState, RUNNER};
use gitlane_core::tabs::load_tabs;
use session::{RepoChangedEvent, Sessions};
use state::{cli_path, TabCache};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    // Must be registered first, as the plugin's docs require.
    .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
      // A second launch hands its argv here instead of opening another window.
      let app = app.clone();
      let path = cli_path(&argv);
      tauri::async_runtime::spawn_blocking(move || {
        if let (Some(path), Some(st)) = (path, app.try_state::<Arc<AppState>>()) {
          st.init();
          if let Err(e) = st.open_path(Path::new(&path)) {
            log::warn!("ignoring path {path} from second launch: {e}");
          }
        }
        if let Some(w) = app.get_webview_window("main") {
          let _ = w.unminimize();
          let _ = w.show();
          let _ = w.set_focus();
        }
        let _ = app.emit("tabs-changed", ());
      });
    }))
    .plugin(
      // Debug builds: Info to stdout. Release builds: Warn to the app log directory.
      tauri_plugin_log::Builder::default()
        .level(if cfg!(debug_assertions) { log::LevelFilter::Info } else { log::LevelFilter::Warn })
        .clear_targets()
        .target(if cfg!(debug_assertions) {
          tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout)
        } else {
          tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir { file_name: None })
        })
        .build(),
    )
    .plugin(tauri_plugin_dialog::init())
    .plugin(tauri_plugin_clipboard_manager::init())
    .invoke_handler(tauri::generate_handler![
      commands::get_tabs,
      commands::open_repo_tab,
      commands::close_tab,
      commands::set_active_tab,
      commands::refresh_tab,
      commands::graph_open,
      commands::graph_rows,
      commands::graph_find,
      commands::graph_set_filter,
      commands::graph_row_of,
      commands::side_panel,
      commands::commit_details,
      commands::commit_files,
      commands::file_history,
      commands::file_blame,
      commands::rewrite_info,
      commands::rebase_plan,
      commands::conflict_files,
      commands::conflict_doc,
      commands::file_diff,
      commands::create_patch,
      commands::open_in_editor,
      commands::reveal_in_finder,
      commands::run_op,
      commands::op_cancel,
      commands::working_status,
      commands::working_diff,
      commands::report_perf,
      commands::perf_diff_target
    ])
    .setup(|app| {
      let data_dir = match std::env::var_os("GITLANE_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => app.path().app_data_dir()?,
      };
      let file = data_dir.join("tabs.json");
      let handle = app.handle().clone();
      let sessions = Sessions::new(
        data_dir.join("view-state.json"),
        Arc::new(move |event: RepoChangedEvent| {
          // New refs may mean a new HEAD: the tab's cached info is stale.
          if event.refs && let Some(st) = handle.try_state::<Arc<AppState>>() {
            st.cache.lock().unwrap().invalidate(&event.root);
          }
          let _ = handle.emit("repo-changed", event);
        }),
      )
      .watching(|| RUNNER.as_ref().ok());
      let cli = cli_path(&std::env::args().collect::<Vec<_>>());
      app.manage(Arc::new(AppState {
        saved: Mutex::new(load_tabs(&file)),
        file,
        cli: Mutex::new(cli),
        cache: Mutex::new(TabCache::default()),
        sessions,
        ops: Mutex::new(HashMap::new()),
        background: Mutex::new(HashMap::new()),
        no_autofetch: commands::autofetch_disabled(std::env::var("GITLANE_NO_AUTOFETCH").ok().as_deref()),
      }));
      // Resolve the login-shell env off the main thread so the window never waits on it.
      std::thread::spawn(|| {
        LazyLock::force(&RUNNER);
      });
      Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while building tauri application");
}
