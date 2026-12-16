//! In-app updates (build plan, card 12.2).
//!
//! The Mac reads `latest.json` of the newest GitHub release for a newer version.
//! The bundle is checked against the update key in tauri.conf.json before it's
//! installed.
//!
//! Never during a recording: an update downloaded while a call is being
//! recorded waits, and installs and restarts the app when the call ends.
//! Nothing installs without the person pressing "Install and restart"; a
//! background check only says an update is there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

/// First background check after launch, then every 6 hours.
const FIRST_CHECK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// How often a downloaded update looks whether the call has ended.
const WAIT_POLL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// Not checked yet in this run.
    Idle,
    Checking,
    UpToDate,
    Available { version: String, notes: String },
    Downloading { version: String, done: u64, total: Option<u64> },
    /// Downloaded and checked: installs when the recording ends.
    WaitingForCall { version: String },
    Installing { version: String },
    Failed { error: String },
}

pub struct Updates {
    status: Mutex<Status>,
    /// Download and install running (one at a time).
    busy: AtomicBool,
}

impl Default for Updates {
    fn default() -> Self {
        Self { status: Mutex::new(Status::Idle), busy: AtomicBool::new(false) }
    }
}

impl Updates {
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
}

fn set(app: &AppHandle, s: Status) {
    *app.state::<Updates>().status.lock().unwrap() = s.clone();
    let _ = app.emit("update-status", s);
}

fn recording(app: &AppHandle) -> bool {
    crate::is_recording(app)
}

/// The GitHub repository releases come from ("owner/name"), set when a release is built.
/// Without it (a build made from the source), the app never looks for updates.
pub const GITHUB_REPO: Option<&str> = option_env!("APARTEE_GITHUB_REPO");

/// The `latest.json` of the newest GitHub release, which `scripts/` writes with each release.
fn update_url() -> Option<String> {
    GITHUB_REPO.map(str::trim).filter(|r| !r.is_empty()).map(|r| format!("https://github.com/{r}/releases/latest/download/latest.json"))
}

/// The update check.
async fn check(app: &AppHandle) -> Result<Option<Update>, String> {
    let url = update_url().ok_or("updates are off in a build made from the source")?;
    let updater = app
        .updater_builder()
        .endpoints(vec![url.parse().map_err(|e| format!("update address: {e}"))?])
        .map_err(|e| e.to_string())?
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    updater.check().await.map_err(|e| e.to_string())
}

/// Check now; the status says what was found. Leaves a download or install in progress alone.
pub async fn check_now(app: &AppHandle) -> Status {
    if app.state::<Updates>().busy.load(Ordering::SeqCst) {
        return app.state::<Updates>().status();
    }
    set(app, Status::Checking);
    let s = match check(app).await {
        Ok(Some(u)) => Status::Available { version: u.version.clone(), notes: u.body.clone().unwrap_or_default() },
        Ok(None) => Status::UpToDate,
        Err(e) => {
            log::warn!("update check failed: {e}");
            Status::Failed { error: e }
        }
    };
    set(app, s.clone());
    s
}

/// Download, check the signature, then install and restart: now, or when the recording ends.
pub async fn install(app: AppHandle) -> Result<(), String> {
    let updates = app.state::<Updates>();
    if updates.busy.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let result = install_inner(&app).await;
    app.state::<Updates>().busy.store(false, Ordering::SeqCst);
    if let Err(e) = &result {
        log::error!("update failed: {e}");
        set(&app, Status::Failed { error: e.clone() });
    }
    result
}

async fn install_inner(app: &AppHandle) -> Result<(), String> {
    // A fresh check: the download link is short-lived.
    let Some(update) = check(app).await? else {
        set(app, Status::UpToDate);
        return Ok(());
    };
    let version = update.version.clone();
    log::info!("downloading update {version}");
    set(app, Status::Downloading { version: version.clone(), done: 0, total: None });
    let mut done: u64 = 0;
    let mut last_emit: u64 = 0;
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                // About every 1% (or 1 MB when the size is unknown).
                let step = total.map(|t| (t / 100).max(1)).unwrap_or(1_000_000);
                if done - last_emit >= step {
                    last_emit = done;
                    set(app, Status::Downloading { version: version.clone(), done, total });
                }
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;

    if recording(app) {
        log::info!("update {version} downloaded; waiting for the call to end");
        set(app, Status::WaitingForCall { version: version.clone() });
        while recording(app) {
            tokio::time::sleep(WAIT_POLL).await;
        }
    }
    // And for the call's report and recap (pilot audit MAC-11): a restart 3 s after a call
    // killed them. At most 2 minutes, and not if another call starts meanwhile.
    let waited = std::time::Instant::now();
    while (crate::POST_CALL.load(Ordering::SeqCst) > 0 && waited.elapsed() < std::time::Duration::from_secs(120)) || recording(app) {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    set(app, Status::Installing { version: version.clone() });
    update.install(&bytes).map_err(|e| e.to_string())?;
    log::info!("update {version} installed; restarting");
    app.restart();
}

/// A quiet check soon after launch and every few hours: it only tells the UI an update is there.
pub fn start_background_checks(app: &AppHandle) {
    if update_url().is_none() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let busy = app.state::<Updates>().busy.load(Ordering::SeqCst);
            let shown = matches!(app.state::<Updates>().status(), Status::Available { .. });
            if !busy && !shown {
                check_now(&app).await;
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[tauri::command]
pub fn update_status(app: AppHandle) -> Status {
    app.state::<Updates>().status()
}

#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Status {
    check_now(&app).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    install(app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reaches_the_ui_with_a_state_tag() {
        let s = serde_json::to_value(Status::Downloading { version: "0.2.0".into(), done: 5, total: Some(10) }).unwrap();
        assert_eq!(s["state"], "downloading");
        assert_eq!(s["total"], 10);
        assert_eq!(serde_json::to_value(Status::WaitingForCall { version: "0.2.0".into() }).unwrap()["state"], "waiting_for_call");
    }
}
