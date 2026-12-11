// Behaviour: the Console's level pills each show their level and every more serious one (All: DEBUG and up, Info:
// INFO and up, the default; Warnings: WARN, ERROR, DANGER; Errors: ERROR and DANGER), the search matches the text
// or the subsystem in any case on top of the level, and each pill counts the lines it would show. The Console
// view draws from these functions.
// Why: radio and mod traces flood the log at DEBUG; a filter that hid an ERROR or a DANGER line, or a count that
// disagreed with the list, sent players hunting for a crash the Console did not show.

import assert from "node:assert/strict";
import { test } from "node:test";

import { LOG_RANK, MIN_RANK, filterLogs, levelCounts, pillCounts, type LevelFilter } from "../src/logFilter";
import type { LogLevel, LogLine } from "../src/types";
import { launcherFile } from "./source";

const line = (level: LogLevel, message: string, target = "engine"): LogLine => ({
  stream: "stdout",
  line: `[${level.toUpperCase()}] [${target}] ${message}`,
  ts: 0,
  level,
  target,
  message,
});

const LOG: LogLine[] = [
  line("debug", "tuning station 3", "radio"),
  line("info", "city loaded"),
  line("warn", "texture missing", "render"),
  line("error", "save failed"),
  line("danger", "panic in the simulator", "sim"),
  line("debug", "frame 120"),
  line("info", "mods: 3 on", "mods"),
];

const levels = (ls: LogLine[]) => ls.map((l) => l.level);

test("each pill shows its level and every more serious one", () => {
  const want: Record<LevelFilter, LogLevel[]> = {
    all: ["debug", "info", "warn", "error", "danger", "debug", "info"],
    info: ["info", "warn", "error", "danger", "info"],
    warn: ["warn", "error", "danger"],
    errors: ["error", "danger"],
  };
  for (const [filter, expected] of Object.entries(want) as [LevelFilter, LogLevel[]][]) {
    assert.deepEqual(levels(filterLogs(LOG, filter, "")), expected, filter);
  }
  assert.deepEqual(Object.entries(LOG_RANK).sort((a, b) => a[1] - b[1]).map(([l]) => l), ["debug", "info", "warn", "error", "danger"]);
  assert.deepEqual(MIN_RANK, { all: 0, info: 1, warn: 2, errors: 3 });
});

test("the search matches the text or the subsystem in any case, within the level", () => {
  assert.deepEqual(filterLogs(LOG, "all", "  RADIO ").map((l) => l.message), ["tuning station 3"], "the subsystem, any case");
  assert.deepEqual(filterLogs(LOG, "info", "radio"), [], "a DEBUG line stays hidden under Info");
  assert.deepEqual(filterLogs(LOG, "warn", "Save").map((l) => l.message), ["save failed"]);
  assert.deepEqual(filterLogs(LOG, "errors", "texture"), [], "a WARN line is not an error");
  assert.deepEqual(levels(filterLogs(LOG, "errors", "PANIC")), ["danger"]);
  assert.equal(filterLogs(LOG, "all", "   ").length, LOG.length, "a blank search matches everything");
});

test("each pill counts the lines it would show", () => {
  assert.deepEqual(levelCounts(LOG), { debug: 2, info: 2, warn: 1, error: 1, danger: 1 });
  const pills = pillCounts(LOG);
  for (const filter of Object.keys(MIN_RANK) as LevelFilter[]) {
    assert.equal(pills[filter], filterLogs(LOG, filter, "").length, filter);
  }
  assert.deepEqual(pillCounts([]), { all: 0, info: 0, warn: 0, errors: 0 });
});

test("the Console filters and counts through these functions", () => {
  const src = launcherFile("src/views/ConsoleView.tsx");
  assert.match(src, /filterLogs\(logs, filter, q\)/);
  assert.match(src, /pillCounts\(logs\)/);
  assert.doesNotMatch(src, /const RANK/, "no second copy of the level order");
});
