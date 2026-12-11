// The mod settings modal's model: how far a number field steps, and the draft the player edits.

import type { Field, ModInfo, Values } from "./types";

/** The widest range a float steps through by a hundredth of itself. */
const STEPPED_RANGE = 1e6;

/** A float's step: a hundredth of its range, at least 0.01. An unbounded range (the type's limits, sent for a field
 *  declared without min/max) or a huge one steps by a hundredth of the default instead, at least 0.01: a hundredth
 *  of `f64::MAX - f64::MIN` is Infinity, and `value + Infinity` lands on a limit of the type. */
function floatStep(min: number, max: number, def: number): number {
  const range = max - min;
  return Number.isFinite(range) && range <= STEPPED_RANGE ? Math.max(range / 100, 0.01) : Math.max(Math.abs(def) / 100, 0.01);
}

/** How far the − and + keys (and the slider) move a number setting: one for an int, `floatStep` for a float. */
export function fieldStep(f: Field): number {
  return f.type === "float" ? floatStep(f.min, f.max, f.default) : 1;
}

/** The draft after the modal's `mod` changed from `shown` (a refreshed list brings a new object for the same mod).
 *  Another mod (or a modal just opened) starts from its saved values; the same mod keeps every field the player
 *  edited, and the fields they did not touch follow the new saved values. Closed, nothing is kept. */
export function nextDraft(draft: Values, shown: ModInfo | null, mod: ModInfo | null): Values {
  if (!mod) return {};
  if (!shown || shown.id !== mod.id) return { ...mod.values };
  const next: Values = { ...mod.values };
  for (const [key, value] of Object.entries(draft)) {
    if (key in mod.values && value !== shown.values[key]) next[key] = value;
  }
  return next;
}
