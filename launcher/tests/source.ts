// Reads the launcher's sources for the frontend tests: the Tauri commands of `src-tauri/src/lib.rs`, the `invoke`
// calls of `src/api.ts` and the interfaces of `src/types.ts`.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

/** `pnpm test` runs in the launcher folder. */
export function launcherFile(rel: string): string {
  const pkg = JSON.parse(readFileSync("package.json", "utf8")) as { name?: string };
  assert.equal(pkg.name, "avenue-launcher", "run the frontend tests from launcher/ (pnpm test)");
  return readFileSync(join(process.cwd(), rel), "utf8");
}

/** Rust has `'` for lifetimes and characters, not strings. */
export type Lang = "rust" | "ts";
const quotesOf = (lang: Lang) => (lang === "rust" ? '"' : "\"'`");

/** Where the string or comment starting at `i` ends (its last character), or `i` when none starts there. */
function skip(src: string, i: number, lang: Lang): number {
  const c = src[i];
  if (c === "/" && src[i + 1] === "/") {
    const end = src.indexOf("\n", i);
    return end < 0 ? src.length - 1 : end;
  }
  if (c === "/" && src[i + 1] === "*") {
    const end = src.indexOf("*/", i + 2);
    assert.ok(end > 0, "unterminated comment");
    return end + 1;
  }
  if (quotesOf(lang).includes(c)) {
    let j = i + 1;
    while (j < src.length && src[j] !== c) j += src[j] === "\\" ? 2 : 1;
    assert.ok(j < src.length, "unterminated string");
    return j;
  }
  return i;
}

/** Index just past the bracket that closes the one opened right before `from`. */
function closing(src: string, from: number, open: string, close: string, lang: Lang): number {
  let depth = 1;
  let i = from;
  while (depth > 0) {
    assert.ok(i < src.length, `no closing ${close}`);
    const end = skip(src, i, lang);
    if (end === i) {
      if (src[i] === open) depth++;
      else if (src[i] === close) depth--;
    }
    i = end + 1;
  }
  return i;
}

/** `text` split at the commas outside brackets, strings and comments (and `<...>` when `angles`). */
export function splitTop(text: string, lang: Lang = "ts", angles = false): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const end = skip(text, i, lang);
    if (end !== i) {
      i = end;
      continue;
    }
    const c = text[i];
    if ("([{".includes(c) || (angles && c === "<")) depth++;
    else if (")]}".includes(c) || (angles && c === ">" && text[i - 1] !== "-")) depth--;
    else if (c === "," && depth === 0) {
      parts.push(text.slice(start, i));
      start = i + 1;
    }
  }
  parts.push(text.slice(start));
  return parts.map((p) => p.replace(/\/\/.*$/gm, "").trim()).filter(Boolean);
}

export const camel = (snake: string) => snake.replace(/_([a-z0-9])/g, (_, c: string) => c.toUpperCase());

export interface RustCommand {
  /** The argument names the window sends (camelCase, as Tauri expects them). */
  args: Map<string, { optional: boolean }>;
}

/** The parameters Tauri fills in itself; the window never sends them. */
const INJECTED = /^(?:tauri::)?(?:AppHandle\b|State<|Window\b|WebviewWindow\b|Webview\b)/;

/** Every `#[tauri::command]` in `src`, by name. */
export function rustCommands(src: string): Map<string, RustCommand> {
  const out = new Map<string, RustCommand>();
  const re = /#\[tauri::command(\([^)]*\))?\]\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)\s*\(/g;
  for (const m of src.matchAll(re)) {
    assert.equal(m[1], undefined, `${m[2]}: an attribute that renames arguments is not read by this test`);
    const start = m.index + m[0].length;
    const params = splitTop(src.slice(start, closing(src, start, "(", ")", "rust") - 1), "rust", true);
    const args = new Map<string, { optional: boolean }>();
    for (const p of params) {
      const colon = p.indexOf(":");
      const name = p.slice(0, colon).replace(/^mut\s+/, "").trim();
      const type = p.slice(colon + 1).trim();
      if (!INJECTED.test(type)) args.set(camel(name), { optional: type.startsWith("Option<") });
    }
    out.set(m[2], { args });
  }
  return out;
}

/** The commands `generate_handler!` registers. */
export function registeredCommands(src: string): string[] {
  const at = src.indexOf("generate_handler![");
  assert.ok(at > 0, "no generate_handler!");
  const start = at + "generate_handler![".length;
  return splitTop(src.slice(start, closing(src, start, "[", "]", "rust") - 1), "rust");
}

export interface InvokeCall {
  command: string;
  /** The keys of the argument object; `null` when there is none. */
  keys: string[] | null;
  line: number;
}

/** Every `invoke("<command>", { ... })` in `src`. Throws on a call whose arguments are not an object literal. */
export function invokeCalls(src: string): InvokeCall[] {
  const calls: InvokeCall[] = [];
  for (const m of src.matchAll(/\binvoke(?:<[^(]*?>)?\(\s*"([a-z_]+)"\s*/g)) {
    const line = src.slice(0, m.index).split("\n").length;
    let i = m.index + m[0].length;
    if (src[i] === ")") {
      calls.push({ command: m[1], keys: null, line });
      continue;
    }
    assert.equal(src[i], ",", `api.ts:${line}: unexpected text after the command name`);
    while (/\s/.test(src[++i]));
    assert.equal(src[i], "{", `api.ts:${line}: the arguments of ${m[1]} must be an object literal`);
    const body = src.slice(i + 1, closing(src, i + 1, "{", "}", "ts") - 1);
    const keys = splitTop(body).map((entry) => {
      const key = /^([A-Za-z_$][\w$]*)\s*(?::|$)/.exec(entry);
      assert.ok(key, `api.ts:${line}: an argument the test cannot read: ${entry}`);
      return key[1];
    });
    calls.push({ command: m[1], keys, line });
  }
  return calls;
}

export interface TsField {
  optional: boolean;
}

/** The fields of every `interface` in `src`, with those of the interfaces it extends. */
export function tsInterfaces(src: string): Map<string, Map<string, TsField>> {
  const raw = new Map<string, { fields: Map<string, TsField>; parents: string[] }>();
  for (const m of src.matchAll(/(?:export\s+)?interface\s+(\w+)(?:\s+extends\s+([\w\s,]+?))?\s*\{/g)) {
    const start = m.index + m[0].length;
    const body = src.slice(start, closing(src, start, "{", "}", "ts") - 1);
    const fields = new Map<string, TsField>();
    let depth = 0;
    for (const line of body.split("\n")) {
      const t = line.trim();
      if (t.startsWith("*") || t.startsWith("/")) continue;
      if (depth === 0) {
        const f = /^(?:readonly\s+)?([A-Za-z_$][\w$]*)(\??):/.exec(t);
        if (f) fields.set(f[1], { optional: f[2] === "?" });
      }
      for (const c of t.replace(/\/\/.*$/, "").replace(/"[^"]*"/g, "")) {
        if (c === "{" || c === "(") depth++;
        else if (c === "}" || c === ")") depth--;
      }
    }
    raw.set(m[1], { fields, parents: (m[2] ?? "").split(",").map((p) => p.trim()).filter(Boolean) });
  }
  const resolve = (name: string): Map<string, TsField> => {
    const r = raw.get(name);
    assert.ok(r, `no interface ${name} in types.ts`);
    return new Map([...r.parents.flatMap((p) => [...resolve(p)]), ...r.fields]);
  };
  return new Map([...raw.keys()].map((name) => [name, resolve(name)]));
}
