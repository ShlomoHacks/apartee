//! The Settings window (⌘,): its own window like every Mac app's, instead of a page in the
//! main window. A normal window, not a panel, so closing it destroys it; it's created again
//! the next time. One at a time: asking again brings it forward on the section asked for.

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "settings";

/// Asked of an open Settings window: a section, and maybe a row in it to point at.
#[derive(Clone, serde::Serialize)]
struct Asked<'a> {
    section: &'a str,
    row: Option<&'a str>,
}

/// For the address: everything but letters and digits as %XX (rows are named by their label).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Open Settings, on `section` when given (else the last one the person looked at), pointing
/// at `row` (a row's English label, e.g. "Show Apartee in screen shares") when given.
pub fn show(app: &AppHandle, section: Option<&str>, row: Option<&str>) {
    let section = section.filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()));
    if let Some(w) = app.get_webview_window(LABEL) {
        if let Some(section) = section {
            let _ = app.emit_to(LABEL, "settings-section", Asked { section, row });
        }
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    // The section rides in the address, so the page opens on it without a flash of another one.
    let url = match (section, row) {
        (Some(s), Some(r)) => format!("index.html?section={s}&row={}", encode(r)),
        (Some(s), None) => format!("index.html?section={s}"),
        _ => "index.html".to_string(),
    };
    let title = crate::app_menu::settings_title(app);
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(800.0, 700.0)
        .min_inner_size(660.0, 480.0)
        .center()
        .focused(true);
    // The sidebar runs to the top of the window under the traffic lights (System Settings' look).
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    if let Err(e) = builder.build() {
        log::warn!("settings window: {e}");
    }
}

/// From any window (the app's pages, the copilot): open Settings on a section, at a row.
#[tauri::command]
pub fn open_settings(app: AppHandle, section: Option<String>, row: Option<String>) {
    show(&app, section.as_deref(), row.as_deref());
}

/// "Show the welcome again", from the Settings window: the main window restarts the welcome
/// tour and comes forward, and Settings closes.
#[tauri::command]
pub fn restart_welcome(app: AppHandle) {
    crate::app_menu::show_welcome(&app);
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.close();
    }
}
