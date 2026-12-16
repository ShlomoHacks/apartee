import { ReactNode, useEffect, useRef, useState } from "react";
import { t } from "./i18n";
import { IconMore } from "./icons";

/** A titled group of rows on a white panel (Handy-style settings group). */
/** Short facts separated by " · ". Each fact stays whole: lines wrap between facts, never inside one. */
export function Meta({ parts }: { parts: (ReactNode | false | null | undefined)[] }) {
  const items = parts.filter((p) => p !== false && p !== null && p !== undefined && p !== "");
  return (
    <>
      {items.map((p, i) => (
        <span key={i}>
          {i > 0 && " · "}
          <span className="meta-part">{p}</span>
        </span>
      ))}
    </>
  );
}

export function Group({
  title,
  action,
  footer,
  children,
}: {
  title?: string;
  action?: ReactNode;
  /** A short note under the rows: an explanation, not a setting. */
  footer?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="group">
      {(title || action) && (
        <div className="group-head">
          {title && <h2 className="group-title">{title}</h2>}
          {action}
        </div>
      )}
      <div className="group-body">{children}</div>
      {footer && <div className="group-foot">{footer}</div>}
    </section>
  );
}

/** One row: label and description on the left, control on the right. */
export function Row({
  label,
  description,
  children,
  stack,
}: {
  label: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
  /** Put the control under the text (for wide controls). */
  stack?: boolean;
}) {
  return (
    <div className={`row${stack ? " stack" : ""}`}>
      <div className="row-text">
        <div className="row-label">{label}</div>
        {description && <div className="row-desc">{description}</div>}
      </div>
      {children && <div className="row-control">{children}</div>}
    </div>
  );
}

/**
 * An on/off switch, for a setting that's simply on or off (macOS uses a switch there, and keeps
 * segmented controls for choosing between named options). Same props as Segmented, with the
 * two options in the order [on, off].
 */
export function Switch<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
}: {
  value: T;
  options: { value: T; label: ReactNode }[];
  onChange: (v: T) => void;
  label: string;
  disabled?: boolean;
}) {
  const [on, off] = options;
  const checked = value === on.value;
  return (
    <button
      type="button"
      role="switch"
      className="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(checked ? off.value : on.value)}
    >
      <span className="switch-knob" />
    </button>
  );
}

/** Rows still loading: a quiet placeholder, so a group never shows as an empty title. */
export function RowsLoading() {
  return (
    <div className="row rows-loading" aria-busy="true" aria-label={t("Loading…")}>
      <div className="row-text">
        <div className="skeleton" style={{ width: "38%" }} />
        <div className="skeleton" style={{ width: "72%", marginTop: 8 }} />
      </div>
    </div>
  );
}

/** Rows that couldn't load: say so, with a way to try again (instead of an empty group). */
export function RowsError({ onRetry }: { onRetry: () => void }) {
  return (
    <div className="row">
      <div className="row-text">
        <div className="row-desc error-text">{t("These settings couldn't be loaded.")}</div>
      </div>
      <div className="row-control">
        <button className="btn" onClick={onRetry}>
          {t("Try again")}
        </button>
      </div>
    </div>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
}: {
  value: T;
  options: { value: T; label: ReactNode }[];
  onChange: (v: T) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    // A radio group behaves like one (audit F.8): Tab reaches the chosen option, the arrow
    // keys choose the next or previous.
    <div
      className="segmented"
      role="radiogroup"
      aria-label={label}
      onKeyDown={(e) => {
        const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
        if (!step || disabled) return;
        e.preventDefault();
        const i = options.findIndex((o) => o.value === value);
        const next = options[(i + step + options.length) % options.length];
        onChange(next.value);
        const buttons = e.currentTarget.querySelectorAll<HTMLButtonElement>("button");
        buttons[options.indexOf(next)]?.focus();
      }}
    >
      {options.map((o, i) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          tabIndex={value === o.value || (!options.some((x) => x.value === value) && i === 0) ? 0 : -1}
          className={value === o.value ? "on" : ""}
          disabled={disabled}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** Click-to-edit text (project and recording names). */
export function EditableText({
  value,
  onSave,
  className,
  label,
}: {
  value: string;
  onSave: (v: string) => Promise<unknown> | void;
  className?: string;
  label: string;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(value);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => setDraft(value), [value]);
  useEffect(() => {
    if (editing) input.current?.select();
  }, [editing]);

  /** Renaming failed: said under the name, instead of the old name coming back in silence. */
  const [error, setError] = useState<string | null>(null);
  const commit = async () => {
    setEditing(false);
    const v = draft.trim();
    if (!v || v === value) return setDraft(value);
    setError(null);
    try {
      await onSave(v);
    } catch (e) {
      setDraft(value);
      setError(t("Not renamed: {error}", { error: String(e) }));
    }
  };

  if (editing) {
    return (
      <input
        ref={input}
        className={`editable-input ${className ?? ""}`}
        value={draft}
        aria-label={label}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit();
          if (e.key === "Escape") {
            setDraft(value);
            setEditing(false);
          }
        }}
      />
    );
  }
  return (
    <>
      <button type="button" className={`editable ${className ?? ""}`} onClick={() => setEditing(true)} title={t("Rename ({label})", { label })}>
        {value}
      </button>
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

/**
 * A remove button that asks first and says when removing failed (audit F.7): files, docs
 * sites, learned answers.
 */
export function RemoveButton({
  name,
  title,
  body,
  onRemove,
  icon,
  disabled,
}: {
  name: string;
  title: string;
  body: ReactNode;
  onRemove: () => Promise<void>;
  /** The trash icon; without it, a "Remove" text button. */
  icon?: ReactNode;
  disabled?: boolean;
}) {
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <>
      <button
        className={icon ? "btn icon quiet" : "btn quiet"}
        aria-label={t("Remove {name}", { name })}
        title={t("Remove")}
        disabled={disabled}
        onClick={() => {
          setError(null);
          setAsking(true);
        }}
      >
        {icon ?? t("Remove")}
      </button>
      {error && (
        <span className="error-text" role="alert">
          {t("Not removed: {error}", { error })}
        </span>
      )}
      {asking && (
        <Confirm
          title={title}
          body={body}
          confirmLabel={t("Remove")}
          onCancel={() => setAsking(false)}
          onConfirm={async () => {
            setAsking(false);
            try {
              await onRemove();
            } catch (e) {
              setError(String(e));
            }
          }}
        />
      )}
    </>
  );
}

/**
 * What every dialog does (audit F.10): focus moves into it, Tab stays inside, Esc closes it
 * (when `onClose` is given), and focus goes back where it was when it closes. Put the ref on
 * the dialog element.
 */
export function useDialog<T extends HTMLElement = HTMLDivElement>(onClose?: () => void) {
  const ref = useRef<T>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const focusable = () =>
      Array.from(
        ref.current?.querySelectorAll<HTMLElement>('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])') ?? [],
      ).filter((el) => el.offsetParent !== null);
    // Unless something inside already took it (autoFocus).
    if (!ref.current?.contains(document.activeElement)) focusable()[0]?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && close.current) {
        e.preventDefault();
        close.current();
        return;
      }
      if (e.key !== "Tab") return;
      const items = focusable();
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (e.shiftKey && (document.activeElement === first || !ref.current?.contains(document.activeElement))) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (document.activeElement === last || !ref.current?.contains(document.activeElement))) {
        e.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      before?.focus?.();
    };
  }, []);
  return ref;
}

/** A dialog over the page, with `useDialog`'s focus and Esc; a click outside closes it too. */
export function DialogFrame({ onClose, className, label, children }: { onClose: () => void; className?: string; label: string; children: ReactNode }) {
  const ref = useDialog(onClose);
  return (
    <div className="overlay" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={ref} className={`dialog${className ? ` ${className}` : ""}`} role="dialog" aria-modal="true" aria-label={label}>
        {children}
      </div>
    </div>
  );
}

/**
 * A step as the recap writes it: "Send the form (owner: you, date: Nov 18)". The owner and
 * the date become a quiet tag after the text; a date that was never set is left out.
 */
export function StepText({ text }: { text: string }) {
  const m = /^(.*?)\s*\(owner: ([^,)]+)(?:, date: ([^)]+))?\)\s*$/.exec(text);
  if (!m) return <>{text}</>;
  const who = m[2].trim().replace(/^./, (c) => c.toUpperCase());
  const when = m[3] && !/^not set$/i.test(m[3].trim()) ? m[3].trim() : "";
  return (
    <>
      {m[1]} <span className="step-tag">{when ? `${who} · ${when}` : who}</span>
    </>
  );
}

/** Small confirm dialog for destructive actions. */
export function Confirm({
  title,
  body,
  confirmLabel,
  onConfirm,
  onCancel,
  tone = "danger",
}: {
  title: string;
  body: ReactNode;
  confirmLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  /** The confirm button's look: "danger" (default) or "primary". */
  tone?: "danger" | "primary";
}) {
  const ref = useDialog(onCancel);
  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-labelledby="confirm-title" onClick={onCancel}>
      <div className="dialog" ref={ref} onClick={(e) => e.stopPropagation()}>
        <h2 id="confirm-title">{title}</h2>
        {body !== null && <div className="dialog-body">{body}</div>}
        <div className="dialog-actions">
          <button className="btn" onClick={onCancel} autoFocus>
            {t("Cancel")}
          </button>
          <button className={`btn ${tone}`} onClick={onConfirm}>
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

/** Breadcrumb path: Projects › Acme Bank › Demo. */
export function Breadcrumbs({ items }: { items: { label: string; onClick?: () => void }[] }) {
  return (
    <nav className="crumbs" aria-label={t("Breadcrumb")}>
      {items.map((it, i) => (
        <span key={i} className="crumb">
          {i > 0 && <span className="crumb-sep" aria-hidden="true">›</span>}
          {it.onClick ? (
            <button className="crumb-link" onClick={it.onClick}>
              {it.label}
            </button>
          ) : (
            <span aria-current="page">{it.label}</span>
          )}
        </span>
      ))}
    </nav>
  );
}

/**
 * Accepts a Markdown file by drag and drop or by click. Children render inside
 * the zone; `onFile` gets the file name and its text.
 */
export function DropZone({
  onFile,
  children,
  className,
  label,
  multiple,
  accept,
  binary,
}: {
  onFile: (name: string, text: string) => Promise<void> | void;
  children: ReactNode;
  className?: string;
  label: string;
  /** Accept several files (onFile runs once per file). */
  multiple?: boolean;
  /** File types offered by the picker (default: Markdown). */
  accept?: string;
  /** Pass the file's bytes as base64 instead of its text (for PDF, Word…). */
  binary?: boolean;
}) {
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const take = async (list: FileList | null | undefined) => {
    const files = Array.from(list ?? []).slice(0, multiple ? 50 : 1);
    for (const file of files) await onFile(file.name, binary ? await toBase64(file) : await file.text());
    if (input.current) input.current.value = "";
  };
  return (
    <div
      className={`dropzone${over ? " over" : ""} ${className ?? ""}`}
      onDragOver={(e) => {
        e.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        e.preventDefault();
        setOver(false);
        take(e.dataTransfer.files);
      }}
    >
      {children}
      <input
        ref={input}
        type="file"
        accept={accept ?? ".md,.markdown,text/markdown"}
        hidden
        multiple={multiple}
        aria-label={label}
        onChange={(e) => take(e.target.files)}
      />
    </div>
  );
}

/** Opens the hidden file picker of the nearest DropZone. */
export function pickFile(e: React.MouseEvent) {
  const zone = (e.currentTarget as HTMLElement).closest(".dropzone");
  zone?.querySelector<HTMLInputElement>("input[type=file]")?.click();
}

/**
 * "Copied" on a copy button, for a moment: it goes back to "Copy", so a second copy is
 * confirmed like the first.
 */
export function useCopied(ms = 1500): [boolean, () => void] {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const mark = () => {
    setCopied(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setCopied(false), ms);
  };
  return [copied, mark];
}

/** "What to put in it": a template the user can copy. */
export function TemplateHint({ template, summary }: { template: string; summary: string }) {
  const [copied, markCopied] = useCopied();
  return (
    <details className="template">
      <summary>{summary}</summary>
      <pre>{template}</pre>
      <button
        type="button"
        className="btn"
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(template);
            markCopied();
          } catch {
            /* clipboard unavailable */
          }
        }}
      >
        {copied ? t("Copied") : t("Copy template")}
      </button>
    </details>
  );
}

/** A file's bytes as base64 (without the data: prefix). */
function toBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(",", 2)[1] ?? "");
    r.onerror = () => reject(r.error);
    r.readAsDataURL(file);
  });
}

export type MenuItem = {
  label: string;
  onSelect: () => void;
  /** A setting that's on or off: shown with a tick, read as a checkbox. */
  checked?: boolean;
  /** Deletes something (red, and kept last). */
  danger?: boolean;
  disabled?: boolean;
};

/**
 * The "…" button and its menu: the page's less frequent actions (delete, a rarely used switch),
 * out of the way of the main ones. Arrow keys move, Esc closes and gives the focus back.
 */
export function MoreMenu({ label, items }: { label: string; items: MenuItem[] }) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const entries = () => [...(wrap.current?.querySelectorAll<HTMLButtonElement>(".menu-item:not(:disabled)") ?? [])];
  useEffect(() => {
    if (!open) return;
    entries()[0]?.focus();
    const away = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);
  const close = () => {
    setOpen(false);
    button.current?.focus();
  };
  return (
    <div
      className="more-menu"
      ref={wrap}
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === "Escape") {
          e.preventDefault();
          close();
        } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          const els = entries();
          const i = els.indexOf(document.activeElement as HTMLButtonElement);
          els[(i + (e.key === "ArrowDown" ? 1 : -1) + els.length) % els.length]?.focus();
        } else if (e.key === "Tab") setOpen(false);
      }}
    >
      <button ref={button} className="btn icon quiet" aria-haspopup="menu" aria-expanded={open} aria-label={label} title={label} onClick={() => setOpen((o) => !o)}>
        <IconMore />
      </button>
      {open && (
        <div className="menu" role="menu" aria-label={label}>
          {items.map((it) => (
            <button
              key={it.label}
              role={it.checked === undefined ? "menuitem" : "menuitemcheckbox"}
              aria-checked={it.checked}
              className={`menu-item${it.danger ? " danger" : ""}`}
              disabled={it.disabled}
              onClick={() => {
                setOpen(false);
                it.onSelect();
              }}
            >
              <span className="menu-tick" aria-hidden="true">
                {it.checked ? "✓" : ""}
              </span>
              {it.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** A prospect's initials ("Acme Bank" → "AB"), for its tile in the sidebar. */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter((w) => /^\p{Lu}|^\p{N}/u.test(w));
  const pick = (words.length ? words : name.trim().split(/\s+/)).slice(0, 2);
  return pick.map((w) => [...w][0] ?? "").join("").toUpperCase() || "?";
}

/** A prospect's tile: its initials on one of a few colours, always the same for one name. */
export function ProspectTile({ name }: { name: string }) {
  let h = 0;
  for (const c of name) h = (h * 31 + c.codePointAt(0)!) >>> 0;
  return (
    <span className={`prospect-tile tile-${h % 6}`} aria-hidden="true">
      {initials(name)}
    </span>
  );
}
