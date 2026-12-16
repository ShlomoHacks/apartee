//! Apartee: a Mac copilot for sales demos.

mod answer_check;
mod app_menu;
mod asks;
mod asr;
mod attention;
mod awake;
mod ask;
mod audio;
mod calendar;
mod calls;
mod closer;
mod display;
mod battlecards;
mod checklist;
mod coaching;
mod consent;
mod mastery;
mod mcp;
mod convert;
mod copilot;
mod copilot_window;
mod dryrun;
mod echo;
mod echo_gate;
mod gcal;
mod inactivity;
mod listen;
mod models;
mod nemotron;
mod notch;
mod nudges;
mod onboarding;
mod permissions;
mod popups;
mod settings_window;
mod gitbook;
mod glossary;
mod insights;
mod export;
mod followups;
mod prepare;
mod trends;
mod profile;
mod prompts;
mod recap;
mod knowledge;
mod semantic;
mod settings;
mod perf;
mod speakers;
mod speaker_check;
mod shortcut;
mod store;
mod style;
mod voice;
mod support;
mod tray;
mod updates;
mod vad;
mod vault;
mod voiceprint;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

use copilot::{Copilot, CopilotConfig};
use listen::{Asr, ListenConfig, ListenSession};

struct AppState {
    data_dir: PathBuf,
    models_dir: PathBuf,
    /// The knowledge folder.
    personal_knowledge_dir: PathBuf,
    asr: Asr,
    asr_loading: Mutex<bool>,
    session: Mutex<Option<ListenSession>>,
    copilot: Mutex<Option<Copilot>>,
    store: store::Store,
    /// The recording being written, while listening.
    writer: Mutex<Option<Arc<store::RecordingWriter>>>,
    /// The live recording's checklist.
    checklist: Mutex<Option<Arc<Mutex<checklist::LiveChecklist>>>>,
    /// Speaker separation model, loaded in the background when installed and on.
    diarizer: speakers::SharedDiarizer,
    diarizer_loading: Mutex<bool>,
    /// Names given to voices in the live recording.
    speaker_names: Mutex<speakers::SpeakerNames>,
    /// People listed in the prospect brief of the live recording (to complete names).
    session_attendees: Mutex<Vec<String>>,
    /// Known voices (voiceprints of people named on earlier calls, and your team).
    voices: Mutex<voiceprint::Gallery>,
    /// Pauses of the live recording: (paused since, total paused ms), so
    /// bookmarks line up with the transcript's clock.
    pause_clock: Mutex<(Option<u64>, u64)>,
    /// The live recording's activity clock ("Are you still there?"), while recording.
    inactivity: Mutex<Option<inactivity::Watch>>,
    /// Meaning-based search model, loaded when installed and on.
    embedder: Mutex<Option<Arc<semantic::Embedder>>>,
    embedder_loading: Mutex<bool>,
    /// Knowledge (re)indexing: running, and asked again while running.
    indexing: std::sync::atomic::AtomicBool,
    index_again: std::sync::atomic::AtomicBool,
    downloading: Mutex<bool>,
    /// A call seen on this Mac (build plan, card 6.1), with its calendar event and prospect.
    call: Mutex<Option<calls::Detected>>,
    /// The "Start Apartee?" card on screen (card 6.6), and the calls the rep said "Not this one" to.
    call_card: Mutex<Option<CallCardView>>,
    /// "Not this one", by call or event occurrence, with when (forgotten after a day, audit B.3).
    dismissed_calls: Mutex<std::collections::HashMap<String, u64>>,
    /// The recording was started by call detection ("Start automatically"): it stops when the call ends.
    auto_started: std::sync::atomic::AtomicBool,
    /// A start requested by a detected call (card or "Start automatically"): becomes
    /// `auto_started` only once that start succeeds (audit A.13). Taken by the next start.
    pending_auto: Mutex<Option<bool>>,
    /// Listen mode, then "Join": the rep's microphone is on now (audit B.11).
    mic_joined: std::sync::atomic::AtomicBool,
    /// The live recording is paused. Kept apart from the session so the menu bar never
    /// waits on the session lock (held while a call starts or the mic switches): the
    /// main thread froze on it (hang reports of 15 Nov 2026).
    paused: std::sync::atomic::AtomicBool,
    /// The calendar card a start was asked from, then the one the recording came from: when
    /// that meeting's call is detected, the recording ends with the call (audit B.10).
    pending_card: Mutex<Option<String>>,
    recording_card: Mutex<Option<String>>,
    /// "Needs attention" during a recording (cards 4.1, 4.2): no call audio, mic silent, AI limit.
    attention: Mutex<attention::Attention>,
    /// The consent reminder of the recording in progress, until the rep closes it (build plan, card 1.1).
    consent: Mutex<Option<consent::Card>>,
    /// "Answers wait for the notice": true until the rep presses Done or Copy notice.
    consent_wait: std::sync::atomic::AtomicBool,
    /// Fixes the glossary's words in the live recording's lines.
    corrector: Mutex<Arc<glossary::Corrector>>,
}

impl AppState {
    /// The knowledge the copilot uses.
    fn knowledge_dir(&self) -> PathBuf {
        self.personal_knowledge_dir.clone()
    }

    /// The glossary the user keeps.
    fn glossary(&self) -> glossary::GlossaryFile {
        glossary::GlossaryFile::new(self.data_dir.join("glossary.json"))
    }

    /// Terms found on their own: battlecard names, product names and
    /// abbreviations in the knowledge base, and (for a project) the people,
    /// tools and competitors of its brief and profile.
    /// (names matched by sound too, terms from the knowledge base matched by spelling).
    fn found_terms(&self, project_id: Option<&str>) -> (Vec<String>, glossary::Mined) {
        let files = knowledge::Knowledge::new(&self.knowledge_dir()).files_with_text();
        let mut out = battlecards::Deck::from_files(&files).names();
        if let Some(project_id) = project_id {
            if let Ok(p) = self.store.get_project(project_id) {
                out.extend(glossary::name_in(&p.name));
            }
            if let Some((_, brief)) = self.store.load_prospect(project_id) {
                out.extend(speakers::attendees(&brief).iter().filter_map(|a| glossary::name_in(a)));
            }
            if let Some(p) = self.store.load_profile(project_id) {
                for item in p.stakeholders.iter().chain(&p.tools).chain(&p.competitors) {
                    out.extend(glossary::name_in(item));
                }
            }
        }
        let mined = glossary::terms_in_text(&files.into_iter().map(|(_, t)| t).collect::<Vec<_>>(), glossary::dictionary().as_deref());
        let mut seen = std::collections::HashSet::new();
        out.retain(|t| seen.insert(t.to_lowercase()));
        (out, mined)
    }

    /// The corrector for a call in this project, in this language: the user's glossary,
    /// then what was found.
    fn make_corrector(&self, project_id: Option<&str>, language: &str) -> glossary::Corrector {
        let (names, mined) = self.found_terms(project_id);
        let file = self.glossary();
        let terms = file.load();
        let off = file.load_off();
        glossary::Corrector::from(glossary::Sources { glossary: &terms, names: &names, mined, off: &off, dictionary: glossary::dictionary(), language })
    }

    /// Rebuild the live recording's corrector (a glossary changed).
    fn refresh_corrector(&self) {
        let live = self.writer.lock().unwrap().as_ref().map(|w| w.meta());
        if let Some(m) = live {
            *self.corrector.lock().unwrap() = Arc::new(self.make_corrector(Some(&m.project_id), &m.language));
        }
    }
}

#[derive(Serialize)]
struct Status {
    models_installed: bool,
    missing_bytes: u64,
    downloading: bool,
    asr_ready: bool,
    listening: bool,
    copilot_active: bool,
    recording: Option<store::RecordingMeta>,
    paused: bool,
    /// The microphone is on (Call mode, or joined from Listen mode).
    mic_on: bool,
    /// Voices on the call audio are being separated.
    separating_speakers: bool,
    /// A 1-on-1 call: voices aren't separated, and can be (`separate_speakers_now`).
    one_on_one: bool,
}

#[tauri::command(async)]
fn get_status(state: State<'_, AppState>) -> Status {
    // One lock per statement: a lock taken inside a struct literal is held
    // until the whole literal is built, and `is_paused` locks the session again.
    let (listening, mic_on, separating_speakers, one_on_one) = {
        let s = state.session.lock().unwrap();
        (
            s.is_some(),
            s.as_ref().map(|x| x.mic_on()).unwrap_or(false),
            s.as_ref().map(|x| x.separates_speakers()).unwrap_or(false),
            s.as_ref().map(|x| x.separation_held()).unwrap_or(false),
        )
    };
    let paused = is_paused(&state);
    let copilot_active = state.copilot.lock().unwrap().is_some();
    let recording = state.writer.lock().unwrap().as_ref().map(|w| w.meta());
    let downloading = *state.downloading.lock().unwrap();
    let asr_ready = state.asr.lock().map(|a| a.is_some()).unwrap_or(false);
    let missing = models::missing_bytes(&state.models_dir);
    Status {
        // Calls can start once speech recognition is here; optional models may still be
        // downloading (an update that changes the search model never blocks calls).
        models_installed: models::required_installed(&state.models_dir),
        missing_bytes: missing,
        downloading,
        asr_ready,
        listening,
        copilot_active,
        recording,
        paused,
        mic_on,
        separating_speakers,
        one_on_one,
    }
}

/// Download everything the app needs (only when the user asks, at setup), then load it.
#[tauri::command]
async fn download_models(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    {
        let mut d = state.downloading.lock().unwrap();
        if *d {
            return Err("download already in progress".into());
        }
        *d = true;
    }
    let dir = state.models_dir.clone();
    let app2 = app.clone();
    let app3 = app.clone();
    let dir2 = dir.clone();
    let result = models::download_missing(
        &dir,
        move |p| {
            let _ = app2.emit("download-progress", p);
        },
        // Speech recognition loads as soon as its files are in (pilot audit MAC-2): the speaker
        // models come after, and a failure there never leaves calls unable to start.
        move |_| {
            if models::required_installed(&dir2) {
                load_asr(app3.clone());
            }
        },
    )
    .await;
    *state.downloading.lock().unwrap() = false;
    if models::required_installed(&dir) {
        load_asr(app.clone());
    }
    if let Err(e) = &result {
        // Said wherever the download shows (audit F.9), not only to whoever started it.
        log::warn!("engine download failed: {e:#}");
        let _ = app.emit("download-error", format!("{e:#}"));
    }
    result.map_err(|e| format!("{e:#}"))?;
    // Speaker separation and search load when a call is coming (audit A.5).
    Ok(())
}

#[tauri::command(async)]
fn list_microphones() -> Vec<String> {
    audio::mic::list_microphones()
}

/// The Mac's microphones and outputs, with what kind each is (AirPods, headphones...).
#[tauri::command(async)]
fn audio_devices() -> audio::devices::AudioDevices {
    audio::devices::list()
}

/// Switch the Mac's microphone or output (the call app on "Same as system" follows).
/// During a call with the microphone on, Apartee's microphone moves to it at once.
#[tauri::command(async)]
fn set_audio_device(app: AppHandle, uid: String, input: bool) -> Result<audio::devices::AudioDevices, String> {
    audio::devices::set_default(&uid, input).map_err(err)?;
    if input {
        let state = app.state::<AppState>();
        // Take the microphone out under the lock, stop it outside (as leave_call does),
        // then start it again on the new default.
        let taken = {
            let mut session = state.session.lock().unwrap();
            match session.as_mut() {
                Some(s) if s.mic_on() => Some(s.take_mic()),
                _ => None,
            }
        };
        if let Some((mic, thread)) = taken {
            listen::stop_mic(mic, thread);
            let mut session = state.session.lock().unwrap();
            if let Some(s) = session.as_mut() {
                if let Err(e) = s.join_mic(None) {
                    log::error!("microphone not restarted on the new device: {e:#}");
                    drop(session);
                    state.mic_joined.store(false, std::sync::atomic::Ordering::SeqCst);
                    let _ = app.emit("mic", false);
                    return Err(format!("{e:#}"));
                }
            }
        }
    }
    let devices = audio::devices::list();
    let _ = app.emit("audio-devices", &devices);
    Ok(devices)
}

#[derive(Serialize)]
struct SettingsView {
    /// The AI as chosen (`ai.json`), and which keys are saved.
    ai: settings::AiPrefs,
    has_anthropic_key: bool,
    has_compatible_key: bool,
    /// The chosen AI is ready to use (a local server, or a service with its key).
    has_api_key: bool,
    /// "On this Mac · llama3.2", "Anthropic · claude-haiku-5-5"…, or empty when none is ready.
    provider_label: String,
    /// Knowledge files and learned answers.
    knowledge: knowledge::Summary,
    /// This app's version, for Settings → About.
    app_version: &'static str,
}

/// The message when no AI is available for a request.
fn no_provider() -> &'static str {
    "no_ai: choose the AI in Settings first"
}

#[tauri::command(async)]
fn get_settings(state: State<'_, AppState>) -> SettingsView {
    let provider = current_provider(&state);
    SettingsView {
        ai: settings::load_ai_prefs(&state.data_dir),
        has_anthropic_key: settings::load_api_key(settings::ProviderKind::Anthropic).is_some(),
        has_compatible_key: settings::load_api_key(settings::ProviderKind::Compatible).is_some(),
        has_api_key: provider.is_some(),
        provider_label: provider.as_ref().map(|p| p.label()).unwrap_or_default(),
        knowledge: knowledge::Knowledge::new(&state.knowledge_dir()).summary(),
        app_version: env!("CARGO_PKG_VERSION"),
    }
}

/// The AI chosen in Settings, when it can be used: a local server always (its model is
/// asked for when none is chosen), a service only with its key.
pub(crate) fn current_provider(state: &AppState) -> Option<copilot::Provider> {
    provider_for(&settings::load_ai_prefs(&state.data_dir))
}

fn provider_for(prefs: &settings::AiPrefs) -> Option<copilot::Provider> {
    use settings::{AiKind, ProviderKind};
    match prefs.kind {
        AiKind::Local => {
            let model = if prefs.local_model.is_empty() { LOCAL_MODEL.lock().unwrap().clone()? } else { prefs.local_model.clone() };
            Some(copilot::Provider::OpenAi { base_url: prefs.local_url.clone(), api_key: None, model, local: true })
        }
        AiKind::Anthropic => Some(copilot::Provider::Anthropic { api_key: settings::load_api_key(ProviderKind::Anthropic)?, model: prefs.anthropic_model.clone() }),
        AiKind::Compatible => {
            if prefs.compatible_model.is_empty() {
                return None;
            }
            Some(copilot::Provider::OpenAi {
                base_url: prefs.compatible_url.clone(),
                api_key: settings::load_api_key(ProviderKind::Compatible),
                model: prefs.compatible_model.clone(),
                local: false,
            })
        }
    }
}

/// The local server's first model, when none is chosen: found by `list_ai_models` and at launch.
static LOCAL_MODEL: Mutex<Option<String>> = Mutex::new(None);

/// Look up the local server's models once, so a local AI without a chosen model works.
fn find_local_model(app: &AppHandle) {
    let prefs = settings::load_ai_prefs(&app.state::<AppState>().data_dir);
    if prefs.kind != settings::AiKind::Local || !prefs.local_model.is_empty() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(models) = copilot::openai::list_models(&copilot::anthropic::http_client(), &prefs.local_url, None).await {
            *LOCAL_MODEL.lock().unwrap() = models.into_iter().next();
            app_menu::refresh_lists(&app);
            let _ = app.emit("ai-changed", ());
        }
    });
}

/// Settings → AI: save the choice. A key given here is saved in the Keychain first.
#[tauri::command]
async fn save_ai_settings(app: AppHandle, state: State<'_, AppState>, prefs: settings::AiPrefs, key: Option<String>) -> Result<SettingsView, String> {
    let prefs = prefs.cleaned();
    if let Some(key) = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) {
        let kind = match prefs.kind {
            settings::AiKind::Anthropic => settings::ProviderKind::Anthropic,
            settings::AiKind::Compatible => settings::ProviderKind::Compatible,
            settings::AiKind::Local => return Err("a local server takes no key".into()),
        };
        settings::save_api_key(kind, &key).map_err(err)?;
    }
    settings::save_ai_prefs(&state.data_dir, &prefs).map_err(err)?;
    find_local_model(&app);
    app_menu::refresh_lists(&app);
    let _ = app.emit("ai-changed", ());
    Ok(get_settings(state))
}

/// Settings → AI: forget a saved key.
#[tauri::command(async)]
fn clear_ai_key(app: AppHandle, state: State<'_, AppState>, kind: settings::AiKind) -> Result<SettingsView, String> {
    let which = match kind {
        settings::AiKind::Anthropic => settings::ProviderKind::Anthropic,
        settings::AiKind::Compatible => settings::ProviderKind::Compatible,
        settings::AiKind::Local => return Ok(get_settings(state)),
    };
    settings::delete_api_key(which).map_err(err)?;
    app_menu::refresh_lists(&app);
    let _ = app.emit("ai-changed", ());
    Ok(get_settings(state))
}

/// Settings → AI: the models a server offers (a local server, or a service with its key).
#[tauri::command]
async fn list_ai_models(prefs: settings::AiPrefs, key: Option<String>) -> Result<Vec<String>, String> {
    let prefs = prefs.cleaned();
    let client = copilot::anthropic::http_client();
    let models = match prefs.kind {
        settings::AiKind::Local => copilot::openai::list_models(&client, &prefs.local_url, None).await,
        settings::AiKind::Compatible => {
            let key = key.filter(|k| !k.trim().is_empty()).or_else(|| settings::load_api_key(settings::ProviderKind::Compatible));
            copilot::openai::list_models(&client, &prefs.compatible_url, key.as_deref()).await
        }
        settings::AiKind::Anthropic => return Ok(vec![copilot::anthropic::MODEL.to_string()]),
    }
    .map_err(|e| format!("{e:#}"))?;
    if prefs.kind == settings::AiKind::Local {
        *LOCAL_MODEL.lock().unwrap() = models.first().cloned();
    }
    Ok(models)
}

/// Settings → AI: one tiny request with the choice as it is on screen (and a key typed
/// but not saved yet), so a wrong address, key or model shows now, not during a call.
#[tauri::command]
async fn test_ai(state: State<'_, AppState>, prefs: settings::AiPrefs, key: Option<String>) -> Result<String, String> {
    let _ = &state;
    let prefs = prefs.cleaned();
    let mut provider = provider_for(&prefs);
    if let Some(key) = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) {
        provider = match prefs.kind {
            settings::AiKind::Anthropic => Some(copilot::Provider::Anthropic { api_key: key, model: prefs.anthropic_model.clone() }),
            settings::AiKind::Compatible if !prefs.compatible_model.is_empty() => {
                Some(copilot::Provider::OpenAi { base_url: prefs.compatible_url.clone(), api_key: Some(key), model: prefs.compatible_model.clone(), local: false })
            }
            _ => provider,
        };
    }
    let provider = provider.ok_or(match prefs.kind {
        settings::AiKind::Local => "choose a model",
        settings::AiKind::Anthropic => "paste your Anthropic key",
        settings::AiKind::Compatible => "choose a model and paste your key",
    })?;
    let started = std::time::Instant::now();
    let reply = provider
        .complete(&copilot::anthropic::patient_client(), prompts::Task::Ask, "Reply with the single word OK.", 64)
        .await
        .map_err(|e| format!("{e:#}"))?;
    log::info!("AI test: {} answered in {} ms", provider.label(), started.elapsed().as_millis());
    if reply.trim().is_empty() {
        return Err("the model answered nothing".into());
    }
    Ok(provider.label())
}

/// 👍 / 👎 on an answer card (build plan, card 3.1). Without ids, the card is
/// from the recording in progress. Saved with the recording.
#[tauri::command(async)]
fn rate_answer(
    state: State<'_, AppState>,
    suggestion_id: u64,
    rating: String,
    reason: Option<String>,
    project_id: Option<String>,
    recording_id: Option<String>,
) -> Result<copilot::Suggestion, String> {
    let take_back = rating == "none";
    if !take_back && (!copilot::Feedback::RATINGS.contains(&rating.as_str()) || reason.as_deref().is_some_and(|r| !copilot::Feedback::REASONS.contains(&r))) {
        return Err("unknown rating".into());
    }
    let live = state.writer.lock().unwrap().as_ref().map(|w| w.meta());
    let (project_id, recording_id) = match (project_id, recording_id) {
        (Some(p), Some(r)) => (p, r),
        _ => live.as_ref().map(|m| (m.project_id.clone(), m.id.clone())).ok_or("no recording in progress")?,
    };
    // A rating taken back (audit F.5).
    if take_back {
        return state.store.rate_suggestion(&project_id, &recording_id, suggestion_id, None).map_err(err);
    }
    let reason = if rating == "up" { None } else { reason };
    let feedback = copilot::Feedback { rating: rating.clone(), reason: reason.clone(), at: store::now_ms() };
    state.store.rate_suggestion(&project_id, &recording_id, suggestion_id, Some(feedback)).map_err(err)
}

/// Encryption at rest: whether some saved files can't be read (the Keychain key).
#[tauri::command]
fn vault_status() -> vault::Status {
    vault::status()
}

/// Where an answer came from (card 3.2): the section's text, and whether "Open" can show it.
#[tauri::command(async)]
fn source_passage(state: State<'_, AppState>, source: String) -> Option<knowledge::SourcePassage> {
    knowledge::Knowledge::new(&state.knowledge_dir()).find_source(&source)
}

/// Open an answer's source (card 3.2): the docs page at its heading, or the
/// original file. In the background (`open -g`), so the meeting keeps the focus.
// Off the main thread: it reads or converts files (a spinning cursor otherwise).
#[tauri::command(async)]
fn open_source(state: State<'_, AppState>, source: String) -> Result<(), String> {
    let mut p = knowledge::Knowledge::new(&state.knowledge_dir()).find_source(&source).ok_or("This source isn't in your knowledge any more.")?;
    // The original is encrypted (vault.rs): Preview or Safari get a decrypted copy in a
    // private temporary folder, deleted after 10 minutes and at the next launch.
    if p.url.as_deref().map_or(true, |u| !u.starts_with("https://")) {
        if let Some(original) = p.original.take() {
            let ext = original.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            let stem = p.file_name.rsplit_once('.').map_or(p.file_name.as_str(), |(s, _)| s);
            let name = if ext.is_empty() { stem.to_string() } else { format!("{stem}.{ext}") };
            p.original = Some(vault::open_copy(&original, &name).map_err(|e| {
                log::warn!("source not opened: {e}");
                "Apartee couldn't open its copy of this file.".to_string()
            })?);
        }
    }
    // A PDF at the cited page (audit F.5): `open` drops "#page=N", Safari keeps it.
    let pdf_page = p.page.filter(|n| *n > 1).zip(p.original.as_ref().filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))));
    if p.url.as_deref().map_or(true, |u| !u.starts_with("https://")) {
        if let Some((page, path)) = pdf_page {
            if let Ok(mut url) = reqwest::Url::from_file_path(path) {
                url.set_fragment(Some(&format!("page={page}")));
                let ok = std::process::Command::new("/usr/bin/open").args(["-g", "-a", "Safari"]).arg(url.as_str()).status().is_ok_and(|s| s.success());
                if ok {
                    return Ok(());
                }
            }
        }
    }
    let target = match (&p.url, &p.original) {
        (Some(url), _) if url.starts_with("https://") => url.clone(),
        (_, Some(path)) => path.to_string_lossy().into_owned(),
        _ => return Err("Apartee has no copy of this file to open. It will after the next sync.".into()),
    };
    std::process::Command::new("/usr/bin/open").arg("-g").arg(&target).status().map_err(|e| e.to_string())?;
    Ok(())
}

/// Change the "needs attention" state; tell the windows and the menu bar when the reason changes.
fn attention_update(app: &AppHandle, f: impl FnOnce(&mut attention::Attention)) {
    if attention_set(app, f) {
        tray::refresh(app);
    }
}

/// The same without the menu bar, for a caller that holds the session lock (the menu bar
/// reads the session). True when the reason changed: the caller refreshes the menu bar.
fn attention_set(app: &AppHandle, f: impl FnOnce(&mut attention::Attention)) -> bool {
    let state = app.state::<AppState>();
    let (before, after) = {
        let mut a = state.attention.lock().unwrap();
        let before = a.reason();
        f(&mut a);
        (before, a.reason())
    };
    let changed = before != after;
    if changed {
        let _ = app.emit("attention", after);
    }
    changed
}

/// Why the recording needs attention now, if it does (the copilot asks when it opens).
#[tauri::command]
fn attention_reason(state: State<'_, AppState>) -> Option<attention::Reason> {
    state.attention.lock().unwrap().reason()
}

// ---------------------------------------------------------------- ask (build plan, list 5)

/// Ids of answers from "ask", far from the live copilot's (which count from 1).
/// Answers to the rep's own questions (Ask box, quick prompts) are numbered from here,
/// so they're never taken for client questions (inbox, coaching counts).
const ASK_ID_START: u64 = 1 << 40;
static ASK_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(ASK_ID_START);

/// The recording in progress: (project, recording, language).
/// "Answers wait for the notice": nothing about the call goes to the AI until the rep gave it.
fn consent_first(state: &AppState) -> Result<(), String> {
    if state.consent_wait.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("consent_first".into());
    }
    Ok(())
}

fn live_recording(state: &AppState) -> Option<(String, String, String)> {
    state.writer.lock().unwrap().as_ref().map(|w| w.meta()).map(|m| (m.project_id, m.id, m.language))
}

/// Ask a question (cards 5.1, 5.2, 5.4, 5.5): `scope` is "live" (the call in
/// progress), "recording" (one saved call) or "all" (every call). During a
/// call the answer also shows as a card in the copilot and is saved with the call.
#[tauri::command]
async fn ask(app: AppHandle, state: State<'_, AppState>, question: String, scope: String, project_id: Option<String>, recording_id: Option<String>) -> Result<ask::AskAnswer, String> {
    let provider = current_provider(&state).ok_or(no_provider())?;
    let ui_language = shortcut::load_prefs(&state.data_dir).ui_language;
    let (scope, provider, language, live) = match scope.as_str() {
        "live" => {
            let (p, r, lang) = live_recording(&state).ok_or("no recording in progress")?;
            consent_first(&state)?;
            let provider = provider;
            (ask::Scope::Live { project_id: p, recording_id: r }, provider, lang, true)
        }
        "recording" => {
            let (p, r) = (project_id.ok_or("which call?")?, recording_id.ok_or("which call?")?);
            if live_recording(&state).is_some_and(|(_, live, _)| live == r) {
                consent_first(&state)?;
            }
            let lang = state.store.list_recordings(&p).ok().and_then(|l| l.into_iter().find(|m| m.id == r)).map(|m| m.language).unwrap_or(ui_language);
            let provider = provider;
            (ask::Scope::Recording { project_id: p, recording_id: r }, provider, lang, false)
        }
        "all" => (ask::Scope::AllCalls, provider, ui_language, false),
        _ => return Err("unknown scope".into()),
    };
    let knowledge = knowledge::Knowledge::new(&state.knowledge_dir()).combined();
    // A question that is one of the saved answers (its question or an "Also asked as"
    // wording) gets that answer word for word, at once, without the AI.
    let saved = knowledge::Knowledge::new(&state.knowledge_dir()).saved_answers();
    let exact = display::now().exact;
    if let Some(s) = copilot::saved_for_question(&question, &saved) {
        if let Some(approved) = copilot::approved_for(Some(&s.question), &saved, exact).filter(|a| a.text.is_some()) {
            let answer = ask::AskAnswer {
                question: s.question.clone(),
                say: approved.text.clone(),
                bullets: vec![],
                source: Some(s.question.clone()),
                source_verified: true,
                not_in_kb: false,
                check: None,
                refs: vec![],
                approved: Some(approved),
            };
            log::info!("ask: a saved answer, without the AI");
            if live {
                show_ask_card(&app, &answer);
            }
            return Ok(answer);
        }
    }
    let style = style::load(&state.data_dir).block();
    let mut answer = ask::ask(&provider, &state.store, knowledge.as_deref(), &saved, &scope, &question, &language, style.as_deref()).await.map_err(|e| format!("{e:#}"))?;
    // The saved answer the AI's answer came from shows as the copilot's cards do: word for
    // word when short, or in full when the rep chose it (display.rs).
    if !answer.not_in_kb {
        answer.approved = copilot::approved_for(answer.source.as_deref(), &saved, exact);
    }
    if live {
        show_ask_card(&app, &answer);
    }
    Ok(answer)
}

/// An ask answer during a call: a normal card in the copilot and the live view, saved with the call.
fn show_ask_card(app: &AppHandle, a: &ask::AskAnswer) {
    let s = copilot::Suggestion {
        id: ASK_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        question: a.question.clone(),
        say: a.say.clone(),
        sensitive: crate::mastery::sensitive(&a.question),
        bullets: a.bullets.clone(),
        source: a.source.clone(),
        source_verified: a.source_verified,
        not_in_kb: a.not_in_kb,
        done: true,
        latency_ms: 0,
        on_demand: true,
        check: a.check.clone(),
        code: None,
        code_removed: false,
        numbers_removed: false,
        unsourced_removed: false,
        feedback: None,
        shown_ms: None,
        quiet: false,
        changed: false,
        held: false,
            checked: None,
            approved: a.approved.clone(),
    };
    if let Some(w) = app.state::<AppState>().writer.lock().unwrap().as_ref() {
        w.add_suggestion(&s);
    }
    let _ = app.emit("suggestion", s);
}

/// What a quick prompt produced (card 5.3). Local results are worded by the interface.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum QuickResult {
    /// "Answer again": Help me now runs; its answer arrives as a card.
    Help,
    /// Matching battlecards were shown (no AI).
    Battlecards { count: usize },
    /// The checklist's open items, partly covered and required first (no AI).
    Checklist { items: Vec<String> },
    /// Measured facts about the call (no AI).
    Facts { minutes: u64, me_share: Option<u32>, client_questions: usize, not_in_knowledge: usize, checklist_done: u32, checklist_total: u32, required_left: u32 },
    /// An AI answer, shown as a card.
    Answer { answer: ask::AskAnswer },
    /// Nothing to go on for this lane: the interface says why, for this lane, instead of a
    /// bare "Not in your knowledge" (`quiet`: the client said nothing lately; `not_in_knowledge`).
    Nothing { reason: &'static str },
}

/// The question sent to the AI for a lane, when it has nothing local to show.
fn lane_question(lane: &str) -> &'static str {
    match lane {
        // Not only battlecards and methods: a team without them still has product facts that
        // answer the point, and areas of the product the call hasn't covered yet.
        "ask_next" => "What should I ask the client next? Base it on what they just said and on the knowledge base: a discovery question about their needs, or about a part of the product that fits what they described and hasn't come up yet. Use any discovery methods or checklists in the knowledge base.",
        "concern" => "How should I answer the concern the client raised most recently? Use what the knowledge base says that addresses it: objection handling or battlecards if there are any, otherwise the product facts that answer the point.",
        "competitive" => "What is our angle against the competitor the client mentioned? Use what the knowledge base says about that competitor or about how we differ: battlecards or comparisons if there are any, otherwise the product facts that set us apart on what the client cares about.",
        "next_steps" => "What next steps should we agree before this call ends? Use what was promised on the call and what is still open.",
        _ => "What should I do now?",
    }
}

/// A battlecard about an objection rather than a competitor.
fn is_objection(c: &battlecards::Card) -> bool {
    let f = c.file.to_lowercase();
    f.contains("objection") || c.title.starts_with('"') || c.title.starts_with('“')
}

/// A quick prompt during a call (card 5.3): "ask_next", "answer_again", "concern",
/// "competitive", "next_steps" or "how_going". Those with something local to show
/// make no AI request.
#[tauri::command]
async fn quick_prompt(app: AppHandle, state: State<'_, AppState>, lane: String) -> Result<QuickResult, String> {
    let (project_id, recording_id, _) = live_recording(&state).ok_or("Quick prompts work during a recording.")?;
    consent_first(&state)?;
    let lines: Vec<listen::TranscriptLine> = state.store.transcript(&project_id, &recording_id).into_iter().filter(|l| !l.partial).collect();
    let now_ms = lines.last().map(|l| l.end_ms).unwrap_or(0);
    match lane.as_str() {
        "answer_again" => {
            trigger_help(&app)?;
            return Ok(QuickResult::Help);
        }
        "ask_next" => {
            let open: Vec<checklist::ItemState> = state
                .checklist
                .lock()
                .unwrap()
                .as_ref()
                .map(|c| c.lock().unwrap().items.iter().filter(|i| !i.done).cloned().collect())
                .unwrap_or_default();
            if !open.is_empty() {
                let mut open = open;
                open.sort_by_key(|i| (!i.partly, !i.item.required));
                return Ok(QuickResult::Checklist { items: open.into_iter().take(3).map(|i| i.item.text).collect() });
            }
        }
        "concern" | "competitive" => {
            let recent: String = lines
                .iter()
                .filter(|l| l.speaker == audio::Speaker::Client && l.start_ms + 180_000 >= now_ms)
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            // The client said nothing in the last 3 minutes: no concern or competitor to look for,
            // so no AI request (build plan card 5.3, audit G).
            if recent.trim().is_empty() {
                return Ok(QuickResult::Nothing { reason: "quiet" });
            }
            let deck = knowledge::Knowledge::new(&state.knowledge_dir()).deck();
            let cards: Vec<battlecards::Card> = deck.matching(&recent).into_iter().filter(|c| is_objection(c) == (lane == "concern")).take(2).collect();
            if !cards.is_empty() {
                let count = cards.len();
                for mut c in cards {
                    c.at_ms = now_ms;
                    let _ = app.emit("battlecard", c);
                }
                return Ok(QuickResult::Battlecards { count });
            }
        }
        "how_going" => {
            let (mut me, mut client) = (0u64, 0u64);
            for l in &lines {
                let d = l.end_ms.saturating_sub(l.start_ms);
                if l.speaker == audio::Speaker::Me {
                    me += d
                } else {
                    client += d
                }
            }
            let listen_only = state.writer.lock().unwrap().as_ref().is_some_and(|w| w.meta().mode == store::Mode::Listen)
                && !state.mic_joined.load(std::sync::atomic::Ordering::SeqCst);
            let cards = state.store.suggestions(&project_id, &recording_id);
            let summary = state.checklist.lock().unwrap().as_ref().map(|c| c.lock().unwrap().summary()).unwrap_or_default();
            return Ok(QuickResult::Facts {
                minutes: now_ms / 60_000,
                me_share: (!listen_only && me + client > 0).then(|| ((me * 100) / (me + client)) as u32),
                // The copilot's own cards (asked questions), not the rep's asks.
                client_questions: cards.iter().filter(|s| s.id < ASK_ID_START).count(),
                not_in_knowledge: cards.iter().filter(|s| s.not_in_kb).count(),
                checklist_done: summary.done,
                checklist_total: summary.total,
                required_left: summary.required_missed,
            });
        }
        "next_steps" => {}
        _ => return Err("unknown quick prompt".into()),
    }
    // Nothing local: one grounded AI answer about the call in progress.
    let provider = current_provider(&state).ok_or(no_provider())?;
    let language = live_recording(&state).map(|(_, _, l)| l).unwrap_or_else(|| "en".into());
    let knowledge = knowledge::Knowledge::new(&state.knowledge_dir()).combined();
    let scope = ask::Scope::Live { project_id, recording_id };
    let style = style::load(&state.data_dir).block();
    // A quick prompt's question is the app's, never one of the saved questions.
    let mut answer = ask::ask(&provider, &state.store, knowledge.as_deref(), &[], &scope, lane_question(&lane), &language, style.as_deref()).await.map_err(|e| format!("{e:#}"))?;
    // Nothing found: said for this lane, not as a red "Not in your knowledge" card about a
    // question the rep didn't ask (the prompt's own wording).
    if answer.not_in_kb {
        return Ok(QuickResult::Nothing { reason: "not_in_knowledge" });
    }
    let saved = knowledge::Knowledge::new(&state.knowledge_dir()).saved_answers();
    answer.approved = copilot::approved_for(answer.source.as_deref(), &saved, display::now().exact);
    show_ask_card(&app, &answer);
    Ok(QuickResult::Answer { answer })
}

// ---------------------------------------------------------------- calls and calendar (build plan, cards 6.1–6.5)

/// Watch for calls (card 6.1): every 2 s, which apps use the microphone. Only when a
/// microphone is running at all, and not with "When a call starts: Do nothing" (audit C.2).
fn start_call_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut candidate: Option<((&str, &str), u64)> = None;
        // The candidate was looked at and isn't a call (a browser with no meeting on the
        // calendar, an app the person turned off): not looked at again until it changes.
        let mut not_a_call = false;
        let mut last_seen = 0u64;
        let mut tick = 0u32;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            tick = tick.wrapping_add(1);
            if tick % 15 == 0 {
                calendar_call_soon(&app);
            }
            expire_calendar_card(&app);
            let now = store::now_ms();
            let state = app.state::<AppState>();
            let current = state.call.lock().unwrap().is_some();
            if !calls::detection_on(&state.data_dir) {
                // Turned off mid-call: that call is no longer followed.
                candidate = None;
                not_a_call = false;
                if current {
                    call_ended(&app);
                }
                continue;
            }
            let using = if calls::any_mic_running() { calls::apps_using_mic() } else { Vec::new() };
            match using.first().copied() {
                Some(found) => {
                    last_seen = now;
                    if candidate.map(|(a, _)| a) != Some(found) {
                        candidate = Some((found, now));
                        not_a_call = false;
                        // A meeting app just took the microphone: get the call models ready
                        // during the 10-second check (audit A.5). Browsers wait for the check.
                        if found.1 != "browser" && !current {
                            let one_on_one = meeting_now(&state).is_some_and(|e| calls::is_one_on_one(&e));
                            warm_call_models(&app, true, !one_on_one);
                        }
                    }
                    if let Some(((name, kind), since)) = candidate {
                        if !current && !not_a_call && now.saturating_sub(since) >= calls::CONFIRM_MS {
                            not_a_call = !call_detected(&app, name, kind, since);
                        }
                    }
                }
                None => {
                    candidate = None;
                    not_a_call = false;
                    if current && now.saturating_sub(last_seen) >= calls::END_AFTER_MS {
                        call_ended(&app);
                    }
                }
            }
        }
    });
}

/// An app has held the microphone for 10 s: a call, unless it isn't one. False when it was
/// set aside (the watcher then leaves it until the app changes).
fn call_detected(app: &AppHandle, name: &str, kind: &str, since: u64) -> bool {
    let state = app.state::<AppState>();
    let prefs = calls::load_prefs(&state.data_dir);
    let now = store::now_ms();
    let events = calendar::events(now.saturating_sub(2 * 3_600_000), now + 2 * 3_600_000, prefs.calendars.as_deref());
    let event = calls::match_event(&events, now, kind).cloned();
    // Not a call: an app turned off with the card's ✕, or a browser with no meeting now.
    if !calls::is_call(&prefs, name, kind, event.as_ref()) {
        return false;
    }
    warm_call_models(app, true, !event.as_ref().is_some_and(calls::is_one_on_one));
    let account: Option<String> = None;
    let (external, project_id) = match &event {
        Some(e) => {
            let own = calls::own_domains(e, account.as_deref());
            let ext = calls::external_domains(e, &own);
            let projects: Vec<(String, String)> = state.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
            // Without attendees there is nothing to tell: treated as a customer call.
            let external = if e.attendees.is_empty() { None } else { Some(calls::has_outside_attendees(e, &own)) };
            (external, calls::prospect_for(&ext, &prefs.domains, &projects))
        }
        None => (None, None),
    };
    let detected = calls::Detected { app: name.to_string(), kind: kind.to_string(), since_ms: since, event, external, project_id: project_id.clone() };
    log::info!("call detected in {name} (calendar event: {})", detected.event.is_some());
    *state.call.lock().unwrap() = Some(detected.clone());
    let _ = app.emit("call-detected", &detected);
    tray::refresh(app);

    let recording = state.writer.lock().unwrap().is_some();
    let key = detected.event.as_ref().map(calls::occurrence_key).unwrap_or_else(|| format!("detected:{since}"));
    if recording {
        // Started from this meeting's calendar card: it now ends with the call (audit B.10).
        if state.recording_card.lock().unwrap().as_deref() == Some(key.as_str()) {
            state.auto_started.store(true, std::sync::atomic::Ordering::SeqCst);
            log::info!("recording follows the detected call");
        }
        return true;
    }
    match calls::offer(&prefs, detected.event.as_ref(), detected.external, project_id.as_deref(), calendar::readable()) {
        // The main window starts it, with the last settings.
        calls::Offer::Start => {
            *state.pending_auto.lock().unwrap() = Some(true);
            let _ = app.emit("auto-start", project_id);
        }
        calls::Offer::Card => show_card(app, key, "detected", Some(detected.app.clone()), detected.event.clone(), detected.project_id.clone()),
        // The menu bar says "Call detected", one click to start.
        calls::Offer::Nothing => {}
    }
    true
}

/// The "Start Apartee?" card (card 6.6), with its attendee brief (card 6.7).
#[derive(Debug, Clone, Serialize)]
struct CallCardView {
    key: String,
    /// "detected" (a call is on) or "calendar" (one starts within a minute).
    source: &'static str,
    app: Option<String>,
    event: Option<calendar::Event>,
    /// The prospect already chosen; else a name to create one with.
    project_id: Option<String>,
    suggested_name: Option<String>,
    /// The prospect is set to "Don't record" (card 1.5): the card shows a lock instead of Start.
    do_not_record: bool,
    brief: Option<calls::AttendeeBrief>,
    /// Why starting failed (audit A.13): shown in the card, which stays open to try again.
    error: Option<String>,
    /// Untouched for a minute, the card folds into the menu bar ("Record this call?"),
    /// instead of staying over everything for the whole call.
    folded: bool,
    /// "Which calls" is "All": the ✕ menu offers "Never for internal meetings".
    asks_internal: bool,
}

fn show_card(app: &AppHandle, key: String, source: &'static str, app_name: Option<String>, event: Option<calendar::Event>, project_id: Option<String>) {
    let state = app.state::<AppState>();
    if state.dismissed_calls.lock().unwrap().contains_key(&key) || state.writer.lock().unwrap().is_some() {
        return;
    }
    {
        let mut slot = state.call_card.lock().unwrap();
        if let Some(c) = slot.as_mut().filter(|c| c.key == key) {
            // The meeting's calendar card is up and its call is now on: the card follows the
            // call, so a recording started from it ends with the call (audit B.10).
            if c.source == "calendar" && source == "detected" {
                c.source = "detected";
                c.app = app_name.or(c.app.take());
                let card = c.clone();
                drop(slot);
                let _ = app.emit("call-card", card);
            }
            return;
        }
    }
    let account: Option<String> = None;
    let own = event.as_ref().map(|e| calls::own_domains(e, account.as_deref())).unwrap_or_default();
    let brief = event.as_ref().map(|e| calls::attendee_brief(&state.store, project_id.as_deref(), e, &own)).filter(|b| !b.people.is_empty());
    let suggested_name = if project_id.is_some() {
        None
    } else {
        event
            .as_ref()
            .and_then(|e| calls::external_domains(e, &own).into_iter().next())
            .and_then(|d| d.split('.').next().map(|l| l.to_string()))
            .filter(|l| l.len() >= 2)
            .map(|l| l[..1].to_uppercase() + &l[1..])
            .or_else(|| event.as_ref().map(|e| e.title.clone()).filter(|t| !t.is_empty()))
    };
    let do_not_record = project_id.as_deref().and_then(|p| state.store.get_project(p).ok()).is_some_and(|p| p.do_not_record);
    let asks_internal = calls::load_prefs(&state.data_dir).which == "all";
    let card = CallCardView { key, source, app: app_name, event, project_id, suggested_name, do_not_record, brief, error: None, folded: false, asks_internal };
    *state.call_card.lock().unwrap() = Some(card.clone());
    popups::show_call_card(app);
    let _ = app.emit("call-card", card);
    tray::refresh(app);
}

fn hide_card(app: &AppHandle) {
    clear_card(app);
    tray::refresh(app);
}

/// The same without the menu bar, for a caller that holds the session lock.
fn clear_card(app: &AppHandle) {
    *app.state::<AppState>().call_card.lock().unwrap() = None;
    popups::hide(app, popups::CALL_CARD);
}

/// Untouched for a minute: the card folds into the menu bar, where "Record this call?" brings
/// it back. It stays offered for this call, out of the way.
#[tauri::command]
fn call_card_fold(app: AppHandle, state: State<'_, AppState>) {
    if let Some(c) = state.call_card.lock().unwrap().as_mut() {
        c.folded = true;
    }
    popups::hide(&app, popups::CALL_CARD);
    tray::refresh(&app);
}

/// "Record this call?" in the menu bar: the folded card comes back.
pub(crate) fn call_card_unfold(app: &AppHandle) {
    let state = app.state::<AppState>();
    let card = {
        let mut slot = state.call_card.lock().unwrap();
        let Some(c) = slot.as_mut() else { return };
        c.folded = false;
        c.clone()
    };
    popups::show_call_card(app);
    let _ = app.emit("call-card", card);
    tray::refresh(app);
}

/// The card's ✕ menu: never offer this meeting, this app, or internal meetings again.
#[tauri::command]
fn call_card_never(app: AppHandle, state: State<'_, AppState>, what: String) -> Result<(), String> {
    let card = state.call_card.lock().unwrap().clone().ok_or("no call card")?;
    let mut p = calls::load_prefs(&state.data_dir);
    match what.as_str() {
        "meeting" => {
            let e = card.event.as_ref().ok_or("no meeting")?;
            if !p.ignores_meeting(&e.id) {
                p.ignored_meetings.push(calls::IgnoredMeeting { id: e.id.clone(), title: e.title.clone() });
            }
        }
        "app" => {
            let a = card.app.clone().ok_or("no app")?;
            if !p.ignores_app(&a) {
                p.ignored_apps.push(a);
            }
        }
        "internal" => p.which = "external".into(),
        _ => return Err(format!("unknown choice {what}")),
    }
    calls::save_prefs(&state.data_dir, &p).map_err(err)?;
    call_card_dismiss(app, state);
    Ok(())
}

/// The card's ✕ menu: "Always start for {prospect}". Remembered, then this call starts.
#[tauri::command]
fn call_card_always(state: State<'_, AppState>, project_id: String) -> Result<(), String> {
    let mut p = calls::load_prefs(&state.data_dir);
    if !p.always_start.contains(&project_id) {
        p.always_start.push(project_id);
    }
    calls::save_prefs(&state.data_dir, &p).map_err(err)
}

/// One minute before a calendar call (card 6.6): the card, with "Ask me" on.
fn calendar_call_soon(app: &AppHandle) {
    let state = app.state::<AppState>();
    let prefs = calls::load_prefs(&state.data_dir);
    if prefs.when != "ask" || state.writer.lock().unwrap().is_some() || state.call.lock().unwrap().is_some() || !calendar::readable() {
        return;
    }
    let now = store::now_ms();
    let events = calendar::events(now.saturating_sub(60_000), now + 2 * 60_000, prefs.calendars.as_deref());
    let Some(e) = events.into_iter().find(|e| e.start_ms <= now + 60_000 && e.start_ms + 60_000 >= now && (e.link.is_some() || !e.attendees.is_empty())) else { return };
    let account: Option<String> = None;
    let own = calls::own_domains(&e, account.as_deref());
    let ext = calls::external_domains(&e, &own);
    if prefs.which == "external" && !e.attendees.is_empty() && !calls::has_outside_attendees(&e, &own) {
        return;
    }
    if prefs.ignores_meeting(&e.id) {
        return;
    }
    let projects: Vec<(String, String)> = state.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
    let project_id = calls::prospect_for(&ext, &prefs.domains, &projects);
    // ✕ "Always start for {prospect}": no card, the call starts by itself when it begins.
    if prefs.always_starts(project_id.as_deref()) {
        return;
    }
    let app_name = e.link_kind.as_deref().map(|k| match k {
        "meet" => "Google Meet",
        "goto" => "GoTo Meeting",
        "skype" => "Skype",
        "ringcentral" => "RingCentral",
        "chime" => "Amazon Chime",
        "around" => "Around",
        "zoom" => "Zoom",
        "teams" => "Teams",
        _ => "Webex",
    }.to_string());
    warm_call_models(app, true, !calls::is_one_on_one(&e));
    show_card(app, calls::occurrence_key(&e), "calendar", app_name, Some(e), project_id);
}

/// A "Starting in a minute" card whose call never came (cancelled, joined from a phone or an
/// app not on the list) closes by itself (audit B.2). Checked at every watcher tick.
fn expire_calendar_card(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.call.lock().unwrap().is_some() {
        return;
    }
    let expired = state
        .call_card
        .lock()
        .unwrap()
        .as_ref()
        .filter(|c| c.source == "calendar")
        .and_then(|c| c.event.as_ref())
        .is_some_and(|e| calls::calendar_card_expired(e, store::now_ms()));
    if expired {
        hide_card(app);
    }
}

#[tauri::command]
fn call_card(state: State<'_, AppState>) -> Option<CallCardView> {
    state.call_card.lock().unwrap().clone()
}

/// "Start" on the card: the chosen prospect, or a new one by that name.
#[tauri::command(async)]
fn call_card_start(app: AppHandle, state: State<'_, AppState>, project_id: Option<String>, new_name: Option<String>) -> Result<(), String> {
    let project_id = match (project_id, new_name.filter(|n| !n.trim().is_empty())) {
        (Some(p), _) => p,
        (None, Some(name)) => state.store.create_project(&name).map_err(err)?.id,
        (None, None) => return Err("choose a prospect".into()),
    };
    let (detected, card_key) = state.call_card.lock().unwrap().as_ref().map(|c| (c.source == "detected", Some(c.key.clone()))).unwrap_or((false, None));
    *state.pending_card.lock().unwrap() = card_key;
    // Started from a detected call: it stops when that call ends, like "Start automatically",
    // once the start succeeds. The card stays until the recording runs (start_session hides
    // it); if starting fails, the reason comes back to the card (audit A.13).
    *state.pending_auto.lock().unwrap() = Some(detected);
    if let Some(c) = state.call_card.lock().unwrap().as_mut() {
        c.error = None;
    }
    let _ = app.emit("auto-start", Some(project_id));
    Ok(())
}

/// Starting from the card or automatically failed (audit A.13): say why in the card, which
/// comes back for the detected call if it had gone (automatic start), so it's never silent.
#[tauri::command]
fn start_failed(app: AppHandle, state: State<'_, AppState>, message: String) {
    state.pending_auto.lock().unwrap().take();
    state.pending_card.lock().unwrap().take();
    if state.call_card.lock().unwrap().is_none() {
        let Some(c) = state.call.lock().unwrap().clone() else { return };
        let key = c.event.as_ref().map(calls::occurrence_key).unwrap_or_else(|| format!("detected:{}", c.since_ms));
        // Shown again even if this call's card was dismissed: the person asked to record it.
        state.dismissed_calls.lock().unwrap().remove(&key);
        show_card(&app, key, "detected", Some(c.app.clone()), c.event.clone(), c.project_id.clone());
    }
    let card = {
        let mut slot = state.call_card.lock().unwrap();
        let Some(card) = slot.as_mut() else { return };
        card.error = Some(message);
        // Said where it's seen: a folded card comes back with the reason.
        card.folded = false;
        card.clone()
    };
    popups::show_call_card(&app);
    let _ = app.emit("call-card", card);
    tray::refresh(&app);
}

/// "Not this one": not offered again for this call.
#[tauri::command]
fn call_card_dismiss(app: AppHandle, state: State<'_, AppState>) {
    if let Some(c) = state.call_card.lock().unwrap().take() {
        let now = store::now_ms();
        let mut dismissed = state.dismissed_calls.lock().unwrap();
        dismissed.retain(|_, at| now.saturating_sub(*at) < 86_400_000);
        dismissed.insert(c.key, now);
    }
    popups::hide(&app, popups::CALL_CARD);
    tray::refresh(&app);
}

/// Attendees of the prospect's next calendar call, for "Prepare next call" (card 6.7).
#[tauri::command(async)]
fn attendee_brief(state: State<'_, AppState>, project_id: String) -> Option<calls::AttendeeBrief> {
    let prefs = calls::load_prefs(&state.data_dir);
    let now = store::now_ms();
    let account: Option<String> = None;
    let projects: Vec<(String, String)> = state.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
    calendar::events(now.saturating_sub(3_600_000), now + 2 * 86_400_000, prefs.calendars.as_deref()).into_iter().find_map(|e| {
        let own = calls::own_domains(&e, account.as_deref());
        let ext = calls::external_domains(&e, &own);
        (calls::prospect_for(&ext, &prefs.domains, &projects).as_deref() == Some(project_id.as_str())).then(|| calls::attendee_brief(&state.store, Some(&project_id), &e, &own))
    })
}

/// A small window measured its content (the call card, the permission helper).
#[tauri::command]
fn fit_popup(app: AppHandle, label: String, height: f64) {
    if label == popups::CALL_CARD || label == popups::PERM_HELPER || label == popups::NOTES {
        popups::fit(&app, &label, height);
    }
}

#[tauri::command]
fn close_popup(app: AppHandle, label: String) {
    if label == popups::CALL_CARD || label == popups::PERM_HELPER || label == popups::NOTES {
        popups::hide(&app, &label);
    }
}

/// Microphone and system audio recording (card 7.2).
#[tauri::command(async)]
fn permission_status() -> permissions::Permissions {
    permissions::status()
}

/// Ask macOS for a permission ("microphone" or "system_audio"). If it was refused
/// before, open System Settings on the right page instead, with the helper (card 7.3).
#[tauri::command]
async fn request_permission(app: AppHandle, kind: String) -> Result<permissions::Permissions, String> {
    let before = permissions::status();
    let state = if kind == "microphone" { before.microphone } else { before.system_audio };
    if state == permissions::State::Denied || state == permissions::State::Unknown {
        open_privacy_settings_with_helper(&app, &kind)?;
        return Ok(before);
    }
    let k = kind.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || if k == "microphone" { permissions::request_microphone() } else { permissions::request_system_audio() })
        .await
        .map_err(|e| e.to_string())?;
    Ok(permissions::status())
}

fn open_privacy_settings_with_helper(app: &AppHandle, kind: &str) -> Result<(), String> {
    open_privacy_page(kind.to_string())?;
    // The floating helper explains the system-audio list only.
    if kind != "microphone" && kind != "calendars" {
        popups::show_permission_helper(app);
    }
    Ok(())
}

fn call_ended(app: &AppHandle) {
    let state = app.state::<AppState>();
    *state.call.lock().unwrap() = None;
    hide_card(app);
    let _ = app.emit("call-ended", ());
    tray::refresh(app);
    // A recording started by detection ends with the call.
    if state.auto_started.swap(false, std::sync::atomic::Ordering::SeqCst) && state.writer.lock().unwrap().is_some() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = stop_session(&app).await {
                log::warn!("stopping the auto-started recording failed: {e}");
            }
        });
    }
}

/// The call seen now, if any (the interface asks when it opens).
#[tauri::command]
fn detected_call(state: State<'_, AppState>) -> Option<calls::Detected> {
    state.call.lock().unwrap().clone()
}

#[derive(Serialize)]
struct CallPrefsView {
    when: String,
    which: String,
    /// Calendar access: "not_determined", "granted", "denied", "restricted", "write_only".
    calendar: &'static str,
    /// The calendars on this Mac, and which count (None: all).
    calendars: Vec<calendar::Calendar>,
    chosen: Option<Vec<String>>,
    /// Google Calendar signed in on this Mac (card 14.1).
    google: gcal::Status,
    /// Prospects created from upcoming meetings with other companies.
    auto_prospects: bool,
    /// What the call card's ✕ remembered, to undo in Settings: apps and meetings never asked
    /// about, and prospects whose calls always start (id, name).
    ignored_apps: Vec<String>,
    ignored_meetings: Vec<calls::IgnoredMeeting>,
    always_start: Vec<(String, String)>,
}

#[tauri::command(async)]
fn call_prefs(state: State<'_, AppState>) -> CallPrefsView {
    let p = calls::load_prefs(&state.data_dir);
    CallPrefsView {
        when: p.when,
        which: p.which,
        calendar: calendar::status(),
        calendars: calendar::calendars(),
        chosen: p.calendars,
        google: gcal::status(&state.data_dir),
        auto_prospects: p.auto_prospects,
        always_start: p.always_start.iter().filter_map(|id| state.store.get_project(id).ok().map(|pr| (id.clone(), pr.name))).collect(),
        ignored_apps: p.ignored_apps,
        ignored_meetings: p.ignored_meetings,
    }
}

/// Prospects from the calendar: each meeting from now to the end of tomorrow with guests from
/// another company's domain that no prospect matches gets one, named after the domain
/// ("acme.com" → "Acme"), and its domains point to it from then on (card 6.4). Runs every
/// minute and when "Coming up" loads; off with "Create prospects from my calendar".
pub(crate) fn auto_prospects(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut prefs = calls::load_prefs(&state.data_dir);
    if !prefs.auto_prospects || !calendar::readable() {
        return;
    }
    let now = store::now_ms();
    let today = calendar::local_day_start(now);
    let end = calendar::local_day_start(today + 2 * 86_400_000 + 3 * 3_600_000);
    let events: Vec<calendar::Event> = calendar::events(now, end, prefs.calendars.as_deref()).into_iter().filter(|e| e.end_ms > now).collect();
    if events.is_empty() {
        return;
    }
    let account: Option<String> = None;
    let projects: Vec<(String, String)> = state.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
    let plan = calls::prospects_to_create(&events, account.as_deref(), &prefs.domains, &projects);
    if plan.is_empty() {
        return;
    }
    let mut made = 0;
    for (name, domains) in plan {
        match state.store.create_project(&name) {
            Ok(p) => {
                for d in domains {
                    prefs.domains.insert(d, p.id.clone());
                }
                made += 1;
            }
            Err(e) => log::warn!("prospect from the calendar not created: {e:#}"),
        }
    }
    if made > 0 {
        let _ = calls::save_prefs(&state.data_dir, &prefs);
        log::info!("{made} prospects created from the calendar");
        app_menu::refresh_lists(app);
        let _ = app.emit_to("main", "menu", serde_json::json!({ "action": "projects_changed" }));
    }
}

/// A Google sign-in waiting in the browser, cancelled from Settings.
static GOOGLE_CANCEL: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>> = Mutex::new(None);

/// Connect Google Calendar (card 14.1): opens Google's sign-in in the browser and waits
/// (5 minutes at most) for the person to allow read-only calendar access.
#[tauri::command]
async fn google_calendar_connect(app: AppHandle) -> Result<CallPrefsView, String> {
    let dir = app.state::<AppState>().data_dir.clone();
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Some(old) = GOOGLE_CANCEL.lock().unwrap().replace(cancel.clone()) {
        old.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let result = gcal::connect(&app, &dir, cancel).await;
    GOOGLE_CANCEL.lock().unwrap().take();
    result.map_err(|e| format!("{e:#}"))?;
    // Calendars picked one by one before: the Google ones count too.
    let mut p = calls::load_prefs(&dir);
    if let Some(chosen) = p.calendars.as_mut() {
        for c in gcal::cached_calendars() {
            if !chosen.contains(&c.id) {
                chosen.push(c.id);
            }
        }
        calls::save_prefs(&dir, &p).map_err(err)?;
    }
    app_menu::refresh_lists(&app);
    Ok(call_prefs(app.state()))
}

#[tauri::command]
fn google_calendar_cancel() {
    if let Some(c) = GOOGLE_CANCEL.lock().unwrap().take() {
        c.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Disconnect Google Calendar: revoked at Google, removed from the Keychain and from memory.
#[tauri::command]
async fn google_calendar_disconnect(app: AppHandle) -> Result<CallPrefsView, String> {
    disconnect_google(&app, "Calendar events: disconnected").await?;
    Ok(call_prefs(app.state()))
}

/// "when" ("ask" / "auto" / "nothing"), "which" ("all" / "external"), or "calendars" (a list of ids, or null for all).
#[tauri::command(async)]
fn set_call_pref(state: State<'_, AppState>, key: String, value: serde_json::Value) -> Result<CallPrefsView, String> {
    let mut p = calls::load_prefs(&state.data_dir);
    match (key.as_str(), value) {
        ("when", serde_json::Value::String(s)) => p.when = s,
        ("which", serde_json::Value::String(s)) => p.which = s,
        ("auto_prospects", serde_json::Value::Bool(b)) => p.auto_prospects = b,
        ("calendars", serde_json::Value::Null) => p.calendars = None,
        ("calendars", v @ serde_json::Value::Array(_)) => p.calendars = Some(serde_json::from_value(v).map_err(|e| e.to_string())?),
        // Undo what the call card's ✕ remembered.
        ("forget_app", serde_json::Value::String(s)) => p.ignored_apps.retain(|a| a != &s),
        ("forget_meeting", serde_json::Value::String(s)) => p.ignored_meetings.retain(|m| m.id != s),
        ("forget_always", serde_json::Value::String(s)) => p.always_start.retain(|a| a != &s),
        _ => return Err(format!("unknown call setting {key}")),
    }
    calls::save_prefs(&state.data_dir, &p).map_err(err)?;
    Ok(call_prefs(state))
}

/// Ask macOS for calendar access (card 6.3); answers once the person chose.
#[tauri::command]
async fn calendar_request_access() -> Result<bool, String> {
    let before = calendar::status();
    let granted = tauri::async_runtime::spawn_blocking(calendar::request).await.map_err(|e| e.to_string())?;
    log::info!("calendar access asked: {before} -> {} (granted: {granted})", calendar::status());
    Ok(granted)
}

/// A development run started from another app (calendar access goes to that app); None in the real app.
#[tauri::command(async)]
fn calendar_launched_from() -> Option<String> {
    calendar::launched_from()
}

/// Today's and tomorrow's calendar events (card 6.3).
#[tauri::command(async)]
fn calendar_events(state: State<'_, AppState>) -> Vec<calendar::Event> {
    let p = calls::load_prefs(&state.data_dir);
    let now = store::now_ms();
    let today = calendar::local_day_start(now);
    // Through the end of tomorrow: the start of the day after, found the same way.
    let end = calendar::local_day_start(today + 2 * 86_400_000 + 3 * 3_600_000);
    calendar::events(today, end, p.calendars.as_deref())
}

/// Apartee as an MCP server for Claude (card 16.2): stdin/stdout, read only, then exit.
pub fn run_mcp() {
    mcp::serve_stdio();
}

/// Settings → Privacy → Use your calls in Claude: whether Claude Desktop has Apartee.
#[tauri::command(async)]
fn claude_status() -> mcp::ClaudeStatus {
    mcp::claude_status(&mcp::claude_config_path())
}

/// Add Apartee to Claude Desktop's configuration, or take it out (`on`).
#[tauri::command(async)]
fn connect_claude(on: bool) -> Result<mcp::ClaudeStatus, String> {
    let status = mcp::connect_claude_desktop(on)?;
    log::info!("claude desktop {}", if on { "connected" } else { "disconnected" });
    Ok(status)
}

/// Read Google Calendar again now, when it's connected and allowed (otherwise nothing to do).
async fn refresh_google(app: &AppHandle) {
    let dir = app.state::<AppState>().data_dir.clone();
    if gcal::available() && gcal::connected(&dir) {
        if let Err(e) = gcal::refresh(&dir).await {
            log::warn!("google calendar not refreshed: {e:#}");
        }
        app_menu::refresh_lists(app);
    }
}

/// Settings → Calls → Google Calendar → Refresh now.
#[tauri::command]
async fn google_calendar_refresh(app: AppHandle) -> CallPrefsView {
    refresh_google(&app).await;
    call_prefs(app.state())
}

/// A meeting on the main screen's "Coming up": the event, and the prospect it's for when known.
#[derive(Serialize)]
struct UpcomingCall {
    event: calendar::Event,
    project_id: Option<String>,
    project_name: Option<String>,
    /// From Google Calendar signed in on this Mac, else the Mac's Calendar app.
    google: bool,
}

/// The main screen's "Coming up": meetings going on now, today and tomorrow, from the Mac's
/// Calendar app and Google Calendar, each matched to its prospect from the guests' email
/// domains (as the call card does). `refresh`: read Google again first.
#[tauri::command]
async fn upcoming_calls(app: AppHandle, refresh: bool) -> Vec<UpcomingCall> {
    if refresh {
        refresh_google(&app).await;
    }
    auto_prospects(&app);
    let state = app.state::<AppState>();
    let prefs = calls::load_prefs(&state.data_dir);
    let now = store::now_ms();
    let today = calendar::local_day_start(now);
    let end = calendar::local_day_start(today + 2 * 86_400_000 + 3 * 3_600_000);
    let account: Option<String> = None;
    let projects: Vec<(String, String)> = state.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
    calendar::events(now.saturating_sub(3 * 3_600_000), end, prefs.calendars.as_deref())
        .into_iter()
        .filter(|e| e.end_ms > now)
        .map(|e| {
            let own = calls::own_domains(&e, account.as_deref());
            let ext = calls::external_domains(&e, &own);
            let project_id = calls::prospect_for(&ext, &prefs.domains, &projects);
            let project_name = project_id.as_ref().and_then(|id| projects.iter().find(|(p, _)| p == id)).map(|(_, n)| n.clone());
            UpcomingCall { google: e.id.starts_with("google:"), event: e, project_id, project_name }
        })
        .collect()
}

/// Coaching nudges during a call (build plan, card 8.1): every 10 s, rules on
/// the transcript, the checklist and the calendar; no AI.
fn start_coach(app: AppHandle, recording_id: String) {
    tauri::async_runtime::spawn(async move {
        let rules = {
            let state = app.state::<AppState>();
            nudges::effective(nudges::load_personal(&state.data_dir))
        };
        let mut coach = nudges::Coach::with_rules(rules);
        // The transcript, read as it grows: not the whole file every 10 s (audit C.7).
        let mut tail: Option<store::TranscriptTail> = None;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            let state = app.state::<AppState>();
            let Some(meta) = state.writer.lock().unwrap().as_ref().map(|w| w.meta()).filter(|m| m.id == recording_id) else { break };
            if is_paused(&state) {
                continue;
            }
            if tail.is_none() {
                tail = state.store.transcript_tail(&meta.project_id, &meta.id);
            }
            let lines: Vec<listen::TranscriptLine> = tail.as_mut().map(|t| t.refresh()).unwrap_or_default().into_iter().filter(|l| !l.partial).collect();
            let wall = store::now_ms();
            let now_ms = lines.last().map(|l| l.end_ms).unwrap_or(0).max(wall.saturating_sub(meta.started_at).saturating_sub(state.pause_clock.lock().unwrap().1));
            let minutes_left = state.call.lock().unwrap().as_ref().and_then(|c| c.event.as_ref()).filter(|e| e.end_ms > wall).map(|e| (e.end_ms - wall).div_ceil(60_000));
            let required_open: Vec<String> = state
                .checklist
                .lock()
                .unwrap()
                .as_ref()
                .map(|c| c.lock().unwrap().items.iter().filter(|i| i.item.required && !i.done).map(|i| i.item.text.clone()).collect())
                .unwrap_or_default();
            // Listen mode, unless the rep joined with their microphone (audit B.11).
            let listen_only = meta.mode == store::Mode::Listen && !app.state::<AppState>().mic_joined.load(std::sync::atomic::Ordering::SeqCst);
            let snap = nudges::Snapshot { lines: &lines, now_ms, listen_only, minutes_left, required_open };
            if let Some(n) = coach.check(&snap) {
                let _ = app.emit("nudge", n);
            }
        }
    });
}

/// The coaching nudges' rules (card 8.2) in force.
#[derive(Serialize)]
struct NudgeSettings {
    rules: nudges::Rules,
    /// The person changed some on this Mac.
    personal: bool,
}

fn nudge_settings_of(state: &AppState) -> NudgeSettings {
    let personal = nudges::load_personal(&state.data_dir);
    NudgeSettings { rules: nudges::effective(personal), personal: personal.is_some() }
}

#[tauri::command(async)]
fn nudge_settings(state: State<'_, AppState>) -> NudgeSettings {
    nudge_settings_of(&state)
}

/// Change one nudge on this Mac. `kind: null` puts back Apartee's rules.
#[tauri::command(async)]
fn set_nudge_rule(state: State<'_, AppState>, kind: Option<String>, on: bool, threshold: u32) -> Result<NudgeSettings, String> {
    let now = nudge_settings_of(&state);
    let Some(kind) = kind else {
        let _ = std::fs::remove_file(state.data_dir.join("nudges.json"));
        return Ok(nudge_settings_of(&state));
    };
    let mut rules = now.rules;
    let r = rules.get_mut(&kind).ok_or("unknown nudge")?;
    *r = nudges::Rule { on, threshold };
    nudges::save_personal(&state.data_dir, &rules.clamped()).map_err(err)?;
    Ok(nudge_settings_of(&state))
}

/// A checklist written from the knowledge for a kind of call (card 10.3): one AI request, about 1 to 2 cents.
#[tauri::command]
async fn draft_checklist(state: State<'_, AppState>, kind: String, project_id: Option<String>) -> Result<Vec<checklist::ChecklistItem>, String> {
    let provider = current_provider(&state).ok_or(no_provider())?;
    let knowledge = knowledge::Knowledge::new(&state.knowledge_dir()).combined();
    if knowledge.as_deref().is_none_or(|k| k.trim().is_empty()) {
        return Err("add your product documents to Knowledge first: the checklist is written from them".into());
    }
    let prospect = project_id.as_deref().and_then(|p| state.store.load_prospect(p)).map(|(_, t)| t);
    let language = shortcut::load_prefs(&state.data_dir).ui_language;
    let user = checklist::draft_message(&kind, knowledge.as_deref(), prospect.as_deref(), &language);
    let text = provider.complete_patient(prompts::Task::Checklist, &user, 900).await.map_err(|e| format!("{e:#}"))?;
    let items = checklist::parse_draft(&text);
    if items.is_empty() {
        return Err("the AI didn't write a checklist; try again".into());
    }
    Ok(items)
}

/// The scrubbed end of the app's log, to show before sending (card 11.2).
#[tauri::command(async)]
fn support_logs_preview(app: AppHandle) -> Option<String> {
    support::recent_logs(&app.path().app_log_dir().ok()?)
}

/// What a support request says about this Mac, without a word of any call (pilot audit MAC-7):
/// versions and memory, permissions, the speech model, the kinds of audio devices (never their
/// names), the update, and the last three calls' health with the copilot's time to card.
fn support_diagnostics(app: &AppHandle) -> serde_json::Value {
    let state = app.state::<AppState>();
    let devices = audio::devices::list();
    let kinds = |list: &[audio::devices::AudioDevice]| list.iter().map(|d| serde_json::json!({ "kind": d.kind, "default": d.is_default })).collect::<Vec<_>>();
    serde_json::json!({
        "app": env!("CARGO_PKG_VERSION"),
        "macos": support::os_version(),
        "arch": std::env::consts::ARCH,
        "ram_gb": perf::ram_gb(),
        "memory_free_pct": perf::memory_free_pct(),
        "permissions": permissions::status(),
        "speech_model": {
            "installed": models::required_installed(&state.models_dir),
            "loaded": state.asr.lock().map(|a| a.is_some()).unwrap_or(false),
            "downloading": *state.downloading.lock().unwrap(),
            "missing_mb": models::missing_bytes(&state.models_dir) / 1_000_000,
            "free_disk_gb": models::free_bytes(&state.models_dir).map(|b| b / 1_000_000_000),
        },
        "audio": { "inputs": kinds(&devices.inputs), "outputs": kinds(&devices.outputs), "headphones": devices.headphones },
        "update": app.state::<updates::Updates>().status(),
        "recording": state.writer.lock().unwrap().is_some(),
        "ai": current_provider(&state).map(|p| match p {
            copilot::Provider::Anthropic { model, .. } => format!("anthropic ({model})"),
            copilot::Provider::OpenAi { model, local: true, .. } => format!("local server ({model})"),
            copilot::Provider::OpenAi { model, .. } => format!("openai-compatible ({model})"),
        }),
        "recent_calls": perf::recent_calls(),
    })
}

/// Where problems are reported: the project's GitHub issues, else the website.
pub(crate) fn report_url() -> String {
    match updates::GITHUB_REPO.map(str::trim).filter(|r| !r.is_empty()) {
        Some(repo) => format!("https://github.com/{repo}/issues/new"),
        None => "https://apartee.app".into(),
    }
}

/// "Report a problem": the text to paste in the report (this Mac's setup, never a word of a
/// call, and the scrubbed log lines the person was shown, if they chose to add them), and
/// where to report it.
#[derive(Serialize)]
struct SupportReport {
    text: String,
    url: String,
}

#[tauri::command(async)]
fn support_report(app: AppHandle, message: String, logs: Option<String>) -> SupportReport {
    let logs = logs.filter(|l| !l.trim().is_empty()).map(|l| l.lines().filter_map(support::without_ai_use).map(|l| support::scrub_line(&l)).collect::<Vec<_>>().join("\n"));
    let diagnostics = serde_json::to_string_pretty(&support_diagnostics(&app)).unwrap_or_default();
    let mut text = message.trim().to_string();
    text.push_str(&format!("\n\n<details><summary>Diagnostics</summary>\n\n```json\n{diagnostics}\n```\n</details>"));
    if let Some(l) = logs {
        text.push_str(&format!("\n\n<details><summary>Log</summary>\n\n```\n{l}\n```\n</details>"));
    }
    SupportReport { text, url: report_url() }
}

/// Personal AI instructions (card 10.2): answer length, tone and a short note.
#[tauri::command(async)]
fn answer_style(state: State<'_, AppState>) -> style::AnswerStyle {
    style::load(&state.data_dir)
}

#[tauri::command(async)]
fn set_answer_style(state: State<'_, AppState>, value: style::AnswerStyle) -> Result<style::AnswerStyle, String> {
    style::save(&state.data_dir, value).map_err(err)
}

/// Learn the rep's voice from their own lines on recent calls (voice.rs), save it and return the style.
#[tauri::command]
async fn learn_voice(state: State<'_, AppState>) -> Result<LearnedVoice, String> {
    let provider = current_provider(&state).ok_or(no_provider())?;
    let (voice, calls) = voice::learn(&provider, &state.store).await.map_err(|e| format!("{e:#}"))?;
    let s = style::load(&state.data_dir);
    let style = style::save(&state.data_dir, style::AnswerStyle { voice, voice_learned: true, ..s }).map_err(err)?;
    Ok(LearnedVoice { style, calls })
}

/// "Learn from my calls": the new style, and how many calls the voice was learned from.
#[derive(Serialize)]
struct LearnedVoice {
    style: style::AnswerStyle,
    calls: usize,
}

/// Once there are enough calls, learn the voice on its own, once: after that only the rep changes it.
fn learn_voice_once(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let s = style::load(&state.data_dir);
        if s.voice_learned || !s.voice.is_empty() || !voice::ready(&state.store) {
            return;
        }
        let Some(provider) = current_provider(&state) else { return };
        match voice::learn(&provider, &state.store).await {
            Ok((voice, _)) => {
                let s = style::load(&state.data_dir);
                if !s.voice_learned && s.voice.is_empty() {
                    let _ = style::save(&state.data_dir, style::AnswerStyle { voice, voice_learned: true, ..s });
                }
            }
            Err(e) => log::warn!("voice not learned: {e:#}"),
        }
    });
}

/// What was measured on a call, for the recap's coaching section (card 8.3).
#[tauri::command(async)]
fn call_stats(state: State<'_, AppState>, project_id: String, recording_id: String) -> Result<coaching::CallStats, String> {
    let d = state.store.get_recording(&project_id, &recording_id).map_err(err)?;
    Ok(coaching::measure(&d))
}

/// Draft the company profile from the website (card 7.5): about a cent of AI, once.
#[tauri::command]
async fn company_profile_draft(state: State<'_, AppState>, url: String) -> Result<String, String> {
    let provider = current_provider(&state).ok_or(no_provider())?;
    let language = shortcut::load_prefs(&state.data_dir).ui_language;
    onboarding::draft_profile(&provider, &url, &language).await.map_err(|e| format!("{e:#}"))
}

/// Save the profile the person checked, as a knowledge file.
#[tauri::command]
async fn save_company_profile(app: AppHandle, state: State<'_, AppState>, markdown: String) -> Result<&'static str, String> {
    knowledge::Knowledge::new(&state.knowledge_dir()).add_file("company-profile.md", &markdown).map_err(err)?;
    reindex(app);
    Ok("saved")
}

/// Starter packs (card 10.4): ordinary knowledge files to edit.
const STARTER_PACKS: &[(&str, &str, &str)] = &[
    ("objections", "objection battlecards.md", include_str!("../resources/starter/objection-battlecards.md")),
    ("email", "follow-up email structure.md", include_str!("../resources/starter/follow-up-email-structure.md")),
];

#[tauri::command]
async fn add_starter_pack(app: AppHandle, state: State<'_, AppState>, pack: String) -> Result<&'static str, String> {
    let (_, name, text) = STARTER_PACKS.iter().find(|(id, _, _)| *id == pack).ok_or("unknown pack")?;
    knowledge::Knowledge::new(&state.knowledge_dir()).add_file(name, text).map_err(err)?;
    reindex(app);
    Ok("saved")
}

/// The onboarding's voice check: the microphone's loudness as "mic-level" events, for up to 30 s.
#[tauri::command(async)]
fn mic_test_start(app: AppHandle, state: State<'_, AppState>, mic: Option<String>) -> Result<onboarding::MicTest, String> {
    if state.writer.lock().unwrap().is_some() {
        return Err("a recording is running".into());
    }
    onboarding::start_mic_test(app, mic).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn mic_test_stop() {
    onboarding::stop_mic_test()
}

/// Open at login (card 7.7): "on", "off", "needs_approval" or "unavailable".
#[tauri::command]
fn login_item_status() -> &'static str {
    onboarding::login_item_status()
}

#[tauri::command]
fn set_login_item(on: bool) -> Result<&'static str, String> {
    onboarding::set_login_item(on).map_err(err)
}

/// The consent reminder of the recording in progress (the copilot asks when it opens).
#[tauri::command]
fn consent_card(state: State<'_, AppState>) -> Option<consent::Card> {
    state.consent.lock().unwrap().clone()
}

/// The rep closed the reminder ("done"), copied the chat notice ("copied"), or
/// the first answer closed it ("auto"). Logged with the recording (card 1.2).
#[tauri::command]
fn consent_action(app: AppHandle, state: State<'_, AppState>, action: String) -> Result<(), String> {
    if !["done", "copied", "auto"].contains(&action.as_str()) {
        return Err(format!("unknown consent action {action}"));
    }
    if let Some(w) = state.writer.lock().unwrap().as_ref() {
        w.consent_action(&action);
    }
    // The notice was given (or copied for the chat): answers may start.
    if action != "auto" && state.consent_wait.swap(false, std::sync::atomic::Ordering::SeqCst) {
        if let Some(c) = state.copilot.lock().unwrap().as_ref() {
            c.wait_for_consent(false);
        }
        let _ = app.emit("consent-wait", false);
    }
    if action != "copied" {
        *state.consent.lock().unwrap() = None;
        let _ = app.emit("consent", None::<consent::Card>);
    }
    Ok(())
}

/// Settings → Calls → Consent reminder (card 1.4).
#[tauri::command(async)]
fn consent_setting(state: State<'_, AppState>) -> consent::Setting {
    consent::setting(&consent::load_prefs(&state.data_dir))
}

#[tauri::command(async)]
fn set_consent_setting(state: State<'_, AppState>, mode: String) -> Result<consent::Setting, String> {
    consent::save_mode(&state.data_dir, &mode).map_err(err)?;
    Ok(consent_setting(state))
}

/// "Don't record calls with this prospect" (card 1.5).
#[tauri::command(async)]
fn set_do_not_record(app: AppHandle, state: State<'_, AppState>, project_id: String, on: bool) -> Result<store::Project, String> {
    let p = state.store.set_do_not_record(&project_id, on).map_err(err)?;
    app_menu::refresh(&app);
    Ok(p)
}

/// The prospect open in the main window (or none), for the menus at the top of the screen.
#[tauri::command]
fn set_menu_context(app: AppHandle, project_id: Option<String>) {
    app_menu::set_context(&app, project_id);
}

/// The floating copilot's window settings (build plan, cards 4.5–4.7).
#[derive(Serialize)]
struct CopilotWindowView {
    in_shares: bool,
    /// The notes window closes once a note is saved.
    notes_close: bool,
    hide_behind_main: bool,
    show_on: String,
    /// "floating" or "notch" (list 9).
    placement: String,
    /// The notch's size (or a band's on a screen without one), for the page's folded band.
    notch: notch::Area,
}

#[tauri::command]
fn copilot_window_prefs(state: State<'_, AppState>) -> CopilotWindowView {
    let p = copilot_window::load_prefs(&state.data_dir);
    CopilotWindowView { in_shares: p.in_shares, notes_close: p.notes_close, hide_behind_main: p.hide_behind_main, show_on: p.show_on, placement: p.placement, notch: notch::area() }
}

/// Change one of them: "in_shares" or "hide_behind_main" (true/false), or "show_on" ("this" / "meeting").
#[tauri::command]
fn set_copilot_window_pref(app: AppHandle, state: State<'_, AppState>, key: String, value: serde_json::Value) -> Result<CopilotWindowView, String> {
    let mut p = copilot_window::load_prefs(&state.data_dir);
    match (key.as_str(), &value) {
        ("in_shares", serde_json::Value::Bool(on)) => {
            p.in_shares = *on;
            copilot_window::apply_in_shares(&app, *on);
        }
        ("hide_behind_main", serde_json::Value::Bool(on)) => p.hide_behind_main = *on,
        ("notes_close", serde_json::Value::Bool(on)) => p.notes_close = *on,
        ("show_on", serde_json::Value::String(s)) if s == "this" || s == "meeting" => p.show_on = s.clone(),
        ("placement", serde_json::Value::String(s)) if s == "floating" || s == "notch" => p.placement = s.clone(),
        _ => return Err(format!("unknown copilot setting {key}")),
    }
    copilot_window::save_prefs(&state.data_dir, &p).map_err(err)?;
    if key == "placement" {
        copilot_window::apply_placement(&app, &state.data_dir, p.placement == "notch");
    }
    app_menu::refresh(&app);
    Ok(copilot_window_prefs(state))
}

// Knowledge: learned answers (used from the next recording on). Knowledge files come from
// the Knowledge page.

/// "Test a question": what the copilot would show on a call if a prospect asked this, with
/// the sections it read. The same knowledge, search, request and checks as on a call.
#[tauri::command]
async fn try_question(app: AppHandle, question: String, language: String) -> Result<copilot::trial::Trial, String> {
    let question: String = question.trim().chars().take(300).collect();
    if question.is_empty() {
        return Err("Type a question first.".into());
    }
    let language = if matches!(language.as_str(), "en" | "fr" | "es") { language } else { "en".into() };
    let (provider, knowledge_base, knowledge_dir) = {
        let state = app.state::<AppState>();
        let provider = current_provider(&state).ok_or("Choose the AI in Settings to test a question.")?;
        let knowledge_base = knowledge::Knowledge::new(&state.knowledge_dir()).combined().ok_or("Add your knowledge first.")?;
        (provider, knowledge_base, state.knowledge_dir())
    };
    let saved = knowledge::Knowledge::new(&knowledge_dir).saved_answers();
    let semantic = search_model_now(&app).map(|embedder| semantic::Semantic { embedder, knowledge_dir });
    copilot::trial::try_question(&provider, &knowledge_base, &saved, semantic.as_ref(), &question, &language).await.map_err(err)
}

/// A knowledge file as Apartee read it.
#[tauri::command(async)]
fn knowledge_file_text(state: State<'_, AppState>, id: String) -> Result<knowledge::FileRead, String> {
    knowledge::Knowledge::new(&state.knowledge_dir()).file_text(&id).ok_or_else(|| "This file can't be shown.".to_string())
}

#[tauri::command(async)]
fn list_learned(state: State<'_, AppState>) -> Vec<knowledge::LearnedAnswer> {
    knowledge::Knowledge::new(&state.knowledge_dir()).learned()
}

/// Save an answer to a question the copilot couldn't answer (or edit one: `id`).
#[tauri::command(async)]
fn put_learned(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
    question: String,
    answer: String,
    project_id: Option<String>,
    recording_id: Option<String>,
) -> Result<knowledge::LearnedAnswer, String> {
    let l = knowledge::Knowledge::new(&state.knowledge_dir())
        .put_learned(id.as_deref(), &question, &answer, project_id, recording_id)
        .map_err(err)?;
    reindex(app);
    Ok(l)
}


/// Disconnect Google Calendar: revoked, forgotten, its calendars unpicked.
async fn disconnect_google(app: &AppHandle, audit_detail: &str) -> Result<(), String> {
    let dir = app.state::<AppState>().data_dir.clone();
    gcal::disconnect(&dir).await.map_err(|e| format!("{e:#}"))?;
    let mut p = calls::load_prefs(&dir);
    if let Some(chosen) = p.calendars.as_mut() {
        chosen.retain(|id| !id.starts_with("google:"));
        calls::save_prefs(&dir, &p).map_err(err)?;
    }
    app_menu::refresh_lists(app);
    let _ = audit_detail;
    let _ = app.emit("call-prefs-changed", ());
    Ok(())
}

// ---------------------------------------------------------------- knowledge files

/// A Markdown file typed or pasted in.
#[tauri::command(async)]
fn add_knowledge_file(app: AppHandle, state: State<'_, AppState>, file_name: String, content: String) -> Result<knowledge::KnowledgeFile, String> {
    let f = knowledge::Knowledge::new(&state.knowledge_dir()).add_file(&file_name, &content).map_err(err)?;
    reindex(app);
    Ok(f)
}

/// A PDF, Word, text or HTML file (base64), converted to Markdown on the Mac.
#[tauri::command(async)]
fn add_knowledge_document(app: AppHandle, state: State<'_, AppState>, file_name: String, data_base64: String) -> Result<knowledge::KnowledgeFile, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data_base64.as_bytes()).map_err(|_| "the file could not be read".to_string())?;
    if bytes.len() > 40 * 1024 * 1024 {
        return Err("the file is over 40 MB".into());
    }
    let f = knowledge::Knowledge::new(&state.knowledge_dir()).add_document(&file_name, &bytes).map_err(err)?;
    reindex(app);
    Ok(f)
}

#[tauri::command(async)]
fn remove_knowledge_file(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    knowledge::Knowledge::new(&state.knowledge_dir()).remove_file(&id).map_err(err)?;
    reindex(app);
    Ok(())
}

/// Import (or refresh) a docs site into knowledge files.
#[tauri::command]
async fn import_docs_site(app: AppHandle, state: State<'_, AppState>, url: String) -> Result<gitbook::DocSource, String> {
    let dir = state.knowledge_dir();
    let app2 = app.clone();
    let s = gitbook::import(&dir, &url, move |p| {
        let _ = app2.emit("docs-import-progress", p);
    })
    .await
    .map_err(|e| format!("{e:#}"))?;
    reindex(app);
    Ok(s)
}

#[tauri::command(async)]
fn remove_docs_site(app: AppHandle, state: State<'_, AppState>, url: String) -> Result<(), String> {
    gitbook::remove(&state.knowledge_dir(), &url).map_err(err)?;
    reindex(app);
    Ok(())
}

// Meaning-based search: optional model, background indexing.

/// The app's languages, for its interface and for calls: English, French and Spanish.
pub(crate) const LANGUAGES: [&str; 3] = ["en", "fr", "es"];

/// One of the app's languages, else English (a language dropped since, such as "de").
pub(crate) fn supported_language(language: &str) -> String {
    if LANGUAGES.contains(&language) { language.into() } else { "en".into() }
}

/// The interface language changed: the menu bar follows.
#[tauri::command]
fn set_ui_language(app: AppHandle, state: State<'_, AppState>, language: String) -> Result<(), String> {
    let mut prefs = shortcut::load_prefs(&state.data_dir);
    prefs.ui_language = supported_language(&language);
    shortcut::save_prefs(&state.data_dir, &prefs).map_err(err)?;
    tray::refresh(&app);
    // The menus at the top of the screen are made again in the new language.
    app_menu::install(&app);
    Ok(())
}

fn load_embedder(app: AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut loading = state.embedder_loading.lock().unwrap();
        if *loading || state.embedder.lock().unwrap().is_some() {
            return;
        }
        *loading = true;
    }
    let paths: Vec<_> = models::EMBEDDER.iter().map(|m| models::model_path(&state.models_dir, m)).collect();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = semantic::Embedder::load_files(&paths[0], &paths[1], &paths[2]);
        let state = app2.state::<AppState>();
        *state.embedder_loading.lock().unwrap() = false;
        match result {
            Ok(e) => {
                *state.embedder.lock().unwrap() = Some(Arc::new(e));
                log::info!("search model loaded");
                reindex(app2.clone());
            }
            Err(e) => log::error!("failed to load the search model: {e:#}"),
        }
    });
}

// ---------------------------------------------------------------- models loaded only around calls (audit A.5)

/// Bumped each time the call models are wanted, so an older "free them" timer does nothing.
static CALL_MODELS_WANTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// How long the call models stay loaded once nothing needs them.
const CALL_MODELS_IDLE: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// A call is coming (detected, one minute before a calendar call, or starting): load
/// speaker separation, voiceprints and search in the background if they aren't loaded.
/// `search: false` when the caller loads search itself right away (the call is starting).
/// `speakers: false` for a 1-on-1 call: its speaker model (gigabytes) isn't loaded ahead.
fn warm_call_models(app: &AppHandle, search: bool, speakers: bool) {
    CALL_MODELS_WANTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let state = app.state::<AppState>();
    let paused_now = SEPARATION_PAUSED.load(std::sync::atomic::Ordering::SeqCst) && state.writer.lock().unwrap().is_some();
    if speakers && live_separation(&state.models_dir) && !paused_now {
        load_diarizer(app.clone());
    }
    if search && models::EMBEDDER.iter().all(|m| models::is_installed(&state.models_dir, m)) {
        load_embedder(app.clone());
    }
    free_call_models_later(app);
}

/// Live speaker separation's memory peaked at 3.5 to 4.1 GB on calls (CTO audit, §2), against
/// 1.0 to 1.2 GB without it. On a Mac with 8 GB or less it would push a 60-minute call with
/// video into swap: there, voices aren't separated during the call (decision D6, pilot audit
/// MAC-1). Only the prospect's voices go unlabelled; everything else works the same.
pub const SMALL_MAC_GB: u64 = 8;

/// Whether this Mac separates voices live (pure but for the Mac's memory).
fn live_separation(models_dir: &std::path::Path) -> bool {
    let installed = models::SPEAKER_MODELS.iter().all(|m| models::is_installed(models_dir, m));
    installed && separation_fits(perf::ram_gb())
}

/// Whether live separation fits this much memory (pure): unknown memory counts as enough.
fn separation_fits(ram_gb: u64) -> bool {
    ram_gb == 0 || ram_gb > SMALL_MAC_GB
}

/// During a call, the Mac ran short of memory and separation was dropped (pilot audit MAC-1):
/// it stays off until the next recording.
static SEPARATION_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Below this much memory still available (macOS's memory pressure level), separation stops.
const SEPARATION_MIN_FREE_PCT: u64 = 15;

/// The search model, loaded now if needed (it takes about a second), for work that
/// needs it right away: the copilot at call start, trends.
fn search_model_now(app: &AppHandle) -> Option<Arc<semantic::Embedder>> {
    let state = app.state::<AppState>();
    if let Some(e) = state.embedder.lock().unwrap().clone() {
        return Some(e);
    }
    if !models::EMBEDDER.iter().all(|m| models::is_installed(&state.models_dir, m)) {
        return None;
    }
    let paths: Vec<_> = models::EMBEDDER.iter().map(|m| models::model_path(&state.models_dir, m)).collect();
    match semantic::Embedder::load_files(&paths[0], &paths[1], &paths[2]) {
        Ok(e) => {
            let e = Arc::new(e);
            let mut slot = state.embedder.lock().unwrap();
            let e = slot.get_or_insert(e).clone();
            drop(slot);
            log::info!("search model loaded");
            reindex(app.clone());
            CALL_MODELS_WANTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            free_call_models_later(app);
            Some(e)
        }
        Err(e) => {
            log::error!("failed to load the search model: {e:#}");
            None
        }
    }
}

/// Free the call models after a quiet spell: no recording, no call detected, and
/// nothing else asked for them meanwhile. Checked again later while a call goes on.
fn free_call_models_later(app: &AppHandle) {
    let wanted = CALL_MODELS_WANTED.load(std::sync::atomic::Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CALL_MODELS_IDLE);
        if CALL_MODELS_WANTED.load(std::sync::atomic::Ordering::SeqCst) != wanted {
            return; // wanted again since: that request has its own timer
        }
        let state = app.state::<AppState>();
        let busy = state.writer.lock().unwrap().is_some() || state.call.lock().unwrap().is_some() || state.indexing.load(std::sync::atomic::Ordering::Acquire);
        if busy {
            free_call_models_later(&app); // look again in 5 minutes
            return;
        }
        let had_diarizer = state.diarizer.lock().map(|mut d| d.take().is_some()).unwrap_or(false);
        let had_embedder = state.embedder.lock().unwrap().take().is_some();
        if had_diarizer || had_embedder {
            log::info!("call models freed after 5 idle minutes (speaker separation: {had_diarizer}, search: {had_embedder})");
        }
    });
}

/// After Stop: speaker separation's memory (about 2.4 GB once it has run on a call) is freed
/// a minute later instead of five, unless a recording starts again meanwhile. Being still in
/// the meeting doesn't keep it: the rep stopped recording. The search model keeps its timer.
const SPEAKERS_FREED_AFTER_STOP: std::time::Duration = std::time::Duration::from_secs(60);

fn free_speaker_model_after_stop(app: &AppHandle) {
    let wanted = CALL_MODELS_WANTED.load(std::sync::atomic::Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SPEAKERS_FREED_AFTER_STOP);
        if CALL_MODELS_WANTED.load(std::sync::atomic::Ordering::SeqCst) != wanted {
            return; // a call or a recording wants the models again
        }
        let state = app.state::<AppState>();
        if state.writer.lock().unwrap().is_some() {
            return; // recording again: the usual timer frees them after that call
        }
        if state.diarizer.lock().map(|mut d| d.take().is_some()).unwrap_or(false) {
            log::info!("speaker separation freed a minute after the recording stopped");
        }
    });
}

/// Compute vectors for new or changed knowledge sections, in the background.
/// Large knowledge needs meaning search: the first time the knowledge is too big to send
/// whole, download the search model (118 MB) in the background, then load it and index.
/// Knowledge small enough goes to the AI in full and never needs it.
fn want_search_model(app: &AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FETCHING: AtomicBool = AtomicBool::new(false);
    let state = app.state::<AppState>();
    if models::EMBEDDER.iter().all(|m| models::is_installed(&state.models_dir, m)) || FETCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let dir = state.knowledge_dir();
    let models_dir = state.models_dir.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let large = tauri::async_runtime::spawn_blocking(move || {
            knowledge::Knowledge::new(&dir).combined().is_some_and(|d| d.trim().len() > copilot::kb::SEND_WHOLE_MAX_CHARS)
        })
        .await
        .unwrap_or(false);
        if large {
            log::info!("the knowledge is too big to send whole: downloading the search model");
            match models::download(&models_dir, &models::EMBEDDER, |_| {}).await {
                Ok(()) => {
                    log::info!("search model downloaded");
                    warm_call_models(&app, true, true);
                }
                // Tried again at the next knowledge change or launch.
                Err(e) => log::warn!("search model not downloaded: {e:#}"),
            }
        }
        FETCHING.store(false, Ordering::Release);
    });
}

/// The questions each section of a searched knowledge base answers, for the sections
/// that have none yet, then their vectors. Stops when a call starts (the rest is written
/// at the next indexing) and when the knowledge changes again.
fn write_section_questions(app: &AppHandle, embedder: &semantic::Embedder, dir: &std::path::Path) {
    use std::sync::atomic::Ordering;
    let state = app.state::<AppState>();
    if !shortcut::load_prefs(&state.data_dir).section_questions {
        return;
    }
    let Some(provider) = current_provider(&state) else { return };
    let Some(doc) = knowledge::Knowledge::new(dir).combined() else { return };
    let kb = copilot::kb::KnowledgeBase::new(&doc);
    // A small knowledge base goes whole into every request: nothing is searched.
    if kb.is_whole() {
        return;
    }
    let t = std::time::Instant::now();
    let go_on = || state.writer.lock().unwrap().is_none() && !state.index_again.load(Ordering::Acquire);
    match tauri::async_runtime::block_on(asks::update(&provider, dir, &kb, go_on)) {
        Ok(0) => {}
        Ok(n) => log::info!("questions written for {n} knowledge sections in {:?}", t.elapsed()),
        Err(e) => log::warn!("section questions not written: {e:#}"),
    }
    // The questions' vectors: one model run each, not during a call either.
    if state.writer.lock().unwrap().is_some() {
        INDEX_AFTER_CALL.store(true, Ordering::Release);
        return;
    }
    if let Err(e) = asks::index(embedder, dir) {
        log::warn!("section questions not indexed: {e:#}");
    }
}

/// Knowledge indexing was put off because a call was being recorded: done after Stop.
static INDEX_AFTER_CALL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// After Stop: the indexing a call put off, if any.
fn reindex_after_call(app: &AppHandle) {
    if INDEX_AFTER_CALL.swap(false, std::sync::atomic::Ordering::AcqRel) {
        log::info!("knowledge indexing put off during the call: starting now");
        reindex(app.clone());
    }
}

fn reindex(app: AppHandle) {
    use std::sync::atomic::Ordering;
    want_search_model(&app);
    let state = app.state::<AppState>();
    // Never during a recording: indexing hundreds of sections takes minutes of CPU next to the
    // call app (19 Nov 2026: two calls at 9.5 GB, speaker separation behind). New sections are
    // still found by their words meanwhile.
    if state.writer.lock().unwrap().is_some() {
        INDEX_AFTER_CALL.store(true, Ordering::Release);
        return;
    }
    let Some(embedder) = state.embedder.lock().unwrap().clone() else { return };
    if state.indexing.swap(true, Ordering::AcqRel) {
        state.index_again.store(true, Ordering::Release);
        return;
    }
    let dir = state.knowledge_dir();
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("index".into())
        .spawn(move || {
            // Background work: below the call app, the transcription and Apartee's own screens.
            nemotron::yield_to_call();
            let state = app2.state::<AppState>();
            let recording = || state.writer.lock().unwrap().is_some();
            loop {
                state.index_again.store(false, Ordering::Release);
                let t = std::time::Instant::now();
                match semantic::index(&embedder, &dir, || !recording(), |p| {
                    let _ = app2.emit("semantic-index-progress", &p);
                }) {
                    Ok(0) => {}
                    Ok(n) => log::info!("indexed {n} knowledge sections in {:?}", t.elapsed()),
                    Err(e) => log::warn!("knowledge indexing failed: {e:#}"),
                }
                if recording() {
                    // A call started meanwhile: the rest after it.
                    INDEX_AFTER_CALL.store(true, Ordering::Release);
                    break;
                }
                // Then the questions each section answers (asks.rs): written by the AI for the
                // sections that have none, never while a call is being recorded.
                write_section_questions(&app2, &embedder, &dir);
                if !state.index_again.load(Ordering::Acquire) {
                    break;
                }
            }
            state.indexing.store(false, Ordering::Release);
            let _ = app2.emit("semantic-ready", ());
        })
        .ok();
}

/// Ask the imported docs site for a draft answer to a question (after calls; ~20 s).
#[tauri::command]
async fn draft_answer(state: State<'_, AppState>, question: String) -> Result<gitbook::Draft, String> {
    let dir = state.knowledge_dir();
    gitbook::draft_answer(&dir, &question).await.map_err(|e| format!("{e:#}"))
}

// Across all projects: home overview, open questions, search.

#[tauri::command(async)]
fn get_overview(state: State<'_, AppState>) -> insights::Overview {
    // It reads every recording ever made: keep the last result while no file changed
    // (checked without opening them) and for at most a minute, for "this week" (audit A.4).
    static CACHE: Mutex<Option<(u64, u64, insights::Overview)>> = Mutex::new(None);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&state.store.fingerprint(), &mut h);
    store::fingerprint_dir(&state.knowledge_dir(), &mut h, 0);
    let key = std::hash::Hasher::finish(&h);
    let now = store::now_ms();
    if let Some((k, at, o)) = CACHE.lock().unwrap().as_ref() {
        if *k == key && now.saturating_sub(*at) < 60_000 {
            return o.clone();
        }
    }
    let o = insights::overview(&state.store, &state.knowledge_dir());
    *CACHE.lock().unwrap() = Some((key, now, o.clone()));
    o
}

#[tauri::command(async)]
fn list_questions(state: State<'_, AppState>) -> Vec<insights::QuestionGroup> {
    insights::questions(&state.store, &state.knowledge_dir())
}

/// Questions → All: every question prospects asked, answered from the knowledge or not.
#[tauri::command(async)]
fn all_questions(state: State<'_, AppState>) -> Vec<insights::QuestionGroup> {
    insights::all_questions(&state.store, &state.knowledge_dir())
}

/// Mark a question as not needing an answer, or reopen it.
#[tauri::command(async)]
fn set_question_dismissed(state: State<'_, AppState>, key: String, dismissed: bool) -> Result<(), String> {
    insights::set_dismissed(&state.knowledge_dir(), &key, dismissed).map_err(err)
}

#[tauri::command(async)]
fn search_calls(state: State<'_, AppState>, query: String) -> Vec<insights::SearchHit> {
    insights::search(&state.store, &query, 60)
}

#[tauri::command(async)]
fn delete_learned(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    knowledge::Knowledge::new(&state.knowledge_dir()).delete_learned(&id).map_err(err)?;
    reindex(app);
    Ok(())
}

#[tauri::command]
fn show_copilot(app: AppHandle) {
    copilot_window::show(&app);
}

/// Collapse the floating copilot to a slim bar, or expand it.
#[tauri::command]
fn set_copilot_collapsed(app: AppHandle, collapsed: bool) -> Result<(), String> {
    copilot_window::set_collapsed(&app, collapsed).map_err(|e| e.to_string())
}

#[tauri::command]
fn copilot_collapsed() -> bool {
    copilot_window::is_collapsed()
}

/// The copilot page measured itself: resize the window to fit, on screen.
#[tauri::command]
fn fit_copilot(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    copilot_window::fit(&app, width, height).map_err(|e| e.to_string())
}

#[tauri::command]
fn hide_copilot(app: AppHandle) {
    copilot_window::hide(&app);
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    copilot_window::copy_text(&text).then_some(()).ok_or_else(|| "could not copy".to_string())
}

#[derive(Serialize)]
struct Started {
    recording: store::RecordingMeta,
    copilot_active: bool,
    checklist: Vec<checklist::ItemState>,
}

#[tauri::command]
async fn start_listening(
    app: AppHandle,
    project_id: String,
    mode: store::Mode,
    mic: Option<String>,
    language: String,
    title: Option<String>,
    checklist: Option<Vec<checklist::ChecklistItem>>,
    // You and one other person: no speaker separation. None (the call card, the menu bar):
    // from the calendar invitation.
    one_on_one: Option<bool>,
) -> Result<Started, String> {
    if app.state::<AppState>().session.lock().unwrap().is_some() {
        return Err("already recording".into());
    }
    // Requested by a detected call? Then it ends with that call, but only if it starts
    // (audit A.13). Any other start is never stopped by a call ending.
    let state = app.state::<AppState>();
    let pending = state.pending_auto.lock().unwrap().take();
    let card = state.pending_card.lock().unwrap().take();
    let started = match start_session(&app, project_id, mode, mic, language, title, checklist, one_on_one) {
        Ok(s) => s,
        Err(e) => {
            // The call card may be gone: the menu bar says so.
            tray::refresh(&app);
            return Err(e);
        }
    };
    state.auto_started.store(pending.unwrap_or(false), std::sync::atomic::Ordering::SeqCst);
    *state.recording_card.lock().unwrap() = card;
    Ok(started)
}

/// Start a recording in a project (from the UI or the menu bar).
/// The one meeting with attendees on the calendar now (started, or starting within 5 minutes),
/// when there is exactly one and the calendar can be read.
fn meeting_now(state: &AppState) -> Option<calendar::Event> {
    if !calendar::readable() {
        return None;
    }
    let now = store::now_ms();
    let p = calls::load_prefs(&state.data_dir);
    let mut on: Vec<calendar::Event> = calendar::events(now.saturating_sub(3 * 3_600_000), now + 5 * 60_000, p.calendars.as_deref())
        .into_iter()
        .filter(|e| e.start_ms <= now + 5 * 60_000 && e.end_ms > now && !e.attendees.is_empty())
        .collect();
    (on.len() == 1).then(|| on.remove(0))
}

fn start_session(
    app: &AppHandle,
    project_id: String,
    mode: store::Mode,
    mic: Option<String>,
    language: String,
    title: Option<String>,
    // This recording's checklist; None = no checklist.
    checklist_items: Option<Vec<checklist::ChecklistItem>>,
    // You and one other person: no speaker separation. None = from the calendar.
    one_on_one: Option<bool>,
) -> Result<Started, String> {
    // A call language the app no longer offers (German, Italian, Portuguese) records in English.
    let language = supported_language(&language);
    let state = app.state::<AppState>();
    // What shows by itself on this call: the rep's choice, as it is
    // now (Settings can change it during the call).
    display::load(&state.data_dir);
    // "Don't record calls with this prospect" (card 1.5): refused, whoever asks
    // (the app, the menu bar). The interface words it from this code.
    if let Ok(p) = state.store.get_project(&project_id) {
        if p.do_not_record {
            return Err(format!("do_not_record:{}", p.name));
        }
    }
    // The onboarding's voice check holds the microphone: the call needs it (audit B.11).
    onboarding::stop_mic_test();
    // Remember it as the starting point for the project's next recording.
    let checklist_items = match checklist_items {
        Some(items) => Some(state.store.save_checklist(&project_id, items).map_err(err)?).filter(|i| !i.is_empty()),
        None => None,
    };
    let mut session = state.session.lock().unwrap();
    if session.is_some() {
        return Err("already recording".into());
    }
    let writer = Arc::new(
        state
            .store
            .start_recording(&project_id, mode, &language, title.as_deref())
            .map_err(|e| format!("{e:#}"))?,
    );
    // Consent reminder (cards 1.1–1.4): shown at the top of the copilot, and logged with the recording.
    let detected = state.call.lock().unwrap().clone();
    let account: Option<String> = None;
    // The meeting this recording is for: the detected call's, else the card's it was started
    // from, before the call was seen (audit B.11).
    let card_event = state.call_card.lock().unwrap().as_ref().and_then(|c| c.event.clone());
    let event = detected.as_ref().and_then(|d| d.event.clone()).or(card_event);
    // Anyone from outside invited? From the detected call, else that meeting, else the one
    // meeting on the calendar now (audit B.11). Unknown counts as a customer call.
    let meeting = event.clone().or_else(|| meeting_now(&state));
    let external = detected.as_ref().and_then(|d| d.external).or_else(|| {
        let e = meeting.as_ref()?;
        (!e.attendees.is_empty()).then(|| calls::has_outside_attendees(e, &calls::own_domains(e, account.as_deref())))
    });
    // You and one other person (chosen at Start, else the invitation): the call audio is that
    // person, so no speaker separation and none of its memory. It can be turned on mid-call.
    let from_calendar = one_on_one.is_none();
    let one_on_one = live_separation(&state.models_dir) && one_on_one.unwrap_or_else(|| meeting.as_ref().is_some_and(calls::is_one_on_one));
    let card = {
        let setting = consent::setting(&consent::load_prefs(&state.data_dir));
        // "Only outside the company" (cards 1.4, 6.5): a calendar call with only colleagues needs no reminder.
        if setting.mode == "external_only" && external == Some(false) {
            None
        } else {
            consent::card_for(&setting, &language)
        }
    };
    // This call's outside domains now point to this prospect (card 6.4).
    if let Some(event) = event.as_ref() {
        let mut prefs = calls::load_prefs(&state.data_dir);
        let own = calls::own_domains(event, account.as_deref());
        let mut changed = false;
        for d in calls::external_domains(event, &own) {
            if prefs.domains.get(&d) != Some(&project_id) {
                prefs.domains.insert(d, project_id.clone());
                changed = true;
            }
        }
        if changed {
            let _ = calls::save_prefs(&state.data_dir, &prefs);
        }
    }
    if let Some(c) = &card {
        writer.set_consent(consent::Log { shown_at: store::now_ms(), version: c.version.clone(), action: None, acted_at: None });
    }
    *state.consent.lock().unwrap() = card.clone();
    // "Answers wait for the notice" (read again when the copilot is handed over below).
    let consent_wait = card.as_ref().is_some_and(|c| c.required);
    let _ = app.emit("consent", card);
    shortcut::set_answer_keys(app, true);
    // The session is locked until the end of this function, and the menu bar reads it:
    // refreshing the menu bar from here waits on this thread's own lock, for ever (every
    // start froze the app, 0.1.11 to 0.1.13). It is refreshed once, at the end.
    clear_card(app);
    start_coach(app.clone(), writer.meta().id.clone());
    state.mic_joined.store(false, std::sync::atomic::Ordering::SeqCst);
    attention_set(app, |a| a.start(mode == store::Mode::Listen));
    // The recording's checklist, ticked live (empty when off: the copilot then never checks it).
    let live_checklist = Arc::new(Mutex::new(match &checklist_items {
        Some(items) => checklist::LiveChecklist::new(items, Some(writer.checklist_path())),
        None => checklist::LiveChecklist::new(&[], None),
    }));

    // The company's words, fixed in every line (and given to the copilot).
    let corrector = Arc::new(state.make_corrector(Some(&project_id), &language));
    log::info!("{} glossary terms", corrector.len());
    *state.corrector.lock().unwrap() = corrector.clone();
    let call_provider = current_provider(&state);
    // Copilot only when a provider key and some knowledge are set;
    // otherwise Apartee still transcribes (and the checklist can be ticked by hand).
    let copilot = match (call_provider.clone(), knowledge::Knowledge::new(&state.knowledge_dir()).combined()) {
        (Some(provider), Some(knowledge_base)) => {
            // The brief plus what earlier calls established.
            let brief = state.store.load_prospect(&project_id).map(|(_, text)| text);
            let learned_about = state.store.load_profile(&project_id).map(|p| format!("## What we know from earlier calls\n\n{}", profile::to_markdown(&p)));
            let terms = corrector.terms();
            let glossary = (!terms.is_empty()).then(|| {
                format!(
                    "## Terms you may hear on this call\n\nThe transcript is automatic and may still misspell these names and abbreviations; read a near miss as the term: {}",
                    terms.join(", ")
                )
            });
            let prospect = [brief, learned_about, glossary].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
            let prospect = (!prospect.is_empty()).then_some(prospect);
            let (a, b, c, w) = (app.clone(), app.clone(), app.clone(), writer.clone());
            // Answers the rep already knows (mastery.rs): read once per call.
            let known = mastery::load(&state.data_dir);
            let call_start = writer.meta().started_at;
            // Per card: when it first appeared, and the known question it matches (decided once
            // its question is there).
            let cards: Arc<Mutex<std::collections::HashMap<u64, (u64, Option<Option<String>>)>>> = Arc::new(Mutex::new(std::collections::HashMap::new()));
            let held = Arc::new(Mutex::new(std::collections::HashMap::<u64, bool>::new()));
            Some(Copilot::start(
                CopilotConfig {
                    provider,
                    knowledge_base,
                    prospect,
                    language: language.clone(),
                    listen_only: mode == store::Mode::Listen,
                    // Loaded now if the call came with no warning (about a second).
                    semantic: search_model_now(app).map(|embedder| semantic::Semantic { embedder, knowledge_dir: state.knowledge_dir() }),
                    style: style::load(&state.data_dir).block(),
                    turns: shortcut::load_prefs(&state.data_dir).copilot_turns,
                    second_pass: shortcut::load_prefs(&state.data_dir).copilot_second_pass,
                    citations: shortcut::load_prefs(&state.data_dir).copilot_citations,
                    saved: knowledge::Knowledge::new(&state.knowledge_dir()).saved_answers(),
                },
                live_checklist.clone(),
                move |mut s: copilot::Suggestion| {
                    {
                        let now = store::now_ms();
                        let mut seen = cards.lock().unwrap();
                        let entry = seen.entry(s.id).or_insert((now.saturating_sub(call_start), None));
                        if entry.1.is_none() && !s.question.trim().is_empty() {
                            // Never for "Help me now", "Not in your knowledge" or a partly confirmed answer.
                            entry.1 = Some((!s.on_demand && !s.not_in_kb).then(|| known.quiet_for(&s.question, now)).flatten());
                        }
                        s.shown_ms = Some(entry.0);
                        if let Some(Some(topic)) = &entry.1 {
                            s.quiet = s.check.is_none();
                            // The documented answer moved on since the rep learned it: show it in full.
                            if s.done && s.quiet && known.changed(topic, &s.bullets.join(" ")) {
                                s.quiet = false;
                                s.changed = true;
                            }
                        }
                    }
                    // Answers on request (display.rs): an answer the rep didn't ask for is worked
                    // out and saved with the call, but never shown. Decided once per card, so a
                    // card already on screen finishes when the setting changes mid-answer.
                    let hold = *held.lock().unwrap().entry(s.id).or_insert_with(|| display::holds(display::now(), s.on_demand));
                    if hold {
                        s.held = true;
                        w.add_suggestion(&s);
                        return;
                    }
                    w.add_suggestion(&s);
                    let _ = a.emit("suggestion", s);
                },
                move |st: copilot::CopilotStatus| {
                    let _ = b.emit("copilot-status", st);
                },
                move |items| {
                    let _ = c.emit("checklist", items);
                },
            ))
        }
        _ => None,
    };

    // Speaker separation is on whenever its model is installed. If it isn't loaded yet (a
    // call started with no warning), it loads now and joins the call a few seconds in:
    // the worker skips its steps until the model is there (audit A.5).
    SEPARATION_PAUSED.store(false, std::sync::atomic::Ordering::SeqCst);
    warm_call_models(app, false, !one_on_one);
    if one_on_one {
        log::info!("1-on-1 call ({}): speaker separation off", if from_calendar { "from the invitation" } else { "chosen" });
        // Loaded for an earlier call or ahead of this one: freed now (never waiting for it).
        if let Ok(mut d) = state.diarizer.try_lock() {
            if d.take().is_some() {
                log::info!("speaker separation freed for this 1-on-1 call");
            }
        }
    }
    let separate = live_separation(&state.models_dir);
    if !separate && perf::ram_gb() > 0 && perf::ram_gb() <= SMALL_MAC_GB {
        log::info!("live speaker separation off on this {} GB Mac", perf::ram_gb());
    }
    let cfg = ListenConfig {
        use_mic: mode == store::Mode::Call,
        mic_device: mic,
        language,
        vad_model: models::model_path(&state.models_dir, &models::SILERO_VAD),
        diarizer: separate.then(|| state.diarizer.clone()),
        separate_now: !one_on_one,
        on_voiceprint: {
            let app = app.clone();
            Some(Arc::new(move |voice| recognise_voice(&app, voice)))
        },
        on_same_voice: {
            let app = app.clone();
            Some(Arc::new(move |from, to| same_voice(&app, from, to)))
        },
    };
    state.speaker_names.lock().unwrap().clear();
    *state.session_attendees.lock().unwrap() =
        state.store.load_prospect(&project_id).map(|(_, text)| speakers::attendees(&text)).unwrap_or_default();
    let app2 = app.clone();
    let app3 = app.clone();
    let feed = copilot.clone();
    let w = writer.clone();
    // Battlecards pop up when a competitor or objection is said (local, no AI).
    let deck = Arc::new(Mutex::new(knowledge::Knowledge::new(&state.knowledge_dir()).deck()));
    log::info!("{} battlecards ready", deck.lock().unwrap().len());
    // Every line, from the transcriber or corrected by the speaker check, goes through here.
    let deliver: Arc<dyn Fn(listen::TranscriptLine) + Send + Sync> = Arc::new(move |mut line: listen::TranscriptLine| {
        // The glossary's words, spelled as the company writes them (drafts too).
        let fixer = app2.state::<AppState>().corrector.lock().unwrap().clone();
        line.text = fixer.fix(&line.text);
        // The prospect is still speaking: their turn isn't over (copilot, `turns`).
        if line.partial && line.speaker == audio::Speaker::Client {
            if let Some(c) = &feed {
                c.client_speaking();
            }
        }
        // The copilot and the saved transcript only get final lines, never drafts.
        // A line shown before its speaker is known is saved with its update.
        if !line.partial {
            // Call audio is coming through (card 4.1).
            if line.speaker == audio::Speaker::Client {
                attention_update(&app2, |a| a.client_line());
            }
            if line.voice_fixed {
                w.update_line(&line);
            } else if !line.voice_pending {
                w.add_line(&line);
            }
            // Introductions name the voice (lines with a known speaker only).
            if !line.voice_pending && !line.voice_fixed {
                name_from_introduction(&app2, &line);
            }
            if !line.voice_update && display::now().battlecards {
                if let Ok(mut d) = deck.lock() {
                    for card in d.check(&line.text, line.start_ms, std::time::Instant::now()) {
                        let _ = app2.emit("battlecard", card);
                    }
                }
            }
            if let Some(c) = &feed {
                if line.voice_update {
                    c.update_voice(line.id, line.voice);
                } else {
                    c.push(line.clone());
                }
            }
        } else if !display::now().battlecards {
            // Battlecards only when asked for (display.rs).
        } else if let Ok(mut d) = deck.lock() {
            // Battlecards from the live draft: the card shows as the word is said,
            // not after the sentence ends (each card shows at most once per cooldown).
            for card in d.check(&line.text, line.start_ms, std::time::Instant::now()) {
                let _ = app2.emit("battlecard", card);
            }
        }
        // Speech (a draft too) is a sign of life: no "Are you still there?".
        note_activity(&app2);
        let _ = app2.emit("transcript", line);
    });
    // Context check of unsure speaker labels: only with separated voices and an AI provider.
    let checker = match (separate, &copilot, call_provider) {
        (true, Some(_), Some(provider)) => {
            let (app_n, deliver_fix) = (app.clone(), deliver.clone());
            Some(speaker_check::SpeakerCheck::start(
                provider,
                move || app_n.state::<AppState>().speaker_names.lock().map(|n| n.clone()).unwrap_or_default(),
                move |line| deliver_fix(line),
            ))
        }
        _ => None,
    };
    let started = ListenSession::start(
        cfg,
        state.asr.clone(),
        move |line| {
            if let Some(c) = &checker {
                c.push(&line);
            }
            deliver(line);
        },
        Arc::new(move |h| {
            let app = &app3;
            attention_update(app, |a| a.health(h.clone()));
            let _ = app.emit("audio-health", h);
        }),
    );
    let s = match started {
        Ok(s) => s,
        Err(e) => {
            // Don't leave an empty recording behind.
            let m = writer.meta();
            let _ = state.store.delete_recording(&m.project_id, &m.id);
            // Nor what the start already turned on (pilot audit MAC-15): the consent card, the
            // answer shortcuts and the attention watch. attention_set, not attention_update: the
            // session is locked here, and the menu bar reads it.
            *state.consent.lock().unwrap() = None;
            let _ = app.emit("consent", None::<consent::Card>);
            shortcut::set_answer_keys(app, false);
            attention_set(app, |a| a.stop());
            return Err(format!("{e:#}"));
        }
    };
    *session = Some(s);
    // How well the Mac keeps up during the call, every 5 minutes (perf.rs).
    perf::call_started(state.data_dir.clone());
    let copilot_active = copilot.is_some();
    // "Answers wait for the notice": told before any line reaches the copilot.
    let wait = consent_wait;
    state.consent_wait.store(wait, std::sync::atomic::Ordering::SeqCst);
    if let Some(c) = copilot.as_ref().filter(|_| wait) {
        c.wait_for_consent(true);
    }
    *state.copilot.lock().unwrap() = copilot;
    let items = live_checklist.lock().unwrap().items.clone();
    *state.checklist.lock().unwrap() = Some(live_checklist);
    let recording = writer.meta();
    *state.writer.lock().unwrap() = Some(writer);
    *state.pause_clock.lock().unwrap() = (None, 0);
    state.paused.store(false, std::sync::atomic::Ordering::SeqCst);
    *state.inactivity.lock().unwrap() = Some(inactivity::Watch::new(store::now_ms()));
    // No idle sleep while recording (pilot audit MAC-17).
    awake::hold();
    // Watched only while recording (audit C.7): nothing wakes up once a second at idle.
    tauri::async_runtime::spawn(watch_inactivity(app.clone(), INACTIVITY_WATCH.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1));
    drop(session);
    if copilot_active {
        // "Show on: the display with the meeting" (card 4.6).
        copilot_window::place_for_call(app, &state.data_dir);
        show_copilot(app.clone());
    }
    let _ = app.emit("listening", true);
    tray::refresh(app);
    Ok(Started { recording, copilot_active, checklist: items })
}

#[tauri::command]
async fn stop_listening(app: AppHandle) -> Result<Option<store::RecordingMeta>, String> {
    stop_session(&app).await
}

/// Stop the recording, transcribe what is left, and save it.
/// A stop is under way; the recording it saved, for a second caller (audit B.6).
/// The longest Stop waits for the call's workers before saving anyway.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAST_STOPPED: Mutex<Option<store::RecordingMeta>> = Mutex::new(None);

/// Stop the recording, one stop at a time (audit B.6). Two can be asked at once: the call
/// ending (automatic stop), inactivity, the menu bar, the Stop button. A second caller waits
/// for the first and gets the same result, instead of saving the call while the first is
/// still transcribing its last words.
async fn stop_session(app: &AppHandle) -> Result<Option<store::RecordingMeta>, String> {
    use std::sync::atomic::Ordering;
    if STOPPING.swap(true, Ordering::SeqCst) {
        while STOPPING.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        return Ok(LAST_STOPPED.lock().unwrap().clone());
    }
    *LAST_STOPPED.lock().unwrap() = None;
    let result = stop_session_once(app).await;
    if let Ok(saved) = &result {
        *LAST_STOPPED.lock().unwrap() = saved.clone();
    }
    STOPPING.store(false, Ordering::SeqCst);
    result
}

async fn stop_session_once(app: &AppHandle) -> Result<Option<store::RecordingMeta>, String> {
    let state = app.state::<AppState>();
    // How long Stop takes, part by part (logged, and sent with the call's last health report).
    let stop_started = std::time::Instant::now();
    state.recording_card.lock().unwrap().take();
    copilot_window::recording_ended();
    if state.inactivity.lock().unwrap().take().is_some_and(|w| w.ends_at().is_some()) {
        let _ = app.emit("inactivity", None::<u64>);
    }
    let session = state.session.lock().unwrap().take();
    state.paused.store(false, std::sync::atomic::Ordering::SeqCst);
    if let Some(s) = &session {
        let prints = s.all_voiceprints();
        if let Some(w) = state.writer.lock().unwrap().as_ref() {
            // Your team's voices only: a prospect's voiceprint is never written to disk.
            let names = state.speaker_names.lock().unwrap().clone();
            w.save_voiceprints(&speakers::team_prints(&prints, &names));
        }
        remember_voices(app, &prints);
    }
    let workers_started = std::time::Instant::now();
    if let Some(s) = session {
        // Joining the workers can take a moment (the last words are transcribed; speaker
        // separation finishes without its backlog, see speakers::finish_backlog).
        // Never longer than STOP_WAIT: a worker that doesn't end (the mic stream hang of
        // 16 Nov 2026) is left behind and the call is saved with what it has.
        let join = tauri::async_runtime::spawn_blocking(move || s.stop());
        match tokio::time::timeout(STOP_WAIT, join).await {
            Ok(r) => r.map_err(|e| e.to_string())?,
            Err(_) => {
                log::error!("stop: {} at {} s, saving the call without waiting further", listen::stopping_at(), STOP_WAIT.as_secs());
                // Speaker separation still working: it ends at its next step and frees the
                // model for the next call (it used to work on for up to a minute).
                speakers::abandon_running();
            }
        }
    }
    let workers_ms = workers_started.elapsed().as_millis() as u64;
    // Dropping the last sender ends the copilot worker after its current call.
    drop(state.copilot.lock().unwrap().take());
    let summary = state.checklist.lock().unwrap().take().map(|c| c.lock().unwrap().summary());
    let writer = state.writer.lock().unwrap().take();
    let save_started = std::time::Instant::now();
    let finished = writer.map(|w| w.finish(summary).map_err(|e| format!("{e:#}")));
    let save_ms = save_started.elapsed().as_millis() as u64;
    let total_ms = stop_started.elapsed().as_millis() as u64;
    if finished.is_some() {
        log::info!("stop: {total_ms} ms (call workers {workers_ms} ms, saving {save_ms} ms)");
    }
    // The call's last health report (nothing is sent when no call was running).
    perf::call_ended(&state.data_dir, finished.is_some().then_some(perf::StopTimes { total_ms, workers_ms, save_ms }));
    let saved = match finished {
        Some(r) => Some(r?),
        None => None,
    };
    let _ = app.emit("listening", false);
    awake::release();
    shortcut::set_answer_keys(&app, false);
    attention_update(&app, |a| a.stop());
    *state.consent.lock().unwrap() = None;
    state.consent_wait.store(false, std::sync::atomic::Ordering::SeqCst);
    let _ = app.emit("consent", None::<consent::Card>);
    if let Some(m) = &saved {
        let _ = app.emit("recording-stopped", m);
        // The notes window has nothing to add to once the call is over.
        popups::hide(app, popups::NOTES);
        // The recap is written in the background (one AI call), after every call with
        // something said, the copilot on or not, so every call gets its summary and follow-ups.
        if m.line_count > 0 {
            let (app, p, r) = (app.clone(), m.project_id.clone(), m.id.clone());
            POST_CALL.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tauri::async_runtime::spawn(async move {
                match make_recap(&app, &p, &r).await {
                    Ok(_) => {
                        let _ = app.emit("recap-ready", &r);
                        refresh_profile_later(&app, &p);
                    }
                    Err(e) => log::warn!("recap failed: {e}"),
                }
                POST_CALL.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                // Then, with nobody waiting: every answer card against the knowledge.
                check_answers(&app, &p, &r).await;
            });
        }
    }
    if saved.is_some() {
        free_speaker_model_after_stop(app);
    }
    reindex_after_call(app);
    tray::refresh(app);
    Ok(saved)
}

/// The most cards one call's check reads (a long call has 20 to 60).
const CHECK_MAX_CARDS: usize = 80;

/// After a call (answer accuracy audit, step 4): every answer card the copilot showed is
/// read again against the knowledge, with thinking on, and the verdict kept on the card
/// (shown on the saved call). A "Not in your knowledge" that the knowledge answers is
/// flagged in the questions inbox as "in the docs". Numbers only in the log.
async fn check_answers(app: &AppHandle, project_id: &str, recording_id: &str) {
    let state = app.state::<AppState>();
    if !shortcut::load_prefs(&state.data_dir).check_answers {
        return;
    }
    let Some(provider) = current_provider(&state).map(|p| p) else { return };
    let cards: Vec<copilot::Suggestion> = state
        .store
        .suggestions(project_id, recording_id)
        .into_iter()
        // The copilot's own cards (not the Ask box's), finished, not checked yet.
        .filter(|s| s.id < ASK_ID_START && s.done && s.checked.is_none() && !s.question.trim().is_empty())
        .take(CHECK_MAX_CARDS)
        .collect();
    if cards.is_empty() {
        return;
    }
    let Some(doc) = knowledge::Knowledge::new(&state.knowledge_dir()).combined() else { return };
    let mut kb = copilot::kb::KnowledgeBase::new(&doc);
    let embedder = search_model_now(app);
    if embedder.is_some() {
        kb.attach_vectors(&semantic::VectorCache::load(&state.knowledge_dir()));
        kb.attach_asks(&asks::vectors(&state.knowledge_dir()));
    }
    let client = copilot::anthropic::patient_client();
    let started = std::time::Instant::now();
    let (mut backed, mut partly, mut wrong, mut missed, mut failed) = (0, 0, 0, 0, 0);
    for card in &cards {
        let evidence = answer_check::evidence(&kb, card, embedder.as_deref());
        let user = answer_check::message(card, &evidence);
        let verdict = match provider.complete_thinking(&client, prompts::Task::AnswerCheck, &user, answer_check::MAX_TOKENS).await {
            Ok(reply) => answer_check::parse(&reply),
            Err(e) => {
                log::warn!("answer check: request failed: {e:#}");
                // A refused key: the rest would fail the same way.
                failed += 1;
                if failed >= 3 {
                    break;
                }
                None
            }
        };
        let Some(check) = verdict else { continue };
        match check.grade {
            answer_check::Grade::Backed => backed += 1,
            answer_check::Grade::Partly => partly += 1,
            answer_check::Grade::Wrong => wrong += 1,
            answer_check::Grade::Missed => missed += 1,
        }
        if let Err(e) = state.store.set_check(project_id, recording_id, card.id, check) {
            log::warn!("answer check not saved: {e:#}");
        }
    }
    log::info!(
        "answer check: {} cards in {} s: {backed} backed, {partly} partly, {wrong} wrong, {missed} missed, {failed} not checked",
        cards.len(),
        started.elapsed().as_secs()
    );
    let _ = app.emit("answers-checked", recording_id);
}

/// After-call work under way (the call's report, its recap): an update waits for it before
/// restarting the app (pilot audit MAC-11).
pub static POST_CALL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Once per launch: calls the app never finished (crash, force-quit, power loss) are finished
/// now (pilot audit MAC-9): they end at their last line, and get their recap, as a call
/// stopped normally does.
static INTERRUPTED_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn finish_interrupted(app: &AppHandle) {
    if INTERRUPTED_DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let state = app.state::<AppState>();
    let current = state.writer.lock().unwrap().as_ref().map(|w| w.meta().id);
    for m in state.store.interrupted(current.as_deref()) {
        let closed = match state.store.close_interrupted(&m.project_id, &m.id) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("an interrupted call couldn't be finished: {e:#}");
                continue;
            }
        };
        log::info!("finished an interrupted call ({} lines)", closed.line_count);
        // Older ones are only closed: no questions from weeks ago, no burst of recaps (their
        // reports were lost with the versions before this one).
        if store::now_ms().saturating_sub(closed.started_at) > 7 * 86_400_000 {
            continue;
        }
        if closed.line_count > 0 {
            let (app, p, r) = (app.clone(), closed.project_id.clone(), closed.id.clone());
            tauri::async_runtime::spawn(async move {
                match make_recap(&app, &p, &r).await {
                    Ok(_) => {
                        let _ = app.emit("recap-ready", &r);
                    }
                    Err(e) => log::warn!("recap of an interrupted call failed: {e}"),
                }
            });
        }
        let _ = app.emit("interrupted-call", &closed.id);
    }
}

/// Build and save the recap of a recording.
async fn make_recap(app: &AppHandle, project_id: &str, recording_id: &str) -> Result<recap::Recap, String> {
    let state = app.state::<AppState>();
    // Part of the call it sums up (a Free workspace counts it with that call).
    let provider = current_provider(&state).ok_or(no_provider())?;
    let detail = state.store.get_recording(project_id, recording_id).map_err(err)?;
    let prospect = state.store.load_prospect(project_id).map(|(_, t)| t);
    let k = knowledge::Knowledge::new(&state.knowledge_dir());
    let knowledge = k.combined();
    // Learned answers close to the call's open questions.
    let open: Vec<_> = recap::open_questions(&detail).iter().map(|q| insights::words(q)).collect();
    let learned: Vec<(String, String)> = k
        .learned()
        .into_iter()
        .filter(|l| {
            let w = insights::words(&l.question);
            open.iter().any(|o| insights::similarity(o, &w) >= 0.4)
        })
        .take(10)
        .map(|l| (l.question, l.answer))
        .collect();
    let path = state.store.recap_path(project_id, recording_id).map_err(err)?;
    let earlier = state.store.load_profile(project_id).map(|p| profile::to_markdown(&p));
    let style = style::load(&state.data_dir).block();
    let r = recap::generate(&provider, &detail, prospect.as_deref(), earlier.as_deref(), knowledge.as_deref(), &learned, style.as_deref(), &path)
        .await
        .map_err(|e| format!("{e:#}"))?;
    update_mastery(app, &detail, &r);
    learn_voice_once(app);
    Ok(r)
}

/// After a recap: each question the copilot answered that the rep answered well themselves,
/// starting before the card appeared, counts toward knowing it; a wrong or partial answer
/// brings its full card back (mastery.rs).
fn update_mastery(app: &AppHandle, detail: &store::RecordingDetail, r: &recap::Recap) {
    if r.answer_checks.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let mut m = mastery::load(&state.data_dir);
    let me_starts: Vec<u64> = detail.lines.iter().filter(|l| !l.partial && l.speaker == audio::Speaker::Me).map(|l| l.start_ms).collect();
    let cards = recap::answered_cards(detail);
    let now = store::now_ms();
    for (i, check) in r.answer_checks.iter().enumerate() {
        let Some(verdict) = check.answer.as_deref().and_then(mastery::Verdict::parse) else { continue };
        // Same order as the recap was given; by the question if the order slipped.
        let card = cards.get(i).filter(|c| insights::similarity(&insights::words(&c.question), &insights::words(&check.question)) >= 0.5).or_else(|| {
            cards.iter().find(|c| insights::similarity(&insights::words(&c.question), &insights::words(&check.question)) >= 0.5)
        });
        let Some(card) = card else { continue };
        // Asked for with "Help me now": the rep needed help, so it never counts as known.
        if card.on_demand {
            continue;
        }
        let before = card.shown_ms.is_some_and(|shown| mastery::answered_before_card(shown, card.latency_ms, &me_starts));
        m.record(&card.question, &card.bullets.join(" "), verdict, before, &detail.meta.id, now);
    }
    m.prune(now);
    if let Err(e) = mastery::save(&state.data_dir, &m) {
        log::warn!("known answers not saved: {e:#}");
    }
    let proposals = m.proposals(now).len();
    if proposals > 0 {
        let _ = app.emit("mastery-proposals", proposals);
    }
}

#[derive(Serialize)]
struct KnownView {
    id: String,
    question: String,
    /// "I know this" (true), or learned from calls.
    known: bool,
    calls: usize,
}

#[derive(Serialize)]
struct MasteryView {
    /// "Quiet answers for what I know".
    auto: bool,
    /// Shown as a chip now.
    quiet: Vec<KnownView>,
    /// Answered well on 3 calls: offer to show them as chips.
    proposals: Vec<KnownView>,
}

fn known_view(t: &mastery::Topic) -> KnownView {
    KnownView { id: t.id.clone(), question: t.question.clone(), known: t.known, calls: t.calls.len() }
}

#[tauri::command(async)]
fn mastery_view(state: State<'_, AppState>) -> MasteryView {
    let m = mastery::load(&state.data_dir);
    let now = store::now_ms();
    MasteryView { auto: m.auto, quiet: m.quiet_topics(now).into_iter().map(known_view).collect(), proposals: m.proposals(now).into_iter().map(known_view).collect() }
}

/// "I know this" on an answer card. False for questions that always show (prices, security…).
#[tauri::command(async)]
fn mark_known(state: State<'_, AppState>, question: String, answer: String) -> Result<bool, String> {
    let mut m = mastery::load(&state.data_dir);
    let ok = m.mark_known(&question, &answer, store::now_ms()).is_some();
    mastery::save(&state.data_dir, &m).map_err(err)?;
    Ok(ok)
}

/// What the copilot shows by itself during a call (display.rs).
#[tauri::command]
fn copilot_shows(state: State<'_, AppState>) -> display::Shows {
    display::load(&state.data_dir)
}

/// Turn "answers" or "battlecards" by themselves on or off; applies to a call in progress.
#[tauri::command]
fn set_copilot_shows(app: AppHandle, state: State<'_, AppState>, key: String, on: bool) -> Result<display::Shows, String> {
    let shows = display::set(&state.data_dir, &key, on).map_err(err)?;
    let _ = app.emit("copilot-shows", shows);
    Ok(shows)
}

/// Strict answers (the copilot's cited mode, web app audit 1.9): every line of an answer must
/// point at the knowledge, and a line that points at nothing is left out. A setting for now,
/// off by default, while it is measured on real calls.
#[tauri::command]
fn strict_answers(state: State<'_, AppState>) -> bool {
    shortcut::load_prefs(&state.data_dir).copilot_citations
}

/// Turn strict answers on or off: applies from the next call (a call reads it as it starts).
#[tauri::command]
fn set_strict_answers(state: State<'_, AppState>, on: bool) -> Result<bool, String> {
    let mut p = shortcut::load_prefs(&state.data_dir);
    p.copilot_citations = on;
    shortcut::save_prefs(&state.data_dir, &p).map_err(err)?;
    Ok(on)
}

/// "show_again" (forget), "accept" or "decline" a known question; or "auto" on/off (`on`).
#[tauri::command(async)]
fn set_mastery(state: State<'_, AppState>, action: String, id: Option<String>, on: Option<bool>) -> Result<MasteryView, String> {
    let mut m = mastery::load(&state.data_dir);
    let now = store::now_ms();
    match (action.as_str(), id.as_deref()) {
        ("show_again", Some(id)) => m.forget(id, now),
        ("accept", Some(id)) => m.accept(id, now),
        ("decline", Some(id)) => m.decline(id, now),
        ("auto", _) => m.auto = on.unwrap_or(false),
        _ => return Err(format!("unknown mastery action {action}")),
    }
    mastery::save(&state.data_dir, &m).map_err(err)?;
    Ok(mastery_view(state))
}

/// Write (or rewrite) the recap and follow-up email of a saved recording,
/// then bring the prospect's profile up to date.
#[tauri::command]
async fn generate_recap(app: AppHandle, project_id: String, recording_id: String) -> Result<recap::Recap, String> {
    let r = make_recap(&app, &project_id, &recording_id).await?;
    refresh_profile_later(&app, &project_id);
    Ok(r)
}

/// Rebuild the prospect's profile from all its recaps (one AI call).
async fn make_profile(app: &AppHandle, project_id: &str) -> Result<profile::Profile, String> {
    let state = app.state::<AppState>();
    let provider = current_provider(&state).ok_or(no_provider())?;
    let project = state.store.get_project(project_id).map_err(err)?;
    let brief = state.store.load_prospect(project_id).map(|(_, t)| t);
    let recaps = state.store.recaps(project_id);
    let path = state.store.profile_path(project_id).map_err(err)?;
    let p = profile::generate(&provider, &project.name, brief.as_deref(), recaps, &path).await.map_err(|e| format!("{e:#}"))?;
    let _ = app.emit("profile-ready", project_id);
    Ok(p)
}

fn refresh_profile_later(app: &AppHandle, project_id: &str) {
    let (app, p) = (app.clone(), project_id.to_string());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = make_profile(&app, &p).await {
            log::warn!("profile update failed: {e}");
        }
    });
}

/// Build the prospect's profile; with `include_missing`, first write the
/// recaps of calls that have none (one AI call each).
#[tauri::command]
async fn build_profile(app: AppHandle, state: State<'_, AppState>, project_id: String, include_missing: bool) -> Result<profile::Profile, String> {
    if include_missing {
        let missing = state.store.recordings_without_recap(&project_id);
        let total = missing.len();
        for (i, m) in missing.iter().enumerate() {
            let _ = app.emit("profile-progress", serde_json::json!({ "done": i, "total": total }));
            if let Err(e) = make_recap(&app, &project_id, &m.id).await {
                log::warn!("recap of {} failed: {e}", m.id);
            }
        }
    }
    make_profile(&app, &project_id).await
}

#[tauri::command]
fn set_paused(app: AppHandle, paused: bool) -> Result<(), String> {
    set_session_paused(&app, paused)
}

fn set_session_paused(app: &AppHandle, paused: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    let session = state.session.lock().unwrap();
    let s = session.as_ref().ok_or("not recording")?;
    s.set_paused(paused);
    state.paused.store(paused, std::sync::atomic::Ordering::SeqCst);
    drop(session);
    if !paused {
        note_activity(app);
    }
    {
        let mut c = state.pause_clock.lock().unwrap();
        let now = store::now_ms();
        match (paused, c.0) {
            (true, None) => c.0 = Some(now),
            (false, Some(since)) => *c = (None, c.1 + now.saturating_sub(since)),
            _ => {}
        }
    }
    let _ = app.emit("paused", paused);
    tray::refresh(app);
    Ok(())
}

fn is_paused(state: &AppState) -> bool {
    state.paused.load(std::sync::atomic::Ordering::SeqCst)
}

// "Are you still there?" (see inactivity.rs)

/// A sign of life in the live recording; it answers an open "Are you still there?".
fn note_activity(app: &AppHandle) {
    let answered = app.state::<AppState>().inactivity.lock().unwrap().as_mut().is_some_and(|w| w.activity(store::now_ms()));
    if answered {
        let _ = app.emit("inactivity", None::<u64>);
    }
}

/// "Continue" in "Are you still there?": keep recording.
#[tauri::command]
fn keep_recording(app: AppHandle) {
    note_activity(&app);
}

/// When the open "Are you still there?" stops the recording (ms), if one is open.
#[tauri::command]
fn inactivity_ends_at(state: State<'_, AppState>) -> Option<u64> {
    state.inactivity.lock().unwrap().as_ref().and_then(|w| w.ends_at())
}

/// How long the Mac slept between two ticks a second apart (pure): nothing for a merely late
/// tick, the gap beyond the second when it's over 20 s.
fn slept_ms(last: u64, now: u64) -> u64 {
    let gap = now.saturating_sub(last);
    if gap > 20_000 {
        gap - 1_000
    } else {
        0
    }
}

/// Which recording's watch is current: an older one ends at its next tick.
static INACTIVITY_WATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Once a second during a recording: ask after ten quiet minutes, stop the recording when
/// nobody answers. Ends with the recording.
async fn watch_inactivity(app: AppHandle, watch: u64) {
    let mut last_tick = store::now_ms();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let state = app.state::<AppState>();
        if INACTIVITY_WATCH.load(std::sync::atomic::Ordering::SeqCst) != watch || state.writer.lock().unwrap().is_none() {
            return;
        }
        // A second's wait that took much longer: the Mac slept (a lid closed without Stop).
        // That time isn't billed (pilot audit MAC-4).
        let now = store::now_ms();
        let slept = slept_ms(last_tick, now);
        last_tick = now;
        if slept > 0 {
            log::info!("the Mac slept {} s during the recording: not counted", slept / 1000);
            if let Some(w) = state.writer.lock().unwrap().as_ref() {
                w.add_away(slept);
            }
        }
        // The reasons that come from silence (no report from the call audio) appear without an
        // event: looked at again every few seconds (pilot audit MAC-5).
        if store::now_ms() / 1000 % 5 == 0 {
            attention_update(&app, |_| {});
            // The Mac runs short of memory mid-call: speaker separation, the biggest user, stops
            // for the rest of the call and frees its memory (pilot audit MAC-1).
            // Never waits on the model (a step in progress holds it): tried again 5 s later.
            if perf::memory_free_pct().is_some_and(|p| p < SEPARATION_MIN_FREE_PCT) && !SEPARATION_PAUSED.load(std::sync::atomic::Ordering::SeqCst) {
                if let Ok(mut d) = state.diarizer.try_lock() {
                    SEPARATION_PAUSED.store(true, std::sync::atomic::Ordering::SeqCst);
                    if d.take().is_some() {
                        log::warn!("memory low: speaker separation stopped for the rest of the call");
                    }
                }
            }
        }
        let step = state.inactivity.lock().unwrap().as_mut().map(|w| w.tick(store::now_ms()));
        match step {
            Some(inactivity::Step::Ask { ends_at }) => {
                log::info!("nobody spoke for a while: asking before stopping the recording");
                // The question shows in the floating copilot (expanded) and the main window.
                if state.copilot.lock().unwrap().is_some() {
                    let _ = copilot_window::set_collapsed(&app, false);
                    copilot_window::show(&app);
                }
                let _ = app.emit("inactivity", Some(ends_at));
            }
            Some(inactivity::Step::End) => {
                log::info!("no answer: stopping the recording for inactivity");
                let _ = app.emit("inactivity-ended", ());
                if let Err(e) = stop_session(&app).await {
                    log::warn!("couldn't stop the recording after inactivity: {e}");
                }
            }
            _ => {}
        }
    }
}

// Speakers and joining the call

/// Turn the microphone on during a Listen-only recording ("join" the conversation).
#[tauri::command(async)]
fn join_call(app: AppHandle, state: State<'_, AppState>, mic: Option<String>) -> Result<(), String> {
    {
        let mut session = state.session.lock().unwrap();
        session.as_mut().ok_or("not recording")?.join_mic(mic).map_err(err)?;
    }
    state.mic_joined.store(true, std::sync::atomic::Ordering::SeqCst);
    attention_update(&app, |a| a.mic_joined(true));
    let _ = app.emit("mic", true);
    Ok(())
}

/// Turn the microphone off again (back to listening).
#[tauri::command(async)]
fn leave_call(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    // Stopping the mic thread can take a moment (it finishes the last sentence) and its
    // health updates need the session lock: take it out under the lock, stop it outside.
    let (mic, thread) = {
        let mut session = state.session.lock().unwrap();
        session.as_mut().ok_or("not recording")?.take_mic()
    };
    listen::stop_mic(mic, thread);
    state.mic_joined.store(false, std::sync::atomic::Ordering::SeqCst);
    attention_update(&app, |a| a.mic_joined(false));
    let _ = app.emit("mic", false);
    Ok(())
}

/// Name a voice in the live recording, and say which side it is on.
#[tauri::command]
fn set_speaker(app: AppHandle, voice: u8, name: String, side: Option<speakers::Side>) -> Result<speakers::SpeakerNames, String> {
    Ok(name_voice(&app, voice, speakers::SpeakerInfo { name, side, ..Default::default() }))
}

/// Name a voice in the live recording; voices with the same name become one person.
fn name_voice(app: &AppHandle, voice: u8, info: speakers::SpeakerInfo) -> speakers::SpeakerNames {
    let state = app.state::<AppState>();
    let (names, merges) = {
        let mut names = state.speaker_names.lock().unwrap();
        let merges = store::set_name(&mut names, voice, info);
        (names.clone(), merges)
    };
    if !merges.is_empty() {
        if let Some(s) = state.session.lock().unwrap().as_ref() {
            for (from, to) in &merges {
                s.merge_voices(*from, *to);
                log::info!("voice {from} is the same person as voice {to}");
            }
        }
    }
    if let Some(w) = state.writer.lock().unwrap().as_ref() {
        w.save_speakers(&names);
    }
    if let Some(c) = state.copilot.lock().unwrap().as_ref() {
        c.set_speakers(names.clone());
    }
    let _ = app.emit("speakers", &names);
    names
}

/// Giving a voice a name that would wrongly merge two people: another voice of
/// this call with that name sounds clearly different, or so does the person
/// saved under that name.
#[derive(serde::Serialize)]
struct NameWarning {
    /// "voice": another voice in this call; "known": the saved voice for that name.
    kind: &'static str,
    other_voice: Option<u8>,
}

// Off the main thread: it reads or converts files (a spinning cursor otherwise).
#[tauri::command(async)]
fn check_speaker_name(state: State<'_, AppState>, project_id: Option<String>, recording_id: Option<String>, voice: u8, name: String) -> Option<NameWarning> {
    let key = name.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    let (names, prints, project) = match (&project_id, &recording_id) {
        (Some(p), Some(r)) => {
            let names = state.store.get_recording(p, r).map(|d| d.speakers).unwrap_or_default();
            (names, state.store.voiceprints(p, r), Some(p.clone()))
        }
        _ => {
            let names = state.speaker_names.lock().unwrap().clone();
            let prints = state.session.lock().unwrap().as_ref().map(|s| s.all_voiceprints()).unwrap_or_default();
            (names, prints, current_project(&state))
        }
    };
    let mine = prints.get(&voice)?;
    let main = speakers::canonical(voice, &names);
    for (&other, info) in &names {
        if other == voice || speakers::canonical(other, &names) == main || info.name.trim().to_lowercase() != key {
            continue;
        }
        if let Some(theirs) = prints.get(&other) {
            if voiceprint::cosine(mine, theirs) < voiceprint::TOO_DIFFERENT {
                return Some(NameWarning { kind: "voice", other_voice: Some(other) });
            }
        }
    }
    let gallery = state.voices.lock().unwrap();
    let known = gallery.named(&name, project.as_deref())?;
    (voiceprint::cosine(mine, &known.embedding) < voiceprint::TOO_DIFFERENT).then_some(NameWarning { kind: "known", other_voice: None })
}

#[derive(serde::Serialize)]
struct TeamVoice {
    name: String,
    updated_at: u64,
}

#[tauri::command(async)]
fn team_voices(state: State<'_, AppState>) -> Vec<TeamVoice> {
    state.voices.lock().unwrap().team().into_iter().map(|v| TeamVoice { name: v.name.clone(), updated_at: v.updated_at }).collect()
}

#[tauri::command(async)]
fn delete_team_voice(state: State<'_, AppState>, name: String) -> Result<(), String> {
    let mut g = state.voices.lock().unwrap();
    g.forget_team(&name);
    g.save().map_err(err)
}

/// Seconds of reading aloud recorded to enrol a teammate.
const ENROL_SECONDS: u64 = 12;

/// Turn a teammate's speech into their saved voice.
fn enrol_from_audio(app: &AppHandle, name: &str, pcm: &[f32]) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("enter the teammate's name".into());
    }
    let speech = voiceprint::speech_only(pcm);
    if speech.len() < voiceprint::MIN_SAMPLES * 2 {
        return Err("not enough speech: read aloud for about 10 seconds".into());
    }
    let state = app.state::<AppState>();
    let embedding = {
        let mut engine = state.diarizer.lock().unwrap();
        match engine.as_mut().and_then(|e| e.voiceprints.as_mut()) {
            Some(m) => m.embed(&speech),
            None => {
                let path = models::model_path(&state.models_dir, &models::SPEAKER_MODELS[1]);
                if !models::is_installed(&state.models_dir, &models::SPEAKER_MODELS[1]) {
                    return Err("download the speaker models first (Settings → Speaker separation)".into());
                }
                voiceprint::Embedder::load(&path).and_then(|mut m| m.embed(&speech))
            }
        }
    }
    .map_err(err)?;
    let mut g = state.voices.lock().unwrap();
    g.enrol(name, &embedding);
    g.save().map_err(err)?;
    log::info!("team voice saved for {name:?}");
    Ok(())
}

/// Record a teammate reading aloud at this Mac.
#[tauri::command]
async fn enrol_team_voice(app: AppHandle, name: String) -> Result<(), String> {
    if app.state::<AppState>().session.lock().unwrap().is_some() {
        return Err("stop the recording first".into());
    }
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = std::sync::mpsc::channel::<audio::AudioChunk>();
        let mic = audio::mic::MicCapture::start(None, tx, Arc::new(Mutex::new(String::new()))).map_err(err)?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(ENROL_SECONDS);
        let mut chunks = Vec::new();
        while std::time::Instant::now() < until {
            if let Ok(c) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
                chunks.push(c);
            }
        }
        mic.stop();
        let rate = chunks.first().map(|c| c.sample_rate).ok_or_else(|| "the microphone gave no audio".to_string())?;
        let raw: Vec<f32> = chunks.into_iter().flat_map(|c| c.samples).collect();
        let pcm = audio::resample::Resampler16k::new(rate).and_then(|mut r| r.push(&raw)).map_err(err)?;
        enrol_from_audio(&app2, &name, &pcm)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A voice memo the teammate sent (m4a, mp3, wav…).
#[tauri::command]
async fn enrol_team_voice_file(app: AppHandle, name: String, file_name: String, data_base64: String) -> Result<(), String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data_base64.as_bytes()).map_err(|_| "the file could not be read".to_string())?;
    if bytes.len() > 50 * 1024 * 1024 {
        return Err("the file is over 50 MB".into());
    }
    let ext = std::path::Path::new(&file_name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    tauri::async_runtime::spawn_blocking(move || {
        let pcm = voiceprint::decode_file(bytes, &ext).map_err(err)?;
        enrol_from_audio(&app, &name, &pcm)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A voice's voiceprint changed: if it is someone known (your team, or a
/// person of this prospect named on an earlier call), name the voice.
fn recognise_voice(app: &AppHandle, voice: u8) {
    let state = app.state::<AppState>();
    let Some(project_id) = current_project(&state) else { return };
    let Some(emb) = state.session.lock().unwrap().as_ref().and_then(|s| s.voiceprint(voice)) else { return };
    {
        let names = state.speaker_names.lock().unwrap();
        let main = speakers::canonical(voice, &names);
        // Names given by hand win over recognition.
        if names.get(&main).is_some_and(|i| !i.name.trim().is_empty() && !i.recognised && !i.from_intro) {
            return;
        }
    }
    let known = state.voices.lock().unwrap().recognise(&emb, &project_id).map(|v| (v.name.clone(), v.side));
    let Some((name, side)) = known else { return };
    let already = state.speaker_names.lock().unwrap().get(&voice).map(|i| i.name == name).unwrap_or(false);
    if !already {
        log::info!("voice {voice} recognised as {name:?}");
        name_voice(app, voice, speakers::SpeakerInfo { name, side, recognised: true, ..Default::default() });
    }
}

/// The speaker model split one person into two voices: show them as one
/// (the voice `from` points to `to`, like voices merged by name).
fn same_voice(app: &AppHandle, from: u8, to: u8) {
    let state = app.state::<AppState>();
    let names = {
        let mut names = state.speaker_names.lock().unwrap();
        let info = names.entry(from).or_default();
        info.same_as = Some(to);
        info.auto_merged = true;
        // One name for the person (so the two stay linked): the main voice's, else the ghost's.
        let ghost = names[&from].clone();
        if names.get(&to).map(|m| m.name.trim().is_empty()).unwrap_or(true) && !ghost.name.trim().is_empty() {
            let main = names.entry(to).or_default();
            main.name = ghost.name.clone();
            main.side = ghost.side;
        }
        let main = names.get(&to).cloned().unwrap_or_default();
        let info = names.get_mut(&from).unwrap();
        info.name = main.name;
        info.side = main.side;
        names.clone()
    };
    if let Some(w) = state.writer.lock().unwrap().as_ref() {
        w.save_speakers(&names);
    }
    if let Some(c) = state.copilot.lock().unwrap().as_ref() {
        c.set_speakers(names.clone());
    }
    let _ = app.emit("speakers", &names);
}

/// End of a call: remember the voices of everyone named, for the next calls.
fn remember_voices(app: &AppHandle, prints: &std::collections::HashMap<u8, Vec<f32>>) {
    let state = app.state::<AppState>();
    let Some(project_id) = current_project(&state) else { return };
    let names = state.speaker_names.lock().unwrap().clone();
    let mut gallery = state.voices.lock().unwrap();
    let mut n = 0;
    for (voice, emb) in prints {
        let main = speakers::canonical(*voice, &names);
        let Some(info) = names.get(&main).filter(|i| !i.name.trim().is_empty()) else { continue };
        if gallery.remember(&info.name, info.side, &project_id, emb) {
            n += 1;
        }
    }
    if n > 0 {
        if let Err(e) = gallery.save() {
            log::warn!("saving voiceprints failed: {e:#}");
        }
        log::info!("remembered {n} voices");
    }
}

/// "Hi, I'm Marc": name the voice (full name and Client side when the prospect
/// brief lists them), unless the voice was already named by hand.
fn name_from_introduction(app: &AppHandle, line: &listen::TranscriptLine) {
    let Some(voice) = line.voice else { return };
    let Some(first) = speakers::detect_intro(&line.text) else { return };
    let state = app.state::<AppState>();
    {
        let names = state.speaker_names.lock().unwrap();
        let main = speakers::canonical(voice, &names);
        if names.get(&main).is_some_and(|i| !i.name.trim().is_empty() && !i.from_intro) {
            return;
        }
    }
    let attendees = state.session_attendees.lock().unwrap().clone();
    let (name, side) = match speakers::match_attendee(&first, &attendees) {
        Some(full) => (full, Some(speakers::Side::Client)),
        None => (first, None),
    };
    log::info!("voice {voice} introduced themselves as {name:?}");
    name_voice(app, voice, speakers::SpeakerInfo { name, side, from_intro: true, ..Default::default() });
}

#[tauri::command]
fn live_speakers(state: State<'_, AppState>) -> speakers::SpeakerNames {
    state.speaker_names.lock().unwrap().clone()
}

/// Name a voice in a saved recording.
#[tauri::command]
fn set_saved_speaker(
    state: State<'_, AppState>,
    project_id: String,
    recording_id: String,
    voice: u8,
    name: String,
    side: Option<speakers::Side>,
) -> Result<speakers::SpeakerNames, String> {
    state
        .store
        .set_speaker(&project_id, &recording_id, voice, speakers::SpeakerInfo { name, side, ..Default::default() })
        .map_err(err)
}

/// People listed under "Attendees" in the project's prospect brief, to name voices quickly.
#[tauri::command(async)]
fn attendee_suggestions(state: State<'_, AppState>, project_id: String) -> Vec<String> {
    state.store.load_prospect(&project_id).map(|(_, text)| speakers::attendees(&text)).unwrap_or_default()
}

/// For the Start screen: whether this Mac separates voices at all, and what the calendar says
/// about the meeting on now (None: no single meeting with attendees now).
#[derive(Serialize)]
struct OneOnOneDefault {
    available: bool,
    calendar: Option<bool>,
}

#[tauri::command(async)]
fn one_on_one_default(state: State<'_, AppState>) -> OneOnOneDefault {
    OneOnOneDefault { available: live_separation(&state.models_dir), calendar: meeting_now(&state).map(|e| calls::is_one_on_one(&e)) }
}

/// Someone else joined a 1-on-1 call: separate voices from now on (the model loads in a few
/// seconds, and catches up). True when it was turned on.
#[tauri::command(async)]
fn separate_speakers_now(app: AppHandle) -> bool {
    let state = app.state::<AppState>();
    let on = state.session.lock().unwrap().as_ref().is_some_and(|s| s.separate_now());
    if on {
        log::info!("1-on-1 call: speaker separation turned on");
        load_diarizer(app.clone());
    }
    on
}

/// Load the speaker model in the background (a few seconds) and tell the UI.
fn load_diarizer(app: AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut loading = state.diarizer_loading.lock().unwrap();
        // Never wait for the model here: the previous call's speaker separation may hold it for
        // a step, and Start would hang behind it (log of 25 Nov 2026: 35 s). Busy = loaded.
        let loaded = match state.diarizer.try_lock() {
            Ok(d) => d.is_some(),
            Err(std::sync::TryLockError::WouldBlock) => true,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().is_some(),
        };
        if *loading || loaded {
            return;
        }
        *loading = true;
    }
    let diar = models::model_path(&state.models_dir, &models::SPEAKER_MODELS[0]);
    let voice = models::model_path(&state.models_dir, &models::SPEAKER_MODELS[1]);
    let slot = state.diarizer.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = speakers::Engine::load(&diar, Some(&voice));
        *app2.state::<AppState>().diarizer_loading.lock().unwrap() = false;
        match result {
            Ok(d) => {
                *slot.lock().unwrap() = Some(d);
                log::info!("speaker separation model loaded");
                let _ = app2.emit("speaker-model-ready", true);
            }
            Err(e) => log::error!("failed to load the speaker model: {e:#}"),
        }
    });
}

/// Ask the copilot about the last minute of the call (shortcut or button).
#[tauri::command]
fn help_now(app: AppHandle) -> Result<(), String> {
    trigger_help(&app)
}

fn trigger_help(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    consent_first(&state)?;
    let copilot = state.copilot.lock().unwrap();
    match copilot.as_ref() {
        Some(c) => {
            c.help_now();
            note_activity(app);
            let _ = app.emit("help-requested", ());
            Ok(())
        }
        None => {
            let msg = "help_needs_copilot";
            let _ = app.emit("copilot-status", copilot::CopilotStatus { ok: false, message: msg.into() });
            Err(msg.into())
        }
    }
}

#[derive(Serialize)]
struct HelpShortcut {
    accelerator: String,
    label: String,
    default_accelerator: String,
}

#[tauri::command]
fn get_help_shortcut(state: State<'_, AppState>) -> HelpShortcut {
    let accelerator = shortcut::load(&state.data_dir);
    HelpShortcut { label: shortcut::label(&accelerator), accelerator, default_accelerator: shortcut::DEFAULT.into() }
}

/// Change the "help me now" shortcut; fails if it is invalid or taken.
#[tauri::command]
fn set_help_shortcut(app: AppHandle, state: State<'_, AppState>, accelerator: String) -> Result<String, String> {
    let label = shortcut::change(&app, &state.data_dir, accelerator.trim()).map_err(err)?;
    tray::set_help_label(&app, &label);
    let _ = app.emit("shortcut-changed", &label);
    Ok(label)
}

#[tauri::command]
fn get_shortcut(state: State<'_, AppState>, which: shortcut::Which) -> HelpShortcut {
    let accelerator = shortcut::load_which(&state.data_dir, which);
    HelpShortcut { label: shortcut::label(&accelerator), accelerator, default_accelerator: which.default_accel().into() }
}

#[tauri::command]
fn set_shortcut(app: AppHandle, state: State<'_, AppState>, which: shortcut::Which, accelerator: String) -> Result<String, String> {
    let label = shortcut::change_which(&app, &state.data_dir, which, accelerator.trim()).map_err(err)?;
    if which == shortcut::Which::Help {
        tray::set_help_label(&app, &label);
        let _ = app.emit("shortcut-changed", &label);
    }
    Ok(label)
}

// Bookmarks

/// Mark this moment of the live recording.
fn bookmark_now(app: &AppHandle) -> Result<store::Bookmark, String> {
    let state = app.state::<AppState>();
    let writer = state.writer.lock().unwrap();
    let w = writer.as_ref().ok_or("start a recording to bookmark a moment")?;
    let now = store::now_ms();
    let (since, total) = *state.pause_clock.lock().unwrap();
    let paused_ms = total + since.map(|s| now.saturating_sub(s)).unwrap_or(0);
    let at_ms = now.saturating_sub(w.meta().started_at).saturating_sub(paused_ms);
    let mark = w.add_bookmark(at_ms).map_err(err)?;
    drop(writer);
    note_activity(app);
    log::info!("bookmark at {} s", at_ms / 1000);
    let _ = app.emit("bookmark-added", &mark);
    Ok(mark)
}

#[tauri::command]
fn add_bookmark(app: AppHandle) -> Result<store::Bookmark, String> {
    bookmark_now(&app)
}

/// The notes window, in front with the cursor in it (⌃⇧N, the copilot's pencil, the Call menu).
/// Only while a call is recording.
pub fn open_notes(app: &AppHandle) {
    if app.state::<AppState>().writer.lock().unwrap().is_none() {
        return;
    }
    popups::show_notes(app);
}

/// The copilot's pencil.
#[tauri::command]
fn open_notes_window(app: AppHandle) {
    open_notes(&app);
}

/// The notes window's view: whose notes they are, and the notes so far.
#[derive(Serialize)]
struct CallNotesView {
    prospect: String,
    text: String,
}

/// The notes of the prospect whose call is being recorded; none when no call is.
#[tauri::command]
fn call_notes(state: State<'_, AppState>) -> Option<CallNotesView> {
    let project_id = state.writer.lock().unwrap().as_ref().map(|w| w.meta().project_id)?;
    let prospect = state.store.get_project(&project_id).map(|p| p.name).unwrap_or_default();
    Some(CallNotesView { prospect, text: state.store.prospect_notes(&project_id).unwrap_or_default() })
}

/// Add a note, on its own line, to the notes of the prospect whose call is being recorded.
#[tauri::command]
fn add_call_note(app: AppHandle, text: String) -> Result<String, String> {
    let state = app.state::<AppState>();
    let project_id = state.writer.lock().unwrap().as_ref().map(|w| w.meta().project_id).ok_or("the call has ended: add notes on the prospect's page")?;
    let notes = state.store.add_prospect_note(&project_id, &text).map_err(err)?;
    note_activity(&app);
    let _ = app.emit("prospect-notes", serde_json::json!({ "project_id": project_id, "text": notes }));
    Ok(notes)
}

/// A prospect's notes, for its page.
// Off the main thread: it reads or converts files (a spinning cursor otherwise).
#[tauri::command(async)]
fn prospect_notes(state: State<'_, AppState>, project_id: String) -> Result<String, String> {
    state.store.prospect_notes(&project_id).map_err(err)
}

/// Save a prospect's notes as edited on its page.
#[tauri::command]
fn save_prospect_notes(state: State<'_, AppState>, project_id: String, text: String) -> Result<(), String> {
    state.store.save_prospect_notes(&project_id, &text).map_err(err)
}

/// Change a bookmark's note, or delete it (`note` = null).
#[tauri::command]
fn edit_bookmark(state: State<'_, AppState>, project_id: String, recording_id: String, id: u64, note: Option<String>) -> Result<Vec<store::Bookmark>, String> {
    state.store.edit_bookmark(&project_id, &recording_id, id, note).map_err(err)
}

// Glossary

#[derive(Serialize)]
struct GlossaryView {
    /// The user's own terms.
    terms: Vec<glossary::Term>,
    /// Terms found on their own (battlecards, knowledge base), with the ones the user switched off.
    found: Vec<FoundTerm>,
}

#[derive(Serialize)]
struct FoundTerm {
    text: String,
    off: bool,
}

fn glossary_view(state: &AppState) -> GlossaryView {
    let (mut found, mined) = state.found_terms(None);
    found.extend(mined.names);
    found.extend(mined.terms);
    let terms = state.glossary().load();
    let off: std::collections::HashSet<String> = state.glossary().load_off().iter().map(|t| glossary::key(t)).collect();
    // Not what the glossary already spells.
    let hidden: std::collections::HashSet<String> = terms.iter().map(|t| glossary::key(&t.text)).collect();
    let mut seen = std::collections::HashSet::new();
    let found = found
        .into_iter()
        .filter(|t| !hidden.contains(&glossary::key(t)) && seen.insert(glossary::key(t)))
        .map(|text| FoundTerm { off: off.contains(&glossary::key(&text)), text })
        .collect();
    GlossaryView { terms, found }
}

#[tauri::command(async)]
fn get_glossary(state: State<'_, AppState>) -> GlossaryView {
    glossary_view(&state)
}

#[tauri::command(async)]
fn save_glossary(app: AppHandle, state: State<'_, AppState>, terms: Vec<glossary::Term>) -> Result<Vec<glossary::Term>, String> {
    let before = state.glossary().load();
    let saved = state.glossary().save(&terms).map_err(err)?;
    state.refresh_corrector();
    // New and changed terms are spelled right in the calls already saved too.
    let changed: Vec<glossary::Term> = saved.iter().filter(|t| !before.contains(t)).cloned().collect();
    fix_past_calls(&app, changed, None);
    Ok(saved)
}

/// Spell these terms (the user's own, new or changed) in the calls already saved: their
/// spelling in another case and their "heard as" spellings, never near misses by sound.
/// In the background; corrected lines are added to each transcript, as a correction made
/// in it would. `skip` is a recording already corrected; the one in progress is skipped
/// too (its new lines go through the live glossary).
fn fix_past_calls(app: &AppHandle, terms: Vec<glossary::Term>, skip: Option<String>) {
    let terms: Vec<glossary::Term> = terms.iter().map(glossary::for_past_calls).collect();
    if terms.is_empty() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let fix = glossary::Corrector::new(&terms, &[], &[]);
        let live = state.writer.lock().unwrap().as_ref().map(|w| w.meta().id);
        let (mut calls, mut lines) = (0, 0);
        for project in state.store.list_projects() {
            for rec in state.store.list_recordings(&project.project.id).unwrap_or_default() {
                if Some(&rec.id) == live.as_ref() || Some(&rec.id) == skip.as_ref() {
                    continue;
                }
                let changed: Vec<listen::TranscriptLine> = state
                    .store
                    .transcript(&project.project.id, &rec.id)
                    .into_iter()
                    .filter_map(|mut line| {
                        let text = fix.fix_exact(&line.text);
                        (text != line.text).then(|| {
                            line.text = text;
                            line
                        })
                    })
                    .collect();
                if changed.is_empty() {
                    continue;
                }
                match state.store.update_lines(&project.project.id, &rec.id, &changed) {
                    Ok(()) => {
                        calls += 1;
                        lines += changed.len();
                    }
                    Err(e) => log::warn!("glossary: a past call was not corrected: {e:#}"),
                }
            }
        }
        // Numbers only: never the terms.
        log::info!("glossary: {} terms spelled in {lines} lines of {calls} past calls", terms.len());
    });
}

/// Switch a term Apartee found by itself off (it is no longer corrected on this Mac) or back on.
#[tauri::command(async)]
fn set_found_term(state: State<'_, AppState>, term: String, on: bool) -> Result<GlossaryView, String> {
    state.glossary().set_off(&term, !on).map_err(err)?;
    state.refresh_corrector();
    Ok(glossary_view(&state))
}

/// Would this correction be remembered for the next calls (a name or an abbreviation),
/// or only fix this line (a reworded sentence, an everyday word)?
#[tauri::command]
fn correction_is_learned(heard: String, term: String) -> bool {
    glossary::worth_learning(&heard, &term)
}

/// A word the transcript got wrong: fix it in this recording and remember it
/// for the next calls. Returns the lines changed.
#[tauri::command(async)]
fn correct_transcript(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    recording_id: String,
    line_id: u64,
    heard: String,
    term: String,
) -> Result<Vec<listen::TranscriptLine>, String> {
    let (heard, term) = (heard.trim().to_string(), term.trim().to_string());
    if heard.is_empty() || term.is_empty() {
        return Err("empty correction".into());
    }
    // A name or an abbreviation is learned and fixed in the whole call; anything else
    // (an everyday word, "with" → "Wiz"; a reworded sentence) only in that line.
    let one_line = !glossary::worth_learning(&heard, &term);
    if !one_line {
        state.glossary().learn(&heard, &term).map_err(err)?;
        state.refresh_corrector();
    }
    let fix = glossary::Corrector::new(&[glossary::Term { text: term.clone(), heard_as: vec![heard.clone()] }], &[], &[]);
    let live = state.writer.lock().unwrap().clone().filter(|w| w.meta().id == recording_id);
    let mut changed = Vec::new();
    for mut line in state.store.transcript(&project_id, &recording_id) {
        if one_line && line.id != line_id {
            continue;
        }
        let text = fix.fix_exact(&line.text);
        if text != line.text {
            line.text = text;
            changed.push(line);
        }
    }
    match &live {
        Some(w) => {
            for l in &changed {
                w.update_line(l);
                let _ = app.emit("transcript", l);
            }
        }
        None => state.store.update_lines(&project_id, &recording_id, &changed).map_err(err)?,
    }
    // A learned correction is made in the other calls already saved too.
    if !one_line {
        fix_past_calls(&app, vec![glossary::Term { text: term, heard_as: vec![heard] }], Some(recording_id));
    }
    Ok(changed)
}

// Follow-ups, trends, call prep, export

#[tauri::command(async)]
fn list_followups(state: State<'_, AppState>, project_id: Option<String>) -> Vec<followups::FollowUp> {
    followups::list(&state.store, &state.data_dir, project_id.as_deref(), store::now_ms())
}

#[tauri::command(async)]
fn set_followup_done(state: State<'_, AppState>, key: String, done: bool) -> Result<(), String> {
    followups::set_done(&state.data_dir, &key, done, store::now_ms()).map_err(err)
}

#[tauri::command]
async fn get_trends(app: AppHandle, days: u32) -> Result<trends::Trends, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let embedder = search_model_now(&app);
        trends::trends(&state.store, embedder.as_deref(), days, store::now_ms())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn prepare_call(state: State<'_, AppState>, project_id: String) -> Result<prepare::Brief, String> {
    prepare::brief(&state.store, &state.data_dir, &state.knowledge_dir(), &project_id, store::now_ms()).map_err(err)
}

/// Save a document (Markdown or Word) to Downloads; returns its path.
// Off the main thread: it reads or converts files (a spinning cursor otherwise).
#[tauri::command(async)]
fn export_document(app: AppHandle, file_name: String, markdown: String, format: String) -> Result<String, String> {
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = export::export(&dir, &file_name, &markdown, &format).map_err(err)?;
    log::info!("exported {}", path.display());
    Ok(path.to_string_lossy().into_owned())
}

/// Open the print dialog for the main window (PDF via "Save as PDF").
#[tauri::command]
fn print_page(app: AppHandle) -> Result<(), String> {
    app.get_webview_window("main").ok_or("no window")?.print().map_err(|e| e.to_string())
}

/// Tell the copilot which feature is being demoed right now.
#[tauri::command]
fn set_now_showing(state: State<'_, AppState>, topic: String) -> Result<(), String> {
    let copilot = state.copilot.lock().unwrap();
    copilot.as_ref().ok_or("the copilot is off")?.set_now_showing(topic);
    Ok(())
}

// Checklist

#[tauri::command(async)]
fn get_checklist(state: State<'_, AppState>, project_id: String) -> Vec<checklist::ChecklistItem> {
    state.store.get_checklist(&project_id)
}

#[tauri::command(async)]
fn save_checklist(state: State<'_, AppState>, project_id: String, items: Vec<checklist::ChecklistItem>) -> Result<Vec<checklist::ChecklistItem>, String> {
    state.store.save_checklist(&project_id, items).map_err(err)
}

#[tauri::command]
fn starter_checklist() -> Vec<checklist::ChecklistItem> {
    checklist::starter()
}

/// The live recording's checklist state.
#[tauri::command]
fn live_checklist(state: State<'_, AppState>) -> Vec<checklist::ItemState> {
    state.checklist.lock().unwrap().as_ref().map(|c| c.lock().unwrap().items.clone()).unwrap_or_default()
}

/// Turn the checklist off during the recording (the copilot stops checking it).
#[tauri::command]
fn turn_off_checklist(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let live = state.checklist.lock().unwrap().clone().ok_or("not recording")?;
    {
        let mut c = live.lock().unwrap();
        c.items.clear();
        if let Some(p) = c.path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
    let _ = app.emit("checklist", Vec::<checklist::ItemState>::new());
    Ok(())
}

/// Tick or untick an item by hand during the recording.
#[tauri::command]
fn toggle_checklist_item(app: AppHandle, state: State<'_, AppState>, id: String, done: bool) -> Result<(), String> {
    let live = state.checklist.lock().unwrap().clone().ok_or("not recording")?;
    let at_ms = state.writer.lock().unwrap().as_ref().map(|w| store::now_ms().saturating_sub(w.meta().started_at)).unwrap_or(0);
    let items = {
        let mut c = live.lock().unwrap();
        if !c.set_manual(&id, done, at_ms) {
            return Err("unknown checklist item".into());
        }
        c.items.clone()
    };
    let _ = app.emit("checklist", items);
    Ok(())
}

// Privacy and data

/// Open the System Settings page for a permission ("microphone" or "audio"); for
/// system audio, the helper floats beside it (card 7.3).
#[tauri::command]
fn open_privacy_settings(app: AppHandle, kind: String) -> Result<(), String> {
    open_privacy_settings_with_helper(&app, &kind)
}

fn open_privacy_page(kind: String) -> Result<(), String> {
    let pane = match kind.as_str() {
        "microphone" => "Privacy_Microphone",
        "calendars" => "Privacy_Calendars",
        // System audio capture lives under "Screen & System Audio Recording".
        _ => "Privacy_ScreenCapture",
    };
    std::process::Command::new("open")
        .arg(format!("x-apple.systempreferences:com.apple.preference.security?{pane}"))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Delete projects, recordings, briefs, the company file, settings and API keys.
/// The speech models are kept unless `remove_models` is set.
#[tauri::command]
async fn delete_all_data(app: AppHandle, state: State<'_, AppState>, remove_models: bool) -> Result<(), String> {
    if state.session.lock().unwrap().is_some() || state.writer.lock().unwrap().is_some() {
        return Err("stop the recording first".into());
    }
    // 1. Keys.
    for kind in settings::ProviderKind::ALL {
        settings::delete_api_key(kind).map_err(err)?;
    }
    // 2. Everything in the app's folder (calls, prospects, knowledge, glossaries, follow-ups,
    //    learned email domains, settings, outboxes), except the downloaded models unless asked.
    state.voices.lock().unwrap().voices.clear();
    if remove_models {
        *state.asr.lock().unwrap() = None;
    }
    for entry in std::fs::read_dir(&state.data_dir).map_err(|e| e.to_string())?.flatten() {
        let p = entry.path();
        if p == state.models_dir && !remove_models {
            continue;
        }
        let r = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        r.map_err(|e| format!("could not delete {}: {e}", p.display()))?;
    }
    // The key the files were encrypted with (vault.rs), and the copies opened in other apps.
    vault::forget_key().map_err(|e| format!("could not delete the data key: {e}"))?;
    vault::clean_open_copies();
    // 4. The logs, which can contain names.
    if let Ok(logs) = app.path().app_log_dir() {
        for entry in std::fs::read_dir(&logs).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    log::info!("all user data deleted (models removed: {remove_models})");
    // 5. Start again from a clean state, in a moment (the page clears its own settings first).
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        app2.restart();
    });
    Ok(())
}

// Projects and recordings

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[tauri::command(async)]
fn list_projects(state: State<'_, AppState>) -> Vec<store::ProjectSummary> {
    state.store.list_projects()
}

#[tauri::command(async)]
fn create_project(app: AppHandle, state: State<'_, AppState>, name: String) -> Result<store::Project, String> {
    let p = state.store.create_project(&name).map_err(err)?;
    app_menu::refresh_lists(&app);
    Ok(p)
}

#[tauri::command(async)]
fn rename_project(app: AppHandle, state: State<'_, AppState>, id: String, name: String) -> Result<store::Project, String> {
    let p = state.store.rename_project(&id, &name).map_err(err)?;
    app_menu::refresh_lists(&app);
    app_menu::refresh(&app);
    Ok(p)
}

#[tauri::command(async)]
fn delete_project(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    if current_project(&state).as_deref() == Some(id.as_str()) {
        return Err("stop the recording first".into());
    }
    // Its learned email domains would point to a prospect that no longer exists.
    calls::forget_project(&state.data_dir, &id);
    {
        let mut g = state.voices.lock().unwrap();
        g.forget_project(&id);
        let _ = g.save();
    }
    state.store.delete_project(&id).map_err(err)?;
    app_menu::refresh_lists(&app);
    Ok(())
}

#[derive(Serialize)]
struct ProjectDetail {
    /// What we know from the calls so far.
    profile: Option<profile::Profile>,
    /// Calls that have no recap yet (the profile can't use them).
    calls_without_recap: usize,
    project: store::Project,
    prospect: Option<settings::FileInfo>,
}

#[tauri::command(async)]
fn get_project(state: State<'_, AppState>, id: String) -> Result<ProjectDetail, String> {
    Ok(ProjectDetail {
        profile: state.store.load_profile(&id),
        calls_without_recap: state.store.recordings_without_recap(&id).len(),
        project: state.store.get_project(&id).map_err(err)?,
        prospect: state.store.load_prospect(&id).map(|(info, _)| info),
    })
}

#[tauri::command(async)]
fn save_prospect_file(state: State<'_, AppState>, project_id: String, file_name: String, content: String) -> Result<settings::FileInfo, String> {
    state.store.save_prospect(&project_id, &file_name, &content).map_err(err)
}

#[tauri::command(async)]
fn remove_prospect_file(state: State<'_, AppState>, project_id: String) -> Result<(), String> {
    state.store.delete_prospect(&project_id).map_err(err)
}

#[tauri::command(async)]
fn list_recordings(state: State<'_, AppState>, project_id: String) -> Result<Vec<store::RecordingMeta>, String> {
    state.store.list_recordings(&project_id).map_err(err)
}

#[tauri::command(async)]
fn get_recording(state: State<'_, AppState>, project_id: String, recording_id: String) -> Result<store::RecordingDetail, String> {
    state.store.get_recording(&project_id, &recording_id).map_err(err)
}

#[tauri::command(async)]
fn rename_recording(state: State<'_, AppState>, project_id: String, recording_id: String, title: String) -> Result<store::RecordingMeta, String> {
    state.store.rename_recording(&project_id, &recording_id, &title).map_err(err)
}

#[tauri::command(async)]
fn delete_recording(app: AppHandle, state: State<'_, AppState>, project_id: String, recording_id: String) -> Result<(), String> {
    if state.writer.lock().unwrap().as_ref().is_some_and(|w| w.meta().id == recording_id) {
        return Err("stop the recording first".into());
    }
    let _ = app;
    state.store.delete_recording(&project_id, &recording_id).map_err(err)
}

/// Quitting during a call (audit B.11): stop it the normal way first, so its last words are
/// transcribed and the call minutes and recap go out; then quit. At most about 17 s.
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn quit(app: &AppHandle) {
    use std::sync::atomic::Ordering;
    let recording = app.state::<AppState>().writer.lock().unwrap().is_some();
    if !recording || QUITTING.swap(true, Ordering::SeqCst) {
        finish_recording_now(app);
        app.exit(0);
        return;
    }
    log::info!("quitting: stopping the recording first");
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match tokio::time::timeout(std::time::Duration::from_secs(15), stop_session(&app)).await {
            Ok(Ok(_)) => tokio::time::sleep(std::time::Duration::from_secs(2)).await, // the call report and recap share
            Ok(Err(e)) => log::warn!("stopping before quitting failed: {e}"),
            Err(_) => log::warn!("stopping before quitting took too long"),
        }
        finish_recording_now(&app);
        app.exit(0);
    });
}

/// Save a recording in progress right away (quitting).
/// Set once the app is exiting: a speech model that finishes loading after that is freed at once.
static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Free the speech models' GPU memory before the process exits. Otherwise the speech
/// engine's C++ clean-up frees the GPU device first, finds the models' buffers still
/// there, and aborts: a crash report on almost every quit, and on "Install and restart"
/// (crash reports, card 12.3). Rust doesn't drop the app's state at exit, so it's done here.
fn release_speech_models(app: &AppHandle) {
    EXITING.store(true, std::sync::atomic::Ordering::SeqCst);
    let state = app.state::<AppState>();
    // A live session holds the models too (its streams): stop it and wait for its threads.
    let session = state.session.lock().map(|mut s| s.take()).unwrap_or(None);
    if let Some(s) = session {
        s.stop();
    }
    let models = state.asr.lock().map(|mut a| a.take()).unwrap_or(None);
    drop(models);
}

fn finish_recording_now(app: &AppHandle) {
    let state = app.state::<AppState>();
    let summary = state.checklist.lock().unwrap().take().map(|c| c.lock().unwrap().summary());
    let writer = state.writer.lock().unwrap().take();
    if let Some(w) = writer {
        let _ = w.finish(summary);
    }
}

fn current_project(state: &State<'_, AppState>) -> Option<String> {
    state.writer.lock().unwrap().as_ref().map(|w| w.meta().project_id)
}

/// Load the speech model in the background (a few seconds on first run) and
/// tell the UI. It is loaded twice: one live stream per copy, one per side of the call.
fn load_asr(app: AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut loading = state.asr_loading.lock().unwrap();
        if *loading || state.asr.lock().map(|a| a.is_some()).unwrap_or(false) {
            return;
        }
        *loading = true;
    }
    let path = models::model_path(&state.models_dir, &models::SPEECH);
    let asr = state.asr.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = asr::load(&path).and_then(|client| Ok(listen::SpeechModels { client, me: asr::load(&path)? }));
        let state = app2.state::<AppState>();
        *state.asr_loading.lock().unwrap() = false;
        match result {
            // The app is quitting: free it now, before the GPU device goes (see release_speech_models).
            Ok(m) if EXITING.load(std::sync::atomic::Ordering::SeqCst) => drop(m),
            Ok(m) => {
                *asr.lock().unwrap() = Some(m);
                log::info!("speech model loaded");
                let _ = app2.emit("asr-ready", true);
            }
            Err(e) => {
                log::error!("failed to load the speech model: {e:#}");
                let _ = app2.emit("asr-error", format!("{e:#}"));
            }
        }
    });
}

/// The app was called SePower (bundle id com.sepower.app). On first launch as
/// Apartee, move its data folder (projects, recordings, models, settings) over.
fn migrate_legacy_data(data_dir: &std::path::Path) {
    let Some(parent) = data_dir.parent() else { return };
    let legacy = parent.join("com.sepower.app");
    if !legacy.exists() || data_dir.exists() {
        return;
    }
    match std::fs::rename(&legacy, data_dir) {
        Ok(()) => log::info!("moved SePower data to {}", data_dir.display()),
        Err(e) => log::error!("could not move SePower data from {}: {e}", legacy.display()),
    }
}

/// A call is being recorded (updates wait for it to end, card 12.2).
pub(crate) fn is_recording(app: &AppHandle) -> bool {
    app.state::<AppState>().writer.lock().unwrap().is_some()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    // Lines earlier versions wrote about the AI's use: cut from the old logs once, before the
    // log below opens its file (this app's log folder, and SePower's from before the rename).
    if let Some(logs) = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Library/Logs")) {
        support::clean_old_logs(&[logs.join(&context.config().identifier), logs.join("com.sepower.app")]);
    }
    tauri::Builder::default()
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                // At most 5 files of ~10 MB: older ones are deleted (audit A.12).
                .max_file_size(10_000_000)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(5))
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        // In-app updates (card 12.2): updates.rs.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default())
        // The menu bar at the top of the screen (app_menu.rs); the menu bar icon has its own handler.
        .on_menu_event(|app, event| app_menu::handle(app, event.id.as_ref()))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        if let Some(dir) = shortcut::answer_nav(shortcut) {
                            let _ = app.emit("answer-nav", dir);
                            return;
                        }
                        if shortcut::is_ask_key(shortcut) {
                            // ⌃⇧A: the copilot's ask box (card 5.2).
                            copilot_window::show(app);
                            if let Some(w) = app.get_webview_window("copilot") {
                                let _ = w.set_focus();
                            }
                            let _ = app.emit("copilot-ask-focus", ());
                            return;
                        }
                        if shortcut::is_notes_key(shortcut) {
                            // ⌃⇧N: the copilot's notes.
                            open_notes(app);
                            return;
                        }
                        if let Some((dx, dy, reset)) = shortcut::move_key(shortcut) {
                            let dir = app.state::<AppState>().data_dir.clone();
                            copilot_window::nudge(app, &dir, dx, dy, reset);
                            return;
                        }
                        let dir = app.state::<AppState>().data_dir.clone();
                        match shortcut::which_pressed(&dir, shortcut) {
                            shortcut::Which::Bookmark => {
                                let _ = bookmark_now(app);
                            }
                            shortcut::Which::Help => {
                                let _ = trigger_help(app);
                            }
                            shortcut::Which::Copilot => copilot_window::toggle(app),
                        }
                    }
                })
                .build(),
        )
        .setup(|app| {
            transcribe_cpp::init_logging();
            if let Err(e) = transcribe_cpp::init_backends_default() {
                log::error!("speech runtime init failed: {e}");
            }
            let data_dir = app.path().app_data_dir()?;
            migrate_legacy_data(&data_dir);
            // Encryption at rest (vault.rs): files are bound to their place in this folder.
            vault::set_root(&data_dir);
            {
                let handle = app.handle().clone();
                vault::on_problem(move || {
                    let _ = handle.emit("vault-problem", vault::status());
                });
            }
            vault::clean_open_copies();
            // Files saved before encryption: encrypted in place, in the background.
            {
                let dir = data_dir.clone();
                std::thread::Builder::new()
                    .name("encrypt-data".into())
                    .spawn(move || {
                        let t = std::time::Instant::now();
                        let m = vault::migrate(&dir);
                        if !m.done_before {
                            log::info!("data encryption: {} files encrypted, {} to retry, key missing: {} ({} ms)", m.encrypted, m.failed, m.no_key, t.elapsed().as_millis());
                        }
                        // Fields earlier versions saved with calls and prospects: removed once,
                        // after the encryption above so the two never rewrite a file together.
                        let n = store::Store::new(dir.clone()).remove_ai_cost_fields();
                        if n > 0 {
                            log::info!("removed old fields from {n} files");
                        }
                    })
                    .ok();
            }
            // Prospects' voiceprints saved with each call by earlier versions: deleted once.
            {
                let store = store::Store::new(data_dir.clone());
                std::thread::spawn(move || {
                    let n = store.delete_prospect_voiceprints();
                    if n > 0 {
                        log::info!("deleted prospect voiceprints from {n} calls");
                    }
                });
            }
            let models_dir = data_dir.join("models");
            app.manage(AppState {
                data_dir: data_dir.clone(),
                models_dir: models_dir.clone(),
                personal_knowledge_dir: data_dir.join("knowledge"),
                corrector: Mutex::new(Arc::new(glossary::Corrector::default())),
                asr: Arc::new(Mutex::new(None)),
                asr_loading: Mutex::new(false),
                session: Mutex::new(None),
                copilot: Mutex::new(None),
                store: store::Store::new(data_dir.clone()),
                writer: Mutex::new(None),
                checklist: Mutex::new(None),
                diarizer: Arc::new(Mutex::new(None)),
                diarizer_loading: Mutex::new(false),
                speaker_names: Mutex::new(Default::default()),
                session_attendees: Mutex::new(Vec::new()),
                voices: Mutex::new(voiceprint::Gallery::load(&data_dir)),
                pause_clock: Mutex::new((None, 0)),
                inactivity: Mutex::new(None),
                embedder: Mutex::new(None),
                embedder_loading: Mutex::new(false),
                indexing: Default::default(),
                index_again: Default::default(),
                downloading: Mutex::new(false),
                consent: Mutex::new(None),
                consent_wait: Default::default(),
                attention: Mutex::new(Default::default()),
                call: Mutex::new(None),
                call_card: Mutex::new(None),
                dismissed_calls: Mutex::new(Default::default()),
                auto_started: Default::default(),
                pending_auto: Mutex::new(None),
                mic_joined: Default::default(),
                paused: Default::default(),
                pending_card: Mutex::new(None),
                recording_card: Mutex::new(None),
            });
            // The copilot hides from screen shares unless the person chose otherwise (card 4.5).
            if copilot_window::load_prefs(&data_dir).in_shares {
                copilot_window::apply_in_shares(app.handle(), true);
            }
            start_call_watch(app.handle().clone());
            models::remove_obsolete(&models_dir);
            // The engine downloads in the background from the first launch (card 7.1),
            // while the person chooses the AI and sets permissions.
            if models::missing_bytes(&models_dir) > 0 {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    if let Err(e) = download_models(handle.clone(), state).await {
                        log::warn!("background download: {e}");
                    }
                });
            }
            if models::required_installed(&models_dir) {
                load_asr(app.handle().clone());
            }
            // Speaker separation, voiceprints and search (about 560 MB) are not loaded at
            // launch: only when a call is coming, and freed after it (audit A.5).
            if let Err(e) = tray::create(app.handle()) {
                log::error!("menu bar icon failed: {e}");
            }
            // The menus at the top of the screen and the Dock icon's.
            app_menu::install(app.handle());
            app_menu::install_dock(app.handle());
            app_menu::start_timer(app.handle().clone());
            // Google Calendar signed in on this Mac (card 14.1): read every 5 minutes.
            gcal::start(app.handle().clone(), app.state::<AppState>().data_dir.clone());
            updates::start_background_checks(app.handle());
            // Calls cut off by a crash or a forced quit: finished now, with their recap.
            finish_interrupted(app.handle());
            // A local AI with no model chosen: ask the server which it has.
            find_local_model(app.handle());
            // Global "help me now" shortcut (configurable in Settings).
            shortcut::register_saved(app.handle(), &data_dir);
            // The copilot floats over everything, full-screen apps included.
            copilot_window::make_overlay(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            // The copilot's position per display (card 4.6), and hiding it behind Apartee's window (card 4.7).
            match (window.label(), event) {
                // The call card dragged somewhere: shown there from now on.
                (popups::CALL_CARD, WindowEvent::Moved(_)) => popups::remember_call_card(window.app_handle()),
                ("copilot", WindowEvent::Moved(_)) => {
                    let app = window.app_handle();
                    copilot_window::remember_position(app, &app.state::<AppState>().data_dir);
                }
                ("main", WindowEvent::Focused(focused)) => {
                    let app = window.app_handle();
                    copilot_window::main_window_focus(app, &app.state::<AppState>().data_dir, *focused);
                }
                _ => {}
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                match window.label() {
                    // The copilot window only hides; reopen it from the main window.
                    "copilot" => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    // Apartee lives in the menu bar: closing the main window hides it.
                    // Quit from the menu bar icon or with ⌘Q.
                    "main" => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    // Panels (the call card, the permission helper): never destroyed, or macOS
                    // aborts the app (see popups::hide). ⌘W or Window → Close only hides them.
                    popups::CALL_CARD | popups::PERM_HELPER => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            save_ai_settings,
            clear_ai_key,
            list_ai_models,
            test_ai,
            support_report,
            add_knowledge_file,
            add_knowledge_document,
            remove_knowledge_file,
            import_docs_site,
            remove_docs_site,
            closer::closer_copy,
            settings_window::open_settings,
            dryrun::dry_run_questions,
            dryrun::dry_run_answer,
            dryrun::dry_run_rate,
            settings_window::restart_welcome,
            updates::update_status,
            updates::check_for_update,
            updates::install_update,
            consent_card,
            consent_action,
            company_profile_draft,
            save_company_profile,
            login_item_status,
            set_login_item,
            mic_test_start,
            mic_test_stop,
            nudge_settings,
            set_nudge_rule,
            answer_style,
            set_answer_style,
            learn_voice,
            draft_checklist,
            add_starter_pack,
            calendar_launched_from,
            google_calendar_connect,
            google_calendar_cancel,
            google_calendar_disconnect,
            google_calendar_refresh,
            mastery_view,
            claude_status,
            connect_claude,
            mark_known,
            set_mastery,
            copilot_shows,
            set_copilot_shows,
            strict_answers,
            set_strict_answers,
            upcoming_calls,
            support_logs_preview,
            call_stats,
            call_card,
            call_card_start,
            call_card_dismiss,
            call_card_fold,
            call_card_never,
            call_card_always,
            start_failed,
            attendee_brief,
            fit_popup,
            close_popup,
            permission_status,
            request_permission,
            detected_call,
            call_prefs,
            set_call_pref,
            calendar_request_access,
            calendar_events,
            ask,
            quick_prompt,
            copilot_window_prefs,
            set_copilot_window_pref,
            rate_answer,
            attention_reason,
            source_passage,
            open_source,
            consent_setting,
            set_consent_setting,
            set_do_not_record,
            set_menu_context,
            keep_recording,
            inactivity_ends_at,
            vault_status,
            get_shortcut,
            set_shortcut,
            set_copilot_collapsed,
            copilot_collapsed,
            fit_copilot,
            hide_copilot,
            copy_text,
            add_bookmark,
            edit_bookmark,
            call_notes,
            add_call_note,
            prospect_notes,
            save_prospect_notes,
            open_notes_window,
            get_glossary,
            save_glossary,
            set_found_term,
            correction_is_learned,
            correct_transcript,
            list_followups,
            set_followup_done,
            get_trends,
            prepare_call,
            export_document,
            print_page,
            check_speaker_name,
            team_voices,
            delete_team_voice,
            enrol_team_voice,
            enrol_team_voice_file,
            get_status,
            one_on_one_default,
            separate_speakers_now,
            download_models,
            list_microphones,
            audio_devices,
            set_audio_device,
            get_settings,
            list_learned,
            try_question,
            knowledge_file_text,
            put_learned,
            delete_learned,
            closer::closer_get,
            closer::closer_save,
            closer::closer_draft,
            draft_answer,
            set_ui_language,
            generate_recap,
            build_profile,
            get_overview,
            list_questions,
            all_questions,
            set_question_dismissed,
            search_calls,
            show_copilot,
            start_listening,
            stop_listening,
            list_projects,
            create_project,
            rename_project,
            delete_project,
            get_project,
            save_prospect_file,
            remove_prospect_file,
            set_paused,
            help_now,
            set_now_showing,
            join_call,
            leave_call,
            set_speaker,
            live_speakers,
            set_saved_speaker,
            attendee_suggestions,
            get_help_shortcut,
            set_help_shortcut,
            get_checklist,
            save_checklist,
            starter_checklist,
            live_checklist,
            toggle_checklist_item,
            turn_off_checklist,
            open_privacy_settings,
            delete_all_data,
            list_recordings,
            get_recording,
            rename_recording,
            delete_recording,
        ])
        .build(context)
        .expect("error while building Apartee")
        .run(|app, event| match event {
            // ⌘Q during a call: stop it properly first (audit B.11), then quit.
            tauri::RunEvent::ExitRequested { api, .. } if app.state::<AppState>().writer.lock().unwrap().is_some() && !QUITTING.load(std::sync::atomic::Ordering::SeqCst) => {
                api.prevent_exit();
                quit(app);
            }
            // Anything else ending the app: save a recording in progress first.
            tauri::RunEvent::Exit => {
                finish_recording_now(app);
                release_speech_models(app);
            }
            // Clicking the Dock icon brings the main window back.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            _ => {}
        });
}

#[cfg(test)]
mod e2e_tests;

#[cfg(test)]
mod separation_tests {
    #[test]
    fn no_live_separation_on_8_gb_or_less() {
        assert!(!super::separation_fits(8));
        assert!(!super::separation_fits(4));
        assert!(super::separation_fits(16));
        assert!(super::separation_fits(0));
    }
}

#[cfg(test)]
mod sleep_tests {
    #[test]
    fn a_late_tick_is_not_sleep_a_long_gap_is() {
        assert_eq!(super::slept_ms(0, 1_000), 0);
        assert_eq!(super::slept_ms(0, 15_000), 0);
        assert_eq!(super::slept_ms(0, 3_600_000), 3_599_000);
        assert_eq!(super::slept_ms(5_000, 1_000), 0);
    }
}

#[cfg(test)]
mod start_lock_tests {
    /// start_session holds the session lock from taking it to `drop(session)`. Anything
    /// that refreshes the menu bar in between locks the session again on the same thread
    /// and the app freezes (0.1.11 to 0.1.13).
    #[test]
    fn nothing_refreshes_the_menu_bar_while_the_session_is_locked() {
        let src = include_str!("lib.rs");
        let body = &src[src.find("\nfn start_session(").expect("start_session")..];
        let from = body.find("let mut session = state.session.lock().unwrap();").expect("the lock");
        let to = body.find("drop(session);").expect("the unlock");
        let held = &body[from..to];
        for call in ["hide_card(", "attention_update(", "tray::refresh(", "app_menu::refresh(", "is_paused(", "show_card("] {
            // A closure handed to another thread may call these: it runs after the lock.
            let direct: Vec<&str> = held.lines().filter(|l| l.contains(call) && !l.trim_start().starts_with("//")).filter(|l| l.starts_with("    ") && !l.starts_with("        ")).collect();
            assert!(direct.is_empty(), "{call} while the session is locked: {direct:?}");
        }
    }
}

/// The quit crash (release_speech_models): a child process loads the speech model on the GPU
/// and exits, without and with freeing it first. Needs the installed model:
/// `cargo test --lib exit_after_freeing_the_speech_model -- --ignored --nocapture`.
#[cfg(test)]
mod exit_tests {
    #[test]
    #[ignore]
    fn exit_after_freeing_the_speech_model() {
        if let Ok(mode) = std::env::var("APARTEE_EXIT_CHILD") {
            transcribe_cpp::init_backends_default().unwrap();
            let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join("Library/Application Support/com.apartee.app/models");
            let model = crate::asr::load(&crate::models::model_path(&dir, &crate::models::SPEECH)).unwrap();
            if mode == "free" {
                drop(model);
            } else {
                std::mem::forget(model); // as before the fix: still allocated at exit
            }
            std::process::exit(0);
        }
        let run = |mode: &str| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "exit_tests::exit_after_freeing_the_speech_model"])
                .env("APARTEE_EXIT_CHILD", mode)
                .output()
                .unwrap()
                .status
        };
        let kept = run("keep");
        let freed = run("free");
        println!("model kept at exit: {kept:?}; freed first: {freed:?}");
        assert!(freed.success(), "exit after freeing the model must be clean: {freed:?}");
    }
}
