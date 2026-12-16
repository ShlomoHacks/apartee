// Lists interface strings that have no French translation, and visible text
// in .tsx files that is not wrapped in t(). Run: bun scripts/i18n-check.ts
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fr } from "../src/locales/fr";
import { es } from "../src/locales/es";
const DICTS: Record<string, Record<string, string>> = { fr, es };

const dir = join(import.meta.dir, "../src");
const files = readdirSync(dir).filter((f) => /\.(tsx|ts)$/.test(f) && !f.startsWith("i18n"));
const keyRe = /\bt\(\s*("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`[^`$]*`)/g;
const tpRe = /\btp\(\s*[^,]+,\s*("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'),\s*("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')/g;
const unquote = (q: string) => (q.startsWith("`") ? q.slice(1, -1) : JSON.parse(q.startsWith("'") ? `"${q.slice(1, -1).replace(/"/g, '\\"')}"` : q));

const missing = new Map<string, string>();
let keys = 0;
for (const f of files) {
  const src = readFileSync(join(dir, f), "utf8");
  for (const m of src.matchAll(keyRe)) {
    keys++;
    const k = unquote(m[1]);
    for (const [l, d] of Object.entries(DICTS)) if (!(k in d)) missing.set(`${l}: ${k}`, f);
  }
  for (const m of src.matchAll(tpRe)) {
    for (const q of [m[1], m[2]]) {
      keys++;
      const k = unquote(q);
      for (const [l, d] of Object.entries(DICTS)) if (!(k in d)) missing.set(`${l}: ${k}`, f);
    }
  }
}
// JSX text nodes that look like words and are not inside {t(...)}.
const bare: string[] = [];
for (const f of files.filter((f) => f.endsWith(".tsx"))) {
  const src = readFileSync(join(dir, f), "utf8");
  src.split("\n").forEach((line, i) => {
    const m = line.match(/>\s*([A-Za-z][A-Za-z'’ ,.!?:-]{2,})\s*</);
    if (m && !/\{t\(/.test(line) && !/^(Apartee|English|Français|OK)$/.test(m[1].trim())) bare.push(`${f}:${i + 1}: ${m[1].trim()}`);
  });
}
// Strings looked up through variables (checklist templates, core) must exist in every language.
for (const k of Object.keys(fr)) for (const [l, d] of Object.entries(DICTS)) if (l !== "fr" && !(k in d)) missing.set(`${l}: ${k}`, "locales");
console.log(`${keys} translated strings checked, ${missing.size} missing translations.`);
for (const [k, f] of missing) console.log(`  missing (${f}): ${JSON.stringify(k)}`);
console.log(`${bare.length} possible untranslated texts in JSX.`);
for (const b of bare.slice(0, 80)) console.log("  bare: " + b);
