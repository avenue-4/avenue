// Behaviour: the launcher's mod page is one model for any mod. A registry mod shows the settings its latest version
// declares on the registry (`GET /api/v1/mods/<slug>` `settings_schema`: labels and descriptions in the player's
// language, the default as its option or index, the bounds); an installed mod shows its own schema with the values
// saved for the profile; a mod that is both keeps the installed texts and values with the registry's facts
// (creator, tags, downloads, stars, a newer version). What no source has is left empty, so the page hides it.
// A setting's value reads as words: On or Off for a switch, a choice's label, never "true".
// Why: the installed page and the registry page showed different things for the same mod, the registry's settings
// were only on the website, and the settings editor printed a switch's default as "Default true".

import "./setup";

import assert from "node:assert/strict";
import { test } from "node:test";

import { fieldsFromWire, modPageModel, readModDetail, settingText, settingsFromSchema, settingsFromWire } from "../src/modPage";
import type { Field, ModInfo, RegistryMod } from "../src/types";

const wire = [
  {
    key: "interval_months",
    type: "int",
    default: 6,
    min: 1,
    max: 120,
    label: { default: "Months between auto-saves", translations: { "pt-BR": "Meses entre salvamentos" } },
    description: "How often the city is saved.",
  },
  { key: "show_toast", type: "bool", default: true, label: "Show a notice" },
  { key: "speed", type: "choice", default: 1, options: ["slow", "fast"], label: "Speed" },
  { key: "mode", type: "choice", default: "b", options: ["a", "b"], label: "Mode" },
  { key: "title", type: "string", default: "City", max_len: 32, label: "Title" },
  { key: "broken", type: "int", default: "six", label: "Broken" },
  { type: "bool", default: false, label: "No key" },
];

test("a registry mod's declared settings read in the player's language, with defaults and bounds", () => {
  const s = settingsFromWire(wire, "pt-BR");
  assert.deepEqual(
    s.map((x) => x.key),
    ["interval_months", "show_toast", "speed", "mode", "title"],
    "an entry without a key or with a default of the wrong type is left out",
  );
  assert.equal(s[0].label, "Meses entre salvamentos");
  assert.equal(s[0].description, "How often the city is saved.");
  assert.deepEqual([s[0].type, s[0].default, s[0].min, s[0].max], ["int", 6, 1, 120]);
  assert.equal(settingsFromWire(wire, "de")[0].label, "Months between auto-saves", "no translation: the default text");
  assert.equal(s[2].default, "fast", "a choice's default by index is its option");
  assert.equal(s[3].default, "b", "a choice's default by name stays");
  assert.deepEqual([s[4].type, s[4].maxLen], ["text", 32], "the registry's string is the launcher's text");
  assert.equal(s[0].value, undefined, "a mod that is not installed has no saved value");
});

test("the browser preview installs a registry mod with the settings its page declares", () => {
  const f = fieldsFromWire(wire);
  assert.deepEqual(
    f.map((x) => [x.key, x.type, x.default]),
    [
      ["interval_months", "int", 6],
      ["show_toast", "bool", true],
      ["speed", "choice", 1],
      ["mode", "choice", 1],
      ["title", "text", "City"],
    ],
    "a choice's default is its index, as a manifest's is",
  );
  assert.deepEqual([f[0].label, f[0].labelI18n, f[0].description], ["Months between auto-saves", { "pt-BR": "Meses entre salvamentos" }, "How often the city is saved."]);
  assert.equal(f[4].type === "text" && f[4].maxLen, 32);
});

test("an installed mod's settings carry the saved values and translated choices", () => {
  const schema: Field[] = [
    { key: "on", label: "On", type: "bool", default: false },
    { key: "style", label: "Style", type: "choice", default: 0, options: ["Short", "Long"], choicesI18n: { "pt-BR": ["Curto", "Longo"] } },
  ];
  const s = settingsFromSchema(schema, { on: true }, "pt-BR");
  assert.equal(s[0].value, true);
  assert.equal(s[1].value, "Short", "a value not saved yet is the default");
  assert.deepEqual(s[1].options, [
    { value: "Short", label: "Curto" },
    { value: "Long", label: "Longo" },
  ]);
});

test("a setting's value reads as words: On or Off, a choice's label", () => {
  const onOff = (on: boolean) => (on ? "Ligado" : "Desligado");
  assert.equal(settingText({ type: "bool" }, true, onOff), "Ligado");
  assert.equal(settingText({ type: "bool" }, false, onOff), "Desligado");
  assert.equal(settingText({ type: "choice", options: [{ value: "fast", label: "Rápido" }] }, "fast", onOff), "Rápido");
  assert.equal(settingText({ type: "int" }, 6, onOff), "6");
});

test("a mod detail keeps what the registry declares and nothing else", () => {
  const d = readModDetail({ slug: "autosave", latest_version: "0.0.1", settings_schema: [wire[0], null, 3], license: " MIT ", breaks_original_saves: true });
  assert.deepEqual(d, {
    version: "0.0.1",
    settings: [wire[0]],
    license: "MIT",
    breaksOriginalSaves: true,
    compatibilityReason: null,
    readme: {},
    quality: null,
    checklist: [],
    stats: null,
    versions: [],
  });
});

const remote = {
  slug: "autosave",
  id: "autosave",
  name: "Auto-Save",
  summary: "Saves the city.",
  kind: "native",
  format: "avenue",
  type: "utilities",
  tags: ["saves"],
  authors: ["avenue"],
  downloads: 1200,
  likes: 34,
  iconUrl: "https://example.test/icon.png",
  version: "0.2.0",
  sha256: "ab",
  sizeBytes: 2048,
  api: "1",
  verified: true,
  securityWarning: null,
  creatorUsername: "avenue",
  creatorDisplayName: "Avenue team",
  creatorAvatarUrl: null,
  creatorProfileUrl: "https://example.test/u/avenue",
  creatorVerified: true,
  pageUrl: "https://example.test/mods/autosave",
  capabilities: ["save_city"],
  updatedAt: "2026-11-01T00:00:00Z",
  installedVersion: null,
  updateAvailable: false,
} as unknown as RegistryMod;

const installed = {
  id: "autosave",
  name: "Auto-Save",
  nameI18n: { "pt-BR": "Salvamento automático" },
  description: "Saves the open city every few game months.",
  version: "0.1.0",
  authors: ["Avenue"],
  kind: "native",
  accessKind: "native",
  capabilities: ["save_city"],
  origin: "builtIn",
  curated: true,
  api: "1",
  dependencies: {},
  conflicts: [],
  schema: [{ key: "interval_months", label: "Months", type: "int", default: 6, min: 1, max: 120 }],
  values: { interval_months: 12 },
  source: { type: "linked" },
} as unknown as ModInfo;

const detail = readModDetail({ slug: "autosave", latest_version: "0.2.0", settings_schema: wire, license: "MIT" });

test("a registry mod's page: the listing's facts and the declared settings, nothing installed", () => {
  const loading = modPageModel({ installed: null, remote, detail: undefined, lang: "en" });
  assert.equal(loading.settings, null, "settings are unknown until the registry page answers");
  const m = modPageModel({ installed: null, remote, detail, lang: "en" });
  assert.equal(m.name, "Auto-Save");
  assert.equal(m.description, "Saves the city.");
  assert.equal(m.version, "0.2.0");
  assert.equal(m.update, null);
  assert.deepEqual([m.downloads, m.likes, m.license, m.verified], [1200, 34, "MIT", true]);
  assert.equal(m.creator?.name, "Avenue team");
  assert.equal(m.settings?.length, 5);
  assert.equal(m.settings?.[0].value, undefined);
});

test("an installed mod that the registry lists: its own texts and values, the registry's facts", () => {
  const m = modPageModel({ installed, remote, detail, lang: "pt-BR" });
  assert.equal(m.name, "Salvamento automático");
  assert.equal(m.description, "Saves the open city every few game months.");
  assert.equal(m.version, "0.1.0");
  assert.equal(m.update, "0.2.0", "a newer registry version is offered");
  assert.deepEqual(
    m.settings?.map((s) => [s.key, s.value]),
    [["interval_months", 12]],
    "the installed schema and saved values win over what the registry declares",
  );
  assert.deepEqual([m.downloads, m.tags, m.creator?.name, m.license], [1200, ["saves"], "Avenue team", "MIT"]);
});

test("an installed mod the registry does not list: what it has, and empty where it has nothing", () => {
  const m = modPageModel({ installed, remote: null, detail: null, lang: "en" });
  assert.deepEqual([m.downloads, m.likes, m.creator, m.pageUrl, m.license, m.update], [null, null, null, null, null, null]);
  assert.deepEqual(m.tags, []);
  assert.equal(m.verified, true, "a built-in mod is verified");
  assert.deepEqual(m.authors, ["Avenue"]);
  assert.equal(m.settings?.[0].value, 12);
});
