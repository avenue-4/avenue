// Play: the wordmark, the Play key with the profile next to it (while the game runs, a bar with its status, time,
// Console and Stop), what the launch depends on (game data, mods, display, engine) and the exact command
// `launch_game` will run.

import { MOD, commandText as commandLine, quoteArg } from "../platform";
import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { ChevronRight, Play, Square, SquareTerminal } from "../components/lucide";

import { api, errText } from "../api";
import { AvenueWordmark } from "../components/AvenueLogo";
import { Button, Status, cx, useToast } from "../components/ui";
import { useT } from "../i18n";
import { playBlocked } from "../launchGuard";
import { uptime, useLauncher } from "../state";
import type { LaunchPreview, ViewId } from "../types";

export function PlayView() {
  const { config, env, mods, game, updateConfig, launch, stop, navigate } = useLauncher();
  const toast = useToast();
  const { t, tn } = useT();
  const [preview, setPreview] = useState<LaunchPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now());
  const [busy, setBusy] = useState(false);

  const active = config.profiles.find((p) => p.id === config.activeProfile) ?? config.profiles[0];

  useEffect(() => {
    api
      .previewLaunch(active.id)
      .then((p) => (setPreview(p), setPreviewError(null)))
      .catch((e) => setPreviewError(errText(e)));
  }, [active.id, config]);

  useEffect(() => {
    if (!game.running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [game.running]);

  const gdOk = env?.gameData.valid ?? false;
  const binOk = Boolean(env?.binary.path);
  const enabled = mods?.profileModsEnabled ? mods.mods.filter((m) => m.enabled) : [];
  const d = config.display;
  const blocked = playBlocked(env);

  const go = async () => {
    setBusy(true);
    await launch(active.id);
    setBusy(false);
  };

  const commandText = preview
    ? commandLine(preview.env, preview.binary ?? "<engine binary not found>", preview.args)
    : "";

  const display = [
    d.windowMode === "fullscreen" ? t("play.fullscreen") : t("play.windowed"),
    d.resolution === "auto" ? t("play.display_size") : d.resolution === "custom" && d.width && d.height ? `${d.width} × ${d.height}` : t("play.saved_size"),
    d.maxFps ? t("play.fps_cap", { n: d.maxFps }) : d.originalFpsCap ? t("play.original_pacing") : null,
    d.vsync ? t("play.vsync") : null,
    d.mute ? t("play.muted") : null,
  ]
    .filter(Boolean)
    .join(", ");

  return (
    <div>
      <section className="relative grid grid-cols-[1fr_300px] gap-8 border-b border-line pb-10">
        <div className="pt-4">
          <AvenueWordmark height={96} halo className="-ml-1.5" />
          <p className="mt-4 max-w-[440px] text-[14px] leading-relaxed text-ink-2">{t("play.tagline")}</p>

          {/* As tall as the Play key with its base, so the hero keeps its height when the game starts or stops. */}
          <div className="mt-8 flex min-h-[57px] items-center gap-4">
            {game.running ? (
              <div className="run-bar">
                <span className="flex items-center gap-2.5 pr-2" title={game.pid ? t("play.pid", { pid: String(game.pid) }) : undefined}>
                  <span className="run-dot" aria-hidden />
                  <span className="text-[14px] font-semibold text-ok">{t("play.running")}</span>
                  <span className="text-[14px] font-medium text-ink tabular-nums">{uptime(game.startedAt, now)}</span>
                </span>
                <span className="mr-1 h-6 w-px bg-line-2" aria-hidden />
                <Button onClick={() => navigate("console")}>
                  <SquareTerminal /> {t("nav.console")}
                </Button>
                <Button variant="danger" onClick={stop}>
                  <Square className="size-3.5! fill-current" /> {t("common.stop")}
                </Button>
              </div>
            ) : (
              <>
                <Button size="lg" variant="brand" onClick={go} disabled={busy || blocked} title={blocked ? t("play.fix_first") : t("play.play_title")} className="h-[52px] min-w-[170px] text-[17px]">
                  <Play className="fill-current" /> {t("common.play")}
                  <kbd className="ml-1.5 rounded bg-brand-ink/10 px-1.5 py-px font-mono text-[10.5px] font-semibold">{MOD}↵</kbd>
                </Button>
                <span className="text-xs text-ink-3">
                  {blocked ? (
                    <Status tone="bad">{!gdOk ? t("play.no_gamedata") : t("play.no_binary")}</Status>
                  ) : active.modsEnabled ? (
                    tn("play.mods_on", enabled.length, { profile: active.name })
                  ) : (
                    t("play.no_mods_on", { profile: active.name })
                  )}
                </span>
              </>
            )}
          </div>
        </div>
        <div className="panel flex flex-col self-center overflow-hidden">
            <Line label={t("play.gamedata")} to="data" onGo={navigate}>
              {gdOk ? tn("play.found_files", env?.gameData.datFiles.length ?? 0) : <Status tone="bad">{t("play.not_found")}</Status>}
            </Line>
            <Line label={t("nav.mods")} to="mods" onGo={navigate}>
              {!active.modsEnabled ? (
                t("play.mods_off")
              ) : (
                tn("play.enabled", enabled.length)
              )}
            </Line>
            <Line label={t("play.display")} to="settings" onGo={navigate}>
              {display}
            </Line>
            <Line label={t("play.engine")} to="settings" onGo={navigate}>
              {binOk ? (
                <span>
                  {env?.engineVersion ?? "dev"}, {env?.binary.source}
                </span>
              ) : (
                <Status tone="bad" title={t("play.build_hint")}>{t("play.binary_missing")}</Status>
              )}
            </Line>
        </div>
      </section>

      <section className="mt-8">
        <div className="mb-3 flex items-baseline justify-between">
          <h2 className="text-[14px] font-semibold text-ink">{t("play.profile")}</h2>
          <button className="rounded-md px-2 py-1 text-xs text-ink-3 transition-colors hover:bg-raised-2 hover:text-ink" onClick={() => navigate("data")}>
            {t("play.manage")}
          </button>
        </div>
        <div className="grid grid-cols-3 gap-3">
          {config.profiles.map((p) => {
            const on = p.id === active.id;
            return (
              <button
                key={p.id}
                disabled={game.running}
                onClick={() => !on && updateConfig((c) => (c.activeProfile = p.id))}
                aria-pressed={on}
                className={cx(
                  "rounded-md border p-4 text-left transition-colors duration-150 disabled:cursor-not-allowed",
                  on ? "border-orange/55 bg-raised-2" : "border-line bg-raised hover:border-line-2 hover:bg-raised-2",
                )}
              >
                <div className="flex items-baseline justify-between gap-2">
                  <span className={cx("text-[13px] font-semibold", on ? "text-orange-hi" : "text-ink")}>{p.name}</span>
                  <span className="text-[11px] text-ink-3">{p.modsEnabled ? t("play.tag_mods") : t("play.tag_no_mods")}</span>
                </div>
                <p className="mt-1 line-clamp-2 text-xs text-ink-3">{p.modsEnabled ? t("play.own_set") : t("play.no_mods_desc")}</p>
              </button>
            );
          })}
        </div>
      </section>

      <details className="group mt-6">
        <summary className="flex cursor-default list-none items-center gap-1.5 text-xs text-ink-3 hover:text-ink-2 [&::-webkit-details-marker]:hidden">
          <ChevronRight className="size-3.5 transition-transform group-open:rotate-90" />
          {t("play.command")}
        </summary>
        <div className="mt-3 rounded-md border border-line bg-raised">
          <pre className="max-h-40 overflow-auto px-4 py-3 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-ink-2" data-selectable>
            {previewError ? (
              <span className="text-bad">{previewError}</span>
            ) : preview ? (
              <>
                {preview.env.map(([k, v]) => `${k}=${shellQuote(v)} `).join("")}
                {"\n"}
                <span className="text-ink">{shellQuote(preview.binary ?? "<engine binary not found>")}</span> {preview.args.map(shellQuote).join(" ")}
              </>
            ) : (
              "…"
            )}
          </pre>
          <div className="flex justify-end border-t border-line px-2 py-1.5">
            <Button
              variant="ghost"
              size="sm"
              disabled={!commandText}
              onClick={() => navigator.clipboard.writeText(commandText).then(() => toast("ok", t("play.copied")))}
            >
              {t("common.copy")}
            </Button>
          </div>
        </div>
      </details>
    </div>
  );
}

function Line({ label, to, onGo, children }: { label: string; to: ViewId; onGo: (v: ViewId) => void; children: ComponentChildren }) {
  return (
    <button onClick={() => onGo(to)} className="group flex w-full items-center gap-3 border-b border-line px-5 py-3 text-left transition-colors duration-150 last:border-0 hover:bg-raised-2">
      <span className="min-w-0 flex-1">
        <span className="block text-[11px] text-ink-3 group-hover:text-ink-2">{label}</span>
        <span className="block truncate text-[13px] text-ink">{children}</span>
      </span>
      <ChevronRight className="size-3.5 shrink-0 -translate-x-1 text-orange opacity-0 transition-all duration-150 group-hover:translate-x-0 group-hover:opacity-100" />
    </button>
  );
}

const shellQuote = (s: string): string => quoteArg(s);
