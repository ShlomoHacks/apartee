import { useEffect, useRef, useState } from "react";
import { api, ChecklistItem, ItemKind, ItemState } from "./api";
import { formatClock } from "./format";
import { IconCheck, IconChevron, IconPlus, IconQuestion, IconSpark, IconStep, IconTrash } from "./icons";
import { Segmented } from "./ui";
import { templateItems, templateOptions, TemplateId } from "./checklistTemplates";
import { t } from "./i18n";
import { suggestedTemplate } from "./Onboarding";

function newId() {
  try {
    return crypto.randomUUID().replace(/-/g, "").slice(0, 16);
  } catch {
    return Math.random().toString(36).slice(2, 14);
  }
}

/** A stable id from the start, so a row keeps focus while it is saved. */
function newItem(kind: ItemKind = "step"): ChecklistItem {
  return { id: newId(), text: "", kind, required: false };
}

/** Project page: edit the steps to cover and questions to ask. Saves as you type. */
/** Edits the next recording's checklist (kept per project as the starting point). */
export function ChecklistEditor({ projectId, onItems }: { projectId: string; onItems?: (items: ChecklistItem[]) => void }) {
  const [items, setItems] = useState<ChecklistItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    api.getChecklist(projectId).then(setItems).catch(() => setItems([]));
  }, [projectId]);

  useEffect(() => {
    if (items) onItems?.(items.filter((i) => i.text.trim()));
  }, [items, onItems]);

  const persist = (next: ChecklistItem[], delay = 600) => {
    setItems(next);
    setSaved(false);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(async () => {
      try {
        // Empty rows (still being typed) are not saved, but stay on screen.
        await api.saveChecklist(projectId, next);
        setError(null);
        setSaved(true);
      } catch (e) {
        setError(String(e));
      }
    }, delay);
  };

  useEffect(() => () => window.clearTimeout(timer.current), []);

  if (!items) return null;
  const stepLabel = t("Step");
  const questionLabel = t("Question");

  const update = (i: number, patch: Partial<ChecklistItem>) => persist(items.map((it, j) => (j === i ? { ...it, ...patch } : it)));
  const move = (i: number, d: -1 | 1) => {
    const j = i + d;
    if (j < 0 || j >= items.length) return;
    const next = items.slice();
    [next[i], next[j]] = [next[j], next[i]];
    persist(next, 0);
  };

  if (items.length === 0) {
    return (
      // One line and the three ways to start: a template, an empty item, or from the documents.
      <div className="group-body checklist-empty">
        <div className="row-label">{t("No checklist yet")}</div>
        <div className="template-picks" role="group" aria-labelledby="checklist-templates">
          <span id="checklist-templates" className="hint-text">
            {t("Templates")}
          </span>
          {/* The answer to "What happens on your calls?" puts its template first (card 7.4). */}
          {templateOptions()
            .sort((a, b) => Number(b.value === suggestedTemplate()) - Number(a.value === suggestedTemplate()))
            .map((o) => (
              <button key={o.value} className={`btn${o.value === suggestedTemplate() ? " primary" : ""}`} onClick={() => persist(templateItems(o.value, newId), 0)}>
                {o.label}
              </button>
            ))}
        </div>
        <div className="inline checklist-start">
          <button className="btn" onClick={() => setItems([newItem()])}>
            <IconPlus width={16} height={16} /> {t("Add an item")}
          </button>
          <DraftFromDocs projectId={projectId} onItems={(drafted) => persist(drafted, 0)} />
        </div>
      </div>
    );
  }

  return (
    <div className="group-body checklist-editor">
      {items.map((it, i) => (
        <div key={it.id} className="check-edit-row">
          <div className="reorder">
            <button className="btn quiet icon-sm" onClick={() => move(i, -1)} disabled={i === 0} aria-label={t("Move up")}>
              <IconChevron width={14} height={14} className="chev up" />
            </button>
            <button className="btn quiet icon-sm" onClick={() => move(i, 1)} disabled={i === items.length - 1} aria-label={t("Move down")}>
              <IconChevron width={14} height={14} className="chev down" />
            </button>
          </div>
          <div className="check-text-stack">
            <input
              className="field check-text"
              value={it.text}
              placeholder={it.kind === "question" ? t("e.g. Which CRM do you use?") : t("e.g. Demo the reporting dashboard")}
              aria-label={t("Checklist item {n}", { n: i + 1 })}
              onChange={(e) => update(i, { text: e.target.value })}
              autoFocus={!it.text && i === items.length - 1}
            />
            <input
              className="field check-answer"
              value={it.answer ?? ""}
              placeholder={it.kind === "question" ? t("Answered when… e.g. they name their CRM") : t("Shown when… e.g. a report is exported")}
              aria-label={t("Item {n}: covered when", { n: i + 1 })}
              onChange={(e) => update(i, { answer: e.target.value || null })}
            />
          </div>
          <Segmented
            label={t("Item type")}
            value={it.kind}
            onChange={(kind) => update(i, { kind })}
            // The kind as an icon; its name is the tooltip and the screen reader's label.
            options={[
              {
                value: "step",
                label: (
                  <span className="kind-icon" title={stepLabel}>
                    <IconStep width={15} height={15} aria-label={stepLabel} />
                  </span>
                ),
              },
              {
                value: "question",
                label: (
                  <span className="kind-icon" title={questionLabel}>
                    <IconQuestion width={15} height={15} aria-label={questionLabel} />
                  </span>
                ),
              },
            ]}
          />
          <label className={`required-toggle${it.required ? " on" : ""}`}>
            <input type="checkbox" checked={it.required} onChange={(e) => update(i, { required: e.target.checked })} />
            {t("Required")}
          </label>
          <button className="btn quiet icon-sm" onClick={() => persist(items.filter((_, j) => j !== i), 0)} aria-label={t("Delete item")}>
            <IconTrash width={16} height={16} />
          </button>
        </div>
      ))}
      <div className="row-extra inline check-edit-foot">
        <button className="btn" onClick={() => setItems([...items, newItem()])}>
          <IconPlus width={16} height={16} /> {stepLabel}
        </button>
        <button className="btn" onClick={() => setItems([...items, newItem("question")])}>
          <IconPlus width={16} height={16} /> {questionLabel}
        </button>
        <select
          className="field template-add"
          aria-label={t("Add from a template…")}
          value=""
          onChange={(e) => {
            const id = e.target.value as TemplateId;
            if (!id) return;
            // Add the items not already in the list.
            const have = new Set(items.map((i) => i.text.trim().toLowerCase()));
            persist([...items, ...templateItems(id, newId).filter((i) => !have.has(i.text.toLowerCase()))], 0);
          }}
        >
          <option value="">{t("Add from a template…")}</option>
          {templateOptions().map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
        <DraftFromDocs
          projectId={projectId}
          compact
          onItems={(drafted) => {
            const have = new Set(items.map((i) => i.text.trim().toLowerCase()));
            persist([...items, ...drafted.filter((i) => !have.has(i.text.trim().toLowerCase()))], 0);
          }}
        />
        <span className="spacer" />
        {error ? <span className="error-text">{error}</span> : saved && <IconCheck className="saved-tick" width={14} height={14} aria-label={t("Saved")} />}
      </div>
    </div>
  );
}

function progress(items: ItemState[]) {
  const done = items.filter((i) => i.done).length;
  return { done, total: items.length, pct: items.length ? (done / items.length) * 100 : 0 };
}

/** Live checklist: to-do first (required highlighted), done collapsed. Tick by hand. */
export function ChecklistPanel({ items, compact, onTurnOff }: { items: ItemState[]; compact?: boolean; onTurnOff?: () => void }) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmOff, setConfirmOff] = useState(false);
  if (items.length === 0) return null;
  const todo = items.filter((i) => !i.done);
  const done = items.filter((i) => i.done);
  const p = progress(items);
  const missingRequired = todo.filter((i) => i.required).length;
  const offLabel = t("Turn off");

  const toggle = async (it: ItemState) => {
    setBusy(it.id);
    setError(null);
    try {
      await api.toggleChecklistItem(it.id, !it.done);
    } catch (e) {
      // Said, not lost (audit F.5).
      setError(t("Not changed: {error}", { error: String(e) }));
    } finally {
      setBusy(null);
    }
  };

  // A plain function, not a component made anew at each update: the rows aren't
  // remounted, so keyboard focus stays on the box just ticked (audit F.5).
  const row = (it: ItemState) => (
    <li key={it.id} className={`check-row${it.done ? " done" : ""}${it.partly && !it.done ? " partly" : ""}${it.required && !it.done ? " required" : ""}`}>
      <button
        className="check-box"
        role="checkbox"
        aria-checked={it.done}
        aria-label={it.text}
        disabled={busy === it.id}
        onClick={() => toggle(it)}
      >
        {it.done ? <IconCheck width={14} height={14} /> : it.partly ? <span className="partly-mark" aria-hidden="true" /> : null}
      </button>
      <span className="check-label">
        {it.kind === "question" && <span className="kind">{t("Ask")}</span>}
        {it.text}
      </span>
      {it.done && it.by === "ai" && (
        <span className="by" title={t("Ticked by the copilot")}>
          <IconSpark width={12} height={12} />
        </span>
      )}
      {!it.done && it.partly && <span className="partly-tag">{t("Partly")}</span>}
      {!it.done && it.required && <span className="req">{t("Required")}</span>}
    </li>
  );

  return (
    <section className={`panel checklist-panel${compact ? " compact" : ""}`} aria-label={t("Demo checklist")}>
      <header className="checklist-head">
        <span className="row-label">{t("Checklist")}</span>
        <span className="hint-text">
          {p.done}/{p.total}
          {missingRequired > 0 && " · " + t("{n} required left", { n: missingRequired })}
        </span>
        {onTurnOff &&
          (confirmOff ? (
            // Asked first (audit F.5).
            <span className="inline" role="group" aria-labelledby="checklist-off-ask">
              <span id="checklist-off-ask" className="hint-text">
                {t("Off for this call?")}
              </span>
              <button
                className="btn small-btn"
                onClick={() => {
                  setConfirmOff(false);
                  onTurnOff();
                }}
              >
                {offLabel}
              </button>
              <button className="btn quiet small-btn" onClick={() => setConfirmOff(false)}>
                {t("Cancel")}
              </button>
            </span>
          ) : (
            <button className="btn quiet small-btn" onClick={() => setConfirmOff(true)}>
              {offLabel}
            </button>
          ))}
      </header>
      {error && <p className="error-text" role="alert">{error}</p>}
      <div className="progress" aria-hidden="true">
        <div style={{ width: `${p.pct}%` }} />
      </div>
      <ul className="check-list">
        {todo.map(row)}
      </ul>
      {done.length > 0 && (
        <details className="check-done">
          <summary>{t("Done ({n})", { n: done.length })}</summary>
          <ul className="check-list">
            {done.map(row)}
          </ul>
        </details>
      )}
    </section>
  );
}

/** When an item was ticked, and by whom. */
function byLine(it: ItemState): string {
  const time = it.at_ms != null ? formatClock(it.at_ms) : "";
  if (it.by === "ai") return t("{time} · copilot", { time });
  if (it.by === "manual") return t("{time} · you", { time });
  return time;
}

/** Saved recording: what was covered, and which required items were missed. */
export function ChecklistResult({ items }: { items: ItemState[] }) {
  if (items.length === 0) return <p className="empty-row panel">{t("No checklist")}</p>;
  const missed = items.filter((i) => !i.done && i.required);
  const p = progress(items);
  return (
    <section className="panel checklist-result">
      <header className="checklist-head">
        <span className="row-label">
          {t("{done} of {total} covered", { done: p.done, total: p.total })}
        </span>
        {missed.length > 0 ? (
          <span className="missed-badge">{t("{n} required missed", { n: missed.length })}</span>
        ) : (
          <span className="badge ok">{t("All required covered")}</span>
        )}
      </header>
      <ul className="check-list">
        {items.map((it) => (
          <li key={it.id} className={`check-row static${it.done ? " done" : ""}${it.required && !it.done ? " missed" : ""}`}>
            <span className="check-box" aria-hidden="true">
              {it.done && <IconCheck width={14} height={14} />}
            </span>
            <span className="check-label">
              {it.kind === "question" && <span className="kind">{t("Ask")}</span>}
              {it.text}
            </span>
            <span className="hint-text">
              {it.done
                ? byLine(it)
                : it.partly
                  ? t("Partly covered")
                  : it.required
                    ? t("Missed")
                    : t("Not covered")}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/**
 * The checklist in the floating copilot (build plan, card 4.3): one line,
 * "Checklist · 4 of 9 · 2 required left", opening a short list with the three
 * states (covered, partly covered, not yet).
 */
export function CopilotChecklist({ items }: { items: ItemState[] }) {
  if (items.length === 0) return null;
  const done = items.filter((i) => i.done).length;
  const requiredLeft = items.filter((i) => i.required && !i.done).length;
  const partly = items.filter((i) => i.partly && !i.done).length;
  const open = items.filter((i) => !i.done);
  return (
    <details className="hud-checklist">
      <summary>
        {t("Checklist")} {done}/{items.length}
        {requiredLeft > 0 && <span className="req-left"> · {t("{n} required left", { n: requiredLeft })}</span>}
        {partly > 0 && <span> · {t("{n} partly", { n: partly })}</span>}
      </summary>
      <ul>
        {open.map((it) => (
          <li key={it.id} className={`${it.partly ? "partly" : ""}${it.required ? " required" : ""}`}>
            <span className="state-mark" aria-label={it.partly ? t("Partly covered") : t("Not yet")} />
            {it.kind === "question" && <span className="kind">{t("Ask")}</span>}
            {it.text}
          </li>
        ))}
        {done > 0 && <li className="covered-note">{t("{n} covered", { n: done })}</li>}
      </ul>
    </details>
  );
}

/** "Write one from my documents" (build plan, card 10.3): 6 to 10 items for a kind of call, from the knowledge. */
function DraftFromDocs({ projectId, onItems, compact }: { projectId: string; onItems: (items: ChecklistItem[]) => void; compact?: boolean }) {
  const [kind, setKind] = useState<"demo" | "discovery" | "technical">("demo");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      onItems(await api.draftChecklist(kind, projectId));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className={compact ? "inline draft-docs compact" : "draft-docs"}>
      <div className="inline">
        <select className="field" value={kind} onChange={(e) => setKind(e.target.value as typeof kind)} aria-label={t("Kind of call")}>
          <option value="demo">{t("Demo")}</option>
          <option value="discovery">{t("Discovery call")}</option>
          <option value="technical">{t("Technical deep-dive")}</option>
        </select>
        <button className="btn" onClick={run} disabled={busy}>
          <IconSpark width={15} height={15} /> {busy ? t("Writing…") : t("Write from my documents")}
        </button>
      </div>
      {error && <p className="error-text">{error}</p>}
    </div>
  );
}
