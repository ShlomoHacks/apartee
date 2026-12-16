//! Local models Apartee needs, where they live, and how they are downloaded.
//!
//! - Nemotron 3.5 ASR Streaming 0.6B (live speech recognition), Q8_0, ~751 MB, run by transcribe.cpp
//! - Silero VAD v6.2 (confirms pauses), ~1.2 MB
//! - Speaker separation and voiceprints (optional, ONNX)
//! - multilingual-e5-small, 8-bit (meaning-based knowledge search; only for large knowledge)

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub id: &'static str,
    pub file_name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// NVIDIA Nemotron 3.5 ASR Streaming (OpenMDW licence, commercial use allowed).
pub const SPEECH: ModelSpec = ModelSpec {
    id: "nemotron-3.5-asr-streaming-0.6b",
    file_name: "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf/resolve/6d44e540bc31b0de1dbe174a3cea87f53a7f22fb/nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
    size: 751_094_240,
    sha256: "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c",
};

/// Silero VAD v6.2 (voice activity detection, confirms pauses), ~1.2 MB.
pub const SILERO_VAD: ModelSpec = ModelSpec {
    id: "silero-vad-v6.2",
    file_name: "silero-vad-v6.2-F32.gguf",
    url: "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/97bbd75179f535e4708bccdf61e9278b8b60dfc7/silero-vad-v6.2-F32.gguf",
    size: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
};

/// Files earlier versions downloaded and no longer use: Canary, and the English-only
/// search model (bge-small-en-v1.5, replaced by multilingual-e5-small, 8-bit, in 0.1.21).
pub const OBSOLETE: [&str; 5] = [
    "canary-180m-flash-Q8_0.gguf",
    // The live second pass of 0.1.23–0.1.28, undone in 0.1.29.
    "parakeet-ultra-Q5_K_M.gguf",
    "bge-small-en-v1.5-config.json",
    "bge-small-en-v1.5-tokenizer.json",
    "bge-small-en-v1.5.safetensors",
];

/// Delete files earlier versions downloaded and no longer use.
pub fn remove_obsolete(models_dir: &Path) {
    for name in OBSOLETE {
        let path = models_dir.join(name);
        if path.exists() {
            match std::fs::remove_file(&path) {
                Ok(()) => log::info!("removed unused model {name}"),
                Err(e) => log::warn!("could not remove {name}: {e}"),
            }
        }
    }
}

/// Required models (downloaded at setup).

/// Optional: meaning-based knowledge search (intfloat/multilingual-e5-small, MIT licence),
/// the official 8-bit ONNX build (118 MB): English, French and Spanish questions find the
/// page that answers them in any of the three. Only downloaded once the
/// knowledge is too big to send whole (copilot::kb::SEND_WHOLE_MAX_CHARS): smaller
/// knowledge goes to the AI in full and needs no search.
pub const EMBEDDER: [ModelSpec; 3] = [
    ModelSpec {
        id: "multilingual-e5-small-q8-config",
        file_name: "multilingual-e5-small-q8-config.json",
        url: const_format_url::CONFIG,
        size: 653,
        sha256: "bbb7c1333fc4b3e27fbc9cd5d2070aabcc1d4dfb99917c3633e772f97545a6b6",
    },
    ModelSpec {
        id: "multilingual-e5-small-q8-tokenizer",
        file_name: "multilingual-e5-small-q8-tokenizer.json",
        url: const_format_url::TOKENIZER,
        size: 17_082_730,
        sha256: "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
    },
    ModelSpec {
        id: "multilingual-e5-small-q8",
        file_name: "multilingual-e5-small-q8.onnx",
        url: const_format_url::WEIGHTS,
        size: 118_346_824,
        sha256: "dd476dd0c2514e9b9be83aeb3853fac0763e0bdf4a71645407587d77c48a2d88",
    },
];

/// The embedding model's download addresses (pinned revision).
mod const_format_url {
    pub const CONFIG: &str = "https://huggingface.co/intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/onnx/config.json";
    pub const TOKENIZER: &str = "https://huggingface.co/intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/onnx/tokenizer.json";
    pub const WEIGHTS: &str = "https://huggingface.co/intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/onnx/model_qint8_avx512_vnni.onnx";
}

/// Optional: speaker separation. NVIDIA Nemotron 3 Diarization (Sept 2026,
/// OpenMDW 1.1, commercial use allowed), one ONNX streaming step; and the
/// WeSpeaker CAM++ voiceprint model (Apache-2.0).
pub const SPEAKER_MODELS: [ModelSpec; 2] = [
    ModelSpec {
        id: "nemotron-3-diarization",
        file_name: "nemotron-3-diarization.onnx",
        url: "https://huggingface.co/christopherthompson81/nemotron3_diarization_onnx/resolve/0f56ef1c329de68fbaa12d55433a5ce5c11cdd52/nemotron-3-diarization.onnx",
        size: 400_128_655,
        sha256: "9d2d58ca88a1b678f221b8515a681478518de10aedf19a6e6dbea861686dd47d",
    },
    ModelSpec {
        id: "wespeaker-campplus",
        file_name: "wespeaker-campplus-lm.onnx",
        url: "https://huggingface.co/Wespeaker/wespeaker-voxceleb-campplus-LM/resolve/c5e01c6fcffcce160861e7e79782828320192b5c/voxceleb_CAM%2B%2B_LM.onnx",
        size: 29_292_449,
        sha256: "1068e4ac3a76bb9c769e6816ef30bf89363f6e966f1d938210cb8ed4038f8e93",
    },
];

/// What a call needs: speech recognition and the pause detector. The other models
/// (speaker separation, search) are optional and may still be downloading.
pub const REQUIRED: [ModelSpec; 2] = [SPEECH, SILERO_VAD];

/// Calls can start: the required models are here.
pub fn required_installed(models_dir: &Path) -> bool {
    REQUIRED.iter().all(|m| is_installed(models_dir, m))
}

pub fn model_path(models_dir: &Path, spec: &ModelSpec) -> PathBuf {
    models_dir.join(spec.file_name)
}

/// A model counts as installed when the file exists with the exact expected size.
/// The SHA-256 is checked once, at the end of the download.
pub fn is_installed(models_dir: &Path, spec: &ModelSpec) -> bool {
    std::fs::metadata(model_path(models_dir, spec))
        .map(|m| m.len() == spec.size)
        .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
}

/// Total bytes still to download for the given models.
/// Everything the first-run screen downloads: speech recognition, voice
/// detection, speaker separation and meaning-based search. Each is always on
/// once installed, so the app never asks for a download again.
/// Downloaded at setup. The search model is not: it comes later, only if the knowledge needs it.
pub const SETUP: [ModelSpec; 4] = [SPEECH, SILERO_VAD, SPEAKER_MODELS[0], SPEAKER_MODELS[1]];

pub fn missing_bytes(models_dir: &Path) -> u64 {
    SETUP.iter()
        .filter(|s| !is_installed(models_dir, s))
        .map(|s| s.size)
        .sum()
}

/// Download every missing setup model, reporting combined progress. `on_file` runs after each
/// file is in place, so speech recognition loads as soon as its files are, whatever the rest do.
pub async fn download_missing<F, G>(models_dir: &Path, on_progress: F, on_file: G) -> Result<()>
where
    F: FnMut(DownloadProgress) + Send,
    G: FnMut(&ModelSpec) + Send,
{
    download_with(models_dir, &SETUP, on_progress, on_file).await
}

/// Download the given models that are not installed yet.
pub async fn download<F>(models_dir: &Path, specs: &[ModelSpec], on_progress: F) -> Result<()>
where
    F: FnMut(DownloadProgress) + Send,
{
    download_with(models_dir, specs, on_progress, |_| {}).await
}

/// Where a model comes from: its pinned original, checked against its SHA-256.
pub fn sources(spec: &ModelSpec) -> [String; 1] {
    [spec.url.to_string()]
}

/// Seconds without a byte before a download counts as stalled (pilot audit MAC-2).
const READ_TIMEOUT_S: u64 = 30;
const CONNECT_TIMEOUT_S: u64 = 15;
/// Tries per source, with a pause before each new one.
const ATTEMPTS: [u64; 3] = [0, 3, 10];
/// Kept free on the disk beyond what the download needs.
const SPARE_BYTES: u64 = 200_000_000;

/// The kinds of failure the screens put in plain words (i18n.ts `downloadErrorText`): the
/// error's message starts with one of these codes.
pub const NO_SPACE: &str = "no_space";
pub const UNREACHABLE: &str = "unreachable";
pub const DAMAGED: &str = "damaged";

/// Free bytes on the volume holding `dir`, or None when unknown.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let probe = if dir.exists() { dir } else { dir.parent()? };
    let path = std::ffi::CString::new(probe.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a zeroed struct for statvfs to fill.
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

/// Whether there's room for `need` bytes and the spare (pure).
pub fn room_for(free: Option<u64>, need: u64) -> bool {
    free.map_or(true, |f| f >= need + SPARE_BYTES)
}

/// A failed fetch: whether trying the same source again can help.
enum Fetch {
    /// Not on this source (404, 403): go to the next one.
    Missing(anyhow::Error),
    /// Network, timeout, server error, a damaged file: try again.
    Retry(anyhow::Error),
    /// The disk is full: stop everything.
    Fatal(anyhow::Error),
}

fn io_fail(e: std::io::Error, what: &str) -> Fetch {
    if e.raw_os_error() == Some(libc::ENOSPC) {
        Fetch::Fatal(anyhow!("{NO_SPACE}: {what}: {e}"))
    } else {
        Fetch::Retry(anyhow!("{what}: {e}"))
    }
}

/// Download one file from one address into `<name>.part`, resuming what an earlier try left
/// (an HTTP Range request; a server that ignores it starts again), then check its SHA-256 and
/// put it in place.
async fn fetch(client: &reqwest::Client, url: &str, spec: &ModelSpec, final_path: &Path, progress: &mut (dyn FnMut(u64) + Send)) -> std::result::Result<(), Fetch> {
    let part = final_path.with_extension("part");
    let mut have = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
    if have >= spec.size {
        let _ = tokio::fs::remove_file(&part).await;
        have = 0;
    }
    let mut hasher = Sha256::new();
    if have > 0 {
        // The bytes already here count toward the checksum.
        match tokio::fs::read(&part).await {
            Ok(bytes) => hasher.update(&bytes),
            Err(_) => {
                let _ = tokio::fs::remove_file(&part).await;
                have = 0;
            }
        }
    }
    let mut req = client.get(url);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let response = req.send().await.map_err(|e| Fetch::Retry(anyhow!("{UNREACHABLE}: {}: {e}", spec.id)))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::FORBIDDEN {
        return Err(Fetch::Missing(anyhow!("{}: {status} from {url}", spec.id)));
    }
    if !status.is_success() {
        return Err(Fetch::Retry(anyhow!("{UNREACHABLE}: {}: {status}", spec.id)));
    }
    let resumed = have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
    if have > 0 && !resumed {
        // The server sent the whole file: start again.
        hasher = Sha256::new();
        have = 0;
    }
    let mut file = if resumed {
        tokio::fs::OpenOptions::new().append(true).open(&part).await.map_err(|e| io_fail(e, spec.id))?
    } else {
        tokio::fs::File::create(&part).await.map_err(|e| io_fail(e, spec.id))?
    };
    let mut written = have;
    progress(written);
    let mut stream = response.bytes_stream();
    let mut last_report = written;
    let mut last_at = std::time::Instant::now();
    while let Some(chunk) = stream.next().await {
        // A stall ends here after READ_TIMEOUT_S (the client's read timeout), as an error to retry.
        let chunk = chunk.map_err(|e| Fetch::Retry(anyhow!("{UNREACHABLE}: {}: {e}", spec.id)))?;
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| io_fail(e, spec.id))?;
        written += chunk.len() as u64;
        // At most 4 a second on a fast connection (audit C.7).
        if (written - last_report >= 1_000_000 && last_at.elapsed() >= std::time::Duration::from_millis(250)) || written == spec.size {
            last_report = written;
            last_at = std::time::Instant::now();
            progress(written);
        }
    }
    file.flush().await.map_err(|e| io_fail(e, spec.id))?;
    drop(file);
    if written < spec.size {
        // Cut short: what arrived stays, and the next try resumes from it.
        return Err(Fetch::Retry(anyhow!("{UNREACHABLE}: {}: got {written} of {} bytes", spec.id, spec.size)));
    }
    let digest = format!("{:x}", hasher.finalize());
    if written != spec.size || digest != spec.sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(Fetch::Retry(anyhow!("{DAMAGED}: {}: checksum mismatch", spec.id)));
    }
    tokio::fs::rename(&part, final_path).await.map_err(|e| io_fail(e, spec.id))?;
    Ok(())
}

/// Download the given models that are not installed yet: each from its sources in turn, three
/// tries each, resuming where a try stopped (pilot audit MAC-2). Files are written to
/// `<name>.part` and only renamed after the checksum matches.
pub async fn download_with<F, G>(models_dir: &Path, specs: &[ModelSpec], mut on_progress: F, mut on_file: G) -> Result<()>
where
    F: FnMut(DownloadProgress) + Send,
    G: FnMut(&ModelSpec) + Send,
{
    tokio::fs::create_dir_all(models_dir)
        .await
        .with_context(|| format!("create {}", models_dir.display()))?;

    let todo: Vec<&ModelSpec> = specs.iter().filter(|s| !is_installed(models_dir, s)).collect();
    let total: u64 = todo.iter().map(|s| s.size).sum();
    if !room_for(free_bytes(models_dir), total) {
        bail!("{NO_SPACE}: {} MB needed", (total + SPARE_BYTES) / 1_000_000);
    }
    let mut done: u64 = 0;
    let client = reqwest::Client::builder()
        .user_agent(concat!("Apartee/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(CONNECT_TIMEOUT_S))
        .read_timeout(std::time::Duration::from_secs(READ_TIMEOUT_S))
        .build()?;

    for spec in todo {
        let final_path = model_path(models_dir, spec);
        let mut last: Option<anyhow::Error> = None;
        let mut ok = false;
        'sources: for url in sources(spec) {
            for wait in ATTEMPTS {
                if wait > 0 {
                    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                }
                let mut report = |w: u64| on_progress(DownloadProgress { downloaded: done + w, total });
                match fetch(&client, &url, spec, &final_path, &mut report).await {
                    Ok(()) => {
                        ok = true;
                        break 'sources;
                    }
                    Err(Fetch::Fatal(e)) => return Err(e),
                    Err(Fetch::Missing(e)) => {
                        log::info!("model source skipped: {e:#}");
                        last = Some(e);
                        continue 'sources;
                    }
                    Err(Fetch::Retry(e)) => {
                        log::warn!("model download try failed: {e:#}");
                        last = Some(e);
                    }
                }
            }
        }
        if !ok {
            return Err(last.unwrap_or_else(|| anyhow!("{UNREACHABLE}: {}", spec.id)));
        }
        done += spec.size;
        on_progress(DownloadProgress { downloaded: done, total });
        on_file(spec);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_model_is_not_installed() {
        let dir = std::env::temp_dir().join("apartee-models-test-missing");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!is_installed(&dir, &SPEECH));
        // Setup downloads everything: speech, voice detection, speakers and search.
        assert_eq!(missing_bytes(&dir), SETUP.iter().map(|m| m.size).sum::<u64>());
        assert_eq!(missing_bytes(&dir), 1_181_756_400, "the setup screen's fallback size (Setup.tsx) must match");
    }

    #[test]
    fn room_for_keeps_a_spare() {
        assert!(room_for(None, 1_000));
        assert!(room_for(Some(2_000_000_000), 1_181_756_400));
        assert!(!room_for(Some(1_200_000_000), 1_181_756_400));
    }

    #[test]
    fn free_bytes_reads_the_disk() {
        assert!(free_bytes(&std::env::temp_dir()).unwrap_or(0) > 0);
    }

    #[test]
    fn wrong_size_is_not_installed() {
        let dir = std::env::temp_dir().join("apartee-models-test-size");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(model_path(&dir, &SPEECH), b"truncated").unwrap();
        assert!(!is_installed(&dir, &SPEECH));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
