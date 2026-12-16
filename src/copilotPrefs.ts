// The copilot's look and pacing (build plan, cards 3.5 and 3.6), chosen in
// Settings → Copilot and remembered on this Mac. Settings tells the copilot
// window at once (a "copilot-prefs" event), so a change shows live.
import { emit, listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { prefs } from "./api";

export type TextSize = "small" | "medium" | "large";
/** "keep": each answer stays until closed (default). "auto": hides after its reading time, paused while hovered. */
export type CardTiming = "keep" | "auto";

export const WIDTH = { min: 320, max: 520, default: 380 };

/** Card 4.8: dark (default), light (Paper and Ink), or following macOS. */
export type CopilotTheme = "dark" | "light" | "system";

export type CopilotPrefs = {
  textSize: TextSize;
  timing: CardTiming;
  width: number;
  theme: CopilotTheme;
  /** Card 4.4: a line with the client's last words at the bottom of the copilot (off by default). */
  transcript: boolean;
};

export function readCopilotPrefs(): CopilotPrefs {
  const size = prefs.get("copilot.textSize");
  const width = Number(prefs.get("copilot.width"));
  return {
    textSize: size === "small" || size === "large" ? size : "medium",
    timing: prefs.get("copilot.timing") === "auto" ? "auto" : "keep",
    width: Number.isFinite(width) && width >= WIDTH.min && width <= WIDTH.max ? Math.round(width) : WIDTH.default,
    theme: ((v) => (v === "light" || v === "system" ? v : "dark"))(prefs.get("copilot.theme")),
    transcript: prefs.get("copilot.transcript") === "true",
  };
}

export function saveCopilotPref<K extends keyof CopilotPrefs>(key: K, value: CopilotPrefs[K]) {
  prefs.set(`copilot.${key}`, String(value));
  Promise.resolve(emit("copilot-prefs")).catch(() => {});
}

export function useCopilotPrefs(): CopilotPrefs {
  const [p, setP] = useState(readCopilotPrefs);
  useEffect(() => {
    const off = listen("copilot-prefs", () => setP(readCopilotPrefs()));
    const onStorage = () => setP(readCopilotPrefs());
    window.addEventListener("storage", onStorage);
    return () => {
      off.then((f) => f()).catch(() => {});
      window.removeEventListener("storage", onStorage);
    };
  }, []);
  return p;
}

/** How long an answer stays when cards hide by themselves: about 4 s plus 0.25 s a word. */
export function readingTimeMs(text: string): number {
  const words = text.split(/\s+/).filter(Boolean).length;
  return 4000 + 250 * words;
}
