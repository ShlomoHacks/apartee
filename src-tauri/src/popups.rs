//! Small floating windows outside the copilot (build plan, cards 6.6 and 7.3):
//! the "Meeting starting: start Apartee?" card, and the helper beside System
//! Settings while the rep turns on system audio recording. Both are
//! non-activating panels (they never take the focus from the meeting) and
//! hidden from screen sharing, like the copilot.

use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const CALL_CARD: &str = "callcard";
pub const PERM_HELPER: &str = "permhelper";
/// The notes window: typed in during a call (⌃⇧N, the copilot's pencil, Call → Take notes).
pub const NOTES: &str = "notes";
const NOTES_WIDTH: f64 = 460.0;

/// The window, created hidden the first time.
fn ensure(app: &AppHandle, label: &str, width: f64, height: f64) -> Option<WebviewWindow> {
    if let Some(w) = app.get_webview_window(label) {
        return Some(w);
    }
    let w = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Apartee")
        .inner_size(width, height)
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .content_protected(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|e| log::warn!("{label} window: {e}"))
        .ok()?;
    let panel = w.clone();
    let _ = app.run_on_main_thread(move || crate::copilot_window::make_panel(&panel));
    Some(w)
}

/// Where the person dragged the call card to, kept between launches.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy)]
struct Spot {
    x: f64,
    y: f64,
}
const SPOT_FILE: &str = "call-card-position.json";

fn data_dir(app: &AppHandle) -> std::path::PathBuf {
    app.state::<crate::AppState>().data_dir.clone()
}

/// The call card was moved (dragged): remember where, unless it's docked at the notch.
pub fn remember_call_card(app: &AppHandle) {
    if crate::copilot_window::in_notch(app) {
        return;
    }
    let Some(w) = app.get_webview_window(CALL_CARD) else { return };
    let (Ok(p), Ok(s)) = (w.outer_position(), w.scale_factor()) else { return };
    let spot = Spot { x: p.x as f64 / s, y: p.y as f64 / s };
    if let Ok(b) = serde_json::to_vec(&spot) {
        let _ = std::fs::write(data_dir(app).join(SPOT_FILE), b);
    }
}

/// The remembered spot, when it's still on a screen (a display may have been unplugged).
fn remembered_spot(app: &AppHandle, w: &WebviewWindow) -> Option<Spot> {
    let spot: Spot = serde_json::from_slice(&std::fs::read(data_dir(app).join(SPOT_FILE)).ok()?).ok()?;
    let on_screen = w.available_monitors().ok()?.iter().any(|m| {
        let s = m.scale_factor();
        let (x, y) = (m.position().x as f64 / s, m.position().y as f64 / s);
        let (wd, ht) = (m.size().width as f64 / s, m.size().height as f64 / s);
        spot.x >= x && spot.x + 120.0 <= x + wd && spot.y >= y && spot.y + 40.0 <= y + ht
    });
    on_screen.then_some(spot)
}

/// Show the call card: where the person last dragged it, else at the top centre of the main
/// display under the menu bar, away from the corner where notifications appear.
pub fn show_call_card(app: &AppHandle) {
    let Some(w) = ensure(app, CALL_CARD, 360.0, 150.0) else { return };
    // Notch mode (card 9.2): the card comes out of the notch, just under it.
    if crate::copilot_window::in_notch(app) {
        crate::notch::place(&w, 360.0, 150.0, Some(6.0), false);
        let _ = w.show();
        return;
    }
    // Out of notch mode: back to the floating level, not over the menu bar (audit B.11).
    crate::notch::restore_level(&w);
    if let Some(spot) = remembered_spot(app, &w) {
        let _ = w.set_position(LogicalPosition::new(spot.x, spot.y));
    } else if let Ok(Some(m)) = w.primary_monitor() {
        let s = m.scale_factor();
        let area = m.work_area();
        let x = (area.position.x as f64 + area.size.width as f64 / 2.0) / s - 180.0;
        let y = area.position.y as f64 / s + 8.0;
        let _ = w.set_position(LogicalPosition::new(x, y));
    }
    let _ = w.show();
}

/// Hidden, never destroyed: the window is reused the next time. These windows are turned
/// into panels by swapping their class (`copilot_window::make_panel`), which detaches
/// WebKit's watchers from the window; destroying one then makes WebKit remove a watcher
/// that's no longer there, and macOS aborts the app. That crashed Apartee about 30 s into
/// a call started from the call card, when the card was closed to save memory (audit C.5).
pub fn hide(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.hide();
    }
}

/// The page measured itself: fit the window's height to it.
pub fn fit(app: &AppHandle, label: &str, height: f64) {
    if label == CALL_CARD && crate::copilot_window::in_notch(app) {
        if let Some(w) = app.get_webview_window(label) {
            crate::notch::place(&w, 360.0, height.clamp(60.0, 600.0), Some(6.0), true);
        }
        return;
    }
    if let Some(w) = app.get_webview_window(label) {
        let width = w.outer_size().ok().zip(w.scale_factor().ok()).map(|(s, f)| s.width as f64 / f).unwrap_or(360.0);
        let _ = w.set_size(LogicalSize::new(width, height.clamp(60.0, 600.0)));
    }
}

/// The notes window, in front with the cursor in it: centred on the copilot's display, a
/// quarter of the way down. Hidden from screen shares like the copilot, unless the rep
/// chose to show the copilot in them.
pub fn show_notes(app: &AppHandle) {
    let Some(w) = ensure(app, NOTES, NOTES_WIDTH, 120.0) else { return };
    let in_shares = crate::copilot_window::load_prefs(&data_dir(app)).in_shares;
    let _ = w.set_content_protected(!in_shares);
    if !w.is_visible().unwrap_or(false) {
        let screen = app.get_webview_window("copilot").and_then(|c| c.current_monitor().ok().flatten()).or_else(|| w.primary_monitor().ok().flatten());
        if let Some(m) = screen {
            let s = m.scale_factor();
            let (x, y) = (m.position().x as f64 / s, m.position().y as f64 / s);
            let (wd, ht) = (m.size().width as f64 / s, m.size().height as f64 / s);
            let _ = w.set_position(LogicalPosition::new(x + (wd - NOTES_WIDTH) / 2.0, y + ht * 0.22));
        }
    }
    let _ = w.show();
    let _ = w.set_focus();
    let _ = app.emit_to(NOTES, "copilot-notes-focus", ());
}

/// Beside System Settings (card 7.3): to its right, or its left when there's no room.
pub fn show_permission_helper(app: &AppHandle) {
    let Some(w) = ensure(app, PERM_HELPER, 300.0, 140.0) else { return };
    let app2 = app.clone();
    std::thread::spawn(move || {
        // System Settings takes a moment to open on the right page.
        let mut bounds = None;
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            bounds = crate::copilot_window::system_settings_bounds();
            if bounds.is_some() {
                break;
            }
        }
        let screen_w = w.current_monitor().ok().flatten().map(|m| m.size().width as f64 / m.scale_factor()).unwrap_or(1440.0);
        // Which side of System Settings it sits on, so its arrow points at it (audit F.6).
        let (x, y, side) = match bounds {
            Some((sx, sy, sw, _)) if sx + sw + 312.0 <= screen_w => (sx + sw + 12.0, sy + 60.0, "right"),
            Some((sx, sy, _, _)) => ((sx - 312.0).max(0.0), sy + 60.0, "left"),
            None => (screen_w - 316.0, 80.0, "unknown"),
        };
        let _ = w.set_position(LogicalPosition::new(x, y));
        let _ = w.show();
        let _ = app2.emit_to(PERM_HELPER, "permission-helper", side);
    });
}
