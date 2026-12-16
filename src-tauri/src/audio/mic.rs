//! Microphone capture with cpal. The cpal stream lives on its own thread
//! (it is not `Send` on every platform) until the stop signal arrives.
//! The thread follows device changes mid-call (AirPods connecting, a headset unplugged).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::thread::JoinHandle;

use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};

use super::{downmix, AudioChunk};

/// Names of the available input devices, default first.
pub fn list_microphones() -> Vec<String> {
    let host = cpal::default_host();
    let default = host.default_input_device().and_then(|d| d.name().ok());
    let mut names: Vec<String> = host
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    names.retain(|n| !n.is_empty());
    if let Some(def) = default {
        names.retain(|n| n != &def);
        names.insert(0, def);
    }
    names
}

fn find_device(name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Ok(mut devices) = host.input_devices() {
            if let Some(d) = devices.find(|d| d.name().map(|n| n == name).unwrap_or(false)) {
                return Ok(d);
            }
        }
        log::warn!("microphone '{name}' not found, using the default");
    }
    host.default_input_device().ok_or_else(|| anyhow!("no microphone found"))
}

pub struct MicCapture {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

/// How often the capture thread checks for a changed or vanished device.
const WATCH_EVERY: Duration = Duration::from_secs(2);

impl MicCapture {
    /// Start capturing. Chunks of mono samples are sent to `out`; the name of
    /// the device in use is kept in `current` (it can change mid-call).
    /// Errors opening the first device are returned before this function returns.
    pub fn start(device_name: Option<String>, out: Sender<AudioChunk>, current: Arc<Mutex<String>>) -> Result<Self> {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String>>();
        let thread = std::thread::Builder::new()
            .name("mic-capture".into())
            .spawn(move || run(device_name, out, stop_rx, ready_tx, current))?;
        match ready_rx.recv() {
            Ok(Ok(name)) => {
                log::info!("microphone capture started on '{name}'");
                Ok(Self { stop: stop_tx, thread: Some(thread) })
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(anyhow!("microphone thread exited")),
        }
    }

    pub fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn default_name() -> Option<String> {
    cpal::default_host().default_input_device().and_then(|d| d.name().ok())
}

/// Open and start an input stream; `failed` is set if the device errors (e.g. unplugged).
fn open(device_name: Option<&str>, out: Sender<AudioChunk>, failed: Arc<AtomicBool>) -> Result<(cpal::Stream, String)> {
    let device = find_device(device_name)?;
    let name = device.name().unwrap_or_default();
    let supported = device.default_input_config()?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels as usize;
    let rate = config.sample_rate.0;
    let err_fn = move |e| {
        log::warn!("microphone stream error: {e}");
        failed.store(true, Ordering::Release);
    };
    let stream = match format {
        SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _| {
                let _ = out.send(AudioChunk::new(downmix(data, channels), rate));
            },
            err_fn,
            None,
        )?,
        SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _| {
                let f: Vec<f32> = data.iter().map(|s| *s as f32 / 32768.0).collect();
                let _ = out.send(AudioChunk::new(downmix(&f, channels), rate));
            },
            err_fn,
            None,
        )?,
        other => return Err(anyhow!("unsupported microphone sample format {other:?}")),
    };
    stream.play()?;
    Ok((stream, name))
}

fn run(
    device_name: Option<String>,
    out: Sender<AudioChunk>,
    stop: Receiver<()>,
    ready: Sender<Result<String>>,
    current: Arc<Mutex<String>>,
) {
    // The streams send to this relay, never to `out`: on macOS cpal keeps a dropped stream's
    // callback (and any sender in it) alive, so `out` would never close and the Me
    // transcription thread would wait for more audio forever: Stop hung on "Saving…" with
    // Bluetooth headphones (sampled 16 Nov 2026). `out` lives only here and closes when
    // this thread ends.
    let (relay, audio) = mpsc::channel::<AudioChunk>();
    let failed = Arc::new(AtomicBool::new(false));
    let (mut stream, mut name) = match open(device_name.as_deref(), relay.clone(), failed.clone()) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    *current.lock().unwrap() = name.clone();
    let _ = ready.send(Ok(name.clone()));

    let mut last_watch = Instant::now();
    loop {
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        match audio.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => {
                if out.send(chunk).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {}
        }
        if last_watch.elapsed() < WATCH_EVERY {
            continue;
        }
        last_watch = Instant::now();
        // Follow the system default when no device was chosen (AirPods connecting),
        // and recover when the device in use disappears.
        let default_moved = device_name.is_none() && default_name().map(|d| d != name).unwrap_or(false);
        let lost = failed.swap(false, Ordering::AcqRel);
        if !default_moved && !lost {
            continue;
        }
        close(stream);
        let wanted = if lost { None } else { device_name.as_deref() };
        match open(wanted, relay.clone(), failed.clone()) {
            Ok((s, n)) => {
                log::info!("microphone switched from '{name}' to '{n}'");
                stream = s;
                name = n;
                *current.lock().unwrap() = name.clone();
            }
            Err(e) => {
                log::error!("could not reopen a microphone: {e:#}");
                *current.lock().unwrap() = String::new();
                match wait_for_any_mic(&stop, relay.clone(), failed.clone()) {
                    Ok((s, n)) => {
                        log::info!("microphone back on '{n}'");
                        stream = s;
                        name = n;
                        *current.lock().unwrap() = name.clone();
                    }
                    Err(_) => return, // stopped while waiting
                }
            }
        }
    }
    close(stream);
}

/// Stop a stream for good: paused first, so the device is let go (the AirPods' microphone
/// back to high-quality sound) even when cpal keeps the stream alive after the drop.
fn close(stream: cpal::Stream) {
    let _ = stream.pause();
    drop(stream);
}

/// No microphone at all (all unplugged): retry until one appears or we are stopped.
fn wait_for_any_mic(stop: &Receiver<()>, out: Sender<AudioChunk>, failed: Arc<AtomicBool>) -> Result<(cpal::Stream, String)> {
    loop {
        match stop.recv_timeout(WATCH_EVERY) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return Err(anyhow!("stopped")),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if let Ok(s) = open(None, out.clone(), failed.clone()) {
            failed.store(false, Ordering::Release);
            return Ok(s);
        }
    }
}
