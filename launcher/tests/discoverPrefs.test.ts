// Behaviour: Discover's saved preferences (sort, page size, layout, audit filter) are read back field by field: a
// value Discover does not offer (a renamed sort, a page size of 0, a string) falls back to that field's default and
// the valid fields are kept; a registry date that does not parse prints as nothing.
// Why: the saved object was spread in unchecked, so a sort left by another version ("rating") made the sort table
// call `undefined` and the Discover page threw while rendering, on every visit; one malformed `updated_at` from a
// registry (`new Date("yesterday")`) threw a RangeError from the date format and broke the page the same way.

import "./setup";

import assert from "node:assert/strict";
import { test } from "node:test";

import { PREFS_DEFAULT, registryDay, sanitizePrefs } from "../src/catalog";
import { launcherFile } from "./source";

test("unknown saved prefs fall back to the defaults", () => {
  assert.deepEqual(sanitizePrefs({ sort: "rating", perPage: 0, layout: "x", audit: "y" }), PREFS_DEFAULT);
  assert.deepEqual(sanitizePrefs({ sort: "likes", perPage: "48", layout: "list", audit: 3 }), {
    ...PREFS_DEFAULT,
    sort: "likes",
    layout: "list",
  });
  assert.deepEqual(sanitizePrefs({ perPage: Number.NaN }), PREFS_DEFAULT);
  assert.deepEqual(sanitizePrefs(null), PREFS_DEFAULT);
  assert.deepEqual(sanitizePrefs([1, 2]), PREFS_DEFAULT);
  assert.deepEqual(sanitizePrefs("grid"), PREFS_DEFAULT);
  assert.deepEqual(sanitizePrefs({ sort: "name", perPage: 12, layout: "grid", audit: "verified" }), {
    sort: "name",
    perPage: 12,
    layout: "grid",
    audit: "verified",
  });
  assert.ok(!("extra" in sanitizePrefs({ extra: 1 })), "only Discover's own fields are kept");
});

test("an unparseable registry date renders as nothing instead of throwing", () => {
  assert.doesNotThrow(() => registryDay("yesterday", "en"));
  assert.equal(registryDay("yesterday", "en"), "");
  assert.equal(registryDay("2026-02-30T99:00:00Z", "en"), "");
  assert.equal(registryDay("2026-01-02T23:30:00Z", "en"), "Jan 2, 2026", "the registry's UTC day");
});

test("the mod page's dates go through registryDay too, so one bad date cannot break the page", () => {
  assert.equal(registryDay("2026-11-10", "en", "short"), "Nov 10", "a stats day, in the short form");
  assert.equal(registryDay("2026-11-10", "en"), "Nov 10, 2026", "a date-only string is the UTC day");
  assert.equal(registryDay("not a day", "en", "short"), "");
  for (const f of ["src/components/ModPage.tsx", "src/components/ModPageTabs.tsx", "src/views/DiscoverView.tsx"]) {
    assert.doesNotMatch(launcherFile(f), /DateTimeFormat\([^)]*\)\s*\.format\(new Date\(/, `${f} formats a registry date unchecked`);
  }
});
