// Coaching nudges in the copilot (build plan, card 8.1): one quiet line at a
// time under the card, from the transcript, checklist and calendar; no AI.
import { useEffect, useState } from "react";
import { api, events, Nudge, subscribe } from "./api";
import { IconBulb, IconSettings, IconX } from "./icons";
import { t } from "./i18n";

export function nudgeText(n: Nudge): string {
  switch (n.kind) {
    case "talk_ratio":
      return t("You've talked {pct}% lately: ask a question.", { pct: n.pct });
    case "monologue":
      return t("{n}-minute monologue: check in.", { n: Math.max(2, n.minutes) });
    case "required_open":
      return t("{n} min left, not covered: {items}.", { n: n.minutes_left, items: n.items.join(", ") });
    case "dont_know":
      return t("“I don't know”: offer to follow up.");
    case "next_step":
      return t("{n} min left, no next step yet.", { n: n.minutes_left });
  }
}

/**
 * The latest nudge, gone after 45 s or when closed. Kept by the copilot itself, so one that
 * comes while it's folded or in the notch isn't lost (audit F.5).
 */
export function useNudge(): [Nudge | null, () => void] {
  const [nudge, setNudge] = useState<Nudge | null>(null);
  useEffect(() => subscribe([events.onNudge(setNudge), events.onListening((on) => !on && setNudge(null))]), []);
  useEffect(() => {
    if (!nudge) return;
    const timer = window.setTimeout(() => setNudge(null), 45_000);
    return () => window.clearTimeout(timer);
  }, [nudge]);
  return [nudge, () => setNudge(null)];
}

/** Each tip's row in Settings → Coaching (its English label), for "Change this tip". */
const NUDGE_ROW: Record<Nudge["kind"], string> = {
  talk_ratio: "Talk ratio",
  monologue: "Monologue",
  required_open: "Required items still open",
  dont_know: "“I don't know”",
  next_step: "No next step",
};

export function NudgeLine({ nudge, onClose }: { nudge: Nudge | null; onClose: () => void }) {
  if (!nudge) return null;
  const tipSettings = t("Tip settings");
  return (
    <p className="hud-nudge" role="status">
      <span>{nudgeText(nudge)}</span>
      <button
        className="hud-icon"
        onClick={() => api.openSettings("coaching", NUDGE_ROW[nudge.kind]).catch(() => {})}
        aria-label={tipSettings}
        title={tipSettings}
      >
        <IconSettings width={12} height={12} />
      </button>
      <button className="hud-icon" onClick={onClose} aria-label={t("Close")}>
        <IconX width={12} height={12} />
      </button>
    </p>
  );
}

/** Folded or in the notch: a quiet mark that a tip is waiting; it opens the copilot (audit F.5). */
export function NudgePip({ nudge, onOpen }: { nudge: Nudge; onOpen: () => void }) {
  const text = nudgeText(nudge);
  return (
    <button className="hud-icon nudge-pip" onClick={onOpen} title={text} aria-label={t("Coaching tip: {tip}", { tip: text })}>
      <IconBulb width={15} height={15} />
    </button>
  );
}
