// Which AI answers (settings.rs): a server on this Mac (Ollama, LM Studio…), Claude on the
// person's own Anthropic key, or any service that speaks the OpenAI API on their key.
// The same chooser in the welcome and in Settings → AI.
import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { AiKind, AiPrefs, api, Settings } from "./api";
import { IconCheck } from "./icons";
import { Segmented } from "./ui";
import { t } from "./i18n";

const KINDS: { value: AiKind; label: () => string }[] = [
  { value: "local", label: () => t("On this Mac") },
  { value: "anthropic", label: () => "Anthropic" },
  { value: "compatible", label: () => t("OpenAI-compatible") },
];

/** Addresses people commonly use, to fill the field in one click. */
const LOCAL_SERVERS = [
  { name: "Ollama", url: "http://localhost:11434/v1" },
  { name: "LM Studio", url: "http://localhost:1234/v1" },
];
const SERVICES = [
  { name: "OpenAI", url: "https://api.openai.com/v1" },
  { name: "OpenRouter", url: "https://openrouter.ai/api/v1" },
  { name: "Groq", url: "https://api.groq.com/openai/v1" },
];

type Msg = { ok: boolean; text: string } | null;

/** The chooser. `onSaved` gets the settings after each save (the welcome moves on with it). */
export function AiChooser({ onSaved, compact }: { onSaved?: (s: Settings) => void; compact?: boolean }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [prefs, setPrefs] = useState<AiPrefs | null>(null);
  const [key, setKey] = useState("");
  const [models, setModels] = useState<string[] | null>(null);
  const [busy, setBusy] = useState<"save" | "test" | "models" | null>(null);
  const [msg, setMsg] = useState<Msg>(null);

  useEffect(() => {
    api.getSettings().then((s) => {
      setSettings(s);
      setPrefs(s.ai);
    });
  }, []);

  const kind = prefs?.kind;
  // The models a local server or a service offers: asked again when the address changes.
  const listUrl = kind === "local" ? prefs?.local_url : kind === "compatible" ? prefs?.compatible_url : null;
  useEffect(() => {
    if (!prefs || !listUrl) {
      setModels(null);
      return;
    }
    if (kind === "compatible" && !key && !settings?.has_compatible_key) {
      setModels(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      setBusy("models");
      api
        .listAiModels(prefs, key || null)
        .then((m) => {
          if (!alive) return;
          setModels(m);
          setMsg(null);
        })
        .catch((e) => {
          if (!alive) return;
          setModels([]);
          setMsg({ ok: false, text: String(e) });
        })
        .finally(() => alive && setBusy(null));
    }, 400);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
    // Only the address, the kind and a typed key ask again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [kind, listUrl, key, settings?.has_compatible_key]);

  if (!settings || !prefs) return null;
  const set = (p: Partial<AiPrefs>) => {
    setPrefs({ ...prefs, ...p });
    setMsg(null);
  };
  const hasKey = kind === "anthropic" ? settings.has_anthropic_key : kind === "compatible" ? settings.has_compatible_key : true;
  const model = kind === "local" ? prefs.local_model : kind === "anthropic" ? prefs.anthropic_model : prefs.compatible_model;
  const setModel = (m: string) => set(kind === "local" ? { local_model: m } : kind === "anthropic" ? { anthropic_model: m } : { compatible_model: m });

  const save = async () => {
    setBusy("save");
    setMsg(null);
    try {
      // A check first: a wrong address, key or model shows now, not during a call.
      const label = await api.testAi(prefs, key || null);
      const s = await api.saveAiSettings(prefs, kind === "local" ? null : key || null);
      setSettings(s);
      setPrefs(s.ai);
      setKey("");
      setMsg({ ok: true, text: label });
      onSaved?.(s);
    } catch (e) {
      setMsg({ ok: false, text: aiErrorText(String(e)) });
    } finally {
      setBusy(null);
    }
  };

  const nothingLocal = kind === "local" && models !== null && models.length === 0;

  return (
    <div className={`ai-chooser${compact ? " compact" : ""}`}>
      <Segmented value={prefs.kind} options={KINDS.map((k) => ({ value: k.value, label: k.label() }))} onChange={(v) => set({ kind: v })} label={t("AI")} />

      {kind === "local" && (
        <>
          <label className="ai-field">
            <span>{t("Server")}</span>
            <input className="field" value={prefs.local_url} onChange={(e) => set({ local_url: e.target.value })} spellCheck={false} />
          </label>
          <div className="ai-presets">
            {LOCAL_SERVERS.map((s) => (
              <button key={s.name} type="button" className={`chip${prefs.local_url === s.url ? " on" : ""}`} onClick={() => set({ local_url: s.url })}>
                {s.name}
              </button>
            ))}
          </div>
        </>
      )}

      {kind === "compatible" && (
        <>
          <label className="ai-field">
            <span>{t("Address")}</span>
            <input className="field" value={prefs.compatible_url} onChange={(e) => set({ compatible_url: e.target.value })} spellCheck={false} />
          </label>
          <div className="ai-presets">
            {SERVICES.map((s) => (
              <button key={s.name} type="button" className={`chip${prefs.compatible_url === s.url ? " on" : ""}`} onClick={() => set({ compatible_url: s.url })}>
                {s.name}
              </button>
            ))}
          </div>
        </>
      )}

      {kind !== "local" && (
        <label className="ai-field">
          <span>{t("Key")}</span>
          <div className="ai-key">
            <input
              className="field"
              type="password"
              value={key}
              placeholder={hasKey ? "••••••••••••" : kind === "anthropic" ? "sk-ant-…" : "sk-…"}
              onChange={(e) => {
                setKey(e.target.value);
                setMsg(null);
              }}
              autoComplete="off"
              spellCheck={false}
            />
            {hasKey && !key && (
              <button
                type="button"
                className="btn quiet"
                onClick={async () => {
                  const s = await api.clearAiKey(prefs.kind);
                  setSettings(s);
                }}
              >
                {t("Remove")}
              </button>
            )}
          </div>
        </label>
      )}

      <label className="ai-field">
        <span>{t("Model")}</span>
        {models && models.length > 0 ? (
          <select className="field" value={model} onChange={(e) => setModel(e.target.value)}>
            {kind === "local" && <option value="">{t("First listed ({name})", { name: models[0] })}</option>}
            {kind !== "local" && !models.includes(model) && <option value={model}>{model || t("Choose…")}</option>}
            {models.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
          </select>
        ) : (
          <input className="field" value={model} placeholder={kind === "local" ? "llama3.2" : kind === "anthropic" ? "claude-haiku-5-5" : "gpt-…"} onChange={(e) => setModel(e.target.value)} spellCheck={false} />
        )}
      </label>

      {nothingLocal && (
        <div className="ai-help">
          <span>{t("Nothing answers there yet.")}</span>
          <button type="button" className="link-btn" onClick={() => openUrl("https://ollama.com/download").catch(() => {})}>
            {t("Get Ollama")}
          </button>
          <code>ollama pull llama3.2</code>
        </div>
      )}

      <div className="ai-actions">
        <button type="button" className="btn primary" disabled={busy !== null} onClick={save}>
          {busy === "save" ? t("Checking…") : t("Check and save")}
        </button>
        {settings.has_api_key && settings.provider_label && !msg && (
          <span className="ok-text">
            <IconCheck width={14} height={14} /> {settings.provider_label}
          </span>
        )}
        {msg && (
          <span className={msg.ok ? "ok-text" : "error-text"} role={msg.ok ? "status" : "alert"}>
            {msg.ok && <IconCheck width={14} height={14} />} {msg.text}
          </span>
        )}
      </div>
    </div>
  );
}

/** A provider's refusal in plain words. */
export function aiErrorText(raw: string): string {
  if (/nothing answers at|Is the server running/i.test(raw)) return t("Nothing answers at that address. Is the server running?");
  if (/not allowed|401|403|invalid.*key|api key/i.test(raw)) return t("The key was refused. Check it and try again.");
  if (/model/i.test(raw) && /not found|does not exist|unknown/i.test(raw)) return t("That model isn't available there.");
  if (/choose a model/.test(raw)) return t("Choose a model.");
  if (/paste your/.test(raw)) return t("Paste your key.");
  return raw.replace(/^(ai_service|network):\s*/, "");
}
