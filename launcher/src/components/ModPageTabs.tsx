// The tabs of a mod's page, as the website draws them (avenue-web `components/mods/detail`): the tab bar, the Stats
// tab's numbers, its 30-day activity chart (inline SVG, a line over a faint area, one series at a time) and its
// Quality Score checklist (one card per check that answers yes or no), and the Versions tab's list.

import { useState } from "preact/hooks";

import { registryDay } from "../catalog";
import { useT, type Key } from "../i18n";
import type { PageStats, PageVersion, QualityRow, RegistryModDetail } from "../modPage";
import { formatBytes } from "../state";
import { Ico, Seal } from "./avenue-ui";
import { cx } from "./ui";

const locale = () => document.documentElement.lang || undefined;
const thousands = (n: number) => new Intl.NumberFormat(locale()).format(n);
const longDay = (d: string) => registryDay(d, locale());
const shortDay = (d: string) => registryDay(d, locale(), "short");

export type PageTab = "overview" | "versions" | "settings" | "stats";

/** The tab bar: one key per tab, the current one underlined; a count beside a tab that lists things. */
export function TabBar({ tabs, current, onPick }: { tabs: { id: PageTab; label: string; count?: number }[]; current: PageTab; onPick: (t: PageTab) => void }) {
  return (
    <div className="page-tabs" role="tablist" data-tabs>
      {tabs.map((t) => (
        <button
          key={t.id}
          type="button"
          role="tab"
          className="page-tab"
          aria-selected={t.id === current}
          onClick={() => onPick(t.id)}
          onKeyDown={(e) => {
            const i = tabs.findIndex((x) => x.id === t.id);
            const next = e.key === "ArrowRight" ? tabs[(i + 1) % tabs.length] : e.key === "ArrowLeft" ? tabs[(i - 1 + tabs.length) % tabs.length] : null;
            if (!next) return;
            e.preventDefault();
            onPick(next.id);
            (e.currentTarget.parentElement?.querySelector(`[data-tab="${next.id}"]`) as HTMLElement | null)?.focus();
          }}
          tabIndex={t.id === current ? 0 : -1}
          data-tab={t.id}
        >
          {t.label}
          {t.count !== undefined && <span className="page-tab-count">{t.count}</span>}
        </button>
      ))}
    </div>
  );
}

/** The page's numbers: views (all time), downloads and stars. */
export function StatsStrip({ stats, downloads, likes }: { stats: PageStats | null; downloads: number | null; likes: number | null }) {
  const { t } = useT();
  const cells: [Key, number | null, string][] = [
    ["modpage.views_label", stats?.views ?? null, "chart"],
    ["modpage.downloads_label", downloads, "download"],
    ["modpage.stars_label", likes, "star"],
  ];
  const shown = cells.filter(([, n]) => n !== null);
  if (!shown.length) return null;
  return (
    <dl className="stats-strip" data-stats-strip>
      {shown.map(([k, n, icon]) => (
        <div key={k}>
          <dt>
            <Ico name={icon} size={14} />
            {t(k)}
          </dt>
          <dd>{thousands(n!)}</dd>
        </div>
      ))}
    </dl>
  );
}

const WIDTH = 600;
const TOP = 6;
const HEIGHT = 120;
const f2 = (n: number) => n.toFixed(2);

/** A day series as a line through the middle of each day's slot and the area under it; the peak touches the top. */
function linePaths(values: number[]) {
  const n = values.length;
  const slot = WIDTH / Math.max(n, 1);
  const peak = Math.max(0, ...values);
  const xs = values.map((_, i) => (i + 0.5) * slot);
  const ys = values.map((v) => (peak ? HEIGHT - ((HEIGHT - TOP) * v) / peak : HEIGHT));
  const line = xs.map((x, i) => `${i ? "L" : "M"}${f2(x)},${f2(ys[i])}`).join(" ");
  const area = n ? `${line} L${f2(xs[n - 1])},${HEIGHT} L${f2(xs[0])},${HEIGHT} Z` : "";
  return { slot, xs, ys, line, area, peak };
}

/** The first day, a third, two thirds and the last. */
const ticks = (n: number) => (n ? [...new Set([0, Math.floor(n / 3), Math.floor((2 * n) / 3), n - 1])].sort((a, b) => a - b) : []);

const SERIES = [
  { key: "downloads", label: "modpage.downloads_label", day: "chart.day_downloads", sum: "chart.sum_downloads", empty: "chart.empty_downloads" },
  { key: "stars", label: "modpage.stars_label", day: "chart.day_stars", sum: "chart.sum_stars", empty: "chart.empty_stars" },
] as const;

/** Downloads and new stars per UTC day over the last 30 days, one series at a time. */
export function ActivityChart({ stats }: { stats: PageStats }) {
  const { t, tn } = useT();
  const [on, setOn] = useState<(typeof SERIES)[number]["key"]>("downloads");
  const spec = SERIES.find((s) => s.key === on)!;
  const values = stats[on];
  const days = stats.days;
  const n = values.length;
  const total = values.reduce((a, b) => a + b, 0);
  const { slot, xs, ys, line, area, peak } = linePaths(values);
  return (
    <figure className="activity" data-activity-chart>
      <figcaption className="activity-head">
        <span className="activity-heading">
          <span className="activity-title">{t("chart.title")}</span>
          <span className="activity-period">{t("chart.period")}</span>
        </span>
        <span className="activity-keys" role="group">
          {SERIES.map((s) => (
            <button key={s.key} type="button" className={cx("activity-key", `is-${s.key}`, s.key === on && "is-on")} aria-pressed={s.key === on} onClick={() => setOn(s.key)} data-series={s.key}>
              <span className="activity-swatch" aria-hidden="true" />
              {t(s.label)}
              <strong>{thousands(stats[s.key].reduce((a, b) => a + b, 0))}</strong>
            </button>
          ))}
        </span>
      </figcaption>
      <div className={`activity-plot is-${on}`}>
        <p className="activity-sum">{tn(spec.sum, total)}</p>
        <div className="activity-frame">
          {peak > 0 && (
            <>
              <span className="activity-y is-max">{thousands(peak)}</span>
              <span className="activity-y is-zero">0</span>
            </>
          )}
          <svg className="activity-svg" viewBox={`0 0 ${WIDTH} ${HEIGHT}`} preserveAspectRatio="none" role="img" aria-label={tn(spec.sum, total)} focusable="false">
            {peak > 0 && <line className="activity-guide" x1="0" x2={WIDTH} y1={TOP} y2={TOP} vector-effect="non-scaling-stroke" />}
            <line className="activity-base" x1="0" x2={WIDTH} y1={HEIGHT} y2={HEIGHT} vector-effect="non-scaling-stroke" />
            {peak > 0 && <path className="activity-area" d={area} />}
            {peak > 0 && <path className="activity-line" d={line} vector-effect="non-scaling-stroke" />}
            {days.map((d, i) => (
              <g key={d} className="activity-day">
                <title>{`${longDay(d)}: ${tn(spec.day, values[i] ?? 0)}`}</title>
                <rect className="activity-hit" x={f2(i * slot)} y="0" width={f2(slot)} height={HEIGHT} />
                {peak > 0 && <line className="activity-mark" x1={f2(xs[i])} x2={f2(xs[i])} y1={f2(ys[i])} y2={HEIGHT} vector-effect="non-scaling-stroke" />}
              </g>
            ))}
          </svg>
          {peak === 0 && <p className="activity-empty">{t(spec.empty)}</p>}
        </div>
        <div className="activity-axis" aria-hidden="true">
          {ticks(n).map((i) => (
            <span key={i} className={cx("activity-tick", i === 0 && "is-start", i === n - 1 && "is-end")} style={{ "--x": `${f2(((i + 0.5) / n) * 100)}%` }}>
              {shortDay(days[i])}
            </span>
          ))}
        </div>
      </div>
    </figure>
  );
}

type Answer = "yes" | "no" | "unknown";
const MARK: Record<Answer, string> = { yes: "check", no: "x", unknown: "clock" };
const ANSWER: Record<Answer, Key> = { yes: "quality.state.pass", no: "quality.state.not_met", unknown: "quality.state.unknown" };
/** Met is yes; partly met and missing are no; a check not run yet is neither. */
const answerOf = (state: QualityRow["state"]): Answer => (state === "pass" ? "yes" : state === "unknown" ? "unknown" : "no");

/** The Avenue Quality Score: the score, the seal when earned, and one card per check. */
export function QualityPanel({ quality, rows }: { quality: RegistryModDetail["quality"]; rows: QualityRow[] }) {
  const { t } = useT();
  const met = rows.filter((r) => r.state === "pass").length;
  const score = Math.round(quality?.score ?? rows.reduce((a, r) => a + (r.points ? r.earned : 0), 0));
  return (
    <section className="panel quality-public px-5 py-4" data-quality>
      <div className="quality-public-head">
        <div>
          <h2>{t("quality.title")}</h2>
          <p>{t("quality.public_lede")}</p>
        </div>
        <div className="quality-public-score">
          {quality?.good && (
            <span className="quality-seal" data-quality-seal>
              <Seal label={t("quality.badge")} size={20} />
              <span>{t("quality.badge")}</span>
            </span>
          )}
          <p className="quality-total-label">{t("quality.total")}</p>
          <p className={cx("quality-total", score >= (quality?.max ?? 100) && "is-full")} data-quality-score={score}>
            <span className="quality-total-n">{score}</span>
            <span className="quality-total-max">{` / ${quality?.max ?? 100}`}</span>
          </p>
        </div>
      </div>
      <h3 className="quality-sub">
        {t("quality.checklist")} <span className="quality-met">{t("quality.met_count", { met, total: rows.length })}</span>
      </h3>
      <ul className="quality-items">
        {rows.map((row) => {
          const answer = answerOf(row.state);
          const label = `quality.row.${row.key}`;
          return (
            <li key={row.key} className={`quality-item is-${answer}`} data-quality-row={row.key}>
              <span className="quality-item-mark" aria-hidden="true">
                <Ico name={MARK[answer]} size={16} />
              </span>
              <span className="quality-item-label">{isKey(label) ? t(label) : row.key}</span>
              <span className="quality-item-foot">
                <span className="quality-item-answer">{t(ANSWER[answer])}</span>
                {row.points && <span className="quality-item-points">{`${row.earned} / ${row.max}`}</span>}
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

const ROWS = ["readme", "docs", "tests", "warnings", "settings_i18n", "scan_clean"];
/** A check the launcher has words for; a check the registry added later shows its key. */
const isKey = (k: string): k is Key => ROWS.includes(k.slice("quality.row.".length));

/** The published versions, newest first: the version and its seal, the date, the size, the downloads and the
 *  SHA-256 the launcher checks the download against. */
export function VersionsList({ versions, latest }: { versions: PageVersion[]; latest: string | null }) {
  const { t } = useT();
  return (
    <section className="panel overflow-x-auto" data-versions>
      <table className="versions-table">
        <thead>
          <tr>
            <th>{t("modpage.version_col")}</th>
            <th>{t("modpage.status_col")}</th>
            <th>{t("modpage.created_col")}</th>
            <th className="num">{t("modpage.size_col")}</th>
            <th className="num">{t("modpage.downloads_label")}</th>
            <th>SHA-256</th>
          </tr>
        </thead>
        <tbody>
          {versions.map((v) => (
            <tr key={v.version} data-version={v.version}>
              <td className="font-mono text-ink">
                {v.version}
                {v.version === latest && <span className="version-latest">{t("modpage.latest")}</span>}
              </td>
              <td>
                {v.verified ? (
                  <span className="inline-flex items-center gap-1.5 text-ink-2">
                    <Seal label={t("discover.seal")} size={13} />
                    {t("discover.status_verified")}
                  </span>
                ) : (
                  <span className="text-ink-3">{t("discover.status_unverified")}</span>
                )}
              </td>
              <td>{v.createdAt ? longDay(v.createdAt) : "—"}</td>
              <td className="num">{v.sizeBytes !== null ? formatBytes(v.sizeBytes) : "—"}</td>
              <td className="num">{v.downloads !== null ? thousands(v.downloads) : "—"}</td>
              <td className="font-mono text-ink-3" title={v.sha256 ?? undefined} data-selectable>
                {v.sha256 ? `${v.sha256.slice(0, 10)}…` : "—"}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}
