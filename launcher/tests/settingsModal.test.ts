// Behaviour: a mod's settings open in a centred modal over a dimmed window, wherever they open from (the Settings
// key of a Mods row, the mod page's "Edit settings" key, a setting on the mod page). The header (name, version,
// "unsaved") and the footer (the settings file, Reset to defaults, Cancel, Save) stay put and only the list of
// settings scrolls, so a mod with dozens of settings fits the window. Defaults read as words, a number has the − and
// + keys around its field (never a native number field), and a locked profile shows the values without letting them
// change. Escape, the backdrop and the close key ask before unsaved changes are dropped.
// Why: the owner wants the settings in a modal, not a side drawer; a long list must not push the Save key out of
// the window, and a stray Escape must not throw away what the player typed.

import "./setup";

import assert from "node:assert/strict";
import { test } from "node:test";

import { h } from "preact";
import { render } from "preact-render-to-string";

import { ModSettingsModal, unsavedKeys } from "../src/components/ModSettingsModal";
import { LauncherCtx, type Launcher } from "../src/state";
import type { ModInfo } from "../src/types";
import { launcherFile } from "./source";

const FILE = "/Users/you/Library/Application Support/dev.avenue4.launcher/ModSettings/autosave.toml";

const mod = {
  id: "autosave",
  name: "Auto-Save",
  version: "0.1.0",
  authors: ["Avenue"],
  kind: "native",
  accessKind: "native",
  capabilities: [],
  curated: true,
  dependencies: {},
  conflicts: [],
  settingsIssues: [],
  schemaSource: "manifest",
  settingsFile: FILE,
  schema: [
    { key: "interval_months", label: "Months between auto-saves", type: "int", default: 6, min: 1, max: 120 },
    { key: "show_toast", label: "Show notification on auto-save", type: "bool", default: true },
    { key: "style", label: "Style", type: "choice", default: 0, options: ["short", "long"] },
  ],
  values: { interval_months: 12, show_toast: true, style: "short" },
} as unknown as ModInfo;

const modal = (readOnly?: string) =>
  render(
    h(
      LauncherCtx.Provider,
      { value: { modsProfile: "enhanced" } as unknown as Launcher },
      h(ModSettingsModal, { mod, onClose: () => {}, onSaved: () => {}, readOnly }),
    ),
  );

test("the settings open in a centred modal whose body alone scrolls", () => {
  const html = modal();
  assert.match(html, /class="fixed inset-0 z-\[90\] flex animate-fade-in items-center justify-center bg-black\/55 p-6"/, "a dimmed, centred backdrop");
  assert.match(html, /role="dialog" aria-modal="true" aria-labelledby="mod-settings-title"/);
  assert.match(html, /class="[^"]*\bflex max-h-full w-\[600px\] flex-col[^"]*"/, "no taller than the window");
  const body = html.indexOf("data-settings-body");
  assert.match(html.slice(html.lastIndexOf("<div", body), body), /min-h-0 flex-1 overflow-y-auto/, "the list of settings scrolls");
  assert.ok(html.indexOf("<header") < body && body < html.indexOf("<footer"), "header and footer stay outside the scrolling list");
  assert.match(html, /id="mod-settings-title"[^>]*>Auto-Save settings</);
});

test("the modal keeps what the drawer showed: defaults in words, changed marks, the stepper and the file", () => {
  const html = modal();
  assert.match(html, /Default On/, "a switch's default is On or Off, never true");
  assert.match(html, /Default 6 · 1 to 120/);
  assert.match(html, /title="Default: 6">changed</, "a value that is not the default is marked");
  assert.match(html, /role="spinbutton"/);
  assert.doesNotMatch(html, /type="number"/, "no native number field, so no spin buttons");
  assert.match(html, new RegExp(`title="${FILE}"`), "the whole path is the tooltip");
  assert.match(html, />\/ModSettings\/autosave\.toml</, "the file name is never cut");
  for (const key of ["Reset to defaults", "Cancel", "Save"]) assert.match(html, new RegExp(`>${key}<`));
  assert.doesNotMatch(html, /data-unsaved/, "nothing is unsaved when it opens");
});

test("a locked profile shows the values and lets nothing change", () => {
  const html = modal("Enhanced has its mods turned off");
  assert.match(html, /Enhanced has its mods turned off/);
  assert.match(html, /role="switch"[^>]*\sdisabled/);
  assert.match(html, /role="spinbutton"[^>]*\sdisabled/);
  assert.match(html, /<button[^>]*\sdisabled[^>]*><span class="key-face[^"]*">Save</);
});

test("unsaved changes are the settings whose draft is not the saved value", () => {
  assert.deepEqual(unsavedKeys(mod, { ...mod.values }), []);
  assert.deepEqual(unsavedKeys(mod, { ...mod.values, interval_months: 24 }), ["interval_months"]);
});

test("closing asks first when a change is not saved, and every host opens the modal", () => {
  const src = launcherFile("src/components/ModSettingsModal.tsx");
  assert.match(src, /const requestClose = \(\) => \(dirty && !readOnly \? setAsking\(true\) : onClose\(\)\);/);
  assert.match(src, /<Dialog[\s\S]*?onClose=\{requestClose\}/, "Escape and the backdrop go through the question");
  assert.match(src, /<IconButton label=\{t\("modsettings\.close"\)\} onClick=\{requestClose\}>/);
  assert.match(src, /<ConfirmDialog[\s\S]*?open=\{asking\}[\s\S]*?onConfirm=\{onClose\}/);
  for (const f of ["src/views/ModsView.tsx", "src/views/DiscoverView.tsx"]) {
    const view = launcherFile(f);
    assert.match(view, /<ModSettingsModal mod=/, f);
    assert.doesNotMatch(view, /ModSettingsDrawer/, f);
  }
  assert.doesNotMatch(launcherFile("src/index.css"), /drawer-in/, "the drawer's slide-in is gone");
});
