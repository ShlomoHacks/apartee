import { useState } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api } from "./api";
import type { Bookmark, CallBrief, Recap, RecordingDetail } from "./api";
import { canonicalVoice } from "./api";
import { formatClock, formatDate, formatDateTime, formatDuration } from "./format";
import { languageName, t } from "./i18n";
import { speakerLabel } from "./Transcript";

// ---------------------------------------------------------------- documents

function section(title: string, items: string[]) {
  const list = items.map((i) => i.trim()).filter((i) => i && i !== "-");
  return list.length ? `## ${title}\n${list.map((i) => `- ${i}`).join("\n")}\n` : "";
}

function join(parts: string[]) {
  return parts.filter(Boolean).join("\n").trim() + "\n";
}

/** What was said just before a bookmark (the line being spoken when it was pressed). */
export function bookmarkContext(d: RecordingDetail, b: Bookmark): string {
  const final = d.lines.filter((l) => !l.partial);
  const before = final.filter((l) => l.start_ms <= b.at_ms);
  const line = before[before.length - 1] ?? final[0];
  return line ? line.text : "";
}

function bookmarkLines(d: RecordingDetail) {
  return d.bookmarks.map((b) => `${formatClock(b.at_ms)} · ${b.note.trim() ? `${b.note.trim()} — ` : ""}${bookmarkContext(d, b)}`);
}

export function recapMarkdown(projectName: string, d: RecordingDetail, r: Recap) {
  return join([
    `# ${d.meta.title}`,
    `${projectName} · ${formatDateTime(d.meta.started_at)}\n`,
    `## ${t("Summary")}\n${r.summary.trim()}\n`,
    section(t("Next steps"), r.next_steps),
    section(t("You still owe them"), r.follow_ups),
    section(t("Needs"), r.needs),
    section(t("Pains"), r.pains ?? []),
    section(t("Risks"), r.risks),
    section(t("Stakeholders"), r.stakeholders ?? []),
    section(t("Current tools"), r.tools ?? []),
    section(t("Competitors"), r.competitors ?? []),
    section(t("Decision and timeline"), r.timeline ?? []),
    section(t("Bookmarks"), bookmarkLines(d)),
  ]);
}

export function emailText(r: Recap, body: string) {
  return `${r.email_subject}\n\n${body.trim()}\n`;
}

/** Compact plain text for a CRM activity note (no Markdown). */
export function crmText(projectName: string, d: RecordingDetail, r: Recap) {
  const block = (title: string, items: string[]) => {
    const list = items.map((i) => i.trim()).filter((i) => i && i !== "-");
    return list.length ? `${title}:\n${list.map((i) => `• ${i}`).join("\n")}` : "";
  };
  return [
    `${projectName} · ${d.meta.title} · ${formatDate(d.meta.started_at)}`,
    r.summary.trim(),
    block(t("Stakeholders"), r.stakeholders ?? []),
    block(t("Needs"), r.needs),
    block(t("Next steps"), r.next_steps),
    block(t("You still owe them"), r.follow_ups),
    block(t("Risks"), r.risks),
    block(t("Competitors"), r.competitors ?? []),
    block(t("Decision and timeline"), r.timeline ?? []),
  ]
    .filter(Boolean)
    .join("\n\n");
}

export function transcriptMarkdown(projectName: string, d: RecordingDetail) {
  const marks = new Set(d.bookmarks.map((b) => markedLineId(d, b)));
  const lines = d.lines
    .filter((l) => !l.partial)
    .map((l) => `**${formatClock(l.start_ms)} ${speakerLabel(l.speaker, d.meta.mode, l.voice, d.speakers)}${marks.has(l.id) ? " 🔖" : ""}:** ${l.text}`);
  return join([`# ${d.meta.title}`, `${projectName} · ${formatDateTime(d.meta.started_at)}\n`, lines.join("\n\n")]);
}

/** The transcript line a bookmark points at. */
export function markedLineId(d: RecordingDetail, b: Bookmark): number | null {
  const before = d.lines.filter((l) => !l.partial && l.start_ms <= b.at_ms);
  return before[before.length - 1]?.id ?? null;
}

export function briefMarkdown(b: CallBrief) {
  return join([
    `# ${t("Prepare the next call with {name}", { name: b.project_name })}`,
    b.last_call ? `${t("Last call: {title}, {date}", { title: b.last_call.title, date: formatDate(b.last_call.at) })}\n` : "",
    b.overview.trim() ? `${b.overview.trim()}\n` : "",
    section(t("You still owe them"), b.owed.map((f) => f.text)),
    section(t("Agreed next steps"), b.next_steps.map((f) => f.text)),
    section(t("Questions still unanswered"), b.open_questions),
    section(t("Checklist items not covered last time"), b.checklist_left),
    section(t("Stakeholders"), b.stakeholders),
    section(t("Pains"), b.pains),
    section(t("Needs"), b.needs),
    section(t("Decision and timeline"), b.decision),
    section(t("Risks"), b.risks),
    section(t("Competitors"), b.competitors),
    ...b.battlecards.map((c) => `## ${c.title}\n${c.body.trim()}\n`),
  ]);
}

// ---------------------------------------------------------------- PDF (print)

function esc(s: string) {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function inline(s: string) {
  return esc(s).replace(/\*\*(.+?)\*\*/g, "<b>$1</b>");
}

/** The small Markdown the app writes, as HTML. */
export function mdToHtml(md: string) {
  const out: string[] = [];
  let list = false;
  let para: string[] = [];
  const flush = () => {
    if (para.length) out.push(`<p>${para.map(inline).join("<br>")}</p>`);
    para = [];
  };
  for (const raw of md.split("\n")) {
    const l = raw.trimEnd();
    const bullet = /^\s*[-*] (.*)$/.exec(l);
    if (!bullet && list) {
      out.push("</ul>");
      list = false;
    }
    if (bullet) {
      flush();
      if (!list) out.push("<ul>");
      list = true;
      out.push(`<li>${inline(bullet[1])}</li>`);
    } else if (/^#{1,3} /.test(l)) {
      flush();
      const level = l.indexOf(" ");
      out.push(`<h${level}>${inline(l.slice(level + 1))}</h${level}>`);
    } else if (!l.trim()) flush();
    else para.push(l);
  }
  flush();
  if (list) out.push("</ul>");
  return out.join("\n");
}

/** The top of every printed page one: whose document this is, and what kind. */
function docHead(kind: string) {
  return `<header class="doc-head"><img src="/brand/apartee-horizontal-colour.svg" alt="Apartee" /><span>${esc(kind)}</span></header>`;
}

function docFoot(note: string) {
  return `<footer class="doc-foot">${esc(note)} · ${esc(t("Exported {date}", { date: formatDate(Date.now()) }))}</footer>`;
}

/** A recap or a call prep as a printed document: the app's Markdown inside the shared head and foot. */
export function documentHtml(kind: string, md: string) {
  // A step's owner and date arrive as "(owner: you, date: Nov 18)": on paper they are a quiet tag at the end of the line.
  const body = mdToHtml(md).replace(/\s*\(owner: ([^,)]+)(?:, date: ([^)]+))?\)/g, (_, who: string, when?: string) => {
    const owner = who.trim().replace(/^./, (c) => c.toUpperCase());
    return ` <span class="doc-tag">${owner}${when ? ` · ${when.trim()}` : ""}</span>`;
  });
  return `<article class="doc">${docHead(kind)}${body}${docFoot(t("Written by Apartee from your call"))}</article>`;
}

/** Ink for each voice on paper: the same six colours as the transcript on screen (.v1 to .v6 in App.css). */
const VOICE_INK = ["#2b2bd9", "#c2410c", "#0f766e", "#9333ea", "#b45309", "#be185d"];
const ME_INK = "#14142b";

/**
 * The transcript as a printed document. Not the Markdown: a transcript is read by turn, so
 * consecutive lines of one speaker are one turn, with its start time in the margin, the
 * speaker in their colour, and bookmarked lines set apart with their note.
 */
export function transcriptHtml(projectName: string, d: RecordingDetail) {
  const lines = d.lines.filter((l) => !l.partial);
  const label = (l: (typeof lines)[number]) => speakerLabel(l.speaker, d.meta.mode, l.voice, d.speakers);
  const ink = (l: (typeof lines)[number]) => (l.speaker === "me" ? ME_INK : VOICE_INK[((l.voice ? canonicalVoice(l.voice, d.speakers) : 1) - 1) % VOICE_INK.length]);
  const notes = new Map<number, string>();
  for (const b of d.bookmarks) {
    const id = markedLineId(d, b);
    if (id !== null) notes.set(id, b.note.trim());
  }

  // Who spoke, in order of first appearance, each with the colour used below.
  const people: { name: string; ink: string }[] = [];
  for (const l of lines) if (!people.some((p) => p.name === label(l))) people.push({ name: label(l), ink: ink(l) });

  const turns: string[] = [];
  let open: { who: string; at: number; ink: string; body: string[] } | null = null;
  const close = () => {
    if (open) turns.push(`<section class="turn"><div class="turn-time">${formatClock(open.at)}</div><div class="turn-body"><div class="turn-who" style="color:${open.ink}">${esc(open.who)}</div>${open.body.join("")}</div></section>`);
    open = null;
  };
  for (const l of lines) {
    const who = label(l);
    if (!open || open.who !== who) {
      close();
      open = { who, at: l.start_ms, ink: ink(l), body: [] };
    }
    if (notes.has(l.id)) {
      const note = notes.get(l.id);
      open.body.push(`<p class="marked"><span class="mark">${esc(t("Bookmark"))} · ${formatClock(l.start_ms)}${note ? ` · ${esc(note)}` : ""}</span>${esc(l.text)}</p>`);
    } else open.body.push(`<p>${esc(l.text)}</p>`);
  }
  close();

  const meta = [projectName, formatDateTime(d.meta.started_at), d.meta.ended_at ? formatDuration(d.meta.ended_at - d.meta.started_at) : "", languageName(d.meta.language)].filter(Boolean);
  return [
    `<article class="doc transcript">`,
    docHead(t("Transcript")),
    `<h1>${esc(d.meta.title)}</h1>`,
    `<p class="doc-meta">${meta.map(esc).join(" · ")}</p>`,
    `<ul class="doc-people">${people.map((p) => `<li><i style="background:${p.ink}"></i>${esc(p.name)}</li>`).join("")}</ul>`,
    `<div class="turns">${turns.join("")}</div>`,
    docFoot(t("Transcribed on this Mac by Apartee. No audio was saved.")),
    `</article>`,
  ].join("");
}

/** Print only this document (the print dialog offers "Save as PDF"). */
async function printDocument(html: string) {
  let root = document.getElementById("print-root");
  if (!root) {
    root = document.createElement("div");
    root.id = "print-root";
    document.body.appendChild(root);
  }
  root.innerHTML = html;
  try {
    await api.printPage();
  } catch {
    window.print();
  }
}

// ---------------------------------------------------------------- UI

/** Export buttons: Markdown, Word, PDF (and optional copy for a CRM). */
export function ExportMenu({
  fileName,
  markdown,
  crm,
  kind,
  html,
}: {
  fileName: string;
  markdown: () => string;
  crm?: () => string;
  /** What the document is, printed at the top of the PDF ("Recap", "Call prep"). */
  kind: string;
  /** The PDF's own layout, when the Markdown isn't how it should read on paper (the transcript). */
  html?: () => string;
}) {
  const [msg, setMsg] = useState<{ ok: boolean; text: string; path?: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const save = async (format: "md" | "docx") => {
    setBusy(true);
    setMsg(null);
    try {
      const path = await api.exportDocument(fileName, markdown(), format);
      setMsg({ ok: true, text: t("Saved to Downloads"), path });
    } catch (e) {
      setMsg({ ok: false, text: String(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="export-menu">
      <span className="hint-text">{t("Export")}</span>
      {/* In t() like every label (audit F.11): a language may name the formats its own way. */}
      <button className="btn small-btn" disabled={busy} onClick={() => save("md")}>
        {t("Text (.md)")}
      </button>
      <button className="btn small-btn" disabled={busy} onClick={() => save("docx")}>
        {t("Word")}
      </button>
      <button className="btn small-btn" disabled={busy} onClick={() => printDocument(html ? html() : documentHtml(kind, markdown()))}>
        {t("PDF")}
      </button>
      {crm && (
        <button
          className="btn small-btn"
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(crm());
              setMsg({ ok: true, text: t("Copied. Paste it as a note in your CRM.") });
            } catch {
              setMsg({ ok: false, text: t("The clipboard is unavailable.") });
            }
          }}
        >
          {t("Copy for CRM")}
        </button>
      )}
      {msg && (
        <span className={msg.ok ? "ok-text" : "error-text"}>
          {msg.text}
          {msg.path && (
            <>
              {" · "}
              <button className="link-btn" onClick={() => revealItemInDir(msg.path!).catch(() => {})}>
                {t("Show in Finder")}
              </button>
            </>
          )}
        </span>
      )}
    </div>
  );
}
