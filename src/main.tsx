import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { lang, loadDictionary, watchAppearance } from "./i18n";
import "./App.css";

watchAppearance();
document.documentElement.lang = lang;

/**
 * Errors in this window go to the crash reports (card 12.3) when "Send crash reports" is on:
 * the message and the stack's function names, scrubbed on the Mac (crash.rs).
 */
function reportError(e: unknown) {
  const err = e instanceof Error ? e : new Error(typeof e === "string" ? e : "Unknown error");
  invoke("report_js_error", { message: `${err.name}: ${err.message}`, stack: err.stack ?? null }).catch(() => {});
}
window.addEventListener("error", (ev) => reportError(ev.error ?? ev.message));
window.addEventListener("unhandledrejection", (ev) => reportError(ev.reason));

/** Which window this page is: the main one, the copilot, the call card (6.6), the permission helper (7.3) or Settings. */
function windowLabel(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main";
  }
}

/**
 * Each window loads only its own screen (audit C.5): the copilot, the call card and the
 * helper don't load Home, Settings and the rest. Imported after the dictionary, so strings
 * translated when a module loads are in the right language.
 */
async function screen(): Promise<React.ComponentType> {
  switch (windowLabel()) {
    case "copilot":
      return (await import("./Copilot")).CopilotWindow;
    case "callcard":
      return (await import("./CallCard")).CallCardWindow;
    case "permhelper":
      return (await import("./PermissionHelper")).PermissionHelperWindow;
    case "notes":
      return (await import("./Notes")).NotesWindow;
    case "settings":
      return (await import("./SettingsView")).SettingsWindow;
    default:
      return (await import("./App")).default;
  }
}

loadDictionary()
  .then(screen)
  .then((Screen) => {
    ReactDOM.createRoot(document.getElementById("root") as HTMLElement, {
      onUncaughtError: (e) => reportError(e),
      onCaughtError: (e) => reportError(e),
    }).render(
      <React.StrictMode>
        <Screen />
      </React.StrictMode>,
    );
  });
