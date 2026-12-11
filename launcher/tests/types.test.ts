// Behaviour: for every type the commands send (`src-tauri/tests/fixtures/ui_types.json`, made by the Rust test
// `ui_types_tests`), `src/types.ts` declares each field Rust sends, and Rust sends each field `types.ts` requires.
// Why: the window reads these objects by field name; a field renamed on one side only arrives as `undefined`.

import assert from "node:assert/strict";
import { test } from "node:test";

import { launcherFile, tsInterfaces } from "./source";

const fixture = JSON.parse(launcherFile("src-tauri/tests/fixtures/ui_types.json")) as Record<string, Record<string, unknown>>;
const interfaces = tsInterfaces(launcherFile("src/types.ts"));

test("types.ts and the commands agree on every field", () => {
  assert.ok(Object.keys(fixture).length >= 19, "the fixture covers the types the window reads");
  const problems: string[] = [];
  for (const [name, sample] of Object.entries(fixture)) {
    const fields = interfaces.get(name);
    if (!fields) {
      problems.push(`${name}: no interface in types.ts`);
      continue;
    }
    const sent = Object.keys(sample);
    for (const k of sent) if (!fields.has(k)) problems.push(`${name}.${k}: sent, not declared in types.ts`);
    for (const [k, f] of fields) if (!f.optional && !sent.includes(k)) problems.push(`${name}.${k}: required by types.ts, never sent`);
  }
  assert.deepEqual(problems, []);
});

test("the reader of this test sees a renamed field", () => {
  const read = tsInterfaces("export interface A {\n  /** doc: x */\n  sizeBytes: number;\n  nested: { inner: string };\n  maybe?: string | null;\n}\ninterface B extends A {\n  extra: boolean;\n}\n");
  assert.deepEqual([...read.get("B")!.keys()], ["sizeBytes", "nested", "maybe", "extra"]);
  assert.equal(read.get("A")!.get("maybe")!.optional, true);
  assert.ok(!read.get("A")!.has("size_bytes") && !read.get("A")!.has("inner"));
});
