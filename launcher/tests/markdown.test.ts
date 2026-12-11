// Behaviour: a mod's page in the launcher shows the mod's README as the website does (headings, paragraphs, lists,
// tables, code, emphasis, links) in the player's language, without ever setting HTML: a raw tag in the README shows
// as text around it, an image as its alt text, and only an http(s) link is a link, opened in the system browser
// through the host. The registry's page brings the README, the Quality Score checklist, the 30-day stats and the
// versions; what is missing or malformed reads as empty, so the page hides that tab.
// Why: the launcher's mod page had none of the website's tabs, and a README is text from a mod's author.

import "./setup";

import assert from "node:assert/strict";
import { test } from "node:test";

import { h } from "preact";
import { render } from "preact-render-to-string";

import { Markdown, parseMarkdown, safeUrl } from "../src/markdown";
import { pickReadme, readModDetail } from "../src/modPage";

const html = (source: string, title?: string) => render(h(Markdown, { source, title, onOpenUrl: () => {} }));

test("a README's blocks read as the website renders them", () => {
  const out = parseMarkdown(
    [
      "# Auto-Save",
      "",
      "Saves the open city every few",
      "game months.",
      "",
      "## Settings",
      "",
      "| Setting | Default | |",
      "|---|:---:|---|",
      "| `interval_months` | 6 | months between saves |",
      "",
      "- one",
      "- two",
      "  still two",
      "",
      "1. first",
      "2. second",
      "",
      "> quoted",
      "",
      "```toml",
      "[mod]",
      'id = "x"',
      "```",
      "---",
    ].join("\n"),
  );
  assert.deepEqual(
    out.map((b) => b.t),
    ["heading", "paragraph", "heading", "table", "list", "list", "quote", "code", "rule"],
  );
  assert.deepEqual(out[1], { t: "paragraph", text: "Saves the open city every few\ngame months." });
  assert.deepEqual(out[3], { t: "table", align: [null, "center", null], head: ["Setting", "Default", ""], rows: [["`interval_months`", "6", "months between saves"]] });
  const ul = out[4];
  assert.ok(ul.t === "list" && !ul.ordered && ul.items.length === 2);
  assert.deepEqual(ul.items[1], [{ t: "paragraph", text: "two\nstill two" }]);
  assert.deepEqual(out[7], { t: "code", lang: "toml", text: '[mod]\nid = "x"' });
});

test("the README never sets HTML: tags, scripts and unsafe links stay text", () => {
  const out = html('Hi <img src=x onerror="alert(1)"> <script>alert(2)</script> [bad](javascript:alert(3)) ![logo](https://x.dev/a.png) **bold** _em_ `<b>`');
  assert.ok(!out.includes("<img"), out);
  assert.ok(!out.includes("<script"), out);
  assert.ok(!out.includes("javascript:"), out);
  assert.ok(out.includes("<span>bad</span>"), out);
  assert.ok(out.includes('<a href="https://x.dev/a.png" title="https://x.dev/a.png">logo</a>'), out);
  assert.ok(out.includes("<strong>bold</strong>") && out.includes("<em>em</em>"), out);
  assert.ok(out.includes("<code>&lt;b></code>"), out);
});

test("only an absolute http(s) address is a link", () => {
  assert.equal(safeUrl("https://avenue4.dev/mods"), "https://avenue4.dev/mods");
  assert.equal(safeUrl("http://example.com"), "http://example.com");
  for (const bad of ["javascript:alert(1)", "file:///etc/passwd", "docs/README.md", "#install", "data:text/html,x", "avenue://install/x/1"]) assert.equal(safeUrl(bad), null, bad);
});

test("a first heading that repeats the mod's name is left out, any other stays", () => {
  assert.ok(!html("# Auto-Save\n\nText.", "Auto-Save").includes("<h2>Auto-Save</h2>"));
  assert.ok(html("# Getting started\n\nText.", "Auto-Save").includes("<h2>Getting started</h2>"));
});

test("the README in the player's language, else its base language, else English, else the first", () => {
  const r = { en: "EN", "pt-BR": "PT", de: "DE" };
  assert.deepEqual(pickReadme(r, "pt-BR"), { lang: "pt-BR", text: "PT" });
  assert.deepEqual(pickReadme({ en: "EN", pt: "PT" }, "pt-BR"), { lang: "pt", text: "PT" });
  assert.deepEqual(pickReadme(r, "ru"), { lang: "en", text: "EN" });
  assert.deepEqual(pickReadme({ de: "DE" }, "ru"), { lang: "de", text: "DE" });
  assert.equal(pickReadme({}, "en"), null);
});

test("the registry page brings the README, quality, stats and versions; malformed parts read as empty", () => {
  const d = readModDetail({
    latest_version: "0.2.0",
    readme: { en: "# A", "pt-BR": "  ", ru: 7 },
    quality: { score: 85, max: 100, good_code_quality: true },
    quality_checklist: [{ key: "readme", state: "pass", earned: 25, max: 25, points: true }, { key: "scan_clean", state: "weird", points: false }, "junk"],
    stats: { views: 12, series_30d: { days: ["2026-12-01", "2026-12-02"], downloads: [3, "x"], stars: [1] } },
    versions: [{ version: "0.2.0", verified: true, created_at: "2026-12-02T10:00:00Z", size_bytes: 2625, sha256: "ab", downloads: 4 }, { verified: true }],
  });
  assert.deepEqual(d.readme, { en: "# A" });
  assert.deepEqual(d.quality, { score: 85, max: 100, good: true });
  assert.deepEqual(d.checklist, [
    { key: "readme", state: "pass", earned: 25, max: 25, points: true },
    { key: "scan_clean", state: "unknown", earned: 0, max: 0, points: false },
  ]);
  assert.deepEqual(d.stats, { views: 12, days: ["2026-12-01", "2026-12-02"], downloads: [3, 0], stars: [1, 0] });
  assert.deepEqual(d.versions, [{ version: "0.2.0", verified: true, createdAt: "2026-12-02T10:00:00Z", sizeBytes: 2625, sha256: "ab", downloads: 4 }]);

  const empty = readModDetail({ latest_version: "0.1.0" });
  assert.deepEqual([empty.readme, empty.quality, empty.checklist, empty.stats, empty.versions], [{}, null, [], null, []]);
});
