// Behaviour: a page that throws while rendering is replaced by the boundary's fallback (with the error's text), the
// rest of the window keeps rendering, and a page that renders fine is shown as it is. App wraps the current page in
// one boundary (reset when the player opens another page) and main.tsx wraps the whole window in another.
// Why: there was no error boundary anywhere, so one bad value (a saved Discover sort, a registry date) threw during
// render and Preact unmounted the whole window: a blank launcher until it was restarted, and again on every visit.

import "./setup";

import assert from "node:assert/strict";
import { test } from "node:test";

import { h, options } from "preact";
import { render } from "preact-render-to-string";

import { ErrorBoundary } from "../src/components/ErrorBoundary";
import { launcherFile } from "./source";

(options as { errorBoundaries?: boolean }).errorBoundaries = true;

function Broken(): never {
  throw new Error("Invalid time value");
}

const fallback = (error: unknown) => h("p", { role: "alert" }, `failed: ${error instanceof Error ? error.message : String(error)}`);

test("a page that throws shows the fallback, and the rest still renders", (t) => {
  t.mock.method(console, "error", () => {});
  const html = render(h("div", null, h("nav", null, "rail"), h(ErrorBoundary, { fallback }, h(Broken, null))));
  assert.match(html, /<nav>rail<\/nav>/);
  assert.match(html, /<p role="alert">failed: Invalid time value<\/p>/);
});

test("a page that renders fine is shown as it is", () => {
  assert.equal(render(h(ErrorBoundary, { fallback }, h("main", null, "Discover"))), "<main>Discover</main>");
});

test("App and main.tsx wrap the pages and the window in a boundary", () => {
  assert.match(launcherFile("src/App.tsx"), /<ErrorBoundary resetKey=\{view\}[\s\S]*?>\s*<Page \/>\s*<\/ErrorBoundary>/);
  assert.match(launcherFile("src/main.tsx"), /<ErrorBoundary[\s\S]*<App \/>[\s\S]*<\/ErrorBoundary>/);
});
