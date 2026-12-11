// Behaviour: the six catalogs of `src/i18n/` have exactly the keys of `en.ts`, each value has the shape of the
// English one (a string, or plural forms), no value or form is empty, no copy uses an em-dash, every `{name}`
// placeholder and `<tag>` span of the English text is in every translation (and no other one), braces only ever
// open a placeholder, and each plural message has every form its language picks for a count and no form the
// language never picks. The launcher's sources hold no path into the old website folder and no old project name.
// Why: a missing key falls back to English in the middle of a translated page; an empty value is a blank button;
// a misspelt `{name}` is shown to the player literally; a missing plural form shows "1 mods" in Russian; and the
// launcher once failed to build because it imported a stylesheet from `../../website/`.

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { de } from "../src/i18n/de";
import { en } from "../src/i18n/en";
import { es } from "../src/i18n/es";
import { LANGUAGES, type Plural } from "../src/i18n/index";
import { ptBR } from "../src/i18n/pt-BR";
import { ru } from "../src/i18n/ru";
import { zhCN } from "../src/i18n/zh-CN";
import { launcherFile } from "./source";

type Catalog = Record<string, string | Plural>;

const CATALOGS: Record<string, Catalog> = { en, "pt-BR": ptBR, es, de, ru, "zh-CN": zhCN };

/** The counts a plural message is shown with (sizes, mods, files): every category a language picks for them. */
const COUNTS = Array.from({ length: 201 }, (_, n) => n);

const placeholders = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
const tags = (s: string) => [...s.matchAll(/<\/?(\w+)>/g)].map((m) => m[0]).sort();
const forms = (v: string | Plural): [string, string][] =>
  typeof v === "string" ? [["", v]] : Object.entries(v).filter((e): e is [string, string] => e[1] !== undefined);
const englishOf = (v: string | Plural) => (typeof v === "string" ? v : v.other);

/** Every problem of `catalog` (language `lang`) against the English `source`, one line each. */
function localeProblems(lang: string, catalog: Catalog, source: Catalog): string[] {
  const out: string[] = [];
  for (const k of Object.keys(source)) if (!(k in catalog)) out.push(`${lang}: missing ${k}`);
  for (const k of Object.keys(catalog)) if (!(k in source)) out.push(`${lang}: extra ${k}`);
  const rules = new Intl.PluralRules(lang);
  const picked = new Set(COUNTS.map((n) => rules.select(n)));
  const known = new Set<string>(rules.resolvedOptions().pluralCategories);
  for (const [k, v] of Object.entries(catalog)) {
    const english = source[k];
    if (english === undefined) continue;
    if (typeof v !== typeof english) {
      out.push(`${lang}: ${k} is ${typeof v === "string" ? "a string" : "plural"}, English is not`);
      continue;
    }
    const want = englishOf(english);
    for (const [form, text] of forms(v)) {
      const at = form ? `${k}.${form}` : k;
      if (typeof text !== "string" || !text.trim()) out.push(`${lang}: ${at} is empty`);
      if (typeof text !== "string") continue;
      if (text.includes("—")) out.push(`${lang}: ${at} has an em-dash`);
      if (/[{}]/.test(text.replace(/\{\w+\}/g, ""))) out.push(`${lang}: ${at} has a brace outside a {placeholder}`);
      if (placeholders(text).join() !== placeholders(want).join()) {
        out.push(`${lang}: ${at} has {${placeholders(text)}}, English has {${placeholders(want)}}`);
      }
      if (tags(text).join() !== tags(want).join()) out.push(`${lang}: ${at} has tags ${tags(text)}, English has ${tags(want)}`);
    }
    if (typeof v !== "string") {
      if (!v.other?.trim()) out.push(`${lang}: ${k} has no other form`);
      for (const c of [...picked].sort()) if (!(c in v)) out.push(`${lang}: ${k} has no ${c} form`);
      for (const c of Object.keys(v)) if (!known.has(c)) out.push(`${lang}: ${k} has a ${c} form the language never uses`);
    }
  }
  return out;
}

test("the six catalogs are the languages the picker and the backend list", () => {
  const codes = LANGUAGES.map((l) => l.code);
  assert.deepEqual([...codes].sort(), Object.keys(CATALOGS).sort());
  const rust = /pub const LANGUAGES: &\[&str\] = &\[([^\]]*)\]/.exec(launcherFile("src-tauri/src/config.rs"))?.[1];
  assert.deepEqual(rust?.split(",").map((s) => s.trim().replace(/"/g, "")), codes, "config.rs LANGUAGES, same order");
});

test("every catalog has exactly the English keys, filled, without em-dashes or broken placeholders", () => {
  assert.ok(Object.keys(en).length > 500, `en.ts has only ${Object.keys(en).length} keys`);
  const problems = Object.entries(CATALOGS).flatMap(([lang, c]) => localeProblems(lang, c, en as Catalog));
  assert.deepEqual(problems, []);
});

test("the reader of this test sees every kind of catalog mistake", () => {
  const source: Catalog = {
    a: "Install {name}",
    b: { one: "{n} mod", other: "{n} mods" },
    c: "Read <code>{file}</code>",
    d: "Plain",
  };
  const broken: Catalog = {
    a: "Instalar {nome}",
    b: { one: "{n} мод", other: "{n} мода" },
    c: "Read {file}",
    d: " ",
    e: "Extra — text",
  };
  assert.deepEqual(localeProblems("ru", broken, source), [
    "ru: extra e",
    "ru: a has {nome}, English has {name}",
    "ru: b has no few form",
    "ru: b has no many form",
    "ru: c has tags , English has </code>,<code>",
    "ru: d is empty",
  ]);
  assert.deepEqual(localeProblems("de", { a: "Install {name", b: { one: "{n}", few: "{n}", other: "{n}" }, c: "<code>{file}</code>", d: "x — y" }, source), [
    "de: a has a brace outside a {placeholder}",
    "de: a has {}, English has {name}",
    "de: b has a few form the language never uses",
    "de: d has an em-dash",
  ]);
  assert.deepEqual(localeProblems("en", { b: "{n} mods", c: "<code>{file}</code>", d: "Plain" }, source), ["en: missing a", "en: b is a string, English is not"]);
});

test("the launcher's sources name no path into the website folder and no old project name", () => {
  const stale = [/\.\.\/\.\.\/website\//, /sc4port/i];
  const hits: string[] = [];
  let read = 0;
  for (const root of ["src", "src-tauri/src"]) {
    for (const rel of readdirSync(root, { recursive: true, encoding: "utf8" })) {
      if (!/\.(ts|tsx|css|html|rs|json|toml)$/.test(rel)) continue;
      const file = join(root, rel);
      const text = readFileSync(file, "utf8");
      read++;
      for (const re of stale) if (re.test(text)) hits.push(`${file}: ${re}`);
    }
  }
  assert.ok(read > 40, `only ${read} source files were read`);
  assert.deepEqual(hits, []);
});
