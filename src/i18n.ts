// Interface language (English, French or Spanish) and theme (System, Light, Dark).
// Strings are written in English in the code and looked up in the language's
// dictionary: t("Start recording") -> "Démarrer l'enregistrement".
// Changing the language reloads the windows (every string re-renders).
import { invoke } from "@tauri-apps/api/core";

export type Lang = "en" | "fr" | "es";
export const LANGS: Lang[] = ["en", "fr", "es"];
export type Theme = "system" | "light" | "dark";

const LANG_KEY = "apartee.uiLanguage";
const THEME_KEY = "apartee.theme";

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* ignore */
  }
}

function initialLang(): Lang {
  const saved = read(LANG_KEY) as Lang | null;
  if (saved && LANGS.includes(saved)) return saved;
  // A language the app no longer has (German): English, saved so every window agrees.
  if (saved) {
    write(LANG_KEY, "en");
    return "en";
  }
  // The Mac's language when the app has it (not German, Italian or Portuguese), else English.
  const sys = (typeof navigator !== "undefined" ? navigator.language : "en").toLowerCase().slice(0, 2) as Lang;
  return LANGS.includes(sys) ? sys : "en";
}

export const lang: Lang = initialLang();

/** An error from starting a recording, in the app's language ("do_not_record:<name>" from the backend, card 1.5). */

/**
 * Why the speech model download stopped, in plain words (pilot audit MAC-2): the backend's
 * message starts with a code (models.rs: no_space, unreachable, damaged).
 */
export function downloadErrorText(raw: string): string {
  if (/no_space/.test(raw)) {
    const mb = /(\d+) MB needed/.exec(raw)?.[1];
    return mb ? t("Not enough space on this Mac: free about {size} GB, then try again.", { size: (Number(mb) / 1000).toFixed(1) }) : t("Not enough space on this Mac: free some space, then try again.");
  }
  if (/unreachable/.test(raw)) return t("Apartee can't reach the download server. Check your network or VPN, then try again.");
  if (/damaged/.test(raw)) return t("The download arrived damaged. Try again.");
  return t("The download stopped. Try again.");
}

export function startError(e: unknown): string {
  const s = String(e);
  const m = /do_not_record:(.*)$/.exec(s);
  if (m) return t("Recording is off for {name}. Change it on their page.", { name: m[1] });
  // The speech model isn't ready yet (first launch, or still downloading).
  if (/still loading|not installed|models? (are|is) missing/i.test(s)) return t("The speech model is still downloading.");
  // The backend's other refusals, worded here so they're in the app's language too.
  if (/already recording/.test(s)) return t("A call is already being recorded.");
  // No input device at all. A refused microphone doesn't stop the start: it records silence,
  // and the live view says so.
  if (/no microphone found/.test(s)) return t("No microphone found. Plug one in.");
  if (/system audio capture/.test(s)) return t("Can't open the call's audio. Allow System Audio Recording in System Settings.");
  return t("The call couldn't start ({error}).", { error: s.replace(/^Error:\s*/, "") });
}
/**
 * A copilot status from the backend, in the interface's language (audit E.3): codes for its
 * own messages, and no AI vendor's name for the AI service's errors. The server's own
 * messages (plan limits) are already worded and pass through. Always ends with punctuation.
 */
export function copilotMessage(raw: string): string {
  const s = raw.replace(/^copilot:\s*/i, "").trim();
  const said = (() => {
    if (s === "no_recent_question") return t("No recent prospect question.");
    if (s === "reconnected") return t("Copilot reconnected.");
    if (s === "help_needs_copilot") return t("Help me now needs the copilot on.");
    if (s === "consent_first") return t("Give the notice first: answers start after Done or Copy notice.");
    if (/^API key rejected/i.test(s)) return t("The AI refused the request. Check Settings → Account.");
    if (/^network:|error sending request|timed out|connection (refused|reset|closed)/i.test(s)) return t("Offline: no answers until you reconnect.");
    if (/^ai_service:|^stream interrupted/i.test(s)) return t("AI problem. Answers resume on their own.");
    return s;
  })();
  return /[.!?…]$/.test(said) ? said : `${said}.`;
}

/** For dates and numbers. */
export const locale = { en: "en-US", fr: "fr-FR", es: "es-ES" }[lang];
/** Only the interface language's strings are loaded (audit C.5), before the first render. */
const DICTIONARIES: Record<Lang, (() => Promise<Record<string, string>>) | null> = {
  en: null,
  fr: () => import("./locales/fr").then((m) => m.fr),
  es: () => import("./locales/es").then((m) => m.es),
};
let dictionary: Record<string, string> | null = null;

export async function loadDictionary(): Promise<void> {
  const load = DICTIONARIES[lang];
  if (!load) return;
  try {
    dictionary = await load();
  } catch (e) {
    // English rather than nothing.
    console.error("[i18n] dictionary not loaded", e);
  }
}

const missing = new Set<string>();

/** Translate an English string; `{name}` placeholders are filled from `vars`. */
export function t(en: string, vars?: Record<string, string | number>): string {
  let s = en;
  if (dictionary) {
    const tr = dictionary[en];
    if (tr !== undefined) s = tr;
    else if (import.meta.env.DEV && !missing.has(en)) {
      missing.add(en);
      console.warn(`[i18n] missing ${lang}:`, JSON.stringify(en));
    }
  }
  if (vars) for (const [k, v] of Object.entries(vars)) s = s.split(`{${k}}`).join(String(v));
  return s;
}

/** Singular or plural: tp(n, "{n} file", "{n} files"). French counts 0 and 1 as singular; Spanish like English. */
export function tp(n: number, one: string, many: string, vars?: Record<string, string | number>): string {
  const singular = lang === "fr" ? n <= 1 : n === 1;
  return t(singular ? one : many, { n, ...vars });
}

export function setLang(l: Lang) {
  write(LANG_KEY, l);
  // The menu bar (drawn by macOS from Rust) follows too.
  invoke("set_ui_language", { language: l })
    .catch(() => {})
    .finally(() => window.location.reload());
}

export function getTheme(): Theme {
  const v = read(THEME_KEY);
  // Apartee is dark-first (the Cockpit look); Light and System are choices in Settings.
  return v === "light" || v === "system" ? v : "dark";
}

/** Apply the saved theme to this window (also called when another window changes it). */
export function applyTheme(theme: Theme = getTheme()) {
  const root = document.documentElement;
  if (theme === "system") delete root.dataset.theme;
  else root.dataset.theme = theme;
}

export function setTheme(theme: Theme) {
  if (theme === getTheme()) return;
  write(THEME_KEY, theme);
  // A reload, not a live change: WebKit keeps some colours of the old theme (buttons, the
  // selected row) when the tokens change under an open window. The same in the other windows.
  window.location.reload();
}

/** Dark right now (chosen, or System and macOS is dark). */
export function isDark(): boolean {
  const theme = getTheme();
  if (theme !== "system") return theme === "dark";
  return typeof matchMedia !== "undefined" && matchMedia("(prefers-color-scheme: dark)").matches;
}

/** Keep every window in step: another window changed the language or theme. */
export function watchAppearance() {
  applyTheme();
  window.addEventListener("storage", (e) => {
    if (e.key === THEME_KEY) window.location.reload();
    if (e.key === LANG_KEY && e.newValue !== lang) window.location.reload();
  });
}

/** A call language's name in the interface language: "fr" -> "French" / "Français". */
export function languageName(code: string): string {
  const en: Record<string, string> = { en: "English", fr: "French", es: "Spanish" };
  return t(en[code] ?? code.toUpperCase());
}
