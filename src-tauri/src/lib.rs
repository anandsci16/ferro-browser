//! Ferro Browser — a fast Rust + Tauri 2 browser for intranet work.
//!
//! * Tabs are native WebView2 (Chromium) views; the browser chrome is a small HTML UI.
//! * Frequently used / favourite intranet pages are pre-loaded and kept fresh in the
//!   background, so opening them is instant.
//! * Every page you visit, and every page it links to (one level down), goes into a
//!   local full-text index (tantivy) — search it from the address bar.
//! * Built-in PDF / Word / Excel / CSV viewer, auto-login, favourites with Alt+1..9 and
//!   keywords, and links that open Explorer folders or launch programs.

mod ai;
mod autologin;
mod browser;
mod bulk;
mod clips;
mod commands;
mod content;
mod docx;
mod downloads;
mod extract;
mod history;
mod hotspot;
mod indexer;
mod launcher;
mod localsend;
mod netinfo;
mod scrapbook;
mod settings;
mod sheets;
mod snapshot;
mod state;
mod util;
mod vault;
mod viewer;
mod webcookies;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Document viewer pages: rbdoc://localhost/view/<id>  (http://rbdoc.localhost on Windows)
        .register_asynchronous_uri_scheme_protocol("rbdoc", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                responder.respond(viewer::handle_protocol(&app, &request));
            });
        })
        .invoke_handler(tauri::generate_handler![
            // browser UI
            commands::get_state,
            commands::new_tab,
            commands::close_tab,
            commands::activate_tab,
            commands::cycle_tab,
            commands::navigate_input,
            commands::nav_action,
            commands::set_overlay,
            commands::focus_content,
            commands::suggest,
            commands::search_index,
            commands::index_stats,
            commands::clear_index,
            commands::get_favorites,
            commands::save_favorites,
            commands::add_current_favorite,
            commands::open_favorite,
            commands::get_settings,
            commands::save_settings,
            commands::list_logins,
            commands::save_login,
            commands::delete_login,
            commands::resolve_save_login,
            commands::resolve_launch,
            commands::open_path,
            commands::reveal_path,
            commands::get_top_sites,
            commands::clear_history,
            commands::tab_index_info,
            commands::crawl_tab,
            commands::find_in_page,
            commands::clear_snapshots,
            commands::split_toggle,
            commands::split_swap,
            commands::page_search,
            commands::list_clips,
            commands::pin_clip,
            commands::delete_clip,
            commands::clear_clips,
            commands::add_clip,
            commands::use_text,
            commands::get_shortcut_list,
            commands::save_shortcuts,
            commands::localsend_info,
            commands::localsend_send,
            commands::data_location,
            commands::dta_collect,
            commands::dta_scan,
            commands::dta_scan_cancel,
            commands::dta_start,
            commands::dta_list,
            commands::dta_control,
            commands::pick_folder,
            commands::scrap_list,
            commands::scrap_capture,
            commands::scrap_new_folder,
            commands::scrap_new_note,
            commands::scrap_update,
            commands::scrap_delete,
            commands::scrap_open,
            commands::scrap_search,
            commands::scrap_reveal,
            commands::ai_status,
            commands::ai_link_folder,
            commands::ai_start,
            commands::ai_import,
            commands::ai_set_model,
            commands::ai_preload,
            commands::ai_grab,
            commands::ai_run,
            commands::ai_stop,
            commands::ai_apply,
            commands::localsend_scan,
            commands::hotspot,
            commands::attach_to_page,
            commands::run_bookmarklet,
            // called from web pages (see capabilities/content-remote.json)
            content::ingest_page,
            content::ingest_child,
            content::tab_meta,
            content::content_shortcut,
            content::request_open_path,
            content::offer_save_login,
            content::download_intent,
            content::snapshot_check,
            content::save_snapshot,
            content::clip_add,
            content::get_shortcuts,
            content::dta_page_links,
            content::scrap_page_data,
            content::ai_source,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            state::init(&handle)?;
            {
                let h = handle.clone();
                std::thread::spawn(move || autologin::migrate_legacy(&h));
            }
            localsend::start(handle.clone());
            clips::start_clipboard_watch(handle.clone());
            {
                // the offline AI is ready when you need it
                let h = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
                    let (auto, cmd) = {
                        let st = tauri::Manager::state::<state::AppState>(&h);
                        let s = st.settings.read();
                        (s.ai_autostart, s.ai_start_cmd.clone())
                    };
                    if auto && !cmd.is_empty() && !ai::status(&h).await.running {
                        let _ = ai::start_server(&h);
                    }
                });
            }
            browser::init_window(&handle)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Ferro Browser");
}
