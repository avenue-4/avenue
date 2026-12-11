// The editor of one mod's settings (`<settings>/<id>.toml`), in a centred modal: bool, int, float, choice and text
// fields from the mod's schema in one column, saved through `save_mod_settings` and reset through
// `reset_mod_settings`. The header and the footer stay put; only the list of settings scrolls, so a mod with dozens
// of settings still fits the window. Escape, a click on the backdrop and the close key ask first when a change is
// not saved; the focus stays inside and goes back to the key that opened it (`Dialog`, `useModalLayer`).

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { X } from "./lucide";

import { api, errText, registryIcon } from "../api";
import { useT } from "../i18n";
import { useLauncher } from "../state";
import { fieldDefault as defaultOf, settingText } from "../modPage";
import { fieldStep, nextDraft } from "../modSettings";
import { choiceLabels, localized, modName } from "../modText";
import type { Field, ModInfo, SettingValue, Values } from "../types";
import { Button, ConfirmDialog, Dialog, IconButton, MiddlePath, Segmented, Select, Stepper, Toggle, cx, useToast } from "./ui";
import { ModIcon } from "./ModIcon";
import { ModRelations, installedDependencies } from "./ModRelations";
import { PermissionSummary } from "./Permissions";

/** The settings whose value in `draft` is not the saved one. */
export const unsavedKeys = (mod: Pick<ModInfo, "schema" | "values">, draft: Values): string[] =>
  mod.schema.filter((f) => draft[f.key] !== mod.values[f.key]).map((f) => f.key);

export function ModSettingsModal({ mod, onClose, onSaved, readOnly }: { mod: ModInfo | null; onClose: () => void; onSaved: () => void; readOnly?: string | null }) {
  const toast = useToast();
  const { t, lang } = useT();
  const { modsProfile } = useLauncher();
  const [draft, setDraft] = useState<Values>(() => ({ ...mod?.values }));
  const [busy, setBusy] = useState(false);
  /** The question before unsaved changes are dropped. */
  const [asking, setAsking] = useState(false);

  // A new list (any refresh) brings a new `mod` object: the draft follows it without losing the player's edits.
  const shown = useRef<ModInfo | null>(mod);
  useEffect(() => {
    setDraft((draft) => nextDraft(draft, shown.current, mod));
    shown.current = mod;
    setAsking(false);
  }, [mod]);

  const dirty = useMemo(() => !!mod && unsavedKeys(mod, draft).length > 0, [mod, draft]);
  const atDefaults = useMemo(() => mod && mod.schema.every((f) => draft[f.key] === defaultOf(f)), [mod, draft]);

  /** Escape, the backdrop and the close key: a change that is not saved is not dropped without a yes. */
  const requestClose = () => (dirty && !readOnly ? setAsking(true) : onClose());

  // ⌘S saves.
  useEffect(() => {
    if (!mod) return;
    const k = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "s") {
        e.preventDefault();
        void save();
      }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  });

  if (!mod) return null;
  const name = modName(mod, lang);

  async function save() {
    if (!mod || !dirty || readOnly) return;
    setBusy(true);
    try {
      const v = await api.saveModSettings(mod.id, draft, modsProfile);
      setDraft(v);
      toast("ok", t("modsettings.saved", { name: modName(mod, lang) }), mod.settingsFile);
      onSaved();
    } catch (e) {
      toast("bad", t("modsettings.not_saved"), errText(e));
    } finally {
      setBusy(false);
    }
  }

  async function reset() {
    if (!mod || readOnly) return;
    setBusy(true);
    try {
      setDraft(await api.resetModSettings(mod.id, modsProfile));
      toast("ok", t("modsettings.restored", { name: modName(mod, lang) }));
      onSaved();
    } catch (e) {
      toast("bad", t("modsettings.reset_failed"), errText(e));
    } finally {
      setBusy(false);
    }
  }

  const set = (k: string, v: SettingValue) => setDraft((d) => ({ ...d, [k]: v }));

  return (
    <>
      <Dialog
        open
        onClose={requestClose}
        labelledBy="mod-settings-title"
        backdropClassName="p-6"
        className="flex max-h-full w-[600px] flex-col rounded-md border border-line-2 bg-raised shadow-[0_24px_64px_-20px_rgb(0_0_0/0.9)]"
        data-mod-settings={mod.id}
      >
        <header className="flex items-start gap-3 px-5 pt-5 pb-4">
          <ModIcon name={name} url={registryIcon(mod.id)} size={40} className="shrink-0" />
          <div className="min-w-0 flex-1">
            <h3 id="mod-settings-title" className="truncate text-[15px] font-semibold text-ink">
              {t("modsettings.label", { name })}
            </h3>
            <div className="mt-0.5 text-xs text-ink-3">
              <span className="font-mono">{mod.version}</span>
              {mod.schemaSource === "inferred" && <span title={t("modsettings.inferred_title")}> · {t("modsettings.inferred")}</span>}
              {dirty && <span className="text-warn" data-unsaved> · {t("modsettings.unsaved")}</span>}
            </div>
          </div>
          <IconButton label={t("modsettings.close")} onClick={requestClose}>
            <X />
          </IconButton>
        </header>

        <div className="min-h-0 flex-1 overflow-y-auto border-t border-line px-5 py-1" data-settings-body>
          <PermissionSummary kind={mod.accessKind} capabilities={mod.capabilities} curated={mod.curated} className="my-3" />
          <ModRelations dependencies={installedDependencies(mod)} conflicts={mod.conflicts ?? []} className="my-3" />
          {readOnly && <div className="my-3 text-xs text-warn">{readOnly}</div>}
          {mod.settingsIssues.length > 0 && (
            <div className="my-3 text-xs text-warn">
              {mod.settingsIssues.map((i) => (
                <div key={i}>{i}</div>
              ))}
            </div>
          )}
          {mod.schema.length === 0 ? (
            <div className="py-10 text-center text-xs text-ink-3">{t("modsettings.no_settings")}</div>
          ) : (
            <div className="border-t border-line">
              {mod.schema.map((f) => (
                <FieldEditor key={f.key} field={f} value={draft[f.key] ?? defaultOf(f)} onChange={(v) => set(f.key, v)} disabled={!!readOnly} />
              ))}
            </div>
          )}
        </div>

        <footer className="border-t border-line px-5 py-3">
          <MiddlePath path={mod.settingsFile} className="mb-3 text-[11px] text-ink-3" />
          <div className="flex items-center justify-between">
            <Button variant="ghost" size="sm" onClick={reset} disabled={busy || !!atDefaults || !!readOnly}>
              {t("modsettings.reset")}
            </Button>
            <div className="flex gap-2">
              <Button variant="ghost" onClick={onClose}>
                {t("common.cancel")}
              </Button>
              <Button variant="primary" onClick={save} disabled={busy || !dirty || !!readOnly} title={t("modsettings.save_title")}>
                {t("common.save")}
              </Button>
            </div>
          </div>
        </footer>
      </Dialog>
      <ConfirmDialog
        open={asking}
        caution
        danger
        title={t("modsettings.discard_title")}
        body={t("modsettings.discard_body", { name })}
        confirm={t("modsettings.discard")}
        onClose={() => setAsking(false)}
        onConfirm={onClose}
      />
    </>
  );
}

function FieldEditor({ field: f, value, onChange, disabled }: { field: Field; value: SettingValue; onChange: (v: SettingValue) => void; disabled: boolean }) {
  const { t, lang } = useT();
  const changed = value !== defaultOf(f);
  const label = localized(f.labelI18n, lang, f.label) || f.key;
  const description = localized(f.descriptionI18n, lang, f.description ?? "");
  // The default in words: On or Off for a switch, a choice's label in the player's language.
  const labels = f.type === "choice" ? choiceLabels(f, lang) : [];
  const shown = settingText(
    { type: f.type, options: f.type === "choice" ? f.options.map((o, i) => ({ value: o, label: labels[i] })) : undefined },
    defaultOf(f),
    (on) => t(on ? "common.on" : "common.off"),
  );
  const head = (
    <div className="min-w-0">
      <div className="flex items-baseline gap-2 text-[13px] text-ink" title={f.key}>
        {label}
        {changed && (
          <span className="shrink-0 text-xs text-ink-3" title={t("modsettings.default_title", { value: shown })}>
            {t("modsettings.changed")}
          </span>
        )}
      </div>
      {description && <p className="mt-0.5 text-xs text-ink-2">{description}</p>}
      <div className="mt-0.5 text-xs text-ink-3">
        {t("modsettings.default", { value: shown })}
        {(f.type === "int" || f.type === "float") && ` · ${t("modsettings.range", { min: String(f.min), max: String(f.max) })}`}
      </div>
    </div>
  );
  const wrap = "border-b border-line py-3.5 last:border-0";

  switch (f.type) {
    case "bool":
      return (
        <label className={cx(wrap, "flex cursor-pointer items-center justify-between gap-6")} data-field={f.key}>
          {head}
          <Toggle checked={value === true} onChange={onChange} disabled={disabled} label={label} />
        </label>
      );
    case "int":
    case "float": {
      const n = typeof value === "number" ? value : Number(value);
      const step = fieldStep(f);
      const fix = (v: number) => (f.type === "int" ? Math.round(v) : Math.round(v * 1000) / 1000);
      return (
        <div className={wrap} data-field={f.key}>
          <div className="flex items-center justify-between gap-6">
            {head}
            <Stepper value={n} min={f.min} max={f.max} step={step} onChange={(v) => onChange(fix(v))} disabled={disabled} label={label} />
          </div>
          <input
            type="range"
            className="mt-3 w-full accent-[#ff7a1a]"
            min={f.min}
            max={f.max}
            step={step}
            value={n}
            disabled={disabled}
            aria-label={label}
            onInput={(e) => onChange(fix(Number(e.currentTarget.value)))}
          />
        </div>
      );
    }
    case "choice": {
      // The option is what is saved; the player's language only changes the label shown for it.
      const options = f.options.map((o, i) => ({ value: o, label: labels[i] }));
      return (
        <div className={cx(wrap, "flex flex-col gap-3")} data-field={f.key}>
          {head}
          {f.options.length <= 4 ? (
            <Segmented value={String(value)} options={options} onChange={onChange} disabled={disabled} label={label} />
          ) : (
            <Select value={String(value)} options={options} onChange={onChange} disabled={disabled} />
          )}
        </div>
      );
    }
    case "text":
      return (
        <div className={cx(wrap, "flex flex-col gap-3")} data-field={f.key}>
          {head}
          <input className="input" value={String(value)} maxLength={f.maxLen} onInput={(e) => onChange(e.currentTarget.value)} disabled={disabled} spellcheck={false} aria-label={label} />
        </div>
      );
  }
}
