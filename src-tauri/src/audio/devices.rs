//! The Mac's microphones and outputs, what kind each is (AirPods, wired headphones, the
//! Mac's own), and switching the system default. The call app (Zoom, Meet, Teams on
//! "Same as system") follows the default, and so does Apartee: one choice for both.
//!
//! Headphones on the output means the microphone can't re-hear the call, so the echo
//! filters stand down (`headphones()`): the rep's lines show at once and a sentence
//! said over the prospect is never taken for echo.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AudioDevice {
    pub uid: String,
    pub name: String,
    /// "airpods", "headphones" (wired or a headset), "bluetooth", "built_in", "phone", "usb",
    /// "display", "virtual" or "other": the interface draws its icon from it.
    pub kind: &'static str,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
    /// The output is headphones: no echo is possible.
    pub headphones: bool,
}

/// Set by the system-audio capture as the output changes (checked every second while
/// recording), read by the echo filters.
static HEADPHONES: AtomicBool = AtomicBool::new(false);

pub fn headphones() -> bool {
    HEADPHONES.load(Ordering::Relaxed)
}

pub fn set_headphones(on: bool) {
    if HEADPHONES.swap(on, Ordering::Relaxed) != on {
        log::info!("output: {}", if on { "headphones, echo filters off" } else { "speakers, echo filters on" });
    }
}

/// What kind of device, from its transport and name.
fn kind_of(transport: &[u8; 4], name: &str, has_input: bool, has_output: bool, data_source: Option<[u8; 4]>) -> &'static str {
    let lower = name.to_lowercase();
    match transport {
        b"blue" | b"blea" if lower.contains("airpods") || lower.contains("beats") => "airpods",
        // A speakerphone has a microphone too, but the call comes out of it.
        b"blue" | b"blea" if has_input && has_output && !lower.contains("speak") => "headphones",
        b"blue" | b"blea" => "bluetooth",
        // The headphone jack is the built-in output with its "headphones" data source.
        b"bltn" if data_source == Some(*b"hdpn") => "headphones",
        b"bltn" => "built_in",
        b"usb " if lower.contains("iphone") => "phone",
        b"usb " if has_input && has_output && !lower.contains("speak") => "headphones",
        b"usb " => "usb",
        b"hdmi" | b"dprt" | b"thun" => "display",
        b"virt" | b"grup" | b"auto" => "virtual",
        _ if lower.contains("iphone") => "phone",
        _ => "other",
    }
}

/// Bluetooth headphones show up as two devices, "<address>:input" and "<address>:output":
/// an output with a microphone half is headphones (a speakerphone aside).
fn pair_bluetooth_halves(d: &mut AudioDevices) {
    fn address(uid: &str) -> &str {
        uid.split(':').next().unwrap_or(uid)
    }
    let ins: Vec<String> = d.inputs.iter().filter(|x| x.kind == "bluetooth").map(|x| address(&x.uid).to_string()).collect();
    let outs: Vec<String> = d.outputs.iter().filter(|x| x.kind == "bluetooth").map(|x| address(&x.uid).to_string()).collect();
    for (list, other) in [(&mut d.inputs, &outs), (&mut d.outputs, &ins)] {
        for x in list.iter_mut() {
            if x.kind == "bluetooth" && other.iter().any(|a| a == address(&x.uid)) && !x.name.to_lowercase().contains("speak") {
                x.kind = "headphones";
            }
        }
    }
}

/// Headphones: nothing played reaches the microphone.
pub fn is_headphones(kind: &str) -> bool {
    matches!(kind, "airpods" | "headphones")
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use cidre::core_audio as ca;
    use cidre::core_audio::{Obj, PropElement, PropScope, PropSelector};

    const DATA_SOURCE: PropSelector = PropSelector(u32::from_be_bytes(*b"ssrc"));

    fn stream_count(d: &ca::Device, scope: PropScope) -> usize {
        d.prop_vec::<u32>(&PropSelector::DEVICE_STREAMS.addr(scope, PropElement::MAIN)).map(|v| v.len()).unwrap_or(0)
    }

    pub(super) fn describe(d: &ca::Device, scope: PropScope) -> Option<(String, String, &'static str)> {
        let uid = d.uid().ok()?.to_string();
        let name = d.name().ok()?.to_string();
        // Apartee's own tap, and other apps' private aggregates.
        if name.is_empty() || name == "apartee-audio-tap" {
            return None;
        }
        let transport = d.transport_type().map(|t| t.0.to_be_bytes()).unwrap_or([0; 4]);
        let (ins, outs) = (stream_count(d, PropScope::INPUT), stream_count(d, PropScope::OUTPUT));
        let source = d.prop::<u32>(&DATA_SOURCE.addr(scope, PropElement::MAIN)).ok().map(u32::to_be_bytes);
        let kind = kind_of(&transport, &name, ins > 0, outs > 0, source);
        Some((uid, name, kind))
    }

    pub fn list() -> AudioDevices {
        let all = ca::System::devices().unwrap_or_default();
        let def_in = ca::System::default_input_device().ok().and_then(|d| d.uid().ok()).map(|u| u.to_string());
        let def_out = ca::System::default_output_device().ok().and_then(|d| d.uid().ok()).map(|u| u.to_string());
        let mut out = AudioDevices::default();
        for d in &all {
            for (scope, list, def) in [(PropScope::INPUT, &mut out.inputs, &def_in), (PropScope::OUTPUT, &mut out.outputs, &def_out)] {
                if stream_count(d, scope) == 0 {
                    continue;
                }
                if let Some((uid, name, kind)) = describe(d, scope) {
                    let is_default = def.as_deref() == Some(uid.as_str());
                    list.push(AudioDevice { uid, name, kind, is_default });
                }
            }
        }
        pair_bluetooth_halves(&mut out);
        // The default first, the rest as macOS lists them.
        out.inputs.sort_by_key(|d| !d.is_default);
        out.outputs.sort_by_key(|d| !d.is_default);
        out.headphones = out.outputs.iter().any(|d| d.is_default && is_headphones(d.kind));
        out
    }

    /// The default output's UID and whether it is headphones.
    pub fn default_output() -> Option<(String, bool)> {
        let d = ca::System::default_output_device().ok()?;
        let (uid, _, kind) = describe(&d, PropScope::OUTPUT)?;
        if kind != "bluetooth" {
            return Some((uid, is_headphones(kind)));
        }
        // A Bluetooth output: headphones when it has a microphone half (pair_bluetooth_halves).
        let phones = list().outputs.iter().any(|o| o.uid == uid && is_headphones(o.kind));
        Some((uid, phones))
    }

    pub fn set_default(uid: &str, input: bool) -> anyhow::Result<()> {
        let device = ca::Device::with_uid(&cidre::cf::String::from_str(uid)).map_err(|e| anyhow::anyhow!("device {uid}: {e:?}"))?;
        if device.0 .0 == 0 {
            anyhow::bail!("this device is no longer connected");
        }
        let sel = if input { PropSelector::HW_DEFAULT_INPUT_DEVICE } else { PropSelector::HW_DEFAULT_OUTPUT_DEVICE };
        Obj(1).set_prop(&sel.global_addr(), &device.0 .0).map_err(|e| anyhow::anyhow!("switching to {uid}: {e:?}"))?;
        // Alerts and sounds follow the output too, as when it's switched in Control Center.
        if !input {
            let _ = Obj(1).set_prop(&PropSelector::HW_DEFAULT_SYS_OUTPUT_DEVICE.global_addr(), &device.0 .0);
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub use mac::{default_output, list, set_default};

#[cfg(not(target_os = "macos"))]
pub fn list() -> AudioDevices {
    AudioDevices::default()
}

#[cfg(not(target_os = "macos"))]
pub fn default_output() -> Option<(String, bool)> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn set_default(_uid: &str, _input: bool) -> anyhow::Result<()> {
    anyhow::bail!("not supported on this system")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airpods_and_headsets_are_headphones_speakers_are_not() {
        assert_eq!(kind_of(b"blue", "Dan's AirPods Pro", true, true, None), "airpods");
        assert_eq!(kind_of(b"blue", "Final Dan", true, true, None), "headphones");
        assert_eq!(kind_of(b"blue", "JBL Flip 5", false, true, None), "bluetooth");
        assert_eq!(kind_of(b"bltn", "External Headphones", false, true, Some(*b"hdpn")), "headphones");
        assert_eq!(kind_of(b"bltn", "MacBook Pro Speakers", false, true, Some(*b"ispk")), "built_in");
        assert_eq!(kind_of(b"usb ", "Jabra Evolve2", true, true, None), "headphones");
        assert_eq!(kind_of(b"usb ", "Dan's iPhone Microphone", true, false, None), "phone");
        assert_eq!(kind_of(b"usb ", "Jabra Speak 510", true, true, None), "usb");
        assert_eq!(kind_of(b"virt", "BlackHole 16ch", true, true, None), "virtual");
        let bt = |uid: &str, name: &str| AudioDevice { uid: uid.into(), name: name.into(), kind: "bluetooth", is_default: false };
        let mut d = AudioDevices {
            inputs: vec![bt("F8-CB:input", "Final Dan")],
            outputs: vec![bt("F8-CB:output", "Final Dan"), bt("00-11:output", "JBL Flip 5")],
            headphones: false,
        };
        pair_bluetooth_halves(&mut d);
        assert_eq!((d.inputs[0].kind, d.outputs[0].kind, d.outputs[1].kind), ("headphones", "headphones", "bluetooth"));
        assert!(is_headphones("airpods") && is_headphones("headphones"));
        assert!(!is_headphones("bluetooth") && !is_headphones("built_in"));
    }

    /// This Mac's devices, to look at: cargo test --lib lists_this_macs_devices -- --ignored --nocapture
    #[test]
    #[ignore]
    fn lists_this_macs_devices() {
        println!("{:#?}", list());
    }
}
