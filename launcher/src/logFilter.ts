// The Console's level filter and search, apart from its drawing: which lines a filter shows and how many each
// filter pill counts.

import type { LogLevel, LogLine } from "./types";

/** The Console's level pills: everything, Info and above (the default), Warnings and above, Errors and Danger. */
export type LevelFilter = "all" | "info" | "warn" | "errors";

/** `logs::LogLevel`, from the least to the most serious. */
export const LOG_RANK: Record<LogLevel, number> = { debug: 0, info: 1, warn: 2, error: 3, danger: 4 };
/** The lowest rank each filter shows. */
export const MIN_RANK: Record<LevelFilter, number> = { all: 0, info: 1, warn: 2, errors: 3 };

/** The lines `filter` shows whose text or subsystem holds `query` (any case; blank matches every line). */
export function filterLogs(logs: readonly LogLine[], filter: LevelFilter, query: string): LogLine[] {
  const needle = query.trim().toLowerCase();
  const min = MIN_RANK[filter];
  return logs.filter((l) => LOG_RANK[l.level] >= min && (!needle || l.line.toLowerCase().includes(needle) || l.target.includes(needle)));
}

/** How many lines of each level the log holds. */
export function levelCounts(logs: readonly LogLine[]): Record<LogLevel, number> {
  const c: Record<LogLevel, number> = { debug: 0, info: 0, warn: 0, error: 0, danger: 0 };
  for (const l of logs) c[l.level] += 1;
  return c;
}

/** The count on each filter pill: the lines it would show, whatever the search. */
export function pillCounts(logs: readonly LogLine[]): Record<LevelFilter, number> {
  const c = levelCounts(logs);
  const problems = c.error + c.danger;
  return { all: logs.length, info: logs.length - c.debug, warn: c.warn + problems, errors: problems };
}
