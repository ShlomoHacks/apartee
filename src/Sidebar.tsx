import { useEffect, useState } from "react";
import { api, events, subscribe } from "./api";
import type { ProjectSummary } from "./api";
import { formatRelative } from "./format";
import { IconBook, IconFolder, IconHome, IconInbox, IconLock, IconPlus, IconSearch, IconSettings, IconSpark } from "./icons";
import { Lockup } from "./Mark";
import { ProspectTile } from "./ui";
import { nextCallFor, useUpcomingCalls, whenLabel } from "./upcoming";
import { t, tp } from "./i18n";

export function Sidebar({
  projects,
  selectedId,
  recordingProjectId,
  page,
  openQuestions,
  locked,
  onSelect,
  onCreate,
  onNavigate,
  createAsk,
}: {
  projects: ProjectSummary[];
  selectedId: string | null;
  recordingProjectId: string | null;
  /** The open top-level page (null while recording). */
  page: string | null;
  openQuestions: number;
  /** While recording, navigation is locked to the live view. */
  locked: boolean;
  onSelect: (id: string) => void;
  onCreate: (name: string) => Promise<void>;
  onNavigate: (page: "home" | "questions" | "knowledge" | "settings", section?: "ai") => void;
  /** Counts Prospects → New prospect… in the menu: each one opens the name field. */
  createAsk?: number;
}) {
  // The AI in use, under the prospects: one click to change it.
  const [ai, setAi] = useState<string | null>(null);
  useEffect(() => {
    const load = () =>
      api
        .getSettings()
        .then((s) => setAi(s.has_api_key ? s.provider_label : ""))
        .catch(() => {});
    load();
    return subscribe([events.onAiChanged(load)]);
  }, []);
  // When you talk to each prospect next, from the calendar (today and tomorrow).
  const upcoming = useUpcomingCalls();
  const next = (id: string) => nextCallFor(upcoming, id);
  const [creating, setCreating] = useState(false);
  const [filter, setFilter] = useState("");
  const shown = filter.trim() ? projects.filter((p) => p.name.toLowerCase().includes(filter.trim().toLowerCase())) : projects;
  const inProject = page === "project" || page === "recording";
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (createAsk && !locked) setCreating(true);
  }, [createAsk, locked]);

  const cancel = () => {
    setCreating(false);
    setName("");
    setError(null);
  };
  const submit = async () => {
    if (!name.trim()) {
      cancel();
      return;
    }
    try {
      await onCreate(name);
      setName("");
      setCreating(false);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <nav className="sidebar" aria-label={t("Prospects")}>
      <div className="sidebar-brand">
        <Lockup width={118} />
      </div>

      <div className="nav-main">
        <button className={`nav-item${page === "home" ? " active" : ""}`} onClick={() => onNavigate("home")} disabled={locked} aria-current={page === "home" ? "page" : undefined}>
          <IconHome className="nav-icon" /> {t("Home")}
        </button>
        <button className={`nav-item${page === "questions" ? " active" : ""}`} onClick={() => onNavigate("questions")} disabled={locked} aria-current={page === "questions" ? "page" : undefined}>
          <IconInbox className="nav-icon" /> {t("Questions")}
          {openQuestions > 0 && (
            <span className="nav-badge" aria-label={tp(openQuestions, "{n} open", "{n} open")}>
              {openQuestions}
            </span>
          )}
        </button>
        <button className={`nav-item${page === "knowledge" ? " active" : ""}`} onClick={() => onNavigate("knowledge")} disabled={locked} aria-current={page === "knowledge" ? "page" : undefined}>
          <IconBook className="nav-icon" /> {t("Knowledge")}
        </button>
      </div>

      <div className="sidebar-section">
        <div className="sidebar-label">{t("Prospects")}</div>
        {creating ? (
          <form
            className="new-project"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <div className="new-project-field">
              <IconFolder className="nav-icon" />
              <input
                autoFocus
                placeholder={t("Prospect name")}
                aria-label={t("New prospect name")}
                value={name}
                onChange={(e) => setName(e.target.value)}
                // Leaving an empty field closes it; a typed name waits for Create.
                onBlur={() => !name.trim() && cancel()}
                onKeyDown={(e) => e.key === "Escape" && cancel()}
              />
            </div>
            <div className="new-project-actions">
              <button type="submit" className="btn primary small-btn" disabled={!name.trim()}>
                {t("Create")}
              </button>
              <button type="button" className="btn quiet small-btn" onMouseDown={(e) => e.preventDefault()} onClick={cancel}>
                {t("Cancel")}
              </button>
            </div>
            {error && <p className="error-text small">{error}</p>}
          </form>
        ) : (
          <button className="nav-item add" onClick={() => setCreating(true)} disabled={locked}>
            <IconPlus /> {t("New prospect")}
          </button>
        )}

        {projects.length > 6 && (
          <label className="sidebar-filter">
            <IconSearch width={14} height={14} />
            <input className="field" placeholder={t("Find a prospect")} aria-label={t("Find a prospect")} value={filter} onChange={(e) => setFilter(e.target.value)} />
          </label>
        )}
        <div className="project-list">
          {/* The filter found nothing: say so, not an empty list (audit F.2). */}
          {filter.trim() && shown.length === 0 && <p className="nav-empty">{t("No prospect matches “{q}”.", { q: filter.trim() })}</p>}
          {shown.map((p) => {
            const active = (inProject || (locked && p.id === selectedId)) && p.id === selectedId;
            const recording = p.id === recordingProjectId;
            return (
              <button
                key={p.id}
                className={`nav-item project${active ? " active" : ""}`}
                onClick={() => onSelect(p.id)}
                disabled={locked && !recording}
                aria-current={active ? "page" : undefined}
              >
                <ProspectTile name={p.name} />
                <span className="nav-text">
                  <span className="nav-name">
                    {p.name}
                    {p.do_not_record && <IconLock width={12} height={12} className="nav-lock" aria-label={t("Calls with this prospect aren't recorded")} />}
                  </span>
                  <span className="nav-meta">
                    {recording
                      ? t("Recording now")
                      : next(p.id)
                        ? whenLabel(next(p.id)!)
                        : p.recording_count === 0
                        ? t("No calls yet")
                        : tp(p.recording_count, "{n} call · {when}", "{n} calls · {when}", { when: formatRelative(p.last_recording_at ?? p.created_at) })}
                  </span>
                </span>
                {recording && <span className="rec-dot small" aria-label={t("Recording now")} />}
              </button>
            );
          })}
        </div>
      </div>

      <div className="sidebar-foot">
        {ai !== null && (
          <button className="nav-item org-chip" onClick={() => onNavigate("settings", "ai")} title={t("AI")}>
            <span className="org-initial" aria-hidden="true">
              <IconSpark width={14} height={14} />
            </span>
            <span className="nav-text">
              <span className="nav-name">{t("AI")}</span>
              <span className="nav-meta">{ai || t("No AI chosen yet")}</span>
            </span>
          </button>
        )}
        {/* Settings opens its own window, so it stays available during a call. */}
        <button className="nav-item" onClick={() => onNavigate("settings")}>
          <IconSettings /> {t("Settings")}
        </button>
      </div>
    </nav>
  );
}
