// Console: the engine's output and the launcher's own lines, streamed live (`avenue://log`). Each line carries a
// level (`logs::classify`) and a subsystem: the view filters by level (Info+ by default, so debug chatter such as
// radio traces stays out of the way), searches the text, follows the newest line and copies what it shows.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";

import { Button, PageHeader, SearchInput, Segmented, Status, cx, useToast } from "../components/ui";
import { useT } from "../i18n";
import { uptime, useLauncher } from "../state";
import { filterLogs, levelCounts, pillCounts, type LevelFilter } from "../logFilter";
import type { LogLevel, LogLine } from "../types";

export function ConsoleView() {
  const { logs, game, clearLogs } = useLauncher();
  const toast = useToast();
  const { t, tn } = useT();
  const [q, setQ] = useState("");
  const [filter, setFilter] = useState<LevelFilter>("info");
  const [follow, setFollow] = useState(true);
  const [now, setNow] = useState(Date.now());
  const box = useRef<HTMLDivElement>(null);

  const shown = useMemo(() => filterLogs(logs, filter, q), [logs, q, filter]);
  const counts = useMemo(() => levelCounts(logs), [logs]);
  const pills = useMemo(() => pillCounts(logs), [logs]);

  useEffect(() => {
    if (follow && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [shown, follow]);

  useEffect(() => {
    if (!game.running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [game.running]);

  const copy = () => navigator.clipboard.writeText(shown.map(fmt).join("\n")).then(() => toast("ok", tn("console.copied", shown.length)));

  return (
    <div className="flex h-[calc(100vh-96px)] flex-col">
      <PageHeader
        title={t("nav.console")}
        subtitle={
          game.running ? (
            <span>
              <Status tone="ok" dot>
                {t("play.running")}
              </Status>{" "}
              · {t("play.pid", { pid: String(game.pid ?? "") })} · <span className="tabular-nums">{uptime(game.startedAt, now)}</span>
            </span>
          ) : game.exitCode !== null ? (
            t("console.exited", { code: String(game.exitCode) })
          ) : (
            t("console.idle")
          )
        }
      />
      <div className="mb-3 flex items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <SearchInput value={q} onChange={setQ} placeholder={t("console.filter")} />
          <Segmented<LevelFilter>
            label={t("console.levels")}
            value={filter}
            onChange={setFilter}
            options={[
              { value: "all", label: <PillLabel text={t("console.all")} n={pills.all} /> },
              { value: "info", label: <PillLabel text={t("console.level_info")} n={pills.info} /> },
              { value: "warn", label: <PillLabel text={t("console.level_warn")} n={pills.warn} /> },
              { value: "errors", label: <PillLabel text={t("console.level_errors")} n={pills.errors} alarm={counts.danger > 0} /> },
            ]}
          />
        </div>
        <div className="flex items-center gap-1">
          <Button size="sm" variant={follow ? "secondary" : "ghost"} onClick={() => setFollow((f) => !f)} title={t("console.follow_title")}>
            {t("console.follow")}
          </Button>
          <Button size="sm" variant="ghost" onClick={copy} disabled={!shown.length}>
            {t("common.copy")}
          </Button>
          <Button size="sm" variant="ghost" onClick={clearLogs} disabled={!logs.length}>
            {t("console.clear")}
          </Button>
        </div>
      </div>
      <div
        ref={box}
        onScroll={(e) => {
          const el = e.currentTarget;
          const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
          if (atBottom !== follow) setFollow(atBottom);
        }}
        className="panel min-h-0 flex-1 overflow-auto bg-rail py-2 font-mono text-[11.5px] leading-[1.6]"
        data-selectable
      >
        {shown.length === 0 ? (
          <div className="flex h-full items-center justify-center text-xs text-ink-3">{logs.length ? t("console.no_match") : t("console.empty")}</div>
        ) : (
          shown.map((l, i) => (
            <div
              key={i}
              className={cx(
                "flex items-baseline gap-3 border-l-2 px-4 hover:bg-raised",
                l.level === "danger" ? "border-[#ff3b55] bg-[#c8102e]/[0.13]" : l.level === "error" ? "border-red/40 bg-red/[0.04]" : "border-transparent",
              )}
            >
              <span className="shrink-0 text-ink-3 tabular-nums select-none">{hms(l.ts)}</span>
              <LevelBadge level={l.level} />
              <span className="w-[13ch] shrink-0 truncate text-ink-3 select-none" title={l.target}>
                [{l.target}]
              </span>
              <span className={cx("min-w-0 break-all whitespace-pre-wrap", MESSAGE_TONE[l.level])}>{highlight(l.message, q)}</span>
            </div>
          ))
        )}
      </div>
      <div className="mt-2 flex justify-between text-[10px] text-ink-3">
        <span>{tn("console.shown", logs.length, { shown: shown.length })}</span>
        <span>{t("console.keeps", { n: 5000 })}</span>
      </div>
    </div>
  );
}

/** A filter pill's name and how many lines it shows; the count turns crimson while a danger line is in the log. */
function PillLabel({ text, n, alarm = false }: { text: string; n: number; alarm?: boolean }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      {text}
      {n > 0 && (
        <span className={cx("rounded-[3px] px-1 text-[10px] tabular-nums", alarm ? "bg-[#c8102e] font-semibold text-white" : "bg-white/[0.06] text-ink-3")}>
          {n}
        </span>
      )}
    </span>
  );
}

/** Badge look per level: muted debug, slate-blue info, amber warn, red error, a solid crimson pill for danger. */
const BADGE: Record<LogLevel, string> = {
  debug: "border-white/10 text-ink-3",
  info: "border-[#7fa3c9]/30 bg-[#7fa3c9]/[0.08] text-[#9dbbdb]",
  warn: "border-warn/35 bg-warn/[0.10] text-warn",
  error: "border-red/45 bg-red/[0.12] text-red-hi",
  danger: "border-[#ff3b55] bg-[#c8102e] text-white shadow-[0_0_0_1px_rgb(200_16_46/0.35)]",
};

const MESSAGE_TONE: Record<LogLevel, string> = {
  debug: "text-ink-3",
  info: "text-ink-2",
  warn: "text-warn",
  error: "text-red-hi",
  danger: "font-medium text-ink",
};

function LevelBadge({ level }: { level: LogLevel }) {
  return (
    <span
      className={cx(
        "inline-block w-[7ch] shrink-0 rounded-[3px] border text-center text-[9.5px] leading-[15px] font-semibold tracking-wider select-none",
        BADGE[level],
      )}
    >
      {level.toUpperCase()}
    </span>
  );
}

const pad = (n: number) => String(n).padStart(2, "0");
/** `HH:MM:SS`, 24-hour, local time. */
const hms = (ts: number) => {
  const d = new Date(ts);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
};
/** One line as copied: ISO time, level, subsystem, message. */
const fmt = (l: LogLine) => `${new Date(l.ts).toISOString()} ${l.level.toUpperCase().padEnd(6)} [${l.target}] ${l.message}`;

function highlight(text: string, q: string) {
  const needle = q.trim();
  if (!needle) return text;
  const i = text.toLowerCase().indexOf(needle.toLowerCase());
  if (i < 0) return text;
  return (
    <>
      {text.slice(0, i)}
      <mark className="rounded-sm bg-brand/30 text-ink">{text.slice(i, i + needle.length)}</mark>
      {text.slice(i + needle.length)}
    </>
  );
}
