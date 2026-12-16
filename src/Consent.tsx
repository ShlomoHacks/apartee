// Recording consent (build plan, list 1): the reminder at the top of the
// copilot when a recording starts (card 1.1), with the line to say and the
// notice to paste in the meeting chat (card 1.3). What the rep does is logged
// with the recording (card 1.2); the first answer closes it by itself.
import { useEffect, useState } from "react";
import { api, ConsentCard, events, subscribe } from "./api";
import { t } from "./i18n";

/** The current reminder, kept in step with the backend (null when there's none). */
export function useConsentCard() {
  const [card, setCard] = useState<ConsentCard | null>(null);
  useEffect(() => {
    api
      .consentCard()
      .then(setCard)
      .catch(() => {});
    return subscribe([events.onConsent(setCard), events.onListening((on) => !on && setCard(null))]);
  }, []);
  return card;
}

export function ConsentReminder({ card }: { card: ConsentCard }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      // The app's own copy: the browser's doesn't work in the copilot's panel (audit F.5).
      await api.copyText(card.notice).catch(() => navigator.clipboard.writeText(card.notice));
      setCopied(true);
      api.consentAction("copied").catch(() => {});
    } catch {
      /* clipboard unavailable */
    }
  };
  return (
    <section className="hud-banner consent" aria-labelledby="consent-title">
      <p id="consent-title" className="consent-title">
        <span className="hud-dot rec" aria-hidden="true" />
        {t("Recording. Let everyone know.")}
      </p>
      <p className="consent-line">“{card.line}”</p>
      {card.required && <p className="consent-wait">{t("Answers start after Done or Copy notice.")}</p>}
      <div className="still-there-actions">
        <button className="btn" onClick={copy} title={card.notice}>
          {copied ? t("Notice copied") : t("Copy notice")}
        </button>
        <button className="btn primary" onClick={() => api.consentAction("done").catch(() => {})}>
          {t("Done")}
        </button>
      </div>
    </section>
  );
}
