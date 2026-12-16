// The helper beside System Settings (build plan, card 7.3): while the rep
// turns on system audio recording, it says where to click, checks every
// second, and closes itself with "Done ✓" once access is granted.
import { useEffect, useState } from "react";
import { api, events, subscribe } from "./api";
import { IconX } from "./icons";
import { t } from "./i18n";

const LABEL = "permhelper";

export function PermissionHelperWindow() {
  const [done, setDone] = useState(false);
  const [round, setRound] = useState(0);
  const [side, setSide] = useState<"right" | "left" | "unknown">("right");
  /** Stopped checking after two minutes: said, with a way to check again (audit F.6). */
  const [gaveUp, setGaveUp] = useState(false);
  useEffect(() => {
    document.documentElement.classList.add("hud-window");
    return subscribe([
      events.onPermissionHelper((s) => {
        setSide(s);
        setDone(false);
        setGaveUp(false);
        setRound((r) => r + 1);
      }),
    ]);
  }, []);
  useEffect(() => {
    let closing: number | undefined;
    const timer = window.setInterval(async () => {
      const p = await api.permissionStatus().catch(() => null);
      if (p?.system_audio === "granted") {
        window.clearInterval(timer);
        setDone(true);
        closing = window.setTimeout(() => api.closePopup(LABEL).catch(() => {}), 1500);
      }
    }, 1000);
    // Not forever: two minutes.
    const stop = window.setTimeout(() => {
      window.clearInterval(timer);
      setGaveUp(true);
    }, 120_000);
    return () => {
      window.clearInterval(timer);
      window.clearTimeout(stop);
      if (closing) window.clearTimeout(closing);
    };
  }, [round]);
  return (
    <div className="hud perm-helper" role="status">
      <button className="hud-icon perm-close" onClick={() => api.closePopup(LABEL).catch(() => {})} aria-label={t("Close")}>
        <IconX width={13} height={13} />
      </button>
      {done ? (
        <p className="perm-done">{t("Done ✓")}</p>
      ) : (
        <>
          <div className="perm-row">
            {/* Toward System Settings: it's on the left when the helper sits to its right (audit F.6). */}
            {side !== "unknown" && (
              <span className="perm-arrow" aria-hidden="true">
                {side === "right" ? "←" : "→"}
              </span>
            )}
            <img src="/brand/apartee-symbol-colour.svg" width={36} height={36} alt="" />
            <p>
              <b>{t("Turn on Apartee in this list")}</b>
              <br />
              {t("Under System Audio Recording Only")}
            </p>
          </div>
          {gaveUp && (
            <button
              className="btn"
              onClick={() => {
                setGaveUp(false);
                setRound((r) => r + 1);
              }}
            >
              {t("Check again")}
            </button>
          )}
        </>
      )}
    </div>
  );
}
