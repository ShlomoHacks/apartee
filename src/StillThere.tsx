// "Are you still there?": after ten minutes with nobody speaking, the app asks
// before stopping the recording (src-tauri/src/inactivity.rs). Shown in the
// main window and in the floating copilot; either answer closes both.
import { useDialog } from "./ui";
import { useEffect, useRef, useState } from "react";
import { api, events, subscribe } from "./api";
import { t } from "./i18n";

/** The open question's deadline (ms), and the seconds left before the recording stops. */
export function useStillThere() {
  const [endsAt, setEndsAt] = useState<number | null>(null);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    api
      .inactivityEndsAt()
      .then(setEndsAt)
      .catch(() => {});
    return subscribe([events.onInactivity(setEndsAt), events.onListening((on) => !on && setEndsAt(null))]);
  }, []);
  useEffect(() => {
    if (endsAt === null) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(timer);
  }, [endsAt]);
  const secondsLeft = endsAt === null ? null : Math.max(0, Math.ceil((endsAt - now) / 1000));
  const keep = () => {
    setEndsAt(null);
    api.keepRecording().catch(() => {});
  };
  return { open: endsAt !== null, secondsLeft, keep };
}

/** Why it asks, and the seconds left: the countdown is the message. */
const reason = () => t("No one has spoken for 10 minutes.");
const count = (secondsLeft: number | null) => t("Stops in {n} s", { n: secondsLeft ?? 0 });

/** Main window: a dialog over the live view. */
export function StillThereDialog({ onStop }: { onStop: () => void }) {
  const { open, secondsLeft, keep } = useStillThere();
  if (!open) return null;
  return <StillThereBox secondsLeft={secondsLeft} keep={keep} onStop={onStop} />;
}

/** Focus inside while it's open; no Esc: it asks for an answer (audit F.10). */
function StillThereBox({ secondsLeft, keep, onStop }: { secondsLeft: number | null; keep: () => void; onStop: () => void }) {
  const dialog = useDialog();
  // The longest count seen is the whole bar: it drains as the seconds go.
  const total = useRef(secondsLeft ?? 0);
  total.current = Math.max(total.current, secondsLeft ?? 0);
  return (
    <div className="overlay" role="alertdialog" aria-modal="true" aria-labelledby="still-there-title" aria-describedby="still-there-body">
      <div ref={dialog} className="dialog">
        <h2 id="still-there-title">{t("Are you still there?")}</h2>
        <div className="dialog-body still-there-body" id="still-there-body">
          <span>{reason()}</span>
          <span className="still-there-count" role="timer">
            {count(secondsLeft)}
          </span>
          <div className="progress" aria-hidden="true">
            <div style={{ width: `${total.current ? ((secondsLeft ?? 0) / total.current) * 100 : 0}%` }} />
          </div>
        </div>
        <div className="dialog-actions">
          <button className="btn" onClick={onStop}>
            {t("Stop and save")}
          </button>
          <button className="btn primary" onClick={keep} autoFocus>
            {t("Keep recording")}
          </button>
        </div>
      </div>
    </div>
  );
}

/** Floating copilot: a banner at the top of the panel. */
export function StillThereBanner() {
  const { open, secondsLeft, keep } = useStillThere();
  if (!open) return null;
  return (
    <div className="hud-banner still-there" role="alert">
      <strong>{t("Are you still there?")}</strong>
      <span>
        {reason()} <b>{count(secondsLeft)}</b>
      </span>
      <div className="still-there-actions">
        <button className="btn small-btn" onClick={() => api.stopListening().catch(() => {})}>
          {t("Stop and save")}
        </button>
        <button className="btn small-btn primary" onClick={keep}>
          {t("Keep recording")}
        </button>
      </div>
    </div>
  );
}
