// Profiles & data: the SimCity 4 Deluxe install the engine reads, the launch profiles, and the folders Avenue uses.

import { useEffect, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { Check, MoreHorizontal, Pencil, Plus, Trash2 } from "../components/lucide";

import { api } from "../api";
import { ActionMenu, Button, ConfirmDialog, PageHeader, Row, Section, Status, Toggle, cx } from "../components/ui";
import { useT } from "../i18n";
import { profileActions } from "../profiles";
import { useLauncher } from "../state";
import { VANILLA_PROFILE, type Accent, type Profile } from "../types";

const DAT_FILES = ["SimCity_1.dat", "SimCity_2.dat", "SimCity_3.dat", "SimCity_4.dat", "SimCity_5.dat", "EP1.dat", "Sound.dat", "Intro.dat"];

export function DataProfilesView() {
  const { t } = useT();
  return (
    <>
      <PageHeader title={t("nav.data")} subtitle={t("data.subtitle")} />
      <div className="flex flex-col gap-5">
        <GameDataCard />
        <ProfilesCard />
        <FoldersCard />
      </div>
    </>
  );
}

function GameDataCard() {
  const { env, config, updateConfig, openFolder, refreshEnv } = useLauncher();
  const { t, rich } = useT();
  const gd = env?.gameData;
  const ok = Boolean(gd?.valid);
  const custom = config.gameDataDir;
  const [path, setPath] = useState(custom ?? gd?.path ?? "");
  useEffect(() => setPath(custom ?? gd?.path ?? ""), [custom, gd?.path]);
  const missing = DAT_FILES.filter((f) => !gd?.datFiles.includes(f));

  const browse = async () => {
    const p = await api.pickFolder(t("data.pick_title"));
    if (p) await updateConfig((c) => (c.gameDataDir = p));
  };

  return (
    <Section
      title={t("data.gd_title")}
      description={t("data.gd_desc")}
      actions={
        <>
          {custom && (
            <Button size="sm" variant="ghost" onClick={() => updateConfig((c) => (c.gameDataDir = null))} title={t("data.forget_title")}>
              {t("data.auto_detect")}
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={refreshEnv}>
            {t("data.detect_again")}
          </Button>
        </>
      }
    >
      <div className="text-[13px]">
        {ok ? (
          <>
            <Status tone="ok" dot>
              {t("data.found")}
            </Status>
            <span className="text-ink-2">
              {" "}
              · {custom ? t("data.set_by_you") : gd?.fromEnv ? t("data.from_env") : t("data.detected")} ·{" "}
              {t("data.files", { have: gd?.datFiles.length ?? 0, all: DAT_FILES.length })}
            </span>
            {missing.length > 0 && <span className="text-ink-3"> · {t("data.missing", { files: missing.join(", ") })}</span>}
          </>
        ) : (
          <Status tone="bad" dot>
            {t("data.not_found")}
          </Status>
        )}
      </div>

      <div className="mt-3 mb-3 flex gap-2">
        <input
          className="input font-mono text-xs"
          value={path}
          placeholder={t("data.placeholder")}
          spellcheck={false}
          onInput={(e) => setPath(e.currentTarget.value)}
          onBlur={() => path.trim() !== (custom ?? gd?.path ?? "") && updateConfig((c) => (c.gameDataDir = path.trim() || null))}
          onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
        />
        <Button onClick={browse}>{t("common.browse")}</Button>
        {ok && (
          <Button variant="ghost" onClick={() => openFolder("gamedata")}>
            {t("common.open")}
          </Button>
        )}
      </div>

      {!ok && (
        <div className="mb-3 grid grid-cols-3 gap-4 border-t border-line pt-3 text-xs text-ink-3 [&_code]:font-mono [&_code]:break-all [&_code]:text-ink-2">
          <Help title={t("data.help_mac")}>{rich("data.help_mac_body")}</Help>
          <Help title={t("data.help_pc")}>{rich("data.help_pc_body")}</Help>
          <Help title={t("data.help_other")}>{rich("data.help_other_body")}</Help>
        </div>
      )}
      {!ok && gd && gd.candidates.length > 0 && (
        <div className="mb-3 text-xs">
          <div className="mb-1 text-ink-3">{t("data.looked")}</div>
          {gd.candidates.map((c) => (
            <div key={c} className="truncate font-mono text-[11px] text-ink-3" data-selectable>
              {c}
            </div>
          ))}
        </div>
      )}
    </Section>
  );
}

function Help({ title, children }: { title: string; children: ComponentChildren }) {
  return (
    <div>
      <div className="mb-1 text-[12px] font-medium text-ink">{title}</div>
      {children}
    </div>
  );
}

/** One card per profile: its name, how many mods it has on, Edit mods (the Mods page on that profile), Use, and a
 *  small menu to rename or delete it. Vanilla is the original game: no mods, never deleted. */
function ProfilesCard() {
  const { config, updateConfig, game, editModsOf } = useLauncher();
  const { t, tn } = useT();
  const [deleting, setDeleting] = useState<Profile | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [counts, setCounts] = useState<Record<string, number>>({});

  // How many mods each profile has on (its own choices file).
  const ids = config.profiles.map((p) => p.id).join(",");
  useEffect(() => {
    let live = true;
    void Promise.all(
      config.profiles.filter((p) => p.modsEnabled).map(async (p) => [p.id, (await api.listMods(p.id).catch(() => null))?.mods.filter((m) => m.enabled).length ?? 0] as const),
    ).then((rows) => live && setCounts(Object.fromEntries(rows)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ids]);

  const create = () => {
    let n = config.profiles.length;
    while (config.profiles.some((p) => p.id === `profile-${n}`)) n++;
    const id = `profile-${n}`;
    const accents: Accent[] = ["indigo", "teal", "amber", "slate"];
    void updateConfig((c) => {
      c.profiles.push({ id, name: t("data.new_name", { n: String(n) }), description: "", modsEnabled: true, accent: accents[n % accents.length], uiTheme: "classic", win32Parity: false, modsProfile: "compatibility" });
    });
    setRenaming(id);
  };

  return (
    <Section
      title={t("data.profiles")}
      description={t("data.profiles_desc")}
      actions={
        <Button size="sm" variant="secondary" onClick={create}>
          <Plus />
          {t("data.new_profile")}
        </Button>
      }
    >
      <div className="grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3 pt-1 pb-3">
        {config.profiles.map((p) => {
          const active = p.id === config.activeProfile;
          const vanilla = p.id === VANILLA_PROFILE;
          const actions = profileActions(p, { active, running: game.running });
          return (
            <div
              key={p.id}
              className={cx(
                "flex min-h-[128px] flex-col rounded-md border bg-raised-2/40 p-4 transition-colors",
                active ? "border-orange/45 bg-orange/[0.05]" : "border-line hover:border-line-2 hover:bg-raised-2/70",
              )}
            >
              <div className="flex items-start gap-2">
                <div className="min-w-0 flex-1">
                  {renaming === p.id ? (
                    <InlineText
                      autoFocus
                      value={p.name}
                      onCommit={(v) => {
                        setRenaming(null);
                        if (v) void updateConfig((c) => c.profiles.forEach((x) => x.id === p.id && (x.name = v)));
                      }}
                      onCancel={() => setRenaming(null)}
                      className="-ml-2 w-full font-semibold"
                    />
                  ) : (
                    <h3 className={cx("truncate text-[14px] leading-8 font-semibold", active ? "text-orange-hi" : "text-ink")}>{p.name}</h3>
                  )}
                  <p className="text-xs text-ink-3">{vanilla ? t("data.vanilla_desc") : tn("data.mods_on", counts[p.id] ?? 0)}</p>
                </div>
                <ActionMenu
                  label={t("data.more", { name: p.name })}
                  icon={<MoreHorizontal />}
                  items={[
                    { label: t("data.rename"), icon: <Pencil />, onClick: () => setRenaming(p.id) },
                    {
                      label: t("data.delete_short"),
                      icon: <Trash2 />,
                      danger: true,
                      disabled: actions.deleteDisabled,
                      hint: actions.deleteReason ? t(actions.deleteReason) : undefined,
                      onClick: () => setDeleting(p),
                    },
                  ]}
                />
              </div>
              <div className="mt-auto flex items-center gap-2 pt-4">
                {!vanilla && (
                  <Button size="sm" variant="secondary" onClick={() => editModsOf(p.id, true)}>
                    {t("data.edit_mods")}
                  </Button>
                )}
                <span className="flex-1" />
                {active ? (
                  <Status tone="muted">
                    <Check className="size-3.5 text-orange" />
                    {t("data.in_use")}
                  </Status>
                ) : (
                  <Button size="sm" variant="ghost" disabled={game.running} onClick={() => updateConfig((c) => (c.activeProfile = p.id))}>
                    {t("data.use")}
                  </Button>
                )}
              </div>
            </div>
          );
        })}
      </div>
      <ConfirmDialog
        open={deleting !== null}
        title={t("data.delete_title", { name: deleting?.name ?? "" })}
        body={t("data.delete_body")}
        confirm={t("data.delete_confirm")}
        danger
        onClose={() => setDeleting(null)}
        onConfirm={() => {
          // Asked again: the game may have started, or the profile been put in use, while the dialog was open.
          const now = deleting && profileActions(deleting, { active: deleting.id === config.activeProfile, running: game.running });
          if (deleting && now && !now.deleteDisabled) void updateConfig((c) => (c.profiles = c.profiles.filter((p) => p.id !== deleting.id)));
        }}
      />
    </Section>
  );
}

function InlineText({ value, onCommit, onCancel, autoFocus, className }: { value: string; onCommit: (v: string) => void; onCancel: () => void; autoFocus?: boolean; className?: string }) {
  const [v, setV] = useState(value);
  const cancelled = useRef(false);
  const focused = useRef(false);
  return (
    <input
      className={cx("h-8 min-w-0 rounded-md border border-orange/60 bg-raised-2 px-2 text-[14px] text-ink outline-none", className)}
      value={v}
      ref={(el) => {
        if (el && autoFocus && document.activeElement !== el && !focused.current) {
          focused.current = true;
          el.focus();
        }
      }}
      onFocus={(e) => e.currentTarget.select()}
      spellcheck={false}
      maxLength={40}
      onInput={(e) => setV(e.currentTarget.value)}
      onBlur={() => (cancelled.current ? onCancel() : onCommit(v.trim() !== value ? v.trim() : ""))}
      onKeyDown={(e) => {
        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        if (e.key === "Escape") {
          cancelled.current = true;
          (e.target as HTMLInputElement).blur();
        }
      }}
    />
  );
}

function FoldersCard() {
  const { env, config, updateConfig, openFolder } = useLauncher();
  const { t } = useT();
  const folders = [
    { kind: "regions" as const, label: t("data.regions"), path: env?.regionsDir },
    { kind: "plugins" as const, label: t("data.plugins"), path: env?.pluginsDir },
    { kind: "mods" as const, label: t("data.mods"), path: env?.modsDir },
    { kind: "settings" as const, label: t("data.profile_settings"), path: env?.settingsDir },
    { kind: "engine" as const, label: t("data.engine"), path: env?.binary.path },
  ];
  return (
    <Section title={t("data.folders")} description={t("data.folders_desc")}>
      <Row label={t("data.real_dir")} hint={config.realUserDir ? t("data.real_dir_on") : t("data.real_dir_off")}>
        <Toggle checked={config.realUserDir} onChange={(v) => updateConfig((c) => (c.realUserDir = v))} label={t("data.real_dir_label")} />
      </Row>
      {folders.map((f) => (
        <Row key={f.kind} label={f.label} hint={<span className="font-mono text-[11px]">{f.path ?? t("data.not_found_short")}</span>}>
          <Button size="sm" variant="ghost" onClick={() => openFolder(f.kind)} disabled={!f.path}>
            {t("common.open")}
          </Button>
        </Row>
      ))}
    </Section>
  );
}
