// Every app command is listed here so Tauri generates `allow-<command>` permissions.
// The capability files in ./capabilities then decide which webview may call what:
//   * the browser UI gets everything,
//   * the new-tab page gets a few read-only helpers,
//   * web pages get only the indexing / tab-title / shortcut hooks.
const COMMANDS: &[&str] = &[
    // browser UI
    "get_state",
    "new_tab",
    "close_tab",
    "activate_tab",
    "cycle_tab",
    "navigate_input",
    "nav_action",
    "set_overlay",
    "focus_content",
    "suggest",
    "search_index",
    "index_stats",
    "clear_index",
    "get_favorites",
    "save_favorites",
    "add_current_favorite",
    "open_favorite",
    "get_settings",
    "save_settings",
    "list_logins",
    "save_login",
    "delete_login",
    "resolve_save_login",
    "resolve_launch",
    "open_path",
    "reveal_path",
    "get_top_sites",
    "clear_history",
    "tab_index_info",
    "crawl_tab",
    "find_in_page",
    "clear_snapshots",
    "split_toggle",
    "split_swap",
    "page_search",
    "list_clips",
    "pin_clip",
    "delete_clip",
    "clear_clips",
    "add_clip",
    "use_text",
    "get_shortcut_list",
    "save_shortcuts",
    "localsend_info",
    "localsend_send",
    "data_location",
    // called from inside web pages by the injected content script
    "ingest_page",
    "ingest_child",
    "tab_meta",
    "content_shortcut",
    "request_open_path",
    "offer_save_login",
    "download_intent",
    "snapshot_check",
    "save_snapshot",
    "clip_add",
    "get_shortcuts",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
