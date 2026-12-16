import { useEffect, useState } from "react";
import { api, events } from "./api";

/** The current "help me now" shortcut label (e.g. "⌃⇧Space"), kept in sync across windows. */
export function useHelpShortcut(): string {
  const [label, setLabel] = useState("⌃⇧Space");
  useEffect(() => {
    api.getHelpShortcut().then((s) => setLabel(s.label)).catch(() => {});
    const un = events.onShortcutChanged(setLabel);
    return () => {
      un.then((f) => f());
    };
  }, []);
  return label;
}

/** The "bookmark this moment" shortcut label. */
export function useBookmarkShortcut(): string {
  const [label, setLabel] = useState("⌃⇧B");
  useEffect(() => {
    api.getShortcut("bookmark").then((s) => setLabel(s.label)).catch(() => {});
  }, []);
  return label;
}

/** The "show or collapse the copilot" shortcut label. */
export function useCopilotShortcut(): string {
  const [label, setLabel] = useState("⌃⇧C");
  useEffect(() => {
    api.getShortcut("copilot").then((s) => setLabel(s.label)).catch(() => {});
  }, []);
  return label;
}

const MODIFIER_CODES = new Set(["ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight", "CapsLock", "Fn"]);

/** Accelerator string from a key press, e.g. "Control+Shift+Space"; null while only modifiers are held. */
export function acceleratorFromEvent(e: KeyboardEvent): string | null {
  if (MODIFIER_CODES.has(e.code) || !e.code) return null;
  const mods = [e.ctrlKey && "Control", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
  return [...mods, e.code].join("+");
}

/** Mac-style preview of the modifiers being held. */
export function heldModifiers(e: KeyboardEvent): string {
  return `${e.ctrlKey ? "⌃" : ""}${e.altKey ? "⌥" : ""}${e.shiftKey ? "⇧" : ""}${e.metaKey ? "⌘" : ""}`;
}
