import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, events, subscribe } from "./api";
import type { CopilotWindowPrefs } from "./api";
import { t } from "./i18n";

const LABEL = "notes";

/**
 * The notes window (⌃⇧N, the copilot's pencil, Call → Take notes): type a note, press Return.
 * Each note goes on its own line in the notes of the call's prospect (shown on its page),
 * encrypted on this Mac; they never leave it. Return then closes the window, or keeps it open for the next note (a setting,
 * also the pin here). Shift-Return starts a new line; Esc closes, keeping what was typed.
 * Hidden from screen shares like the copilot.
 */
export function NotesWindow() {
  const [text, setText] = useState("");
  const [notes, setNotes] = useState({ prospect: "", text: "" });
  const [prefs, setPrefs] = useState<CopilotWindowPrefs | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const box = useRef<HTMLTextAreaElement>(null);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    document.documentElement.classList.add("hud-window");
  }, []);

  // Each time it opens: this call's notes, the setting, and the cursor in the box.
  useEffect(() => {
    const opened = () => {
      setError(null);
      api
        .callNotes()
        .then((n) => setNotes(n ?? { prospect: "", text: "" }))
        .catch(() => {});
      api.copilotWindowPrefs().then(setPrefs).catch(() => {});
      requestAnimationFrame(() => {
        const el = box.current;
        if (!el) return;
        el.focus();
        el.selectionStart = el.selectionEnd = el.value.length;
      });
    };
    opened();
    return subscribe([events.onNotesFocus(opened)]);
  }, []);

  // The box grows with what is typed; the window fits the page.
  useLayoutEffect(() => {
    const el = box.current;
    if (el) {
      el.style.height = "auto";
      el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
    }
    const h = root.current?.offsetHeight;
    if (h) api.fitPopup(LABEL, h).catch(() => {});
  }, [text, notes, error, prefs]);

  const close = () => api.closePopup(LABEL).catch(() => {});

  const save = async () => {
    const note = text.trim();
    if (!note || saving) return;
    setSaving(true);
    setError(null);
    try {
      const all = await api.addCallNote(note);
      setNotes((n) => ({ ...n, text: all }));
      setText("");
      if (prefs?.notes_close !== false) close();
    } catch (e) {
      setError(t("Not saved: {error}", { error: String(e) }));
    } finally {
      setSaving(false);
    }
  };

  const keepOpen = prefs ? !prefs.notes_close : false;
  const togglePin = () => {
    if (!prefs) return;
    api
      .setCopilotWindowPref("notes_close", !prefs.notes_close)
      .then(setPrefs)
      .catch(() => {});
    box.current?.focus();
  };
  const pinLabel = keepOpen ? t("Stays open after each note") : t("Closes after each note");
  // The last few notes, a line each.
  const recent = notes.text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .slice(-3);

  return (
    <div ref={root} className="hud notes-window" role="dialog" aria-label={t("Notes")}>
      <textarea
        ref={box}
        className="notes-input"
        value={text}
        rows={1}
        maxLength={4000}
        spellCheck
        placeholder={t("Note")}
        aria-label={t("Note")}
        disabled={saving}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            close();
          } else if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void save();
          }
        }}
      />
      {error && (
        <p className="notes-error" role="alert">
          {error}
        </p>
      )}
      {recent.length > 0 && (
        <ol className="notes-recent" aria-label={t("Notes")}>
          {recent.map((l, i) => (
            <li key={i}>
              <span className="notes-text">{l}</span>
            </li>
          ))}
        </ol>
      )}
      <div className="notes-foot">
        <span className="notes-keys" aria-hidden="true">
          <kbd>↩</kbd> {keepOpen ? t("save") : t("save and close")}
          <kbd>⇧↩</kbd> {t("new line")}
          <kbd>esc</kbd>
        </span>
        {notes.prospect && <span className="notes-count">{notes.prospect}</span>}
        <button className={`hud-icon notes-pin${keepOpen ? " on" : ""}`} onClick={togglePin} title={pinLabel} aria-label={t("Keep the notes open")} aria-pressed={keepOpen} disabled={!prefs}>
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M9 4h6l-1 6 4 4H6l4-4z" />
            <path d="M12 14v6" />
          </svg>
        </button>
      </div>
    </div>
  );
}

/**
 * A prospect's notes on its page: one text, a line per note taken during its calls, editable.
 * Saved shortly after typing stops and when the box is left; a note added from the notes
 * window during a call shows here at once.
 */
export function ProspectNotes({ projectId }: { projectId: string }) {
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const saved = useRef("");
  const timer = useRef(0);
  const box = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    let alive = true;
    setText(null);
    api
      .prospectNotes(projectId)
      .then((n) => {
        if (!alive) return;
        saved.current = n;
        setText(n);
      })
      .catch(() => alive && setText(""));
    return () => {
      alive = false;
    };
  }, [projectId]);

  useEffect(
    () =>
      subscribe([
        events.onProspectNotes((e) => {
          if (e.project_id !== projectId) return;
          saved.current = e.text;
          setText(e.text);
        }),
      ]),
    [projectId],
  );

  const save = async (now: string) => {
    window.clearTimeout(timer.current);
    if (now === saved.current) return;
    setError(null);
    try {
      await api.saveProspectNotes(projectId, now);
      saved.current = now;
    } catch (e) {
      setError(t("Not saved: {error}", { error: String(e) }));
    }
  };

  // The box grows with the notes.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(Math.max(el.scrollHeight, 64), 420)}px`;
  }, [text]);

  if (text === null) return null;
  return (
    <section className="group prospect-notes" aria-label={t("Notes")}>
      <h2 className="group-title">{t("Notes")}</h2>
      <textarea
        ref={box}
        className="field prospect-notes-field"
        value={text}
        placeholder={t("During a call: ⌃⇧N, type, ↩")}
        aria-label={t("Notes")}
        spellCheck
        onChange={(e) => {
          const v = e.target.value;
          setText(v);
          window.clearTimeout(timer.current);
          timer.current = window.setTimeout(() => void save(v), 600);
        }}
        onBlur={(e) => void save(e.target.value)}
      />
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
