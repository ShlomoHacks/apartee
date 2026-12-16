// First-run pieces (build plan, list 7): the "What happens on your calls?"
// question (7.4), the company website step (7.5), "Book your setup call"
// (7.6) and open at login, asked once (7.7).
import { useDialog } from "./ui";
import { useState } from "react";
import { api, prefs } from "./api";
import type { TemplateId } from "./checklistTemplates";
import { IconPlus, IconX } from "./icons";
import { t } from "./i18n";

export type Pain = "technical" | "se_absent" | "security" | "competitors" | "unknown" | "promises";
export const PAINS: Pain[] = ["technical", "se_absent", "security", "competitors", "unknown", "promises"];

export function painLabel(p: Pain): string {
  return {
    technical: t("I get stumped by technical or product questions"),
    se_absent: t("Our sales engineers can't join every call"),
    security: t("Security and compliance questions slow our deals down"),
    competitors: t("Prospects compare us with competitors on the call"),
    unknown: t("When nobody knows the answer, the question gets lost"),
    promises: t("We lose track of what we promised"),
  }[p];
}

/** The part of Apartee that deals with it, named as soon as it's picked. */
export function painAnswer(p: Pain): string {
  return {
    technical: t("Live answers, with the source"),
    se_absent: t("Your SEs' saved answers"),
    security: t("Security answers, word for word"),
    competitors: t("Battlecards"),
    unknown: t("Questions"),
    promises: t("Follow-ups"),
  }[p];
}

/** The answers to "Which of these sound familiar?", in the order picked. */
export function chosenPains(): Pain[] {
  const raw = prefs.get("setup.pains") ?? prefs.get("setup.pain") ?? "";
  return raw.split(",").filter((p): p is Pain => (PAINS as string[]).includes(p));
}

/** The checklist template to suggest first: the sales method, else the kind of call. */
export function suggestedTemplate(): TemplateId | null {
  const m = prefs.get("setup.method");
  if (m === "meddicc" || m === "bant" || m === "spiced") return m;
  const c = prefs.get("setup.calls");
  if (c === "discovery") return "discovery";
  if (c === "demo" || c === "technical" || c === "mix") return "demo";
  return chosenPains().includes("promises") ? "discovery" : chosenPains().length ? "demo" : null;
}

/** The company website step (7.5): read the site, draft the profile, edit, save. */
export function CompanyWebsiteForm({ onSaved, autoFocus }: { onSaved: () => void; autoFocus?: boolean }) {
  const [url, setUrl] = useState(prefs.get("setup.website") ?? "");
  const [draft, setDraft] = useState<Profile | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<"saved" | null>(null);
  const write = async () => {
    setBusy(true);
    setError(null);
    prefs.set("setup.website", url.trim());
    try {
      setDraft(parseProfile(await api.companyProfileDraft(url)));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const save = async () => {
    if (!draft) return;
    setBusy(true);
    setError(null);
    try {
      setSaved(await api.saveCompanyProfile(profileMarkdown(draft)));
      prefs.set("setup.company", "1");
      onSaved();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="company-form">
      {saved ? (
        <p className="ok-text">
          {t("Saved in your knowledge.")}
        </p>
      ) : !draft ? (
        <form
          className="inline"
          onSubmit={(e) => {
            e.preventDefault();
            write();
          }}
        >
          <input className="field" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="acme.com" aria-label={t("Your company's website")} autoFocus={autoFocus} />
          <button className="btn primary" disabled={busy || url.trim().length < 4}>
            {busy ? t("Reading the website…") : t("Draft the profile")}
          </button>
        </form>
      ) : (
        <>
          <ProfileEditor profile={draft} onChange={setDraft} />
          <div className="inline company-actions">
            <button className="btn primary" onClick={save} disabled={busy || !draft.name.trim()}>
              {busy ? t("Saving…") : t("Save the profile")}
            </button>
            <button className="btn quiet" onClick={() => setDraft(null)}>
              {t("Start again")}
            </button>
          </div>
        </>
      )}
      {error && <p className="error-text">{error}</p>}
    </div>
  );
}

export function CompanyWebsiteDialog({ onClose, onSaved }: { onClose: () => void; onSaved: () => void }) {
  // Esc closes it, Tab stays inside (audit F.10).
  const dialog = useDialog(onClose);
  return (
    <div className="overlay" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={dialog} className="dialog company-dialog" role="dialog" aria-modal="true" aria-labelledby="company-title">
        <div className="prep-head">
          <h2 id="company-title">{t("Your company's website")}</h2>
          <button className="btn quiet icon-sm" onClick={onClose} aria-label={t("Close")}>
            <IconX width={16} height={16} />
          </button>
        </div>
        <CompanyWebsiteForm onSaved={onSaved} autoFocus />
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- the drafted profile, edited as sections

/** The company profile: a name, then headed lists ("What we sell", "Who we sell to"…). */
export type Profile = { name: string; sections: { heading: string; items: string[] }[] };

/** "Not on the website", in English (the AI's) or in the interface's language (what's saved). */
const isEmptyLine = (s: string) => /^not on the website\.?$/i.test(s) || s.toLowerCase() === t("Not on the website").toLowerCase();

/** The AI's Markdown into sections; "Not on the website" lines become empty lists. */
export function parseProfile(md: string): Profile {
  const p: Profile = { name: "", sections: [] };
  for (const raw of md.split("\n")) {
    const line = raw.trim();
    if (!line) continue;
    if (line.startsWith("## ")) p.sections.push({ heading: line.slice(3).trim(), items: [] });
    else if (line.startsWith("# ")) p.name = line.slice(2).trim();
    else {
      const item = line.replace(/^[-*•]\s*/, "").trim();
      if (!item || isEmptyLine(item)) continue;
      if (!p.sections.length) p.sections.push({ heading: t("About us"), items: [] });
      p.sections[p.sections.length - 1].items.push(item);
    }
  }
  return p;
}

/** Back to Markdown for the knowledge file: the copilot reads headings. */
export function profileMarkdown(p: Profile): string {
  const out = [`# ${p.name.trim() || t("Our company")}`];
  for (const s of p.sections) {
    const items = s.items.map((i) => i.trim()).filter(Boolean);
    // In the interface's language, like the headings (audit F.9).
    out.push("", `## ${s.heading}`, ...(items.length ? items.map((i) => `- ${i}`) : [`- ${t("Not on the website")}`]));
  }
  return out.join("\n") + "\n";
}

/** A textarea that grows with its text (one line to start). */
function Grow({ value, onChange, label, placeholder, onEnter }: { value: string; onChange: (v: string) => void; label: string; placeholder?: string; onEnter?: () => void }) {
  return (
    <textarea
      className="profile-line"
      rows={1}
      value={value}
      placeholder={placeholder}
      aria-label={label}
      ref={(el) => {
        if (el) {
          el.style.height = "auto";
          el.style.height = `${el.scrollHeight}px`;
        }
      }}
      onChange={(e) => onChange(e.target.value.replace(/\n/g, " "))}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          onEnter?.();
        }
      }}
    />
  );
}

function ProfileEditor({ profile, onChange }: { profile: Profile; onChange: (p: Profile) => void }) {
  const setItems = (si: number, items: string[]) => onChange({ ...profile, sections: profile.sections.map((s, i) => (i === si ? { ...s, items } : s)) });
  return (
    <div className="profile-editor">
      <label className="profile-name">
        <span className="hint-text">{t("Company")}</span>
        <input className="field" value={profile.name} onChange={(e) => onChange({ ...profile, name: e.target.value })} aria-label={t("Company")} />
      </label>
      {profile.sections.map((s, si) => (
        <section key={si} className="profile-section" aria-label={s.heading}>
          <h3 className="profile-heading">{s.heading}</h3>
          {s.items.length === 0 && <p className="hint-text">{t("Not on the website")}</p>}
          <ul>
            {s.items.map((item, ii) => (
              <li key={ii}>
                <Grow
                  value={item}
                  label={s.heading}
                  onChange={(v) => setItems(si, s.items.map((x, k) => (k === ii ? v : x)))}
                  onEnter={() => setItems(si, [...s.items.slice(0, ii + 1), "", ...s.items.slice(ii + 1)])}
                />
                <button className="btn quiet icon-sm" onClick={() => setItems(si, s.items.filter((_, k) => k !== ii))} aria-label={t("Remove")} title={t("Remove")}>
                  <IconX width={14} height={14} />
                </button>
              </li>
            ))}
          </ul>
          <button className="link-btn profile-add" onClick={() => setItems(si, [...s.items, ""])}>
            <IconPlus width={13} height={13} /> {t("Add a line")}
          </button>
        </section>
      ))}
    </div>
  );
}
