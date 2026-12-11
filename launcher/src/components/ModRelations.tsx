// What a mod needs and what it cannot share a city with: its dependencies (with the version asked for and the
// config values it pins on each), its conflicts, and, for an installed mod, what is wrong with them right now.

import { useT } from "../i18n";
import type { ModInfo, ModDependency } from "../types";
import { cx } from "./ui";

/** The dependencies of an installed mod: its manifest's requirement strings with the config it pins on each. */
export function installedDependencies(m: Pick<ModInfo, "dependencies" | "pinned" | "optionalDependencies">): ModDependency[] {
  const optional = new Set(m.optionalDependencies ?? []);
  return Object.entries(m.dependencies ?? {}).map(([id, version]) => ({ id, version, settings: m.pinned?.[id] ?? {}, optional: optional.has(id) }));
}

/** Problems of an installed mod's relations, against the other mods of the profile. `version`: the dependency is
 * installed in a version the requirement does not take. */
export type RelationIssue =
  | { kind: "missing" | "off" | "conflict"; id: string }
  | { kind: "version"; id: string; requirement: string; installed: string };

export function relationIssues(m: ModInfo, all: ModInfo[]): RelationIssue[] {
  const byId = new Map(all.map((x) => [x.id, x]));
  const optional = new Set(m.optionalDependencies ?? []);
  // The launcher's own check (versions included); the id check alone for a list without it.
  const missing = new Map((m.missingDependencies ?? []).map((d) => [d.id, d]));
  const out: RelationIssue[] = [];
  for (const id of Object.keys(m.dependencies ?? {})) {
    if (optional.has(id)) continue;
    const dep = byId.get(id);
    const lack = missing.get(id);
    if (lack?.installed) out.push({ kind: "version", id, requirement: lack.requirement, installed: lack.installed });
    else if (!dep || lack) out.push({ kind: "missing", id });
    else if (m.enabled && !dep.enabled) out.push({ kind: "off", id });
  }
  if (m.enabled) for (const id of m.conflicts ?? []) if (byId.get(id)?.enabled) out.push({ kind: "conflict", id });
  return out;
}

/** "Requires" and "Conflicts with" lists; renders nothing for a mod with neither. `issues` marks the problems. */
export function ModRelations({ dependencies, conflicts, issues = [], className }: { dependencies: ModDependency[]; conflicts: string[]; issues?: RelationIssue[]; className?: string }) {
  const { t } = useT();
  if (dependencies.length === 0 && conflicts.length === 0) return null;
  const flag = (id: string) => issues.find((i) => i.id === id);
  return (
    <div className={cx("text-xs text-ink-3", className)} data-selectable data-relations>
      {dependencies.length > 0 && (
        <div>
          <span className="font-medium text-ink-2">{t("rel.requires")}</span>
          <ul className="mt-0.5 space-y-0.5">
            {dependencies.map((d) => {
              const issue = flag(d.id);
              const pins = Object.entries(d.settings ?? {});
              return (
                <li key={d.id} data-dep={d.id}>
                  <span className="font-mono text-ink-2">{d.id}</span> <span className="font-mono">{d.version}</span>
                  {d.optional && <span className="ml-2">{t("rel.optional")}</span>}
                  {issue?.kind === "missing" && <span className="ml-2 text-warn">{t("rel.missing")}</span>}
                  {issue?.kind === "version" && <span className="ml-2 text-warn">{t("rel.installed_version", { version: issue.installed })}</span>}
                  {issue?.kind === "off" && <span className="ml-2 text-warn">{t("rel.off")}</span>}
                  {pins.length > 0 && (
                    <div className="ml-3 text-ink-3" title={t("rel.pins_title", { id: d.id })}>
                      {t("rel.pins")}{" "}
                      {pins.map(([k, v], i) => (
                        <span key={k}>
                          {i > 0 && ", "}
                          <span className="font-mono text-ink-2">
                            {k} = {v}
                          </span>
                        </span>
                      ))}
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
      )}
      {conflicts.length > 0 && (
        <div className={cx(dependencies.length > 0 && "mt-1")}>
          <span className="font-medium text-ink-2">{t("rel.conflicts")}</span>{" "}
          {conflicts.map((id, i) => (
            <span key={id}>
              {i > 0 && ", "}
              <span className={cx("font-mono", flag(id) ? "text-warn" : "text-ink-2")}>{id}</span>
              {flag(id) && <span className="ml-1 text-warn">({t("rel.conflict_on")})</span>}
            </span>
          ))}
        </div>
      )}
    </div>
  );
}
