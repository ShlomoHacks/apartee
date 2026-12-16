//! End-to-end checks with the real models. Ignored by default (they need the
//! downloaded models). Run with:
//!   APARTEE_TEST_MODELS=/path/to/models APARTEE_TEST_AUDIO=/path/to/wavs \
//!   cargo test --lib e2e -- --ignored --nocapture
//! APARTEE_TEST_AUDIO must contain en.wav and fr.wav (16 kHz mono).

use std::path::PathBuf;

use crate::asr::{self, LineCutter, Piece};
use crate::audio::resample::Resampler16k;
use crate::models;

fn env_dir(var: &str) -> PathBuf {
    PathBuf::from(std::env::var(var).unwrap_or_else(|_| panic!("set {var}")))
}

fn read_wav(path: PathBuf) -> Vec<f32> {
    let mut r = hound::WavReader::open(&path).expect("open wav");
    assert_eq!(r.spec().sample_rate, 16_000);
    match r.spec().sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect(),
    }
}

/// 16 kHz -> 48 kHz by repeating samples, to exercise the real resampling path.
fn to_48k(pcm: &[f32]) -> Vec<f32> {
    pcm.iter().flat_map(|s| [*s, *s, *s]).collect()
}

/// Stream 16 kHz audio through the live model in 10 ms chunks, the way the
/// capture threads do (a pause flushes the stream and starts a new one), and
/// return the finished lines.
fn stream_lines(model: &transcribe_cpp::Model, language: &str, pcm_16k: &[f32]) -> Vec<Piece> {
    let vad = crate::vad::SileroVad::load(&models::model_path(&env_dir("APARTEE_TEST_MODELS"), &models::SILERO_VAD)).unwrap();
    let mut voice = crate::vad::VoiceClock::new(vad);
    let mut session = model.session().unwrap();
    let mut n = 0;
    let mut cutter = LineCutter::new(move || {
        n += 1;
        n
    });
    let mut lines = Vec::new();
    let mut chunks = pcm_16k.chunks(160).peekable();
    let mut fed = 0u64;
    while chunks.peek().is_some() {
        let offset = fed / 16;
        let mut stream = asr::begin(&mut session, language).unwrap();
        cutter.stream_restarted();
        let mut at_pause = false;
        for chunk in chunks.by_ref() {
            fed += chunk.len() as u64;
            voice.push(chunk);
            let up = stream.feed(chunk).unwrap();
            let toks = up.result_changed.then(|| asr::tokens(&stream, offset));
            lines.extend(cutter.update(toks.as_deref(), fed / 16).into_iter().filter(|p| !p.partial));
            lines.extend(cutter.long_pause(voice.quiet_ms()));
            if cutter.flush_due(fed / 16, voice.quiet_ms()) {
                at_pause = true;
                break;
            }
        }
        let before = cutter.line_start();
        stream.finalize().unwrap();
        let toks = asr::tokens(&stream, offset);
        lines.extend(cutter.update(Some(&toks), fed / 16).into_iter().filter(|p| !p.partial));
        if at_pause {
            lines.extend(cutter.after_pause_flush(before, voice.quiet_ms()));
        } else {
            lines.extend(cutter.flush());
        }
    }
    lines
}

#[test]
#[ignore]
fn e2e_download_and_transcribe_a_simulated_call_live() {
    transcribe_cpp::init_backends_default().unwrap();
    let models_dir = env_dir("APARTEE_TEST_MODELS");
    let audio_dir = env_dir("APARTEE_TEST_AUDIO");

    // Real download path for whatever is missing (checksum verified).
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(models::download_missing(
        &models_dir,
        |p| eprintln!("download {}/{}", p.downloaded, p.total),
        |_| {},
    ))
    .unwrap();
    assert_eq!(models::missing_bytes(&models_dir), 0);

    // A "call": English question, 1.5 s silence, another English question, 1 s silence. At 48 kHz.
    let en = read_wav(audio_dir.join("en.wav"));
    let mut call_16k = en.clone();
    call_16k.extend(vec![0.0; 24_000]);
    call_16k.extend(en.clone());
    call_16k.extend(vec![0.0; 16_000]);
    let call_48k = to_48k(&call_16k);
    let mut rs = Resampler16k::new(48_000).unwrap();
    let mut pcm = Vec::new();
    for chunk in call_48k.chunks(480) {
        pcm.extend(rs.push(chunk).unwrap());
    }

    let model = asr::load(&models::model_path(&models_dir, &models::SPEECH)).unwrap();
    let t = std::time::Instant::now();
    let lines = stream_lines(&model, "en", &pcm);
    eprintln!("{} s of audio in {} ms", pcm.len() / 16_000, t.elapsed().as_millis());
    for l in &lines {
        eprintln!("{}..{} ms: {}", l.start_ms, l.end_ms, l.text);
    }
    assert_eq!(lines.len(), 2, "one line per question: {lines:?}");
    assert!(lines[1].start_ms > lines[0].end_ms);
    let en_l = lines[0].text.to_lowercase();
    assert!(en_l.contains("salesforce") && en_l.contains("encrypted"), "{}", lines[0].text);

    let fr = read_wav(audio_dir.join("fr.wav"));
    let fr_lines = stream_lines(&model, "fr", &fr);
    let fr_text = fr_lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
    eprintln!("FR: {fr_text}");
    let fr_l = fr_text.to_lowercase();
    assert!(fr_l.contains("licence") && fr_l.contains("utilisateur"), "{fr_text}");
}

#[test]
#[ignore]
fn e2e_echo_gate_on_real_speech() {
    use crate::echo_gate::{is_echo, EnvelopeTrack};
    let audio_dir = env_dir("APARTEE_TEST_AUDIO");
    let en = read_wav(audio_dir.join("en.wav"));
    let fr = read_wav(audio_dir.join("fr.wav"));
    // The call: one second of silence, then the English question.
    let mut call = vec![0.0f32; 16_000];
    call.extend(&en);
    let mut track = EnvelopeTrack::default();
    for c in call.chunks(480) {
        track.push(c);
    }
    let start_ms = 1_000;
    let end_ms = start_ms + (en.len() as u64 * 1000 / 16_000);
    let mut seed = 42u64;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 10_000) as f32 / 5_000.0 - 1.0
    };
    // Mic re-hears the speakers 120 ms later at 15% with room noise.
    let delay = 1_920;
    let echo: Vec<f32> = (0..en.len()).map(|i| if i >= delay { 0.15 * en[i - delay] } else { 0.0 } + 0.003 * noise()).collect();
    // Salesperson speaks French over the client, with that same echo underneath.
    let talk: Vec<f32> = (0..en.len()).map(|i| fr.get(i).copied().unwrap_or(0.0) + echo[i] * 0.5).collect();
    assert!(is_echo(&track, &echo, start_ms, end_ms), "echo should be dropped");
    assert!(!is_echo(&track, &talk, start_ms, end_ms), "real speech over the call must pass");
}




/// Spanish transcription (es.wav in APARTEE_TEST_AUDIO).
#[test]
#[ignore]
fn e2e_spanish() {
    transcribe_cpp::init_backends_default().unwrap();
    let model = asr::load(&models::model_path(&env_dir("APARTEE_TEST_MODELS"), &models::SPEECH)).unwrap();
    let audio = env_dir("APARTEE_TEST_AUDIO");
    // Synthetic voices mangle product names; check the language itself.
    for (lang, word) in [("es", "soportan")] {
        let pcm = read_wav(audio.join(format!("{lang}.wav")));
        let text = stream_lines(&model, lang, &pcm).iter().map(|l| l.text.clone()).collect::<Vec<_>>().join(" ");
        eprintln!("{lang}: {text}");
        assert!(text.to_lowercase().contains(word), "{lang}: {text}");
    }
}

/// A long real call through the live path, to compare settings:
/// APARTEE_TEST_CALL=raw 16 kHz f32 file, APARTEE_TEST_OUT=output text file,
#[test]
#[ignore]
fn e2e_long_call() {
    transcribe_cpp::init_backends_default().unwrap();
    let model_path = std::env::var("APARTEE_SPEECH_MODEL").map(PathBuf::from).unwrap_or_else(|_| models::model_path(&env_dir("APARTEE_TEST_MODELS"), &models::SPEECH));
    let model = asr::load(&model_path).unwrap();
    let bytes = std::fs::read(std::env::var("APARTEE_TEST_CALL").unwrap()).unwrap();
    let mut pcm: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    // APARTEE_GAIN=<target rms>: slow causal level control, as a live version would do.
    if let Some(target) = std::env::var("APARTEE_GAIN").ok().and_then(|v| v.parse::<f32>().ok()) {
        let mut level = target;
        for c in pcm.chunks_mut(1_600) {
            let rms = (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt();
            if rms > 0.01 {
                level = 0.9 * level + 0.1 * rms; // speech only, ~1 s time constant
            }
            let g = (target / level.max(1e-4)).clamp(0.5, 8.0);
            for x in c.iter_mut() {
                *x = (*x * g).clamp(-1.0, 1.0);
            }
        }
    }
    if std::env::var("APARTEE_PLAIN").is_ok() {
        let mut session = model.session().unwrap();
        let frames = std::env::var("APARTEE_LOOKAHEAD").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
        let mut stream = asr::begin_with(&mut session, "en", frames).unwrap();
        for c in pcm.chunks(1280) {
            stream.feed(c).unwrap();
        }
        stream.finalize().unwrap();
        std::fs::write(std::env::var("APARTEE_TEST_OUT").unwrap(), stream.text().full).unwrap();
        return;
    }
    let t = std::time::Instant::now();
    let lines = stream_lines(&model, "en", &pcm);
    eprintln!("{} lines in {} ms", lines.len(), t.elapsed().as_millis());
    let out: String = lines.iter().map(|l| format!("[{:.1}s] {}\n", l.start_ms as f64 / 1000.0, l.text)).collect();
    let tsv: String = lines.iter().map(|l| format!("{}\t{}\t{}\n", l.start_ms, l.end_ms, l.text)).collect();
    std::fs::write(format!("{}.tsv", std::env::var("APARTEE_TEST_OUT").unwrap()), tsv).unwrap();
    std::fs::write(std::env::var("APARTEE_TEST_OUT").unwrap(), out).unwrap();
}
