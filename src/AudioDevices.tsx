// The device switcher: the Mac's microphone and sound output, one click away during a call.
// Picking one switches the Mac's default, so the call app ("Same as system") and Apartee
// move together. AirPods, headphones and the Mac's own are told apart by their icon.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, type AudioDevice, type AudioDeviceKind, type AudioDevices } from "./api";
import { t } from "./i18n";
import { IconAirpods, IconHeadphones, IconLaptop, IconMic, IconPhone, IconSpeaker, IconWave } from "./icons";

export function deviceIcon(kind: AudioDeviceKind, input: boolean, size = 16): ReactNode {
  const p = { width: size, height: size };
  switch (kind) {
    case "airpods":
      return <IconAirpods {...p} />;
    case "headphones":
      return <IconHeadphones {...p} />;
    case "built_in":
      return <IconLaptop {...p} />;
    case "phone":
      return <IconPhone {...p} />;
    case "virtual":
      return <IconWave {...p} />;
    default:
      return input ? <IconMic {...p} /> : <IconSpeaker {...p} />;
  }
}

/** Real devices first, virtual ones (aggregates, loopbacks) last. */
const order = (list: AudioDevice[]) => [...list].sort((a, b) => Number(a.kind === "virtual") - Number(b.kind === "virtual"));

export function AudioDeviceSwitch({ onError }: { onError: (message: string) => void }) {
  const [devices, setDevices] = useState<AudioDevices | null>(null);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  const load = () => api.audioDevices().then(setDevices).catch(() => {});
  const openRef = useRef(open);
  openRef.current = open;
  useEffect(() => {
    load();
    // AirPods connecting or a headset unplugged: seen within a few seconds, and on coming back.
    // Asked only while it can be seen (the menu open, or the window in front and visible),
    // not every 5 s for the whole call behind the call app.
    const every = setInterval(() => {
      if (openRef.current || (document.visibilityState === "visible" && document.hasFocus())) load();
    }, 5_000);
    const shown = () => {
      if (document.visibilityState === "visible") load();
    };
    window.addEventListener("focus", load);
    document.addEventListener("visibilitychange", shown);
    return () => {
      clearInterval(every);
      window.removeEventListener("focus", load);
      document.removeEventListener("visibilitychange", shown);
    };
  }, []);
  useEffect(() => {
    if (!open) return;
    load();
    wrap.current?.querySelector<HTMLButtonElement>(".menu-item")?.focus();
    const away = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);

  const pick = async (d: AudioDevice, input: boolean) => {
    if (d.is_default) return setOpen(false);
    setBusy(d.uid);
    try {
      setDevices(await api.setAudioDevice(d.uid, input));
      setOpen(false);
      button.current?.focus();
    } catch (e) {
      onError(t("Couldn't switch to {device}: {error}", { device: d.name, error: String(e) }));
    } finally {
      setBusy(null);
    }
  };

  if (!devices || (!devices.inputs.length && !devices.outputs.length)) return null;
  const mic = devices.inputs.find((d) => d.is_default);
  const out = devices.outputs.find((d) => d.is_default);
  const summary = [mic && `${t("Microphone")}: ${mic.name}`, out && `${t("Sound")}: ${out.name}`].filter(Boolean).join("\n");

  const group = (label: string, list: AudioDevice[], input: boolean) => (
    <div className="device-group" role="group" aria-label={label}>
      <div className="device-group-label">
        {input ? <IconMic width={13} height={13} /> : <IconSpeaker width={13} height={13} />} {label}
      </div>
      {order(list).map((d) => (
        <button
          key={d.uid}
          role="menuitemradio"
          aria-checked={d.is_default}
          className={`menu-item device-item${d.kind === "virtual" ? " virtual" : ""}`}
          disabled={busy !== null}
          onClick={() => pick(d, input)}
        >
          <span className="device-icon">{deviceIcon(d.kind, input)}</span>
          <span className="device-name">{d.name}</span>
          <span className="menu-tick" aria-hidden="true">
            {busy === d.uid ? "…" : d.is_default ? "✓" : ""}
          </span>
        </button>
      ))}
    </div>
  );

  return (
    <div
      className="more-menu device-switch"
      ref={wrap}
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === "Escape") {
          e.preventDefault();
          setOpen(false);
          button.current?.focus();
        } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          const els = [...(wrap.current?.querySelectorAll<HTMLButtonElement>(".menu-item:not(:disabled)") ?? [])];
          const i = els.indexOf(document.activeElement as HTMLButtonElement);
          els[(i + (e.key === "ArrowDown" ? 1 : -1) + els.length) % els.length]?.focus();
        } else if (e.key === "Tab") setOpen(false);
      }}
    >
      <button
        ref={button}
        className={`btn device-button${devices.headphones ? " phones" : ""}`}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("Audio devices")}
        title={summary}
        onClick={() => setOpen((o) => !o)}
      >
        {out && deviceIcon(out.kind, false)}
        {mic && mic.kind !== out?.kind && deviceIcon(mic.kind, true)}
      </button>
      {open && (
        <div className="menu device-menu" role="menu" aria-label={t("Audio devices")}>
          {group(t("Microphone"), devices.inputs, true)}
          {group(t("Sound"), devices.outputs, false)}
        </div>
      )}
    </div>
  );
}
