// Behaviour: a message key no catalog has renders as the key itself (for `t`, `tn` and `rich`) instead of throwing;
// a date or time that does not parse renders as nothing; and no source calls `t()` on a plural message (plurals go
// through `tn`, which picks the form for the count).
// Why: keys built at runtime from data (a saved sort, a registry type, a relation kind) reached `raw.other` on
// `undefined` and threw while rendering, taking the whole page down; `Intl.DateTimeFormat#format` throws a
// RangeError on an invalid date (a hand-edited consent file's `answered_at`); and `t("discover.count")` gave screen
// readers "1 mods".

import "./setup";

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { en } from "../src/i18n/en";
import { makeI18n, type Key } from "../src/i18n/index";

test("an unknown key renders as the key, never throws", () => {
  for (const lang of ["en", "de"] as const) {
    const i18n = makeI18n(lang, () => {});
    assert.equal(i18n.t("no.such" as Key), "no.such");
    assert.equal(i18n.tn("no.such" as Key, 2), "no.such");
    assert.doesNotThrow(() => i18n.rich("no.such" as Key));
  }
});

test("an invalid date renders as nothing", () => {
  const i18n = makeI18n("en", () => {});
  assert.equal(i18n.date("x"), "");
  assert.equal(i18n.dateTime("x"), "");
  assert.equal(i18n.date(Number.NaN), "");
  assert.notEqual(i18n.date("2026-01-02T12:00:00Z"), "", "a valid date still prints");
});

test("t() is never called on a plural message", () => {
  const plurals = Object.entries(en)
    .filter(([, v]) => typeof v === "object")
    .map(([k]) => k);
  const files = (dir: string): string[] =>
    readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
      e.isDirectory() ? files(join(dir, e.name)) : /\.tsx?$/.test(e.name) ? [join(dir, e.name)] : [],
    );
  const misuse: string[] = [];
  for (const file of files("src")) {
    const src = readFileSync(file, "utf8");
    for (const key of plurals) {
      const re = new RegExp(`(^|\\W)t\\("${key.replace(/\./g, "\\.")}"`);
      if (re.test(src)) misuse.push(`${file}: t("${key}")`);
    }
  }
  assert.deepEqual(misuse, []);
});

// Behaviour: a count of zero reads as plural in every language ("0 mods ligados", "0 mods on"), one as singular.
// Why: Portuguese plural rules put 0 in the "one" form, and the Play page said "0 mod ligado".
test("zero takes the plural form, one the singular, in every language", () => {
  const pt = makeI18n("pt-BR", () => {});
  assert.match(pt.tn("play.mods_on", 0, { profile: "Enhanced" }), /0 mods ligados/);
  assert.match(pt.tn("play.mods_on", 1, { profile: "Enhanced" }), /1 mod ligado$/);
  assert.match(pt.tn("play.mods_on", 3, { profile: "Enhanced" }), /3 mods ligados/);
  assert.match(pt.tn("play.enabled", 0), /^0 ligados$/);
  const en = makeI18n("en", () => {});
  assert.match(en.tn("play.mods_on", 0, { profile: "Enhanced" }), /0 mods/);
  assert.match(en.tn("play.mods_on", 1, { profile: "Enhanced" }), /1 mod\b/);
});
