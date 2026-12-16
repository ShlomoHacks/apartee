import { StepText } from "./ui";
import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, CallStats, events, subscribe, KnownQuestion, Recap, RecordingDetail } from "./api";
import { crmText, ExportMenu, recapMarkdown } from "./exporting";
import { IconAlert, IconCopy, IconLock, IconSpark } from "./icons";
import { t } from "./i18n";
import { UnansweredQuestions, type QuestionFocus } from "./Knowledge";
import { AnswersForClient } from "./Closer";

/**
 * After the call, on two tabs of the call page. "recap": the summary, coaching, the prospect's
 * questions. "send": the follow-up email, the answers page and HubSpot.
 */
export function RecapPanel({
  projectId,
  recordingId,
  initial,
  pending,
  onChange,
  detail,
  projectName,
  onOpenQuestion,
  emailDraft,
  onEmailDraft,
  view = "recap",
}: {
  projectId: string;
  recordingId: string;
  initial: Recap | null;
  /** For exports (title, date, bookmarks). */
  detail?: RecordingDetail;
  projectName?: string;
  /** Being written in the background right after the call. */
  pending: boolean;
  onChange: (r: Recap) => void;
  /** A question not in the knowledge: open it in the Questions inbox. */
  onOpenQuestion?: (f: QuestionFocus) => void;
  /** The email as edited so far, kept by the page so it survives leaving this tab (null: not edited). */
  emailDraft?: string | null;
  onEmailDraft?: (email: string) => void;
  /** Which tab is drawn. The same panel serves both, so the email keeps its edits between them. */
  view?: "recap" | "send";
}) {
  const [recap, setRecap] = useState<Recap | null>(initial);
  const [busy, setBusy] = useState(pending && !initial);
  const [error, setError] = useState<string | null>(null);
  const [email, setEmail] = useState(emailDraft ?? initial?.email ?? "");
  useEffect(() => {
    // Only once there is a recap: before that the email is empty, not a draft to keep.
    if (recap) onEmailDraft?.(email);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [email, recap]);
  /** The subject as edited: what Copy and Open in Mail send. Kept here, so it lasts between the Recap and Send tabs. */
  const [subject, setSubject] = useState(initial?.email_subject ?? "");
  const [copied, setCopied] = useState<string | null>(null);
  /** "Write again" with an edited email: asked first, since the edits would be lost (audit F.4). */
  const [confirmRewrite, setConfirmRewrite] = useState(false);

  const apply = (r: Recap) => {
    setRecap(r);
    setEmail(r.email);
    setSubject(r.email_subject ?? "");
    onChange(r);
  };

  useEffect(
    () =>
      subscribe([
        events.onRecapReady((id) => {
          if (id !== recordingId) return;
          api
            .getRecording(projectId, recordingId)
            .then((d) => d.recap && apply(d.recap))
            .finally(() => setBusy(false));
        }),
      ]),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [projectId, recordingId],
  );
  // The background recap failed or never started: stop waiting after a while.
  useEffect(() => {
    if (!busy || recap) return;
    // Said, not silently back to "Write recap" (audit F.4).
    const timer = setTimeout(() => {
      setBusy(false);
      setError(t("The recap didn't arrive. Write it again?"));
    }, 90_000);
    return () => clearTimeout(timer);
  }, [busy, recap]);

  const generate = async () => {
    setBusy(true);
    setError(null);
    try {
      apply(await api.generateRecap(projectId, recordingId));
    } catch (e) {
      // Said in plain words, not the raw error.
      setError(
        /not enough was said/i.test(String(e))
          ? t("Not enough was said on this call for a recap.")
          : t("The recap couldn't be written. Check your connection and try again."),
      );
    } finally {
      setBusy(false);
    }
  };

  const copy = async (what: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(what);
      setTimeout(() => setCopied(null), 1500);
    } catch {
      /* clipboard unavailable */
    }
  };

  if (!recap) {
    // Nothing to send before the recap: said in one line, with the same button.
    if (view === "send")
      return (
        <section className="panel recap-empty">
          <p className="row-desc">{busy ? t("Writing the recap and follow-up email…") : t("No recap yet.")}</p>
          {!busy && (
            <button className="btn primary" onClick={generate}>
              {t("Write recap")}
            </button>
          )}
          {error && (
            <p className="error-text" role="alert">
              {error}
            </p>
          )}
        </section>
      );
    return (
      <section className="panel recap-empty">
        <IconSpark width={22} height={22} />
        <div className="row-label">{busy ? t("Writing the recap and follow-up email…") : t("Recap and follow-up email")}</div>
        {busy && <p className="row-desc">{t("About 15 seconds.")}</p>}
        {!busy && (
          <button className="btn primary" onClick={generate}>
            {t("Write recap")}
          </button>
        )}
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
      </section>
    );
  }

  const asText = [
    recap.summary,
    list(t("Pains"), recap.pains ?? []),
    list(t("Needs"), recap.needs),
    list(t("Stakeholders"), recap.stakeholders ?? []),
    list(t("Current tools"), recap.tools ?? []),
    list(t("Next steps"), recap.next_steps),
    list(t("Risks"), recap.risks),
    // Named as on screen, and with every section shown there.
    list(t("You still owe them"), recap.follow_ups),
    list(t("Competitors"), recap.competitors ?? []),
    list(t("Decision and timeline"), recap.timeline ?? []),
  ]
    .filter(Boolean)
    .join("\n\n");

  if (view === "send")
    return (
      <div className="recap">
        <section className="panel recap-card">
          <header className="recap-head">
            <h2 className="group-title">{t("Follow-up email")}</h2>
            <div className="inline">
              <button className="btn small-btn" onClick={() => copy("email", `${subject.trim()}\n\n${email}`)}>
                <IconCopy width={14} height={14} /> {copied === "email" ? t("Copied") : t("Copy")}
              </button>
              <button
                className="btn small-btn"
                onClick={() =>
                  openUrl(`mailto:?subject=${encodeURIComponent(subject.trim())}&body=${encodeURIComponent(email)}`).catch(() => {})
                }
              >
                {t("Open in Mail")}
              </button>
            </div>
          </header>
          <input className="field email-subject" type="text" aria-label={t("Subject")} value={subject} onChange={(e) => setSubject(e.target.value)} />
          <textarea className="field recap-email" aria-label={t("Follow-up email")} value={email} onChange={(e) => setEmail(e.target.value)} rows={14} />
        </section>

        {/* The written answers to their questions, put in the email or copied. */}
        <AnswersForClient
          projectId={projectId}
          recordingId={recordingId}
          recapAt={recap.generated_at}
          linkInEmail={(text) => email.includes(text)}
          onAddToEmail={(text) => setEmail((e) => (e.includes(text) ? e : `${e.trimEnd()}\n\n${text}\n`))}
        />

      </div>
    );

  return (
    <div className="recap">
      <section className="panel recap-card">
        <header className="recap-head">
          <h2 className="group-title">{t("Summary")}</h2>
          <div className="inline">
            <button className="btn small-btn" onClick={() => copy("recap", asText)}>
              <IconCopy width={14} height={14} /> {copied === "recap" ? t("Copied") : t("Copy recap")}
            </button>
            {/* Writes the recap and the email again; asked first when the email was edited. */}
            <button className="btn small-btn" onClick={() => (email.trim() !== recap.email.trim() || subject.trim() !== (recap.email_subject ?? "").trim() ? setConfirmRewrite(true) : generate())} disabled={busy || confirmRewrite}>
              {busy ? t("Writing…") : t("Write again")}
            </button>
          </div>
        </header>
        {(confirmRewrite || error) && (
          <p className="hint-text recap-meta">
            {confirmRewrite && (
              <span role="alert">
                {t("Rewriting replaces your edits to the email.")}{" "}
                <button
                  className="link-btn"
                  onClick={() => {
                    setConfirmRewrite(false);
                    generate();
                  }}
                >
                  {t("Rewrite anyway")}
                </button>{" "}
                <button className="link-btn" onClick={() => setConfirmRewrite(false)}>
                  {t("Cancel")}
                </button>
              </span>
            )}
            {error && (
              <span className="error-text" role="alert">
                {" "}
                {error}
              </span>
            )}
          </p>
        )}
        <p className="recap-summary">{recap.summary}</p>
        <div className="recap-grid">
          <RecapList title={t("Needs")} items={recap.needs} />
          <RecapList title={t("Next steps")} items={recap.next_steps} />
          <RecapList title={t("Risks")} items={recap.risks} />
          <RecapList title={t("You still owe them")} items={recap.follow_ups} accent />
          {(recap.pains ?? []).length > 0 && <RecapList title={t("Pains")} items={recap.pains} />}
          {(recap.stakeholders ?? []).length > 0 && <RecapList title={t("Stakeholders")} items={recap.stakeholders} />}
          {(recap.tools ?? []).length > 0 && <RecapList title={t("Current tools")} items={recap.tools} />}
          {(recap.competitors ?? []).length > 0 && <RecapList title={t("Competitors")} items={recap.competitors} />}
          {(recap.timeline ?? []).length > 0 && <RecapList title={t("Decision and timeline")} items={recap.timeline} />}
        </div>
        {detail && (
          <ExportMenu
            fileName={t("{title} - recap", { title: detail.meta.title })}
            kind={t("Recap")}
            markdown={() => recapMarkdown(projectName ?? "", detail, recap)}
            crm={() => crmText(projectName ?? "", detail, recap)}
          />
        )}
      </section>

      <CoachingCard projectId={projectId} recordingId={recordingId} tips={recap.coaching ?? []} />

      {/* Questions not in the knowledge, with what you said on the call to save and suggest to the team. */}
      {detail && <UnansweredQuestions suggestions={detail.suggestions} recordingId={recordingId} callAnswers={recap.call_answers} onOpenQuestion={onOpenQuestion} />}

      <MasteryProposals />
    </div>
  );
}

function list(title: string, items: string[]) {
  return items.length ? `${t("{title}:", { title })}\n${items.map((i) => `- ${i}`).join("\n")}` : "";
}

function RecapList({ title, items, accent }: { title: string; items: string[]; accent?: boolean }) {
  return (
    <div className={`recap-list${accent && items.length ? " accent" : ""}`}>
      <h3 className="row-label">{title}</h3>
      {items.length === 0 ? (
        <p className="hint-text">{t("Nothing noted")}</p>
      ) : (
        <ul>
          {items.map((i, n) => (
            <li key={n}>
              <StepText text={i} />
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

const minSec = (ms: number) => `${Math.floor(ms / 60_000)}:${String(Math.round(ms / 1000) % 60).padStart(2, "0")}`;

/** The recap's coaching section (build plan, card 8.3): measured on this Mac, plus two things to try next time. */
function CoachingCard({ projectId, recordingId, tips }: { projectId: string; recordingId: string; tips: string[] }) {
  const [stats, setStats] = useState<CallStats | null>(null);
  useEffect(() => {
    api
      .callStats(projectId, recordingId)
      .then(setStats)
      .catch(() => {});
  }, [projectId, recordingId]);
  if (!stats) return null;
  // Each stat is a number, with a bar when it is a share of something.
  const tiles: { label: string; value: string; share?: number; note?: string; warn?: boolean }[] = [];
  const part = (done: number, total: number) => (total > 0 ? Math.round((done / total) * 100) : 0);
  if (stats.talk_ratio !== null)
    tiles.push({ label: t("You talked"), value: `${stats.talk_ratio}%`, share: stats.talk_ratio, warn: stats.talk_ratio > 70 });
  if (stats.longest_monologue_ms !== null)
    tiles.push({ label: t("Longest monologue"), value: minSec(stats.longest_monologue_ms), warn: stats.longest_monologue_ms > 150_000 });
  if (stats.client_questions > 0)
    tiles.push({
      // The copilot had an answer for them, which isn't the same as the rep answering (audit F.4).
      label: t("Answered from your knowledge"),
      value: `${stats.answered} / ${stats.client_questions}`,
      share: part(stats.answered, stats.client_questions),
    });
  if (stats.checklist_total > 0)
    tiles.push({
      label: t("Checklist"),
      value: `${stats.checklist_done} / ${stats.checklist_total}`,
      share: part(stats.checklist_done, stats.checklist_total),
      note: stats.required_total > 0 ? t("{done} of {total} required", { done: stats.required_done, total: stats.required_total }) : undefined,
      warn: stats.required_done < stats.required_total,
    });
  if (tiles.length === 0 && tips.length === 0) return null;
  return (
    <section className="panel recap-card coaching-card" aria-labelledby="coaching-title">
      <header className="recap-head">
        <h2 className="group-title" id="coaching-title">
          {t("Coaching")}
        </h2>
        <span className="mini-tag" title={t("Measured on this Mac from the transcript and the checklist. Only you see it.")}>
          <IconLock width={12} height={12} /> {t("Only you")}
        </span>
      </header>
      {tiles.length > 0 && (
        <dl className="coach-tiles">
          {tiles.map((x) => (
            <div key={x.label} className={x.warn ? "warn" : ""}>
              <dt>{x.label}</dt>
              <dd>
                <span className="coach-value">
                  {x.value}
                  {/* Not colour alone (audit F.4): the icon says it too. */}
                  {x.warn && (
                    <span className="coach-flag" role="img" aria-label={t("Worth a look")} title={t("Worth a look")}>
                      <IconAlert width={14} height={14} />
                    </span>
                  )}
                </span>
                {x.share !== undefined && (
                  <div className="meter coach-meter" aria-hidden="true">
                    <div style={{ width: `${Math.max(0, Math.min(100, x.share))}%` }} />
                  </div>
                )}
                {x.note && <span className="coach-note">{x.note}</span>}
              </dd>
            </div>
          ))}
        </dl>
      )}
      {tips.length > 0 && (
        <div className="coach-tips">
          <h3 className="row-label">{t("Try next time")}</h3>
          <ol>
            {tips.map((x, n) => (
              <li key={n}>{x}</li>
            ))}
          </ol>
        </div>
      )}
    </section>
  );
}

/**
 * After a recap: questions the rep has now answered well on 3 calls, before the card
 * appeared. Offered as a single line from then on ("You know this · Show"); never automatic
 * unless "Quiet answers for what I know" is on.
 */
function MasteryProposals() {
  const [list, setList] = useState<KnownQuestion[]>([]);
  useEffect(() => {
    const load = () =>
      api
        .masteryView()
        .then((m) => setList(m.proposals))
        .catch(() => {});
    load();
    const un = api.onMasteryProposals(load);
    return () => {
      un.then((f) => f());
    };
  }, []);
  if (list.length === 0) return null;
  const act = (action: "accept" | "decline", id: string) =>
    api
      .setMastery(action, id)
      .then((m) => setList(m.proposals))
      .catch(() => {});
  return (
    <section className="panel recap-card mastery-proposals">
      <h2 className="group-title">{t("You know these")}</h2>
      <p className="hint-text">{t("Answered well on {n} calls. Show them as one line from now on?", { n: 3 })}</p>
      {list.map((q) => (
        <div key={q.id} className="mastery-row">
          <span className="mastery-q">{q.question}</span>
          <span className="inline">
            <button className="btn primary small-btn" onClick={() => act("accept", q.id)}>
              {t("Yes")}
            </button>
            <button className="btn small-btn" onClick={() => act("decline", q.id)}>
              {t("Not now")}
            </button>
          </span>
        </div>
      ))}
    </section>
  );
}
