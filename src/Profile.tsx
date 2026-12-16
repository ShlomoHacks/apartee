import { useEffect, useState } from "react";
import { api, events, subscribe, Profile } from "./api";
import { formatRelative } from "./format";
import { t, tp } from "./i18n";
import { IconCopy, IconSpark } from "./icons";

/** "What we know" about a prospect: built from the recaps of all its calls. */
export function ProfilePanel({
  projectId,
  initial,
  callsWithoutRecap,
  recordingCount,
}: {
  projectId: string;
  initial: Profile | null;
  callsWithoutRecap: number;
  recordingCount: number;
  /** No longer used here: the calls are listed once, under "Past calls" on the prospect page. */
  onOpenRecording?: (recordingId: string) => void;
}) {
  const [profile, setProfile] = useState<Profile | null>(initial);
  const [missing, setMissing] = useState(callsWithoutRecap);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    setProfile(initial);
    setMissing(callsWithoutRecap);
  }, [initial, callsWithoutRecap]);
  useEffect(
    () =>
      subscribe([
        events.onProfileReady((id) => {
          if (id !== projectId) return;
          api
            .getProject(projectId)
            .then((d) => {
              setProfile(d.profile);
              setMissing(d.calls_without_recap);
            })
            .catch(() => {});
        }),
        events.onProfileProgress(setProgress),
      ]),
    [projectId],
  );

  const build = async () => {
    setBusy(true);
    setError(null);
    try {
      setProfile(await api.buildProfile(projectId, missing > 0));
      setMissing(0);
    } catch (e) {
      // Said in plain words, not the raw error.
      setError(
        /no call recaps yet/i.test(String(e))
          ? t("There is no call recap to build from yet. Write the recap of a call first.")
          : t("What we know couldn't be updated. Check your connection and try again."),
      );
    } finally {
      setBusy(false);
      setProgress(null);
    }
  };

  // Facts to read at a glance. What is owed and the next steps live in the Follow-ups list on the
  // same page; they are only added to the copied text.
  const facts: [string, string[]][] = profile
    ? [
        [t("Stakeholders"), profile.stakeholders],
        [t("Pains"), profile.pains],
        [t("Needs"), profile.needs],
        [t("Current tools"), profile.tools],
        [t("Decision and timeline"), profile.decision],
        [t("Competitors"), profile.competitors],
        [t("Risks and objections"), profile.risks],
      ]
    : [];
  const sections: [string, string[]][] = profile ? [...facts, [t("Next steps"), profile.next_steps], [t("You still owe them"), profile.follow_ups]] : [];

  const copy = async () => {
    if (!profile) return;
    const text = [
      profile.overview,
      ...sections.filter(([, items]) => items.length).map(([title, items]) => `${title}:\n${items.map((i) => `- ${i}`).join("\n")}`),
    ].join("\n\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      /* clipboard unavailable */
    }
  };

  const buildLabel = busy
    ? progress && progress.total
      ? t("Writing recaps… {done} of {total}", { done: progress.done, total: progress.total })
      : t("Updating…")
    : missing > 0
      ? tp(missing, "Build from calls ({n} call to recap)", "Build from calls ({n} calls to recap)")
      : profile
        ? t("Update")
        : t("Build from calls");

  return (
    <section className="group know" aria-label={t("What we know from calls")}>
      <div className="group-head">
        <h2 className="group-title">{t("What we know from calls")}</h2>
        {profile && (
          <div className="know-actions">
            <span className="hint-text">
              {tp(profile.calls, "From {n} call · updated {when}", "From {n} calls · updated {when}", { when: formatRelative(profile.updated_at) })}
            </span>
            <button className="btn small-btn" onClick={copy}>
              <IconCopy width={14} height={14} /> {copied ? t("Copied") : t("Copy")}
            </button>
            <button className="btn small-btn" onClick={build} disabled={busy}>
              {buildLabel}
            </button>
          </div>
        )}
      </div>
      {!profile ? (
        <div className="panel profile-empty">
          {/* Not "built automatically" next to a Build button (audit F.3). */}
          <div className="row-label">{recordingCount > 0 ? t("Not built yet") : t("Built after your first call")}</div>
          {recordingCount > 0 && (
            <div className="inline">
              <button className="btn primary" onClick={build} disabled={busy}>
                <IconSpark width={14} height={14} /> {buildLabel}
              </button>
            </div>
          )}
          {error && (
            <p className="error-text" role="alert">
              {error}
            </p>
          )}
        </div>
      ) : (
        <div className="panel know-body">
          <p className="know-overview">{profile.overview}</p>

          <div className="know-facts">
            {facts
              .filter(([, items]) => items.length > 0)
              .map(([title, items]) => (
                <KnowList key={title} title={title} items={items} people={title === t("Stakeholders")} />
              ))}
          </div>

          {error && (
            <p className="error-text" role="alert">
              {error}
            </p>
          )}
        </div>
      )}
    </section>
  );
}

/** One list of facts. For people, "Jane Doe, CTO: wants…" shows the name and role first. */
function KnowList({ title, items, className, people }: { title: string; items: string[]; className?: string; people?: boolean }) {
  return (
    <div className={`know-list${className ? ` ${className}` : ""}`}>
      <h3>{title}</h3>
      <ul>
        {items.map((item, n) => {
          const cut = people ? item.indexOf(":") : -1;
          return (
            <li key={n}>
              {cut > 0 ? (
                <>
                  <b>{item.slice(0, cut)}</b>
                  <span className="know-note">{item.slice(cut + 1).trim()}</span>
                </>
              ) : (
                item
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
