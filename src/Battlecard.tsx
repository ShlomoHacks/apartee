import { useEffect, useState } from "react";
import { events, subscribe, Battlecard } from "./api";
import { t } from "./i18n";
import { IconX } from "./icons";

/** Battlecards triggered during the call (newest first, at most two shown). */
export function useBattlecards(): [Battlecard[], (title: string) => void] {
  const [cards, setCards] = useState<Battlecard[]>([]);
  useEffect(
    () =>
      subscribe([
        events.onBattlecard((c) => setCards((prev) => [c, ...prev.filter((p) => p.title !== c.title)].slice(0, 2))),
        events.onListening((on) => on && setCards([])),
      ]),
    [],
  );
  return [cards, (title) => setCards((prev) => prev.filter((c) => c.title !== title))];
}

export function BattlecardList({ cards, onClose }: { cards: Battlecard[]; onClose: (title: string) => void }) {
  if (cards.length === 0) return null;
  return (
    <div className="battlecards">
      {cards.map((c) => (
        <article key={c.title} className="panel battlecard">
          <header className="battlecard-head">
            <span className="battlecard-tag">{t("Battlecard")}</span>
            <span className="row-label">{c.title}</span>
            <button className="btn quiet icon-sm" onClick={() => onClose(c.title)} aria-label={t("Close")}>
              <IconX width={14} height={14} />
            </button>
          </header>
          <BattlecardBody body={c.body} />
          <p className="hint-text">{t("Heard “{word}” · from {file}", { word: c.matched, file: c.file })}</p>
        </article>
      ))}
    </div>
  );
}

/** A battlecard's text: "- " lines as bullets, "#" headings as plain lines. */
export function BattlecardBody({ body }: { body: string }) {
  return (
    <div className="battlecard-body">
      {body
        .split("\n")
        .filter((l) => l.trim())
        .map((l, i) => {
          const bullet = l.trim().match(/^[-*•]\s+(.*)$/);
          return bullet ? (
            <p key={i} className="battlecard-bullet">
              {bullet[1]}
            </p>
          ) : (
            <p key={i}>{l.replace(/^#+\s*/, "")}</p>
          );
        })}
    </div>
  );
}
