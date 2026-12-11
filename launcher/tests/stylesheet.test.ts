// Behaviour: the launcher's `src/index.css` takes the design system from the shared package (`@avenue/ui/theme.css`),
// every stylesheet it imports by path is a file inside the launcher folder, and no stylesheet of the launcher points
// into the old website folder.
// Why: the shared UI stylesheet was imported from `../../website/static/`; once the website moved to its own
// repository that file was gone and `pnpm build` failed, so the launcher could not be built from this repository. A
// second copy of the theme inside the launcher drifted from the website's, so the tokens and keys now come from one
// package both apps import.

import assert from "node:assert/strict";
import { existsSync, readdirSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { test } from "node:test";

import { launcherFile } from "./source";

const imports = (css: string) => [...css.matchAll(/@import\s+"([^"]+)"/g)].map((m) => m[1]);

test("index.css imports the shared theme of @avenue/ui after tailwindcss", () => {
  const list = imports(launcherFile("src/index.css"));
  const tw = list.indexOf("tailwindcss");
  const theme = list.indexOf("@avenue/ui/theme.css");
  assert.ok(tw >= 0, "index.css imports tailwindcss");
  assert.ok(theme > tw, "index.css imports @avenue/ui/theme.css after tailwindcss");
  assert.ok(existsSync(join(process.cwd(), "node_modules/@avenue/ui/package.json")), "@avenue/ui is installed");
});

test("the stylesheets index.css imports by path are files of the launcher", () => {
  const root = process.cwd();
  for (const rel of imports(launcherFile("src/index.css")).filter((p) => p.startsWith("."))) {
    const file = resolve(join(root, "src"), rel);
    const inside = relative(root, file);
    assert.ok(!inside.startsWith("..") && dirname(file).startsWith(root), `${rel} leaves the launcher folder`);
    assert.ok(existsSync(file), `${rel} does not exist`);
  }
});

test("no stylesheet of the launcher points into the old website folder", () => {
  const sheets = readdirSync(join(process.cwd(), "src"), { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".css"));
  assert.ok(sheets.includes("index.css"), "src/index.css is found");
  const hits = sheets.filter((f) => /\.\.\/\.\.\/website\//.test(launcherFile(join("src", f))));
  assert.deepEqual(hits, []);
});
