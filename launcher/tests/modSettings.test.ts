// Behaviour: a float setting whose range is unbounded (the type's limits, as the backend sends a field declared
// without min/max or inferred from a config file) steps by a finite amount, so + and - move the value; and the
// settings modal's draft survives a refreshed mods list: the same mod keeps the player's unsaved edits (fields they
// did not touch follow new saved values), another mod starts from its own saved values.
// Why: the step was a hundredth of `f64::MAX - f64::MIN`, which is Infinity: + and - sent `value ± Infinity`, which
// the stepper pins to a limit of the type (and a step without decimals rounds every typed float to a whole number),
// silently replacing the player's value. And every refresh (an automatic mod update, a profile save) brought a new
// `mod` object, and the modal reset its draft on that, so a background refresh threw away what the player was typing.

import "./setup";

import assert from "node:assert/strict";
import { test } from "node:test";

import { fieldStep, nextDraft } from "../src/modSettings";
import type { Field, ModInfo } from "../src/types";
import { launcherFile } from "./source";

const unbounded: Field = { type: "float", key: "scale", label: "Scale", default: 1.5, min: -Number.MAX_VALUE, max: Number.MAX_VALUE } as Field;

test("an unbounded float steps by a finite amount", () => {
  const step = fieldStep(unbounded);
  assert.ok(Number.isFinite(step) && step > 0, `step ${step}`);
  // The modal's stepper keeps `value ± step` inside [min, max]: a finite step moves the value, Infinity pins it.
  const clamp = (v: number) => Math.min(Number.MAX_VALUE, Math.max(-Number.MAX_VALUE, v));
  assert.notEqual(clamp(1.5 + step), Number.MAX_VALUE, "+ moves the value, not to the type's limit");
  assert.notEqual(clamp(1.5 + step), 1.5, "+ moves the value");
  assert.notEqual(clamp(1.5 - step), 1.5, "- moves the value");
  assert.ok(String(step).includes("."), "a fractional step, so a typed float keeps its decimals");
  assert.equal(fieldStep({ ...unbounded, min: 0, max: 10 } as Field), 0.1, "a bounded float still steps by a hundredth of its range");
  assert.equal(fieldStep({ ...unbounded, default: 2000 } as Field), 20, "a large value steps by a hundredth of itself");
  assert.equal(fieldStep({ type: "int", key: "n", label: "N", default: 3, min: 0, max: 9 } as Field), 1, "an int steps by one");
});

test("the settings modal steps with fieldStep, never by a raw hundredth of the range", () => {
  const modal = launcherFile("src/components/ModSettingsModal.tsx");
  assert.match(modal, /const step = fieldStep\(f\);/);
  assert.doesNotMatch(modal, /\(f\.max - f\.min\) \/ 100/, "the Infinity step is gone");
});

const mod = (id: string, values: ModInfo["values"]): ModInfo => ({ id, values }) as unknown as ModInfo;

test("a refreshed list keeps the player's unsaved edits", () => {
  const saved = mod("roads", { lanes: 2, speed: 1.0 });
  const draft = { lanes: 4, speed: 1.0 };
  assert.deepEqual(nextDraft(draft, saved, mod("roads", { lanes: 2, speed: 1.0 })), draft, "same mod, same values: kept");
  assert.deepEqual(
    nextDraft(draft, saved, mod("roads", { lanes: 2, speed: 1.5 })),
    { lanes: 4, speed: 1.5 },
    "an edited field stays; an untouched one follows the new saved value",
  );
  assert.deepEqual(nextDraft(draft, saved, mod("trains", { cars: 3 })), { cars: 3 }, "another mod starts from its values");
  assert.deepEqual(nextDraft({}, null, saved), { lanes: 2, speed: 1.0 }, "opening the modal starts from the saved values");
  assert.deepEqual(nextDraft(draft, saved, null), {}, "closed: nothing kept");
});

test("the settings modal's draft follows a refreshed mod through nextDraft", () => {
  const modal = launcherFile("src/components/ModSettingsModal.tsx");
  assert.match(modal, /setDraft\(\(draft\) => nextDraft\(draft, shown\.current, mod\)\);\s*shown\.current = mod;/);
  assert.doesNotMatch(modal, /if \(mod\) setDraft\(\{ \.\.\.mod\.values \}\);/, "a refresh no longer resets the draft");
});
