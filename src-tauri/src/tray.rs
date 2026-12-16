//! Menu bar icon: recording state, and start / pause / stop in one click.
//! Idle: the black small-cut symbol as a template image (adapts to the menu
//! bar). Recording: the colour symbol, so the red aside shows. Needs
//! attention (build plan, card 4.2): the aside turns amber and the menu's
//! first line says why (no call audio, mic silent, AI limit reached).

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::AppState;

/// Menu text in the interface language.
fn tr(app: &AppHandle, en: &'static str) -> &'static str {
    let lang = crate::shortcut::load_prefs(&app.state::<AppState>().data_dir).ui_language;
    // (French, Spanish)
    let t: (&'static str, &'static str) = match en {
        "Not recording" => ("Pas d'enregistrement", "Sin grabar"),
        "Start recording…" => ("Démarrer l'enregistrement…", "Empezar a grabar…"),
        "Pause" => ("Pause", "Pausar"),
        "Resume" => ("Reprendre", "Reanudar"),
        "Stop and save" => ("Arrêter et enregistrer", "Detener y guardar"),
        "Help me now" => ("Aide-moi", "Ayúdame"),
        "Open Apartee" => ("Ouvrir Apartee", "Abrir Apartee"),
        "Show floating copilot" => ("Afficher le copilote flottant", "Mostrar el copiloto flotante"),
        "Quit Apartee" => ("Quitter Apartee", "Salir de Apartee"),
        "Report a problem…" => ("Signaler un problème…", "Informar de un problema…"),
        "Recording" => ("Enregistrement", "Grabando"),
        "Paused" => ("En pause", "En pausa"),
        "Apartee · recording" => ("Apartee · enregistrement", "Apartee · grabando"),
        "No call audio" => ("Pas d'audio de l'appel", "Sin audio de la llamada"),
        "Microphone silent" => ("Micro muet", "Micrófono en silencio"),
        "Call detected" => ("Appel détecté", "Llamada detectada"),
        "Record this call?" => ("Enregistrer cet appel ?", "¿Grabar esta llamada?"),
        "Apartee · needs attention" => ("Apartee · à vérifier", "Apartee · requiere atención"),
        other => (other, other),
    };
    match lang.as_str() {
        "fr" => t.0,
        "es" => t.1,
        _ => en,
    }
}

const ICON_IDLE: &[u8] = include_bytes!("../icons/tray-idle@2x.png");
const ICON_RECORDING: &[u8] = include_bytes!("../icons/tray-recording@2x.png");
/// The recording symbol with an amber aside (card 4.2).
const ICON_ATTENTION: &[u8] = include_bytes!("../icons/tray-attention@2x.png");

pub struct TrayState {
    status: MenuItem<Wry>,
    start: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    stop: MenuItem<Wry>,
    help: MenuItem<Wry>,
    show: MenuItem<Wry>,
    copilot: MenuItem<Wry>,
    support: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", tr(app, "Not recording"), false, None::<&str>)?;
    let start = MenuItem::with_id(app, "start", tr(app, "Start recording…"), true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", tr(app, "Pause"), false, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", tr(app, "Stop and save"), false, None::<&str>)?;
    let label = crate::shortcut::label(&crate::shortcut::load(&app.state::<AppState>().data_dir));
    let help = MenuItem::with_id(app, "help", help_text(app, &label), false, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", tr(app, "Open Apartee"), true, None::<&str>)?;
    let copilot = MenuItem::with_id(app, "copilot", tr(app, "Show floating copilot"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", tr(app, "Quit Apartee"), true, None::<&str>)?;
    // Card 11.2.
    let support = MenuItem::with_id(app, "support", tr(app, "Report a problem…"), true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &start,
            &pause,
            &stop,
            &help,
            &PredefinedMenuItem::separator(app)?,
            &show,
            &copilot,
            &PredefinedMenuItem::separator(app)?,
            &support,
            &quit,
        ],
    )?;
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(ICON_IDLE)?)
        .icon_as_template(true)
        .tooltip("Apartee")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| handle(app, event.id.as_ref()))
        .build(app)?;
    app.manage(TrayState { status, start, pause, stop, help, show, copilot, support, quit });
    Ok(())
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub(crate) fn handle(app: &AppHandle, id: &str) {
    match id {
        // The main window knows the selected project and recording settings.
        "start" => {
            show_main(app);
            let _ = app.emit("tray-start", ());
        }
        "pause" => {
            let paused = crate::is_paused(&app.state::<AppState>());
            let _ = crate::set_session_paused(app, !paused);
        }
        "stop" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = crate::stop_session(&app).await {
                    log::error!("stop from menu bar failed: {e}");
                }
            });
        }
        "help" => {
            let _ = crate::trigger_help(app);
        }
        "show" => show_main(app),
        "status" => crate::call_card_unfold(app),
        "copilot" => crate::copilot_window::show(app),
        "support" => {
            show_main(app);
            let _ = app.emit("open-support", ());
        }
        "quit" => crate::quit(app),
        _ => {}
    }
}

fn help_text(app: &AppHandle, label: &str) -> String {
    format!("{}    {label}", tr(app, "Help me now"))
}

/// Show the current "help me now" shortcut in the menu.
pub fn set_help_label(app: &AppHandle, label: &str) {
    if let Some(tray) = app.try_state::<TrayState>() {
        let _ = tray.help.set_text(help_text(app, label));
    }
}

/// The first line of the menu (and of the app menu's Call menu): recording, paused, a warning, a call seen.
pub fn status_line(app: &AppHandle) -> String {
    let state = app.state::<AppState>();
    let recording = state.writer.lock().unwrap().as_ref().map(|w| w.meta());
    let paused = crate::is_paused(&state);
    let warning = state.attention.lock().unwrap().reason().map(|r| match r {
        crate::attention::Reason::NoCallAudio => tr(app, "No call audio"),
        crate::attention::Reason::MicSilent => tr(app, "Microphone silent"),
    });
    let status = match &recording {
        Some(m) => {
            let project = state.store.get_project(&m.project_id).map(|p| p.name).unwrap_or_default();
            match warning.filter(|_| !paused) {
                Some(w) => format!("⚠ {w} · {project}"),
                None => format!("{} · {}", tr(app, if paused { "Paused" } else { "Recording" }), project),
            }
        }
        // The call card folded away: it's offered here, one click to bring it back.
        None if folded_card(app).is_some() => format!("{} · {}", tr(app, "Record this call?"), folded_card(app).unwrap_or_default()),
        // A call seen but not recorded (card 6.1): say so, "Start recording…" is one click away.
        None => match state.call.lock().unwrap().as_ref() {
            Some(c) => format!("{} · {}", tr(app, "Call detected"), c.event.as_ref().map(|e| e.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| c.app.clone())),
            None => tr(app, "Not recording").into(),
        },
    };
    status
}

/// The folded call card's meeting, when there is one (its title, else the app).
fn folded_card(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let slot = state.call_card.lock().unwrap();
    let c = slot.as_ref().filter(|c| c.folded)?;
    Some(c.event.as_ref().map(|e| e.title.clone()).filter(|t| !t.is_empty()).or_else(|| c.app.clone()).unwrap_or_default())
}

/// Update the menu and icon after a state change.
pub fn refresh(app: &AppHandle) {
    // The Call menu at the top of the screen shows the same state.
    crate::app_menu::refresh(app);
    let Some(tray) = app.try_state::<TrayState>() else { return };
    let state = app.state::<AppState>();
    let recording = state.writer.lock().unwrap().as_ref().map(|w| w.meta());
    let paused = crate::is_paused(&state);
    let copilot = state.copilot.lock().unwrap().is_some();

    let warning = state.attention.lock().unwrap().reason();
    let status = status_line(app);
    let on = recording.is_some();
    let _ = tray.status.set_text(status);
    // The first line is a button only to bring back the folded call card.
    let _ = tray.status.set_enabled(!on && folded_card(app).is_some());
    let _ = tray.start.set_enabled(!on);
    let _ = tray.pause.set_enabled(on);
    let _ = tray.pause.set_text(tr(app, if paused { "Resume" } else { "Pause" }));
    let _ = tray.start.set_text(tr(app, "Start recording…"));
    let _ = tray.show.set_text(tr(app, "Open Apartee"));
    let _ = tray.copilot.set_text(tr(app, "Show floating copilot"));
    let _ = tray.quit.set_text(tr(app, "Quit Apartee"));
    let _ = tray.support.set_text(tr(app, "Report a problem…"));
    let label = crate::shortcut::label(&crate::shortcut::load(&state.data_dir));
    let _ = tray.help.set_text(help_text(app, &label));
    let _ = tray.stop.set_enabled(on);
    let _ = tray.help.set_enabled(on && copilot && !paused);

    if let Some(icon) = app.tray_by_id("main") {
        let recording_icon = on && !paused;
        let attention = recording_icon && warning.is_some();
        let bytes = if attention { ICON_ATTENTION } else if recording_icon { ICON_RECORDING } else { ICON_IDLE };
        if let Ok(img) = Image::from_bytes(bytes) {
            let _ = icon.set_icon(Some(img));
        }
        let _ = icon.set_icon_as_template(!recording_icon);
        let tip = if attention { tr(app, "Apartee · needs attention") } else if recording_icon { tr(app, "Apartee · recording") } else { "Apartee" };
        let _ = icon.set_tooltip(Some(tip));
    }
}
