// The commands the browser bar and the web pages may call; tauri-build turns each into an
// `allow-<command>` permission, and ./capabilities decides who gets which.
const COMMANDS: &[&str] = &[
    // the browser bar
    "get_tabs",
    "new_tab",
    "close_tab",
    "activate_tab",
    "cycle_tab",
    "navigate",
    "nav",
    "set_home",
    "reopen_tab",
    "toggle_bookmark",
    "save_bookmarks",
    "open_bookmark",
    "set_autostart",
    // web pages (title, keyboard shortcuts, open link in a new tab)
    "page_title",
    "page_key",
    "page_open",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
