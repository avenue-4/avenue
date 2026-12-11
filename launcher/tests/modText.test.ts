// Behaviour: a mod's name, summary, setting labels and choice labels show in the player's language when the
// backend found a translation (inline in `mod.toml` or in `locales/<lang>.toml`): the exact locale tag first, then
// the same language (`pt` for `pt-BR`), then the `mod.toml` text. A choice keeps saving its option, whatever label
// is shown. The Mods page and the settings modal draw these texts.
// Why: translations live in separate locale files so translators never touch `mod.toml`; a window that ignored
// them showed English to every player, and one that saved the translated label broke the mod's settings.

import assert from "node:assert/strict";
import { test } from "node:test";

import { choiceLabels, localized, modName, modSummary } from "../src/modText";
import type { Field, PackageManifest } from "../src/types";
import { launcherFile } from "./source";

const mod = {
  id: "report",
  name: "Monthly Report",
  description: "A report every month.",
  nameI18n: { "pt-BR": "Relatório Mensal", "zh-CN": "月报" },
  descriptionI18n: { "pt-BR": "Um relatório por mês.", de: "Ein Bericht pro Monat." },
} as unknown as PackageManifest & { description: string };

const style: Field & { type: "choice" } = {
  key: "style",
  label: "Style",
  type: "choice",
  default: 0,
  options: ["Short", "Long"],
  choicesI18n: { "pt-BR": ["Curto", "Longo"], de: ["Short", "Lang"] },
};

test("the mod's name and summary follow the player's language, else mod.toml's", () => {
  assert.equal(modName(mod, "pt-BR"), "Relatório Mensal");
  assert.equal(modName(mod, "pt"), "Relatório Mensal", "the same language");
  assert.equal(modName(mod, "zh-CN"), "月报");
  assert.equal(modName(mod, "de"), "Monthly Report", "de has no name: the mod.toml one");
  assert.equal(modSummary(mod, "de"), "Ein Bericht pro Monat.");
  assert.equal(modSummary(mod, "pt-BR"), "Um relatório por mês.");
  assert.equal(modSummary(mod, "es"), "A report every month.");
  const plain = { name: "Plain", description: "No translations." } as unknown as PackageManifest & { description: string };
  assert.deepEqual([modName(plain, "pt-BR"), modSummary(plain, "pt-BR")], ["Plain", "No translations."]);
});

test("a choice shows its labels in the player's language and saves its option", () => {
  assert.deepEqual(choiceLabels(style, "pt-BR"), ["Curto", "Longo"]);
  assert.deepEqual(choiceLabels(style, "de"), ["Short", "Lang"]);
  assert.deepEqual(choiceLabels(style, "ru"), ["Short", "Long"], "no translation: the options");
  assert.deepEqual(choiceLabels({ ...style, choicesI18n: { "pt-BR": ["Só um"] } }, "pt-BR"), ["Short", "Long"], "a list of the wrong length is not trusted");
  assert.deepEqual(style.options, ["Short", "Long"], "the options themselves never change");
});

test("a locale is matched by its tag, then by its language", () => {
  assert.equal(localized({ "pt-BR": "a", pt: "b" }, "pt-br", "x"), "a", "the exact tag in any case");
  assert.equal(localized({ "pt-PT": "c" }, "pt-BR", "x"), "c", "the same language");
  assert.equal(localized({ es: "d" }, "pt-BR", "x"), "x");
  assert.equal(localized(undefined, "pt-BR", "x"), "x");
});

test("the Mods page and the settings modal draw these texts", () => {
  const view = launcherFile("src/views/ModsView.tsx");
  assert.match(view, /modName\(m, lang\)/);
  assert.match(view, /modSummary\(m, lang\)/);
  const modal = launcherFile("src/components/ModSettingsModal.tsx");
  assert.match(modal, /choiceLabels\(f, lang\)/);
  assert.match(modal, /modName\(mod, lang\)/);
  assert.match(modal, /value: o, label: labels\[i\]/, "the option is the value, the translation only its label");
  assert.doesNotMatch(modal, /export function localized/, "one copy of the locale rule");
});
