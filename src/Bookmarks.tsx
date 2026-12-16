import { useEffect, useState } from "react";
import { api } from "./api";
import type { Bookmark, RecordingDetail } from "./api";
import { bookmarkContext } from "./exporting";
import { formatClock } from "./format";
import { IconTrash } from "./icons";
import { t } from "./i18n";
import { Confirm } from "./ui";

/** Moments marked during the call: jump to them, add a note, remove. */
export function BookmarksPanel({
  detail,
  projectId,
  recordingId,
  onJump,
  onChange,
}: {
  detail: RecordingDetail;
  projectId: string;
  recordingId: string;
  onJump: (ms: number) => void;
  onChange: (b: Bookmark[]) => void;
}) {
  if (detail.bookmarks.length === 0) return null;
  return (
    <section className="panel bookmarks" aria-label={t("Bookmarks")}>
      <h2 className="group-title">{t("Bookmarks")}</h2>
      {detail.bookmarks.map((b) => (
        <BookmarkRow
          key={b.id}
          b={b}
          context={bookmarkContext(detail, b)}
          onJump={() => onJump(b.at_ms)}
          onSave={async (note) => onChange(await api.editBookmark(projectId, recordingId, b.id, note))}
        />
      ))}
    </section>
  );
}

function BookmarkRow({ b, context, onJump, onSave }: { b: Bookmark; context: string; onJump: () => void; onSave: (note: string | null) => Promise<void> }) {
  const [note, setNote] = useState(b.note);
  useEffect(() => setNote(b.note), [b.note]);
  // A bookmark with a note is asked about before it goes: the note can't be brought back.
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async (next: string | null) => {
    setError(null);
    try {
      await onSave(next);
    } catch (e) {
      setError(next === null ? t("Not removed: {error}", { error: String(e) }) : t("Not saved: {error}", { error: String(e) }));
    }
  };
  const removeLabel = t("Remove bookmark");
  return (
    <div className="bookmark-row">
      <button className="link-btn bookmark-time" onClick={onJump}>
        {formatClock(b.at_ms)}
      </button>
      <div className="bookmark-body">
        <input
          className="field"
          placeholder={t("Note")}
          aria-label={t("Note for the bookmark at {time}", { time: formatClock(b.at_ms) })}
          value={note}
          onChange={(e) => setNote(e.target.value)}
          onBlur={() => note.trim() !== b.note && save(note.trim())}
          onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
        />
        {context && <p className="hint-text bookmark-context">“{context}”</p>}
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
      </div>
      <button className="btn icon quiet" aria-label={removeLabel} title={removeLabel} onClick={() => (b.note.trim() || note.trim() ? setAsking(true) : save(null))}>
        <IconTrash width={14} height={14} />
      </button>
      {asking && (
        <Confirm
          title={t("Remove this bookmark?")}
          body={t("Its note is removed too.")}
          confirmLabel={t("Remove")}
          onCancel={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            save(null);
          }}
        />
      )}
    </div>
  );
}
