// The left rail: the wordmark, the pages (⌘1–6), and at the bottom the Play / Stop key with the engine and
// registry status, and the language key. Rows behave like the website's filter rows: a plate on hover, the current page raised.

import { MOD } from "../platform";
import { Compass, FolderCog, Package, Play, Settings2, Square, SquareTerminal } from "./lucide";
import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";

import { api } from "../api";
import { useT, type Key } from "../i18n";
import { uptime, useLauncher } from "../state";
import type { ViewId } from "../types";
import { AvenueWordmark } from "./AvenueLogo";
import { LanguageSwitcher } from "./LanguagePicker";
import { Button, cx } from "./ui";

export const VIEWS: { id: ViewId; label: Key; key: string; icon: ComponentChildren }[] = [
  { id: "play", label: "nav.play", key: "1", icon: <Play /> },
  { id: "mods", label: "nav.mods", key: "2", icon: <Package /> },
  { id: "discover", label: "nav.discover", key: "3", icon: <Compass /> },
  { id: "data", label: "nav.data", key: "4", icon: <FolderCog /> },
  { id: "settings", label: "nav.settings", key: "5", icon: <Settings2 /> },
  { id: "console", label: "nav.console", key: "6", icon: <SquareTerminal /> },
];

type RegistryStatus = { state: "checking" | "online" | "preview" | "offline"; count: number; url: string; detail?: string };

/** Pings the registry (the build's URL) when the rail mounts and every two minutes. */
function useRegistryStatus(): RegistryStatus {
  const [s, setS] = useState<RegistryStatus>({ state: "checking", count: 0, url: "" });
  useEffect(() => {
    let live = true;
    const check = () =>
      api
        .fetchRegistryMods()
        .then((l) => live && setS({ state: l.source === "preview" ? "preview" : "online", count: l.count, url: l.registryUrl, detail: l.offlineReason }))
        .catch((e) => live && setS((old) => ({ state: "offline", count: 0, url: old.url, detail: String(e) })));
    void check();
    const t = setInterval(check, 120_000);
    return () => {
      live = false;
      clearInterval(t);
    };
  }, []);
  return s;
}

export function Sidebar() {
  const { view, navigate, game, mods, logs, config, env, launch, stop, chooseLanguage } = useLauncher();
  const { t, tn } = useT();
  const enabled = mods?.profileModsEnabled ? mods.mods.filter((m) => m.enabled).length : 0;
  const errors = logs.filter((l) => l.stream === "stderr").length;
  const registry = useRegistryStatus();
  const [now, setNow] = useState(Date.now());
  const blocked = !env?.gameData.valid || !env?.binary.path;
  const profile = config.profiles.find((p) => p.id === config.activeProfile) ?? config.profiles[0];

  useEffect(() => {
    if (!game.running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [game.running]);

  const reg = {
    checking: { dot: "bg-ink-3", text: t("rail.checking") },
    online: { dot: "bg-ok", text: tn("rail.online", registry.count) },
    preview: { dot: "bg-warn", text: t("rail.preview") },
    offline: { dot: "bg-bad", text: t("rail.offline") },
  }[registry.state];

  return (
    <nav aria-label={t("nav.main")} className="flex w-[244px] shrink-0 flex-col border-r border-line bg-rail pt-[46px]" data-tauri-drag-region>
      <button onClick={() => navigate("play")} className="mx-5 mb-8 self-start opacity-95 transition-opacity hover:opacity-100" aria-label={t("nav.home")}>
        <AvenueWordmark height={34} />
      </button>

      <div className="flex flex-col gap-1 px-3">
        {VIEWS.map((v, i) => {
          const active = v.id === view;
          const count = v.id === "mods" && enabled > 0 ? enabled : v.id === "console" && !game.running && errors > 0 ? errors : null;
          return (
            <button
              key={v.id}
              onClick={() => navigate(v.id)}
              title={`${t(v.label)} (${MOD}${v.key})`}
              aria-current={active ? "page" : undefined}
              className={cx(
                "group flex h-10 items-center gap-3 rounded-[5px] px-3 text-[13.5px] transition-[background-color,color,box-shadow] duration-150 ease-out [&_svg]:size-[17px] [&_svg]:shrink-0",
                active
                  ? "bg-orange/[0.11] font-medium text-orange-hi"
                  : "text-ink-2 hover:bg-white/[0.035] hover:text-ink",
                i === 3 && "mt-4",
              )}
            >
              <span className={cx("transition-colors duration-200", active ? "text-red-hi" : "text-ink-3 group-hover:text-ink-2")}>{v.icon}</span>
              <span className="flex-1 truncate text-left">{t(v.label)}</span>
              {v.id === "console" && game.running ? (
                <span className="size-1.5 rounded-full bg-ok" title={t("rail.engine_running")} />
              ) : count !== null ? (
                <span className={cx("text-xs tabular-nums", v.id === "console" ? "text-bad" : active ? "text-orange-hi" : "text-ink-3")}>{count}</span>
              ) : (
                <span className="font-mono text-[10.5px] text-ink-3 opacity-0 transition-opacity duration-200 group-hover:opacity-100">{MOD}{v.key}</span>
              )}
            </button>
          );
        })}
      </div>

      <div className="mt-auto flex flex-col gap-2 px-4 pb-4">
        {game.running ? (
          <>
            <button onClick={() => navigate("console")} className="flex items-center gap-2 rounded-md px-1 text-xs text-ok tabular-nums hover:text-ink">
              <span className="run-dot" aria-hidden />
              {t("rail.running", { time: uptime(game.startedAt, now) })}
            </button>
            {/* The Play page has its own Stop key in the run bar. */}
            {view !== "play" && (
              <Button variant="danger" onClick={stop} className="w-full">
                <Square className="fill-current" /> {t("common.stop")}
              </Button>
            )}
          </>
        ) : (
          view !== "play" && (
            <Button variant="primary" onClick={() => void launch()} disabled={blocked} title={t("rail.play_title", { profile: profile.name })} className="h-9 w-full">
              <Play className="fill-current" /> {t("common.play")}
              <span className="ml-auto text-[11px] font-medium opacity-70">{profile.name}</span>
            </Button>
          )
        )}
        <button
          onClick={() => void api.openUrl(registry.url).catch(() => navigate("settings"))}
          title={registry.detail ?? registry.url}
          className="mt-1 flex items-center gap-2 rounded-md px-2 py-1.5 text-left text-xs text-ink-3 transition-colors hover:bg-raised hover:text-ink-2"
        >
          <span className={cx("size-1.5 shrink-0 rounded-full", reg.dot)} />
          <span className="truncate">{reg.text}</span>
        </button>
        <LanguageSwitcher onChoose={chooseLanguage} />
      </div>
    </nav>
  );
}
