// "Report a problem" (build plan, card 11.2): a message, with the app and macOS versions and
// this Mac's setup, and the end of the app's log only if ticked (scrubbed on this Mac first:
// shown here before copying). Nothing is sent from the app: the text is copied, and the
// project's GitHub issues open to paste it.
import { useDialog } from "./ui";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useState } from "react";
import { api, subscribe } from "./api";
import { listen } from "@tauri-apps/api/event";
import { IconX } from "./icons";
import { t } from "./i18n";

export function SupportDialog({ onClose }: { onClose: () => void }) {
  const [message, setMessage] = useState("");
  const [logs, setLogs] = useState(false);
  const [preview, setPreview] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (logs && preview === null)
      api
        .supportLogsPreview()
        .then((p) => setPreview(p ?? ""))
        .catch(() => setPreview(""));
  }, [logs, preview]);
  const report = async () => {
    setBusy(true);
    setError(null);
    try {
      // The lines shown in "See what's copied", nothing read later (audit A.12).
      const r = await api.supportReport(message, logs ? preview : null);
      await api.copyText(r.text);
      await openUrl(r.url);
      setDone(true);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  // Esc and the ✕ close it; a click outside doesn't throw away a typed message (audit F.10).
  const dialog = useDialog(onClose);
  return (
    <div className="overlay" onClick={(e) => e.target === e.currentTarget && (done || !message.trim()) && onClose()}>
      <div ref={dialog} className="dialog support-dialog" role="dialog" aria-modal="true" aria-labelledby="support-title">
        <div className="prep-head">
          <h2 id="support-title">{t("Report a problem")}</h2>
          <button className="btn quiet icon-sm" onClick={onClose} aria-label={t("Close")}>
            <IconX width={16} height={16} />
          </button>
        </div>
        {done ? (
          <>
            <p className="ok-text">{t("Copied. Paste it in the page that opened.")}</p>
            <div className="dialog-actions">
              <button className="btn primary" onClick={onClose}>
                {t("Close")}
              </button>
            </div>
          </>
        ) : (
          <>
            <textarea
              className="field"
              rows={6}
              value={message}
              onChange={(e) => setMessage(e.target.value)}
              autoFocus
              aria-label={t("Your message")}
              placeholder={t("What happened, and what you expected")}
            />
            <p className="hint-text">{t("With the app and macOS versions and this Mac's setup: never a word of your calls.")}</p>
            <label className="check-line">
              <input type="checkbox" checked={logs} onChange={(e) => setLogs(e.target.checked)} />
              <span>
                {t("Include the app's recent log")}
                <span className="hint-text"> {t("Quotes, emails, file paths and web addresses are removed first.")}</span>
              </span>
            </label>
            {logs && preview !== null && (
              <details className="support-preview">
                <summary className="hint-text">{t("See what's copied")}</summary>
                <pre>{preview || t("The log is empty.")}</pre>
              </details>
            )}
            <div className="dialog-actions">
              <button className="btn" onClick={onClose}>
                {t("Cancel")}
              </button>
              <button className="btn primary" disabled={busy || message.trim().length < 3 || (logs && preview === null)} onClick={report}>
                {t("Copy and open GitHub")}
              </button>
            </div>
            {error && <p className="error-text">{error}</p>}
          </>
        )}
      </div>
    </div>
  );
}

/** The menu bar's "Report a problem…" opens it from anywhere in the main window. */
export function useSupportDialog(): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(false);
  useEffect(() => subscribe([listen("open-support", () => setOpen(true))]), []);
  return [open, setOpen];
}
