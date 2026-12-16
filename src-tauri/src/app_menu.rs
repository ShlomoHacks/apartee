//! The menu bar at the top of the screen while Apartee is the active app
//! (Apartee · Edit · Call · Prospects · Knowledge · Window · Help), and the Dock
//! icon's menu. Every item does something the app already does elsewhere; the
//! menus make it findable, in the interface language.
//!
//! Item ids start with "m." so the menu bar icon's handler (tray.rs), which
//! receives every menu event too, ignores them.
//!
//! Two kinds of refresh: `refresh` (cheap: recording state, toggles; called with
//! the menu bar icon's) and `refresh_lists` (reads the disk: recent prospects,
//! the next meeting, questions, sync, account; on changes and every minute).

use std::sync::Mutex;

use serde::Serialize;
use tauri::menu::{AboutMetadata, CheckMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::AppState;

/// The quick prompts, as in the copilot (Ask.tsx).
const LANES: [(&str, &str); 6] = [
    ("ask_next", "What should I ask next?"),
    ("answer_again", "Answer again"),
    ("concern", "Handle this concern"),
    ("competitive", "Competitive angle"),
    ("next_steps", "Next steps"),
    ("how_going", "How's the call going?"),
];

const WEBSITE: &str = "https://apartee.app";

fn lang(app: &AppHandle) -> String {
    crate::shortcut::load_prefs(&app.state::<AppState>().data_dir).ui_language
}

/// Menu text in the interface language; `{x}` placeholders are filled by the caller.
fn tr(lang: &str, en: &'static str) -> &'static str {
    // (French, Spanish): the app's own words where it has them (src/locales).
    let t: (&'static str, &'static str) = match en {
        // Menus
        "Edit" => ("Édition", "Edición"),
        "Call" => ("Appel", "Llamada"),
        "Prospects" => ("Prospects", "Clientes potenciales"),
        "Knowledge" => ("Connaissances", "Conocimiento"),
        "Window" => ("Fenêtre", "Ventana"),
        "Help" => ("Aide", "Ayuda"),
        // Apartee
        "About Apartee" => ("À propos d'Apartee", "Acerca de Apartee"),
        "Settings…" => ("Réglages…", "Ajustes…"),
        "Check for Updates…" => ("Rechercher des mises à jour…", "Buscar actualizaciones…"),
        "AI: {name}" => ("IA : {name}", "IA: {name}"),
        "No AI chosen yet" => ("Aucune IA choisie", "Ninguna IA elegida"),
        "Choose the AI…" => ("Choisir l'IA…", "Elegir la IA…"),
        "Report a problem…" => ("Signaler un problème…", "Informar de un problema…"),
        "Hide Apartee" => ("Masquer Apartee", "Ocultar Apartee"),
        "Hide Others" => ("Masquer les autres", "Ocultar otros"),
        "Show All" => ("Tout afficher", "Mostrar todo"),
        "Quit Apartee" => ("Quitter Apartee", "Salir de Apartee"),
        // Edit
        "Undo" => ("Annuler", "Deshacer"),
        "Redo" => ("Rétablir", "Rehacer"),
        "Cut" => ("Couper", "Cortar"),
        "Copy" => ("Copier", "Copiar"),
        "Paste" => ("Coller", "Pegar"),
        "Select All" => ("Tout sélectionner", "Seleccionar todo"),
        // Call
        "Start recording…" => ("Démarrer l'enregistrement…", "Empezar a grabar…"),
        "Pause" => ("Pause", "Pausar"),
        "Resume" => ("Reprendre", "Reanudar"),
        "Stop and save" => ("Arrêter et enregistrer", "Detener y guardar"),
        "Stop and save · {name}" => ("Arrêter et enregistrer · {name}", "Detener y guardar · {name}"),
        "Help me now" => ("Aide-moi", "Ayúdame"),
        "Bookmark this moment" => ("Marquer ce moment", "Marcar este momento"),
        "Take notes" => ("Prendre des notes", "Tomar notas"),
        "Ask about this call…" => ("Poser une question sur cet appel…", "Preguntar sobre esta llamada…"),
        "Quick prompts" => ("Raccourcis", "Atajos"),
        "What should I ask next?" => ("Que demander ensuite ?", "¿Qué debería preguntar ahora?"),
        "Answer again" => ("Répondre à nouveau", "Responder de nuevo"),
        "Handle this concern" => ("Répondre à cette objection", "Responder a esta objeción"),
        "Competitive angle" => ("Angle concurrentiel", "Ángulo competitivo"),
        "Next steps" => ("Prochaines étapes", "Próximos pasos"),
        "How's the call going?" => ("Comment se passe l'appel ?", "¿Cómo va la llamada?"),
        "Show copilot" => ("Afficher le copilote", "Mostrar el copiloto"),
        "Copilot in the notch" => ("Copilote dans l'encoche", "Copiloto en la muesca"),
        "Show Apartee in screen shares" => ("Afficher Apartee dans les partages d'écran", "Mostrar Apartee al compartir pantalla"),
        "Don't record calls with this prospect" => ("Ne pas enregistrer les appels avec ce prospect", "No grabar las llamadas con este prospecto"),
        "Don't record calls with {name}" => ("Ne pas enregistrer les appels avec {name}", "No grabar las llamadas con {name}"),
        // Prospects
        "New prospect…" => ("Nouveau prospect…", "Nuevo cliente potencial…"),
        "Search calls…" => ("Rechercher dans les appels…", "Buscar en las llamadas…"),
        "Prepare next call" => ("Préparer le prochain appel", "Preparar la próxima llamada"),
        "Prepare next call · {name}, {when}" => ("Préparer le prochain appel · {name}, {when}", "Preparar la próxima llamada · {name}, {when}"),
        "Prepare next call · {name}" => ("Préparer le prochain appel · {name}", "Preparar la próxima llamada · {name}"),
        "tomorrow {time}" => ("demain {time}", "mañana {time}"),
        "Recent prospects" => ("Prospects récents", "Clientes potenciales recientes"),
        "No prospects yet" => ("Aucun prospect pour l'instant", "Aún no hay clientes potenciales"),
        // Knowledge
        "Open Knowledge" => ("Ouvrir les connaissances", "Abrir el conocimiento"),
        "Unanswered questions" => ("Questions sans réponse", "Preguntas sin respuesta"),
        "Unanswered questions ({n})" => ("Questions sans réponse ({n})", "Preguntas sin respuesta ({n})"),
        // Window
        "Minimize" => ("Placer dans le Dock", "Minimizar"),
        "Zoom" => ("Réduire/agrandir", "Zoom"),
        "Apartee window" => ("Fenêtre Apartee", "Ventana de Apartee"),
        "Close Window" => ("Fermer la fenêtre", "Cerrar ventana"),
        // Help
        "Getting started" => ("Bien démarrer", "Primeros pasos"),
        "Keyboard shortcuts" => ("Raccourcis clavier", "Atajos de teclado"),
        "What we store" => ("Ce que nous conservons", "Qué guardamos"),
        "Copy diagnostics for support" => ("Copier le diagnostic pour le support", "Copiar el diagnóstico para soporte"),
        "Apartee website" => ("Site web d'Apartee", "Sitio web de Apartee"),
        // Dock
        "Open Apartee" => ("Ouvrir Apartee", "Abrir Apartee"),
        other => (other, other),
    };
    match lang {
        "fr" => t.0,
        "es" => t.1,
        _ => en,
    }
}

fn fill(s: &str, vars: &[(&str, &str)]) -> String {
    vars.iter().fold(s.to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

/// The handles needed to update items after a change.
struct Items {
    account: MenuItem<Wry>,
    sign: MenuItem<Wry>,
    status: MenuItem<Wry>,
    start: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    stop: MenuItem<Wry>,
    help: MenuItem<Wry>,
    bookmark: MenuItem<Wry>,
    notes: MenuItem<Wry>,
    ask: MenuItem<Wry>,
    quick: Submenu<Wry>,
    copilot: MenuItem<Wry>,
    notch: CheckMenuItem<Wry>,
    in_shares: CheckMenuItem<Wry>,
    dnr: CheckMenuItem<Wry>,
    new_prospect: MenuItem<Wry>,
    search: MenuItem<Wry>,
    prepare: MenuItem<Wry>,
    recent: Submenu<Wry>,
    knowledge: MenuItem<Wry>,
    questions: MenuItem<Wry>,
    welcome: MenuItem<Wry>,
}

#[derive(Default)]
pub struct MenuState(Mutex<Option<Items>>);

/// The prospect open in the main window, if any (set by the interface).
static CONTEXT: Mutex<Option<String>> = Mutex::new(None);
/// The next calendar meeting with a known prospect: (project id, prospect name, start ms).
static NEXT: Mutex<Option<(String, String, u64)>> = Mutex::new(None);
/// Recording at the last refresh: a change refreshes the lists too.
static WAS_RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn item(app: &AppHandle, id: &str, text: impl AsRef<str>, accel: Option<&str>) -> tauri::Result<MenuItem<Wry>> {
    MenuItem::with_id(app, id, text, true, accel)
}

/// Global shortcuts as accelerators, so the menu shows them the Mac way. They stay
/// global: macOS gives the key to the global shortcut first, so nothing runs twice.
fn global_accel(app: &AppHandle, which: crate::shortcut::Which) -> String {
    crate::shortcut::load_which(&app.state::<AppState>().data_dir, which)
}

fn build(app: &AppHandle) -> tauri::Result<(Menu<Wry>, Items)> {
    let l = lang(app);
    let l = l.as_str();
    let tr = |en: &'static str| tr(l, en);
    let sep = || PredefinedMenuItem::separator(app);

    // Apartee
    let about = PredefinedMenuItem::about(
        app,
        Some(tr("About Apartee")),
        Some(AboutMetadata {
            name: Some("Apartee".into()),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            copyright: Some("© 2026 Apartee".into()),
            website: Some(WEBSITE.into()),
            ..Default::default()
        }),
    )?;
    let settings = item(app, "m.settings", tr("Settings…"), Some("CmdOrCtrl+,"))?;
    // Where Mac apps keep it: under About. Opens Settings → General → Updates and checks now.
    let check_updates = item(app, "m.updates", tr("Check for Updates…"), None)?;
    let account = MenuItem::with_id(app, "m.account_line", tr("No AI chosen yet"), false, None::<&str>)?;
    let sign = item(app, "m.account", tr("Choose the AI…"), None)?;
    let quit = item(app, "m.quit", tr("Quit Apartee"), Some("CmdOrCtrl+Q"))?;
    let app_menu = Submenu::with_items(
        app,
        "Apartee",
        true,
        &[
            &about,
            &check_updates,
            &sep()?,
            &settings,
            &sep()?,
            &account,
            &sign,
            &sep()?,
            &PredefinedMenuItem::hide(app, Some(tr("Hide Apartee")))?,
            &PredefinedMenuItem::hide_others(app, Some(tr("Hide Others")))?,
            &PredefinedMenuItem::show_all(app, Some(tr("Show All")))?,
            &sep()?,
            &quit,
        ],
    )?;

    // Edit: keeps ⌘C, ⌘V, ⌘Z… working in text fields.
    let edit = Submenu::with_items(
        app,
        tr("Edit"),
        true,
        &[
            &PredefinedMenuItem::undo(app, Some(tr("Undo")))?,
            &PredefinedMenuItem::redo(app, Some(tr("Redo")))?,
            &sep()?,
            &PredefinedMenuItem::cut(app, Some(tr("Cut")))?,
            &PredefinedMenuItem::copy(app, Some(tr("Copy")))?,
            &PredefinedMenuItem::paste(app, Some(tr("Paste")))?,
            &PredefinedMenuItem::select_all(app, Some(tr("Select All")))?,
        ],
    )?;

    // Call
    use crate::shortcut::Which;
    let status = MenuItem::with_id(app, "m.status", "", false, None::<&str>)?;
    let start = item(app, "m.start", tr("Start recording…"), None)?;
    let pause = item(app, "m.pause", tr("Pause"), None)?;
    let stop = item(app, "m.stop", tr("Stop and save"), None)?;
    let help = item(app, "m.help", tr("Help me now"), Some(&global_accel(app, Which::Help))).or_else(|_| item(app, "m.help", tr("Help me now"), None))?;
    let bookmark = item(app, "m.bookmark", tr("Bookmark this moment"), Some(&global_accel(app, Which::Bookmark))).or_else(|_| item(app, "m.bookmark", tr("Bookmark this moment"), None))?;
    let ask = item(app, "m.ask", tr("Ask about this call…"), Some(crate::shortcut::ASK_KEY))?;
    let notes = item(app, "m.notes", tr("Take notes"), Some(crate::shortcut::NOTES_KEY))?;
    let lanes: Vec<MenuItem<Wry>> = LANES.iter().map(|(id, en)| item(app, &format!("m.lane.{id}"), tr(en), None)).collect::<tauri::Result<_>>()?;
    let lane_refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = lanes.iter().map(|i| i as &dyn tauri::menu::IsMenuItem<Wry>).collect();
    let quick = Submenu::with_items(app, tr("Quick prompts"), true, &lane_refs)?;
    let copilot = item(app, "m.copilot", tr("Show copilot"), Some(&global_accel(app, Which::Copilot))).or_else(|_| item(app, "m.copilot", tr("Show copilot"), None))?;
    let notch = CheckMenuItem::with_id(app, "m.notch", tr("Copilot in the notch"), true, false, None::<&str>)?;
    let in_shares = CheckMenuItem::with_id(app, "m.in_shares", tr("Show Apartee in screen shares"), true, false, None::<&str>)?;
    let dnr = CheckMenuItem::with_id(app, "m.dnr", tr("Don't record calls with this prospect"), false, false, None::<&str>)?;
    let call = Submenu::with_items(
        app,
        tr("Call"),
        true,
        &[
            &status,
            &sep()?,
            &start,
            &pause,
            &stop,
            &sep()?,
            &help,
            &quick,
            &ask,
            &notes,
            &bookmark,
            &sep()?,
            &copilot,
            &notch,
            &in_shares,
            &sep()?,
            &dnr,
        ],
    )?;

    // Prospects
    let new_prospect = item(app, "m.new_prospect", tr("New prospect…"), Some("CmdOrCtrl+N"))?;
    let search = item(app, "m.search", tr("Search calls…"), Some("CmdOrCtrl+F"))?;
    let prepare = item(app, "m.prepare", tr("Prepare next call"), None)?;
    let recent = Submenu::with_items(app, tr("Recent prospects"), true, &[])?;
    let prospects = Submenu::with_items(app, tr("Prospects"), true, &[&new_prospect, &search, &sep()?, &prepare, &sep()?, &recent])?;

    // Knowledge
    let knowledge = item(app, "m.knowledge", tr("Open Knowledge"), None)?;
    let questions = item(app, "m.questions", tr("Unanswered questions"), None)?;
    let knowledge_menu = Submenu::with_items(app, tr("Knowledge"), true, &[&knowledge, &questions])?;

    // Window
    let window = Submenu::with_items(
        app,
        tr("Window"),
        true,
        &[
            &PredefinedMenuItem::minimize(app, Some(tr("Minimize")))?,
            &PredefinedMenuItem::maximize(app, Some(tr("Zoom")))?,
            &sep()?,
            &item(app, "m.show", tr("Apartee window"), Some("CmdOrCtrl+0"))?,
            &PredefinedMenuItem::close_window(app, Some(tr("Close Window")))?,
        ],
    )?;

    // Help
    let welcome = item(app, "m.welcome", tr("Getting started"), None)?;
    let shortcuts = item(app, "m.shortcuts", tr("Keyboard shortcuts"), None)?;
    let privacy = item(app, "m.privacy", tr("What we store"), None)?;
    let help_menu = Submenu::with_items(
        app,
        tr("Help"),
        true,
        &[
            &welcome,
            &shortcuts,
            &privacy,
            &sep()?,
            &item(app, "m.report", tr("Report a problem…"), None)?,
            &item(app, "m.diagnostics", tr("Copy diagnostics for support"), None)?,
            &sep()?,
            &item(app, "m.website", tr("Apartee website"), None)?,
        ],
    )?;

    let menu = Menu::with_items(app, &[&app_menu, &edit, &call, &prospects, &knowledge_menu, &window, &help_menu])?;
    #[cfg(target_os = "macos")]
    {
        // macOS adds the open windows to Window, and a search field to Help.
        let _ = window.set_as_windows_menu_for_nsapp();
        let _ = help_menu.set_as_help_menu_for_nsapp();
    }
    let items = Items {
        account,
        sign,
        status,
        start,
        pause,
        stop,
        help,
        bookmark,
        notes,
        ask,
        quick,
        copilot,
        notch,
        in_shares,
        dnr,
        new_prospect,
        search,
        prepare,
        recent,
        knowledge,
        questions,
        welcome,
    };
    Ok((menu, items))
}

/// Build the menu and put it in place (at launch, and when the interface language changes).
pub fn install(app: &AppHandle) {
    match build(app) {
        Ok((menu, items)) => {
            if let Err(e) = app.set_menu(menu) {
                log::error!("app menu: {e}");
                return;
            }
            if app.try_state::<MenuState>().is_none() {
                app.manage(MenuState::default());
            }
            *app.state::<MenuState>().0.lock().unwrap() = Some(items);
            refresh_lists(app);
            refresh(app);
        }
        Err(e) => log::error!("app menu: {e}"),
    }
}

/// The prospect open in the main window changed.
pub fn set_context(app: &AppHandle, project_id: Option<String>) {
    *CONTEXT.lock().unwrap() = project_id;
    refresh(app);
}

/// Recording state, toggles and what depends on the open prospect. Cheap.
pub fn refresh(app: &AppHandle) {
    let Some(menu) = app.try_state::<MenuState>() else { return };
    let state = app.state::<AppState>();
    let recording = state.writer.lock().unwrap().as_ref().map(|w| w.meta());
    let paused = crate::is_paused(&state);
    let copilot = state.copilot.lock().unwrap().is_some();
    let on = recording.is_some();
    let l = lang(app);
    let l = l.as_str();
    let prefs = crate::copilot_window::load_prefs(&state.data_dir);
    let context = CONTEXT.lock().unwrap().clone();
    let context_project = context.as_deref().and_then(|id| state.store.get_project(id).ok());
    let next = NEXT.lock().unwrap().clone();
    {
        let guard = menu.0.lock().unwrap();
        let Some(m) = guard.as_ref() else { return };
        let _ = m.status.set_text(crate::tray::status_line(app));
        let _ = m.start.set_enabled(!on);
        let _ = m.pause.set_enabled(on);
        let _ = m.pause.set_text(tr(l, if paused { "Resume" } else { "Pause" }));
        let _ = m.stop.set_enabled(on);
        let _ = m.stop.set_text(match &recording {
            Some(r) => fill(tr(l, "Stop and save · {name}"), &[("name", &state.store.get_project(&r.project_id).map(|p| p.name).unwrap_or_default())]),
            None => tr(l, "Stop and save").into(),
        });
        let live = on && copilot && !paused;
        let _ = m.help.set_enabled(live);
        let _ = m.quick.set_enabled(live);
        let _ = m.ask.set_enabled(on && copilot);
        let _ = m.bookmark.set_enabled(on);
        let _ = m.notes.set_enabled(on);
        let _ = m.copilot.set_enabled(true);
        let _ = m.notch.set_checked(prefs.placement == "notch");
        let _ = m.in_shares.set_checked(prefs.in_shares);
        // While recording, the main window shows the live call only: no other page. Settings
        // has its own window, so it stays open to change during a call.
        for i in [&m.sign, &m.new_prospect, &m.search, &m.knowledge, &m.questions, &m.welcome] {
            let _ = i.set_enabled(!on);
        }
        let _ = m.recent.set_enabled(!on);
        let _ = m.prepare.set_enabled(!on && (next.is_some() || context_project.is_some()));
        let _ = m.prepare.set_text(match (&next, &context_project) {
            (Some((_, name, start)), _) => fill(tr(l, "Prepare next call · {name}, {when}"), &[("name", name), ("when", &when(l, *start))]),
            (None, Some(p)) => fill(tr(l, "Prepare next call · {name}"), &[("name", &p.name)]),
            _ => tr(l, "Prepare next call").into(),
        });
        let _ = m.dnr.set_enabled(!on && context_project.is_some());
        let _ = m.dnr.set_checked(context_project.as_ref().is_some_and(|p| p.do_not_record));
        let _ = m.dnr.set_text(match &context_project {
            Some(p) => fill(tr(l, "Don't record calls with {name}"), &[("name", &p.name)]),
            None => tr(l, "Don't record calls with this prospect").into(),
        });
    }
    if WAS_RECORDING.swap(on, std::sync::atomic::Ordering::SeqCst) != on {
        refresh_lists(app);
    }
}

/// "14:30", "2:30 PM", or "tomorrow 09:00": the time of a meeting in the next two days.
fn when(lang: &str, start_ms: u64) -> String {
    let now = crate::store::now_ms();
    let today = crate::calendar::local_day_start(now);
    let (day, since_midnight) = if start_ms >= today + 86_400_000 { (1, start_ms - today - 86_400_000) } else { (0, start_ms.saturating_sub(today)) };
    let minutes = since_midnight / 60_000;
    let (h, m) = (minutes / 60 % 24, minutes % 60);
    let time = if lang == "en" {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    } else {
        format!("{h:02}:{m:02}")
    };
    if day == 0 {
        time
    } else {
        fill(tr(lang, "tomorrow {time}"), &[("time", &time)])
    }
}

/// The next meeting in the next two days whose attendees match a prospect.
fn next_meeting(state: &AppState) -> Option<(String, String, u64)> {
    if !crate::calendar::readable() {
        return None;
    }
    let prefs = crate::calls::load_prefs(&state.data_dir);
    let now = crate::store::now_ms();
    let account: Option<String> = None;
    let projects: Vec<(String, String)> = state.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
    crate::calendar::events(now.saturating_sub(10 * 60_000), now + 2 * 86_400_000, prefs.calendars.as_deref())
        .into_iter()
        .filter(|e| e.end_ms > now)
        .find_map(|e| {
            let own = crate::calls::own_domains(&e, account.as_deref());
            let ext = crate::calls::external_domains(&e, &own);
            let id = crate::calls::prospect_for(&ext, &prefs.domains, &projects)?;
            let name = projects.iter().find(|(p, _)| *p == id)?.1.clone();
            Some((id, name, e.start_ms))
        })
}

/// Recent prospects, the next meeting, open questions, knowledge sync and the account.
pub fn refresh_lists(app: &AppHandle) {
    let Some(menu) = app.try_state::<MenuState>() else { return };
    let state = app.state::<AppState>();
    let l = lang(app);
    let l = l.as_str();
    *NEXT.lock().unwrap() = next_meeting(&state);

    let mut projects = state.store.list_projects();
    projects.sort_by_key(|p| std::cmp::Reverse(p.last_recording_at.unwrap_or(0).max(p.project.created_at)));
    let open_questions = crate::get_overview(app.state()).open_questions;
    let ai = crate::current_provider(&state).map(|p| p.label());

    {
        let guard = menu.0.lock().unwrap();
        let Some(m) = guard.as_ref() else { return };
        // Recent prospects: rebuilt each time.
        if let Ok(old) = m.recent.items() {
            for i in old {
                let _ = match &i {
                    MenuItemKind::MenuItem(x) => m.recent.remove(x),
                    MenuItemKind::Submenu(x) => m.recent.remove(x),
                    MenuItemKind::Predefined(x) => m.recent.remove(x),
                    MenuItemKind::Check(x) => m.recent.remove(x),
                    MenuItemKind::Icon(x) => m.recent.remove(x),
                };
            }
        }
        if projects.is_empty() {
            if let Ok(none) = MenuItem::with_id(app, "m.none", tr(l, "No prospects yet"), false, None::<&str>) {
                let _ = m.recent.append(&none);
            }
        }
        for p in projects.iter().take(5) {
            if let Ok(i) = MenuItem::with_id(app, format!("m.project.{}", p.project.id), &p.project.name, true, None::<&str>) {
                let _ = m.recent.append(&i);
            }
        }

        let _ = m.questions.set_text(if open_questions > 0 {
            fill(tr(l, "Unanswered questions ({n})"), &[("n", &open_questions.to_string())])
        } else {
            tr(l, "Unanswered questions").into()
        });

        let _ = m.account.set_text(match &ai {
            Some(name) => fill(tr(l, "AI: {name}"), &[("name", name)]),
            None => tr(l, "No AI chosen yet").into(),
        });
    }
    #[cfg(target_os = "macos")]
    dock::remember_next(app);
}

/// Refresh the lists every minute (sync times, the next meeting, questions).
pub fn start_timer(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            // Prospects from upcoming meetings with other companies (on by default).
            crate::auto_prospects(&app);
            // Not during a recording: the lists read every call ever recorded (the open
            // questions), and the live call's files change all the time, so nothing is reused.
            // They're refreshed when the recording stops.
            let recording = app.state::<crate::AppState>().writer.lock().unwrap().is_some();
            if !recording {
                refresh_lists(&app);
            }
            refresh(&app);
        }
    });
}

/// What the main window should do: open a page, a prospect, the new prospect field…
#[derive(Serialize, Clone)]
struct Nav<'a> {
    action: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section: Option<&'a str>,
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn nav(app: &AppHandle, action: &str, id: Option<String>, section: Option<&str>) {
    show_main(app);
    let _ = app.emit_to("main", "menu", Nav { action, id, section });
}

/// The Settings window's title, in the interface language ("Settings…" without the dots).
pub fn settings_title(app: &AppHandle) -> String {
    tr(&lang(app), "Settings…").trim_end_matches('…').to_string()
}

/// The main window restarts the welcome tour and comes forward.
pub fn show_welcome(app: &AppHandle) {
    nav(app, "welcome", None, None);
}

fn open_url(app: &AppHandle, url: &str) {
    use tauri_plugin_opener::OpenerExt;
    if let Err(e) = app.opener().open_url(url, None::<&str>) {
        log::warn!("open {url}: {e}");
    }
}

pub fn handle(app: &AppHandle, id: &str) {
    let Some(id) = id.strip_prefix("m.") else { return };
    let state = app.state::<AppState>();
    match id {
        "settings" => crate::settings_window::show(app, None, None),
        // The Updates row shows the check as it goes (checking, ready to install, up to date).
        "updates" => {
            crate::settings_window::show(app, Some("general"), Some("Updates"));
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                crate::updates::check_now(&app).await;
            });
        }
        "account" => crate::settings_window::show(app, Some("ai"), None),
        "report" => crate::tray::handle(app, "support"),
        "quit" => crate::quit(app),
        // The same as the menu bar icon's.
        "start" | "pause" | "stop" | "help" | "support" => crate::tray::handle(app, id),
        "bookmark" => {
            if let Err(e) = crate::bookmark_now(app) {
                log::info!("bookmark from the menu: {e}");
            }
        }
        "ask" => {
            crate::copilot_window::show(app);
            if let Some(w) = app.get_webview_window("copilot") {
                let _ = w.set_focus();
            }
            let _ = app.emit("copilot-ask-focus", ());
        }
        "notes" => crate::open_notes(app),
        "copilot" => crate::copilot_window::show(app),
        "notch" => {
            let notch = crate::copilot_window::load_prefs(&state.data_dir).placement != "notch";
            let _ = crate::set_copilot_window_pref(app.clone(), app.state(), "placement".into(), serde_json::json!(if notch { "notch" } else { "floating" }));
            refresh(app);
        }
        "in_shares" => {
            let on = !crate::copilot_window::load_prefs(&state.data_dir).in_shares;
            let _ = crate::set_copilot_window_pref(app.clone(), app.state(), "in_shares".into(), serde_json::json!(on));
            refresh(app);
        }
        "dnr" => {
            let Some(pid) = CONTEXT.lock().unwrap().clone() else { return };
            let on = !state.store.get_project(&pid).map(|p| p.do_not_record).unwrap_or(false);
            if let Err(e) = state.store.set_do_not_record(&pid, on) {
                log::warn!("don't record from the menu: {e}");
            }
            let _ = app.emit_to("main", "menu", Nav { action: "project_changed", id: Some(pid), section: None });
            refresh(app);
        }
        "new_prospect" => nav(app, "new_prospect", None, None),
        "search" => nav(app, "search", None, None),
        "prepare" => {
            let target = NEXT.lock().unwrap().as_ref().map(|n| n.0.clone()).or_else(|| CONTEXT.lock().unwrap().clone());
            if let Some(pid) = target {
                nav(app, "prepare", Some(pid), None);
            }
        }
        "knowledge" => nav(app, "knowledge", None, None),
        "questions" => nav(app, "questions", None, None),
        "show" => show_main(app),
        "welcome" => nav(app, "welcome", None, None),
        "shortcuts" => crate::settings_window::show(app, Some("shortcuts"), None),
        "privacy" => crate::settings_window::show(app, Some("privacy"), None),
        "diagnostics" => {
            crate::copilot_window::copy_text(&diagnostics(app));
        }
        "website" => open_url(app, WEBSITE),
        other => {
            if let Some(pid) = other.strip_prefix("project.") {
                nav(app, "project", Some(pid.to_string()), None);
            } else {
                for (lane, _) in LANES {
                    if other.strip_prefix("lane.") == Some(lane) {
                        crate::copilot_window::show(app);
                        let _ = app.emit_to("copilot", "menu-quick-prompt", lane);
                    }
                }
            }
        }
    }
}

/// What support needs to know about this Mac, never what was said or who with.
fn diagnostics(app: &AppHandle) -> String {
    let state = app.state::<AppState>();
    let macos = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let ai = match crate::current_provider(&state) {
        Some(crate::copilot::Provider::Anthropic { model, .. }) => format!("Anthropic ({model})"),
        Some(crate::copilot::Provider::OpenAi { model, local: true, .. }) => format!("local server ({model})"),
        Some(crate::copilot::Provider::OpenAi { model, .. }) => format!("OpenAI-compatible service ({model})"),
        None => "none chosen".into(),
    };
    let engine = if crate::models::missing_bytes(&state.models_dir) == 0 { "installed" } else { "downloading" };
    format!(
        "Apartee {} ({})\nmacOS {macos} · {}\nAI: {ai}\nSpeech engine: {engine}\nInterface: {}",
        env!("CARGO_PKG_VERSION"),
        if cfg!(debug_assertions) { "development build" } else { "release" },
        std::env::consts::ARCH,
        lang(app),
    )
}

/// The Dock icon's menu (right-click): start or stop, the copilot, the next meeting.
/// Tauri has no Dock menu, so this answers AppKit's `applicationDockMenu:` itself; macOS
/// adds Options, Show All Windows, Hide and Quit below.
#[cfg(target_os = "macos")]
mod dock {
    use std::sync::{Mutex, OnceLock};

    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{msg_send, sel};
    use objc2_foundation::NSString;
    use tauri::{AppHandle, Manager};

    use super::{tr, NEXT};
    use crate::AppState;

    static APP: OnceLock<AppHandle> = OnceLock::new();
    /// The next meeting's label, worked out off the main thread (the Dock asks on it).
    static NEXT_LABEL: Mutex<Option<String>> = Mutex::new(None);

    pub fn remember_next(app: &AppHandle) {
        let l = super::lang(app);
        *NEXT_LABEL.lock().unwrap() = NEXT.lock().unwrap().as_ref().map(|(_, name, start)| super::fill(tr(&l, "Prepare next call · {name}, {when}"), &[("name", name), ("when", &super::when(&l, *start))]));
    }

    /// Tags of the Dock menu's items, mapped to the app menu's ids.
    const ACTIONS: [&str; 5] = ["m.start", "m.stop", "m.copilot", "m.prepare", "m.show"];

    fn entries(app: &AppHandle) -> Vec<(String, isize, bool)> {
        let state = app.state::<AppState>();
        let l = super::lang(app);
        let l = l.as_str();
        let on = state.writer.lock().map(|w| w.is_some()).unwrap_or(false);
        let mut out = vec![(crate::tray::status_line(app), -1, false), (String::new(), -2, false)];
        if on {
            out.push((tr(l, "Stop and save").into(), 1, true));
            out.push((tr(l, "Show copilot").into(), 2, true));
        } else {
            out.push((tr(l, "Start recording…").into(), 0, true));
            if let Some(next) = NEXT_LABEL.lock().unwrap().clone() {
                out.push((next, 3, true));
            }
        }
        out.push((String::new(), -2, false));
        out.push((tr(l, "Open Apartee").into(), 4, true));
        out
    }

    extern "C-unwind" fn picked(_this: *mut AnyObject, _cmd: Sel, sender: *mut AnyObject) {
        let Some(app) = APP.get() else { return };
        // SAFETY: `sender` is the NSMenuItem that was chosen.
        let tag: isize = unsafe { msg_send![sender, tag] };
        if let Some(id) = usize::try_from(tag).ok().and_then(|i| ACTIONS.get(i)) {
            super::handle(app, id);
        }
    }

    fn target() -> *mut AnyObject {
        static TARGET: OnceLock<usize> = OnceLock::new();
        *TARGET.get_or_init(|| {
            let class = match AnyClass::get(c"NSObject").and_then(|base| ClassBuilder::new(c"AparteeDockTarget", base)) {
                Some(mut b) => {
                    // SAFETY: one object argument, no return value, like an action.
                    unsafe { b.add_method(sel!(picked:), picked as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)) };
                    b.register()
                }
                None => AnyClass::get(c"AparteeDockTarget").expect("dock target class"),
            };
            // SAFETY: a plain NSObject subclass; kept for the life of the app.
            let obj: *mut AnyObject = unsafe { msg_send![class, new] };
            obj as usize
        }) as *mut AnyObject
    }

    extern "C-unwind" fn dock_menu(_this: *mut AnyObject, _cmd: Sel, _sender: *mut AnyObject) -> *mut AnyObject {
        let Some(app) = APP.get() else { return std::ptr::null_mut() };
        let (Some(menu_class), Some(item_class)) = (AnyClass::get(c"NSMenu"), AnyClass::get(c"NSMenuItem")) else { return std::ptr::null_mut() };
        // SAFETY: AppKit objects made and used on the main thread (AppKit asks for this
        // menu there); the menu is autoreleased, as AppKit expects.
        unsafe {
            let menu: *mut AnyObject = msg_send![menu_class, new];
            let _: () = msg_send![menu, setAutoenablesItems: Bool::NO];
            let empty = NSString::from_str("");
            for (title, tag, enabled) in entries(app) {
                if tag == -2 {
                    let sep: *mut AnyObject = msg_send![item_class, separatorItem];
                    let _: () = msg_send![menu, addItem: sep];
                    continue;
                }
                let title = NSString::from_str(&title);
                let item: *mut AnyObject = msg_send![item_class, alloc];
                let item: *mut AnyObject = msg_send![item, initWithTitle: &*title, action: sel!(picked:), keyEquivalent: &*empty];
                let _: () = msg_send![item, setTag: tag];
                if tag >= 0 {
                    let _: () = msg_send![item, setTarget: target()];
                }
                let _: () = msg_send![item, setEnabled: Bool::new(enabled)];
                let _: () = msg_send![menu, addItem: item];
                let _: () = msg_send![item, release];
            }
            msg_send![menu, autorelease]
        }
    }

    /// Answer `applicationDockMenu:` on the app's delegate. On the main thread.
    pub fn install(app: &AppHandle) {
        let _ = APP.set(app.clone());
        let _ = app.run_on_main_thread(|| {
            let Some(ns_app_class) = AnyClass::get(c"NSApplication") else { return };
            // SAFETY: main thread; the delegate is Tauri's, alive for the life of the app.
            // The method is added only if the delegate doesn't have one, and the delegate
            // is set again so AppKit notices the new method.
            unsafe {
                let ns_app: *mut AnyObject = msg_send![ns_app_class, sharedApplication];
                let delegate: *mut AnyObject = msg_send![ns_app, delegate];
                if delegate.is_null() {
                    log::warn!("dock menu: no app delegate");
                    return;
                }
                let class = objc2::ffi::object_getClass(delegate) as *mut AnyClass;
                let imp: objc2::runtime::Imp = std::mem::transmute(dock_menu as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject);
                let added = objc2::ffi::class_addMethod(class, sel!(applicationDockMenu:), imp, c"@@:@".as_ptr());
                if added.as_bool() {
                    let _: () = msg_send![ns_app, setDelegate: delegate];
                } else {
                    log::warn!("dock menu: the app delegate already has one");
                }
            }
        });
    }
}

/// The Dock menu (macOS only).
pub fn install_dock(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    dock::install(app);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_menu_word() {
        let words = [
            "Edit", "Call", "Knowledge", "Window", "Help", "About Apartee", "Check for Updates…", "Settings…", "Quit Apartee", "Start recording…", "Stop and save · {name}", "Quick prompts",
            "New prospect…", "Search calls…", "Prepare next call · {name}, {when}", "Recent prospects", "Open Knowledge", "Unanswered questions ({n})", "Choose the AI…",
            "AI: {name}", "No AI chosen yet", "Report a problem…", "Getting started", "Keyboard shortcuts", "What we store", "Copy diagnostics for support", "Apartee website", "Don't record calls with {name}",
        ];
        for lang in ["fr", "es"] {
            for w in words {
                assert_ne!(tr(lang, w), w, "{lang}: {w}");
            }
        }
        for (_, en) in LANES {
            assert_ne!(tr("fr", en), en);
        }
        assert_eq!(tr("en", "Edit"), "Edit");
    }

    #[test]
    fn placeholders_are_kept_in_every_language() {
        for en in ["Stop and save · {name}", "Don't record calls with {name}", "Unanswered questions ({n})", "AI: {name}", "Prepare next call · {name}, {when}", "tomorrow {time}"] {
            let holes: Vec<&str> = en.split('{').skip(1).map(|s| s.split('}').next().unwrap()).collect();
            for lang in ["fr", "es"] {
                for h in &holes {
                    assert!(tr(lang, en).contains(&format!("{{{h}}}")), "{lang}: {en}");
                }
            }
        }
        assert_eq!(fill("a {n} b", &[("n", "3")]), "a 3 b");
    }
}
