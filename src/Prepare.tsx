import { useEffect, useState } from "react";
import { api } from "./api";
import type { CallBrief } from "./api";
import { briefMarkdown, ExportMenu } from "./exporting";
import { formatDate } from "./format";
import { IconCopy, IconX } from "./icons";
import { t } from "./i18n";
import { BattlecardBody } from "./Battlecard";
import { BriefLine, BriefPeople } from "./CallCard";
import type { AttendeeBrief } from "./api";
import { useCopied, StepText } from "./ui";

/**
 * "Before the next call": what you owe them, what's still unanswered and what was missed last
 * time, beside the prospect page instead of a modal over it (built locally, no AI). Opens by
 * itself when the calendar has a call with them today or tomorrow.
 */
export function PrepPanel({ projectId, when, onClose }: { projectId: string; when: string | null; onClose: () => void }) {
  const [b, setB] = useState<CallBrief | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, markCopied] = useCopied();
  // Who's on the next calendar call with them (card 6.7).
  const [people, setPeople] = useState<AttendeeBrief | null>(null);
  // Same width as the CSS that moves the panel under the Start card.
  const [narrow] = useState(() => window.matchMedia?.("(max-width: 1100px)").matches ?? false);
  useEffect(() => {
    api
      .prepareCall(projectId)
      .then(setB)
      .catch(() => setError(t("Your notes for the next call couldn't be gathered. Close this panel and open it again.")));
    api
      .attendeeBrief(projectId)
      .then(setPeople)
      .catch(() => setPeople(null));
  }, [projectId]);

  const empty =
    b &&
    !b.overview &&
    [b.owed, b.next_steps, b.open_questions, b.checklist_left, b.stakeholders, b.pains, b.needs, b.decision, b.risks, b.battlecards].every((x) => x.length === 0);

  return (
    <aside className="prep-panel" aria-labelledby="prep-title">
      <header className="prep-panel-head">
        <div>
          <h2 id="prep-title" className="group-title">
            {t("Before the next call")}
          </h2>
          <p className="hint-text">
            {when
              ? t("Next call · {when}", { when })
              : b?.last_call
                ? t("Last call: {title}, {date}", { title: b.last_call.title, date: formatDate(b.last_call.at) })
                : null}
          </p>
        </div>
        <button className="btn icon quiet" onClick={onClose} aria-label={t("Close")} title={t("Close")}>
          <IconX width={16} height={16} />
        </button>
      </header>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      {/* A loading state, not an empty panel (audit F.4). */}
      {!b && !error && (
        <p className="hint-text" role="status">
          {t("Loading…")}
        </p>
      )}
      {/* What to act on first: owed, unanswered, missed last time, then what was agreed. */}
      {b && !empty && (
        <>
          <List title={t("You still owe them")} items={b.owed.map((f) => f.text)} accent />
          <List title={t("Questions still unanswered")} items={b.open_questions} accent />
          <List title={t("Checklist items not covered last time")} items={b.checklist_left} />
          <List title={t("Agreed next steps")} items={b.next_steps.map((f) => f.text)} />
        </>
      )}
      {people && people.people.length > 0 && (
        <section className="prep-attendees">
          <h3 className="row-label">
            {t("On the next call")} · <BriefLine brief={people} />
          </h3>
          <BriefPeople brief={people} />
        </section>
      )}
      {b && empty && <p className="hint-text">{t("No call recap yet.")}</p>}
      {b && !empty && (
        <>
          {/* The background folds in a narrow window, so the panel doesn't push the page down. */}
          <details className="prep-more" open={!narrow || undefined}>
          <summary className="row-label">{t("More about them")}</summary>
          {b.overview && <p className="prep-overview">{b.overview}</p>}
          <List title={t("Stakeholders")} items={b.stakeholders} />
          <List title={t("Pains")} items={b.pains} />
          <List title={t("Needs")} items={b.needs} />
          <List title={t("Decision and timeline")} items={b.decision} />
          <List title={t("Risks")} items={b.risks} />
          <List title={t("Competitors")} items={b.competitors} />
          {b.battlecards.length > 0 && (
            <div className="prep-cards">
              <h3 className="row-label">{t("Battlecards")}</h3>
              {b.battlecards.map((c) => (
                <div key={c.title} className="prep-card">
                  <div className="row-label">{c.title}</div>
                  <BattlecardBody body={c.body} />
                </div>
              ))}
            </div>
          )}
          </details>
          <footer className="prep-foot">
            <button
              className="btn small-btn"
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(briefMarkdown(b));
                  markCopied();
                } catch {
                  /* clipboard unavailable */
                }
              }}
            >
              <IconCopy width={14} height={14} /> {copied ? t("Copied") : t("Copy")}
            </button>
            <ExportMenu fileName={t("{name} - call prep", { name: b.project_name })} kind={t("Call prep")} markdown={() => briefMarkdown(b)} />
          </footer>
        </>
      )}
    </aside>
  );
}

function List({ title, items, accent }: { title: string; items: string[]; accent?: boolean }) {
  if (items.length === 0) return null;
  return (
    <div className={`recap-list${accent ? " accent" : ""}`}>
      <h3 className="row-label">{title}</h3>
      <ul>
        {items.map((i, n) => (
          <li key={n}>
            <StepText text={i} />
          </li>
        ))}
      </ul>
    </div>
  );
}
