import { useEffect, useState } from "react";
import { api, GlossaryTerm, GlossaryView } from "./api";
import { IconPencil, IconTrash } from "./icons";
import { t } from "./i18n";
import { RowsLoading } from "./ui";

const split = (s: string) =>
  s
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);

/**
 * The company's words: fixed in every transcript line and given to the copilot.
 * The organisation's terms (set by its admins) come first and can't be changed here;
 * then the user's own, which they add, edit and remove; then the terms Apartee found
 * by itself, each of which can be switched off on this Mac.
 */
export function GlossarySection() {
  const [view, setView] = useState<GlossaryView | null>(null);
  const [term, setTerm] = useState("");
  const [heard, setHeard] = useState("");
  /** The term being edited (its text when editing started), with the fields' values. */
  const [editing, setEditing] = useState<{ was: string; text: string; heard: string } | null>(null);
  const [showFound, setShowFound] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The glossary didn't load: said, with a retry, instead of no section at all. */
  const [loadFailed, setLoadFailed] = useState(false);

  const load = () => {
    setLoadFailed(false);
    return api
      .getGlossary()
      .then(setView)
      .catch(() => setLoadFailed(true));
  };
  useEffect(() => {
    load();
  }, []);

  const attempt = async (work: () => Promise<unknown>) => {
    try {
      await work();
      setError(null);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  };
  /** Saving the user's terms can hide or bring back found terms: the whole view is read again. */
  const save = (next: GlossaryTerm[]) => attempt(async () => (await api.saveGlossary(next), setView(await api.getGlossary())));
  const setFound = (text: string, on: boolean) => attempt(async () => setView(await api.setFoundTerm(text, on)));

  if (!view)
    return (
      <section className="group">
        <div className="group-head">
          <h2 className="group-title">{t("Glossary")}</h2>
        </div>
        <div className="group-body">
          {loadFailed ? (
            <div className="row">
              <div className="row-text">
                <div className="row-desc error-text" role="alert">
                  {t("The glossary couldn't be loaded.")}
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
  const { terms, found } = view;
  const used = found.filter((f) => !f.off).length;
  return (
    <section className="group">
      <div className="group-head">
        <h2 className="group-title">{t("Glossary")}</h2>
        <span className="hint-text">{t("Spelled your way in every transcript")}</span>
      </div>
      <div className="group-body">
        {terms.map((g) =>
          editing?.was === g.text ? (
            <form
              key={g.text}
              className="glossary-add glossary-edit"
              onSubmit={async (e) => {
                e.preventDefault();
                const text = editing.text.trim();
                if (!text) return;
                if (await save(terms.map((x) => (x.text === g.text ? { text, heard_as: split(editing.heard) } : x)))) setEditing(null);
              }}
            >
              <input className="field" autoFocus aria-label={t("Term")} value={editing.text} onChange={(e) => setEditing({ ...editing, text: e.target.value })} />
              <input
                className="field"
                placeholder={t("Heard as (optional), e.g. sneak, snack")}
                aria-label={t("Heard as")}
                value={editing.heard}
                onChange={(e) => setEditing({ ...editing, heard: e.target.value })}
              />
              <button className="btn primary" type="submit" disabled={!editing.text.trim()}>
                {t("Save")}
              </button>
              <button className="btn quiet" type="button" onClick={() => setEditing(null)}>
                {t("Cancel")}
              </button>
            </form>
          ) : (
            <div key={g.text} className="row glossary-row">
              <div className="row-text">
                <div className="row-label">{g.text}</div>
                {g.heard_as.length > 0 && <div className="row-desc">{t("Heard as: {list}", { list: g.heard_as.join(", ") })}</div>}
              </div>
              <button
                className="btn icon quiet"
                aria-label={t("Edit {name}", { name: g.text })}
                title={t("Edit")}
                onClick={() => setEditing({ was: g.text, text: g.text, heard: g.heard_as.join(", ") })}
              >
                <IconPencil />
              </button>
              <button className="btn icon quiet" aria-label={t("Remove {name}", { name: g.text })} title={t("Remove")} onClick={() => save(terms.filter((x) => x.text !== g.text))}>
                <IconTrash />
              </button>
            </div>
          ),
        )}
        <form
          className="glossary-add"
          onSubmit={async (e) => {
            e.preventDefault();
            if (!term.trim()) return;
            if (await save([...terms, { text: term.trim(), heard_as: split(heard) }])) {
              setTerm("");
              setHeard("");
            }
          }}
        >
          <input className="field" placeholder={t("Term, e.g. SBOM or SSO")} aria-label={t("Term")} value={term} onChange={(e) => setTerm(e.target.value)} />
          <input
            className="field"
            placeholder={t("Heard as (optional), e.g. sneak, snack")}
            aria-label={t("Heard as")}
            value={heard}
            onChange={(e) => setHeard(e.target.value)}
          />
          <button className="btn primary" type="submit" disabled={!term.trim()}>
            {t("Add")}
          </button>
        </form>
        {found.length > 0 && (
          <div className="row-extra">
            <button className="link-btn" aria-expanded={showFound} onClick={() => setShowFound(!showFound)}>
              {showFound ? t("Hide the terms found automatically") : t("{n} more terms found automatically", { n: used })}
            </button>
            {showFound && (
              <div className="glossary-found" role="group" aria-label={t("Terms found automatically")}>
                {found.map((f) => (
                  <button
                    key={f.text}
                    className={f.off ? "chip off" : "chip on"}
                    aria-pressed={!f.off}
                    title={f.off ? t("Correct {name} again", { name: f.text }) : t("Stop correcting {name}", { name: f.text })}
                    onClick={() => setFound(f.text, f.off)}
                  >
                    {f.text}
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
        {error && <p className="error-text">{error}</p>}
      </div>
    </section>
  );
}
