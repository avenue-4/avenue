// The startup update dialog: what the update check found that waits for the player (an engine or launcher release,
// mod updates that were not installed on their own), each with its version change, its notes and, in an amber
// box, what it changes (breaking changes, another mod API line, new permissions). Items that change what the game
// or a mod may do start off, so the player turns each one on to agree to it; the backend installs only what its
// last check offered and checks every package again.

import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import { ShieldAlert, TriangleAlert } from "./lucide";

import { api, errText } from "../api";
import { useT, type I18n } from "../i18n";
import { useLauncher } from "../state";
import type { ConfirmReason, EngineBreak, StartupUpdateSummary } from "../types";
import { applyBlock, applyPicked, initialPick, skipShown } from "../updateFlow";
import { capabilitySentence, safeText } from "./Permissions";
import { Button, Dialog, Toggle, cx, useToast } from "./ui";

export function UpdateModal({ summary, onClose, onSkipped }: { summary: StartupUpdateSummary; onClose: () => void; onSkipped: (rest: StartupUpdateSummary) => void }) {
  const { config, game, setUpdatePrefs, applyUpdatePrefs, refreshMods, refreshEnv, checkUpdates } = useLauncher();
  const i18n = useT();
  const { t, tn } = i18n;
  const toast = useToast();
  // An engine release that installs on its own is already being installed (its progress is on the Play key).
  const engine = summary.engineAutoInstall ? null : summary.engineOffer;
  const launcher = summary.launcherOffer;
  const mods = summary.modPlan.needsConfirmation;
  const engineBlocked = !!summary.engineBlocked;
  const [pick, setPick] = useState(() => initialPick(summary));
  const [busy, setBusy] = useState<"apply" | "skip" | null>(null);
  const [dontShow, setDontShow] = useState(false);
  const prefs = config.updates;
  const autoOn = prefs.autoUpdateMods && prefs.autoUpdateEngine && prefs.autoUpdateLauncher;
  // Nothing installs while the game runs: the button is off, and a click that races the game's start sends nothing.
  const block = applyBlock(pick, game.running);

  // Dismiss: if "don't show again" is checked, record a skip so the modal won't auto-open next time.
  const handleDismiss = () => {
    if (dontShow) void skip();
    else onClose();
  };

  const toggleMod = (id: string, on: boolean) =>
    setPick((p) => {
      const next = new Set(p.mods);
      if (on) next.add(id);
      else next.delete(id);
      return { ...p, mods: next };
    });

  const updateNow = async () => {
    setBusy("apply");
    try {
      const r = await applyPicked(pick, game.running, api.applySelectedUpdates);
      if (!r) return;
      if (r.engine) {
        await refreshEnv();
        toast("ok", t("app.engine_updated", { version: r.engine.version }));
      }
      if (r.launcher) toast("ok", t("app.launcher_updated", { version: r.launcher }), t("app.launcher_updated_body"));
      if (r.mods.length) {
        await refreshMods();
        toast("ok", tn("upd.mods_updated", r.mods.length), r.mods.map((m) => `${m.name} ${m.fromVersion} → ${m.toVersion}`).join("\n"));
      }
      if (r.failures.length) toast("bad", t("app.update_failed"), r.failures.map((f) => f.error).join("\n"));
      // Refresh pending state so the notification pill reflects what was just installed.
      await checkUpdates();
      onClose();
    } catch (e) {
      toast("bad", t("app.update_failed"), errText(e));
    } finally {
      setBusy(null);
    }
  };

  // "Skip this version": none of the versions shown is offered at start again (Settings still offers them), and the
  // pill stops counting them.
  const skip = async () => {
    setBusy("skip");
    try {
      const { summary: rest, error } = await skipShown(summary, api.skipUpdateVersion, applyUpdatePrefs);
      onSkipped(rest);
      if (error) {
        toast("bad", t("app.settings_failed"), errText(error));
        return;
      }
      toast("info", t("upd.skipped"));
      onClose();
    } finally {
      setBusy(null);
    }
  };

  return (
    <Dialog
      open
      onClose={() => !busy && handleDismiss()}
      labelledBy="update-dialog-title"
      backdropClassName="p-6"
      className="flex max-h-full w-[580px] flex-col rounded-md border border-line-2 bg-raised"
      data-update-dialog
    >
      <div className="px-5 pt-5 pb-3">
        <h3 id="update-dialog-title" className="text-[15px] font-semibold text-ink">
          {t("upd.title")}
        </h3>
        <p className="mt-1.5 text-[13px] leading-relaxed text-ink-2">{t("upd.intro")}</p>
      </div>

      <div className="min-h-0 flex-1 space-y-2 overflow-y-auto px-5 pb-4">
        {engine && (
          <Item
            title={t("upd.engine")}
            from={summary.currentEngineVersion}
            to={engine.version}
            notes={engine.notes}
            checked={pick.engine}
            disabled={engineBlocked || !!busy}
            onCheck={(v) => setPick((p) => ({ ...p, engine: v }))}
          >
            {engineBlocked && (
              <Callout tone="bad">{engine.minLauncherVersion ? t("upd.launcher_first", { version: engine.minLauncherVersion }) : summary.engineBlocked}</Callout>
            )}
            {summary.engineBreakingReasons.length > 0 && (
              <Callout tone="warn">
                <ul className="space-y-1">
                  {summary.engineBreakingReasons.map((r, i) => (
                    <li key={i}>{engineBreakText(r, i18n)}</li>
                  ))}
                </ul>
              </Callout>
            )}
          </Item>
        )}
        {launcher && (
          <Item
            title={t("upd.launcher")}
            from={launcher.currentVersion}
            to={launcher.version}
            notes={launcher.notes}
            checked={pick.launcher}
            disabled={!!busy}
            onCheck={(v) => setPick((p) => ({ ...p, launcher: v }))}
          >
            <p className="mt-1 text-xs text-ink-3">{t("upd.launcher_next_start")}</p>
          </Item>
        )}
        {mods.map((m) => {
          const warnings = m.reasons.filter((r) => r.kind !== "autoUpdateDisabled");
          return (
            <Item
              key={m.id}
              title={safeText(m.name, 120)}
              from={m.fromVersion}
              to={m.toVersion}
              notes={m.summary}
              checked={pick.mods.has(m.id)}
              disabled={!!busy}
              onCheck={(v) => toggleMod(m.id, v)}
            >
              {warnings.length > 0 && (
                <Callout tone={warnings.some((r) => r.kind === "nativeMod" || r.kind === "unverifiedMod") ? "bad" : "warn"}>
                  <ul className="space-y-1">
                    {warnings.map((r, i) => (
                      <li key={i}>{confirmReasonText(r, i18n)}</li>
                    ))}
                  </ul>
                </Callout>
              )}
            </Item>
          );
        })}
        {summary.failures.length > 0 && (
          <div className="pt-1 text-xs text-ink-3" data-selectable>
            <div className="font-medium text-ink-2">{t("upd.failures")}</div>
            {summary.failures.map((f, i) => (
              <div key={i} className="mt-0.5 break-words text-bad">
                {f.id ? `${f.id}: ` : ""}
                {f.error}
              </div>
            ))}
          </div>
        )}
      </div>

      <div className="border-t border-line px-5 py-4">
        <div className="flex items-start justify-between gap-4">
          <div className="min-w-0">
            <div className="text-[13px] font-medium text-ink">{t("upd.auto_toggle")}</div>
            <div className="mt-0.5 text-xs text-ink-3">{t("upd.auto_toggle_hint")}</div>
          </div>
          <Toggle
            checked={autoOn}
            disabled={!!busy}
            label={t("upd.auto_toggle")}
            onChange={(v) =>
              void setUpdatePrefs((u) => {
                u.autoUpdateMods = u.autoUpdateEngine = u.autoUpdateLauncher = v;
              })
            }
          />
        </div>
        <div className="mt-3 flex items-center gap-2">
          <input
            type="checkbox"
            id="upd-dont-show"
            checked={dontShow}
            disabled={!!busy}
            onChange={(e) => setDontShow(e.currentTarget.checked)}
            className="accent-warn cursor-pointer"
          />
          <label htmlFor="upd-dont-show" className="cursor-pointer select-none text-xs text-ink-3">
            {t("upd.dont_show_again")}
          </label>
        </div>
        <div className="mt-3 flex items-center gap-2">
          <Button variant="ghost" disabled={!!busy} onClick={() => void skip()}>
            {t("upd.skip")}
          </Button>
          <div className="flex-1" />
          <Button disabled={!!busy} onClick={handleDismiss}>
            {t("upd.later")}
          </Button>
          <Button
            variant="primary"
            data-autofocus=""
            disabled={!!busy || !!block}
            title={block === "gameRunning" ? t("updates.game_running") : block === "nothingSelected" ? t("upd.nothing_selected") : undefined}
            onClick={() => void updateNow()}
          >
            {busy === "apply" ? t("updates.downloading") : t("upd.update_now")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

function Item({
  title,
  from,
  to,
  notes,
  checked,
  disabled,
  onCheck,
  children,
}: {
  title: string;
  from: string | null;
  to: string;
  notes: string;
  checked: boolean;
  disabled: boolean;
  onCheck: (v: boolean) => void;
  children?: ComponentChildren;
}) {
  return (
    <div className={cx("rounded-md border border-line bg-raised-2/40 p-3 transition-colors", checked && "border-line-2")} data-update-item>
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex items-baseline justify-between gap-3">
            <span className="truncate text-[13px] font-medium text-ink">{title}</span>
            <span className="shrink-0 font-mono text-xs text-ink-2" data-selectable>
              {from ?? "–"} → <span className="text-ink">{to}</span>
            </span>
          </div>
        </div>
        <Toggle checked={checked} disabled={disabled} label={title} onChange={onCheck} />
      </div>
      {notes && (
        <p className="mt-1.5 line-clamp-4 text-xs whitespace-pre-line text-ink-3" data-selectable>
          {safeText(notes, 600)}
        </p>
      )}
      {children}
    </div>
  );
}

function Callout({ tone, children }: { tone: "warn" | "bad"; children: ComponentChildren }) {
  const Icon = tone === "bad" ? ShieldAlert : TriangleAlert;
  return (
    <div className={cx("mt-2 flex gap-2 rounded-md border-2 p-2.5 text-xs", tone === "bad" ? "border-bad bg-bad/10 text-bad" : "border-warn bg-warn/10 text-warn")} role="alert">
      <Icon className="mt-0.5 size-4 shrink-0" aria-hidden />
      <div className="min-w-0">{children}</div>
    </div>
  );
}

/** One reason an engine release waits for the player, in the player's language (the release's own text is not). */
export function engineBreakText(r: EngineBreak, { t }: I18n): string {
  switch (r.kind) {
    case "breakingChange":
      return t("upd.breaking_change", { text: safeText(r.text, 300) });
    case "apiLineChanged":
      return t("upd.api_changed", { from: r.from, to: r.to });
    case "newCapabilities":
      return t("upd.engine_capabilities", { list: r.capabilities.join(", ") });
  }
}

/** One reason a mod update waits for the player. */
export function confirmReasonText(r: ConfirmReason, { t }: I18n): string {
  switch (r.kind) {
    case "autoUpdateDisabled":
      return t("upd.reason_auto_off");
    case "newCapabilities":
      return t("upd.reason_capabilities", { list: r.capabilities.map((c) => capabilitySentence(c, t)).join("; ") });
    case "apiLineChanged":
      return t("upd.api_changed", { from: r.from, to: r.to });
    case "unverifiedMod":
      return t("upd.reason_unverified");
    case "nativeMod":
      return t("upd.reason_native");
    case "breakingChange":
      return t("upd.reason_breaking");
  }
}
