//! System audio capture (the client's voice, as played by Google Meet) through
//! a Core Audio process tap. macOS 14.4+; needs `NSAudioCaptureUsageDescription`.
//! The permission prompt appears the first time the tap is created.
//!
//! Tap and aggregate-device setup adapted from Meetily (MIT, see LICENSE).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{anyhow, Result};
use cidre::{arc, av, cat, cf, core_audio as ca, os};
use ringbuf::{
    traits::{Consumer, Producer, Split},
    HeapCons, HeapProd, HeapRb,
};

use super::AudioChunk;

struct AudioContext {
    format: arc::R<av::AudioFormat>,
    producer: HeapProd<f32>,
    current_sample_rate: Arc<AtomicU32>,
    dropped: Arc<AtomicBool>,
}

struct Tap {
    /// The output it was built on (its clock): rebuilt when the output changes.
    output_uid: String,
    _device: ca::hardware::StartedDevice<ca::AggregateDevice>,
    _ctx: Box<AudioContext>,
    _tap: ca::TapGuard,
    consumer: HeapCons<f32>,
    sample_rate: Arc<AtomicU32>,
    dropped: Arc<AtomicBool>,
}

extern "C" fn audio_proc(
    device: ca::Device,
    _now: &cat::AudioTimeStamp,
    input_data: &cat::AudioBufList<1>,
    _input_time: &cat::AudioTimeStamp,
    _output_data: &mut cat::AudioBufList<1>,
    _output_time: &cat::AudioTimeStamp,
    ctx: Option<&mut AudioContext>,
) -> os::Status {
    let Some(ctx) = ctx else { return os::Status::NO_ERR };
    let rate = device.nominal_sample_rate().unwrap_or(ctx.format.absd().sample_rate) as u32;
    ctx.current_sample_rate.store(rate, Ordering::Release);

    if let Some(view) = av::AudioPcmBuf::with_buf_list_no_copy(&ctx.format, input_data, None) {
        if let Some(data) = view.data_f32_at(0) {
            push(ctx, data);
        }
    } else if ctx.format.common_format() == av::audio::CommonFormat::PcmF32 {
        let first = &input_data.buffers[0];
        let n = first.data_bytes_size as usize / std::mem::size_of::<f32>();
        if n > 0 && !first.data.is_null() {
            let data = unsafe { std::slice::from_raw_parts(first.data as *const f32, n) };
            push(ctx, data);
        }
    }
    os::Status::NO_ERR
}

fn push(ctx: &mut AudioContext, data: &[f32]) {
    if ctx.producer.push_slice(data) < data.len() {
        ctx.dropped.store(true, Ordering::Release);
    }
}

fn open_tap() -> Result<Tap> {
    let output_device = ca::System::default_output_device()
        .map_err(|e| anyhow!("default output device: {e:?}"))?;
    let output_uid = output_device.uid().map_err(|e| anyhow!("output device UID: {e:?}"))?;
    let output_name = output_uid.to_string();

    // Global mono tap of everything the Mac plays. The aggregate device holds
    // only the tap (adding the output device too would capture audio twice).
    let tap = ca::TapDesc::with_mono_global_tap_excluding_processes(&cidre::ns::Array::new())
        .create_process_tap()
        .map_err(|e| anyhow!("create process tap: {e:?}"))?;

    let sub_tap = cf::DictionaryOf::with_keys_values(
        &[ca::sub_device_keys::uid()],
        &[tap.uid().map_err(|e| anyhow!("tap UID: {e:?}"))?.as_type_ref()],
    );
    let agg_desc = cf::DictionaryOf::with_keys_values(
        &[
            ca::aggregate_device_keys::is_private(),
            ca::aggregate_device_keys::is_stacked(),
            ca::aggregate_device_keys::tap_auto_start(),
            ca::aggregate_device_keys::name(),
            ca::aggregate_device_keys::main_sub_device(),
            ca::aggregate_device_keys::uid(),
            ca::aggregate_device_keys::tap_list(),
        ],
        &[
            cf::Boolean::value_true().as_type_ref(),
            cf::Boolean::value_false(),
            cf::Boolean::value_true(),
            cf::str!(c"apartee-audio-tap").as_type_ref(),
            &output_uid,
            &cf::Uuid::new().to_cf_string(),
            &cf::ArrayOf::from_slice(&[sub_tap.as_ref()]),
        ],
    );

    let asbd = tap.asbd().map_err(|e| anyhow!("tap format: {e:?}"))?;
    let format = av::AudioFormat::with_asbd(&asbd).ok_or_else(|| anyhow!("tap audio format"))?;
    let (producer, consumer) = HeapRb::<f32>::new(48_000 * 4).split(); // ~4 s of headroom
    let sample_rate = Arc::new(AtomicU32::new(asbd.sample_rate as u32));
    let dropped = Arc::new(AtomicBool::new(false));
    let mut ctx = Box::new(AudioContext {
        format,
        producer,
        current_sample_rate: sample_rate.clone(),
        dropped: dropped.clone(),
    });

    let agg = ca::AggregateDevice::with_desc(&agg_desc)
        .map_err(|e| anyhow!("aggregate device: {e:?}"))?;
    let proc_id = agg
        .create_io_proc_id(audio_proc, Some(&mut ctx))
        .map_err(|e| anyhow!("IO proc: {e:?}"))?;
    let device = ca::device_start(agg, Some(proc_id)).map_err(|e| anyhow!("start tap: {e:?}"))?;

    Ok(Tap { output_uid: output_name, _device: device, _ctx: ctx, _tap: tap, consumer, sample_rate, dropped })
}

pub struct SystemCapture {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl SystemCapture {
    /// Start capturing system audio; chunks of mono samples are sent to `out`.
    pub fn start(out: Sender<AudioChunk>) -> Result<Self> {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32>>();
        let thread = std::thread::Builder::new()
            .name("system-capture".into())
            .spawn(move || run(out, stop_rx, ready_tx))?;
        match ready_rx.recv() {
            Ok(Ok(rate)) => {
                log::info!("system audio capture started at {rate} Hz");
                Ok(Self { stop: stop_tx, thread: Some(thread) })
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(anyhow!("system audio thread exited")),
        }
    }

    pub fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(out: Sender<AudioChunk>, stop: Receiver<()>, ready: Sender<Result<u32>>) {
    let mut tap = match open_tap() {
        Ok(t) => t,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(tap.sample_rate.load(Ordering::Acquire)));
    if let Some((_, phones)) = super::devices::default_output() {
        super::devices::set_headphones(phones);
    }
    let mut buf = vec![0.0f32; 4096];
    let mut ticks = 0u32;
    // A working tap delivers samples all the time, silence included: none for a while means the
    // device stopped feeding it (after sleep, an output the watch couldn't follow). Rebuilt then,
    // at most every 10 s (pilot audit MAC-5).
    let mut last_samples = std::time::Instant::now();
    let mut last_rebuild = std::time::Instant::now();
    loop {
        // Every 40 ms (25 wake-ups a second, not 100): the ring holds 4 s (audit C.7).
        match stop.recv_timeout(Duration::from_millis(40)) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        // Once a second: the output changed (AirPods connected, a headset unplugged, picked
        // in Apartee or Control Center). The tap is rebuilt on it: built on a device that's
        // gone, it would hear nothing for the rest of the call.
        ticks += 1;
        if ticks % 25 == 0 {
            if let Some((uid, phones)) = super::devices::default_output() {
                super::devices::set_headphones(phones);
                if uid != tap.output_uid {
                    let _ = drain(&mut tap, &mut buf, &out);
                    match open_tap() {
                        Ok(t) => {
                            log::info!("system audio: output changed, capture moved to it");
                            tap = t;
                        }
                        Err(e) => log::warn!("system audio: couldn't follow the new output: {e:#}"),
                    }
                }
            }
        }
        if tap.dropped.swap(false, Ordering::AcqRel) {
            log::warn!("system audio: ring buffer overflow, samples dropped");
        }
        match drain(&mut tap, &mut buf, &out) {
            None => return,
            Some(true) => last_samples = std::time::Instant::now(),
            Some(false) => {
                if tap_stalled(last_samples.elapsed(), last_rebuild.elapsed()) {
                    last_rebuild = std::time::Instant::now();
                    match open_tap() {
                        Ok(t) => {
                            log::warn!("system audio: no samples for {} s, capture rebuilt", last_samples.elapsed().as_secs());
                            tap = t;
                        }
                        Err(e) => log::warn!("system audio: no samples, and the capture couldn't be rebuilt: {e:#}"),
                    }
                }
            }
        }
    }
}

/// Whether the tap has gone quiet long enough to rebuild it (pure): 5 s without a sample, and
/// 10 s since the last rebuild.
fn tap_stalled(since_samples: Duration, since_rebuild: Duration) -> bool {
    since_samples >= Duration::from_secs(5) && since_rebuild >= Duration::from_secs(10)
}

/// Send what the tap captured: whether any came (Some), or None once nobody listens.
fn drain(tap: &mut Tap, buf: &mut [f32], out: &Sender<AudioChunk>) -> Option<bool> {
    let mut any = false;
    loop {
        let n = tap.consumer.pop_slice(buf);
        if n == 0 {
            return Some(any);
        }
        any = true;
        let chunk = AudioChunk::new(buf[..n].to_vec(), tap.sample_rate.load(Ordering::Acquire));
        if out.send(chunk).is_err() {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_tap_is_rebuilt_after_5_s_at_most_every_10_s() {
        let s = Duration::from_secs;
        assert!(!tap_stalled(s(3), s(60)));
        assert!(tap_stalled(s(5), s(60)));
        assert!(!tap_stalled(s(30), s(4)));
    }
}
