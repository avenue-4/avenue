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
