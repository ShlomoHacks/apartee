import { useEffect, useState } from "react";
import { api } from "./api";
import type { FollowUp } from "./api";
import { formatRelative } from "./format";
import { t, tp } from "./i18n";
import { Meta, RowsLoading, StepText } from "./ui";

/** Next steps and promises from every call recap, to tick off. */
export function FollowUpList({
  projectId,
  limit,
  onOpenRecording,
  showProspect = true,
}: {
  /** Only this prospect's (all prospects when absent). */
  projectId?: string;
  /** Show at most this many open items, with "See all". */
  limit?: number;
  onOpenRecording: (projectId: string, recordingId: string) => void;
  showProspect?: boolean;
}) {
  const [items, setItems] = useState<FollowUp[] | null>(null);
  const [all, setAll] = useState(false);
  const [showDone, setShowDone] = useState(false);
  /** The load failed: said, with a retry, instead of an empty list. */
  const [failed, setFailed] = useState(false);
  const load = () => {
    setFailed(false);
    api
      .listFollowups(projectId ?? null)
      .then(setItems)
      .catch(() => setFailed(true));
  };
  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId]);
  // Loading or failed: inside the usual frame, so the page doesn't jump when the list arrives.
  if (!items)
    return (
      <section className="group">
        <div className="group-head">
          <h2 className="group-title">{t("Follow-ups")}</h2>
        </div>
        <div className="group-body">
          {failed ? (
            <div className="row">
              <div className="row-text">
                <div className="row-desc error-text" role="alert">
                  {t("Follow-ups couldn't be loaded.")}
                </div>
              </div>
              <div className="row-control">
                <button className="btn" onClick={load}>
                  {t("Try again")}
                </button>
              </div>
            </div>
          ) : (
            <RowsLoading />
          )}
        </div>
      </section>
    );

  const open = items.filter((f) => !f.done_at);
  const done = items.filter((f) => f.done_at);
  const overdue = open.filter((f) => f.overdue).length;
  const shown = limit && !all ? open.slice(0, limit) : open;

  const toggle = async (f: FollowUp) => {
    const doneNow = !f.done_at;
    setItems((prev) => prev && prev.map((x) => (x.key === f.key ? { ...x, done_at: doneNow ? Date.now() : null, overdue: doneNow ? false : x.overdue } : x)));
    try {
      await api.setFollowupDone(f.key, doneNow);
    } catch {
      api.listFollowups(projectId ?? null).then(setItems).catch(() => {});
    }
  };

  const row = (f: FollowUp) => (
    <div key={f.key} className={`row followup${f.done_at ? " done" : ""}${f.overdue ? " overdue" : ""}`}>
      <input type="checkbox" checked={!!f.done_at} onChange={() => toggle(f)} aria-label={t("Done: {text}", { text: f.text })} />
      <div className="row-text">
        <div className="row-label clamp-2">
          <StepText text={f.text} />
        </div>
        <div className="row-desc">
          <Meta
            parts={[
              <span className={`followup-kind ${f.kind}`}>{f.kind === "owed" ? t("You owe them") : t("Next step")}</span>,
              <button className="link-btn" onClick={() => onOpenRecording(f.project_id, f.recording_id)}>
                {showProspect ? `${f.project_name} · ${f.recording_title}` : f.recording_title}
              </button>,
              formatRelative(f.call_at),
              f.overdue && <span className="overdue-tag">{t("Overdue")}</span>,
            ]}
          />
        </div>
      </div>
    </div>
  );

  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">
          {t("Follow-ups")}
          {overdue > 0 && <span className="missed-badge small">{tp(overdue, "{n} overdue", "{n} overdue")}</span>}
        </h2>
        {limit && open.length > limit && (
          <button className="link-btn" onClick={() => setAll(!all)}>
            {all ? t("Show less") : t("See all {n}", { n: open.length })}
          </button>
        )}
      </div>
      <div className="group-body">
        {items.length === 0 ? (
          <p className="empty-row">{t("No follow-ups yet.")}</p>
        ) : open.length === 0 ? (
          <p className="empty-row">{t("All follow-ups done.")}</p>
        ) : (
          shown.map(row)
        )}
        {done.length > 0 && (
          <button className="row clickable compact followup-toggle" onClick={() => setShowDone(!showDone)}>
            <span className="hint-text">{showDone ? t("Hide done") : tp(done.length, "Show {n} done", "Show {n} done")}</span>
          </button>
        )}
        {showDone && done.map(row)}
      </div>
    </section>
  );
}
