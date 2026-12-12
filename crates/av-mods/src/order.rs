//! The load order of the enabled mods, and why any enabled mod does not load.
//!
//! A mod loads after its dependencies, after the mods in its `load.after` and before those in its
//! `load.before` (when they are enabled); among mods free to go, lower `load.priority` first, then
//! by id, so the order depends only on the manifests and the enabled set. For content mods the order
//! is the order their packages are mounted: like plugins, a later one overrides.
//!
//! A mod is skipped, with its reason, when a dependency is missing, not enabled, of the wrong version
//! or itself skipped; when it conflicts with another enabled mod (both are skipped: the resolver does
//! not choose for the user); or when it is part of an ordering cycle (every member is skipped and the
//! cycle is named). The rest still load. An `optional` dependency that is missing, not enabled or
//! skipped does not skip the mod; one that loads goes first and must be of a fitting version.
//!
//! A dependency in the table form pins settings of the dependency ([`LoadPlan::pins`]): while the
//! dependent loads, those settings read the pinned values. A pin the dependency's manifest does not
//! allow (an undeclared key, a value of another kind or out of range) skips the dependent as a manifest
//! error. Two loading mods may pin one setting only to the same value: the one later in the load order
//! that pins another value is skipped, naming the earlier one.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use avenue_mod_api::SettingValue;
use semver::{Version, VersionReq};

use crate::choices::Choices;
use crate::error::ManifestError;
use crate::id::ModId;
use crate::manifest::{Dependency, InterfaceRole, Manifest};

/// Why an enabled mod does not load. `BadPin`: a setting pinned in `[dependencies.<dep>] settings` does not fit the
/// dependency's manifest. `PinConflict`: the mod pins a setting of `dep` to another value than `with`, a mod earlier
/// in the load order, does. `DeterministicSkip`: the game runs deterministically (a replay, a scenario) and the
/// manifest says `[runtime] deterministic = "skip"`. `MissingInterface`: a `uses` row of `[[interfaces]]` that is not
/// optional, and no dependency that loads provides `interface@major`. `InterfaceAmbiguous`: two or more loading
/// dependencies provide the interface a `uses` row names, so which one it talks to would be a guess (host-only, never
/// on the wire).
#[derive(Debug, Clone, PartialEq)]
pub enum SkipReason {
    NotAvailable,
    MissingDependency {
        dep: ModId,
        required: VersionReq,
    },
    DependencyVersion {
        dep: ModId,
        required: VersionReq,
        found: Version,
    },
    DependencyNotEnabled {
        dep: ModId,
    },
    DependencySkipped {
        dep: ModId,
    },
    Conflict {
        with: ModId,
    },
    Cycle {
        members: Vec<ModId>,
    },
    /// A manifest error found when the mods are ordered: a pin the dependency's manifest does not allow, or a `uses`
    /// row whose `optional` differs from the dependency that provides it.
    BadPin(ManifestError),
    PinConflict {
        dep: ModId,
        key: String,
        with: ModId,
    },
    DeterministicSkip,
    MissingInterface {
        interface: String,
        major: u16,
    },
    InterfaceAmbiguous {
        interface: String,
        major: u16,
        providers: Vec<ModId>,
    },
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkipReason::NotAvailable => write!(f, "enabled, but not installed"),
            SkipReason::MissingDependency { dep, required } => {
                write!(f, "needs {dep} {required}, which is not installed")
            }
            SkipReason::DependencyVersion { dep, required, found } => {
                write!(f, "needs {dep} {required}, found {found}")
            }
            SkipReason::DependencyNotEnabled { dep } => write!(f, "needs {dep}, which is not enabled"),
            SkipReason::DependencySkipped { dep } => write!(f, "needs {dep}, which did not load"),
            SkipReason::Conflict { with } => write!(f, "conflicts with {with}"),
            SkipReason::Cycle { members } => {
                let names: Vec<&str> = members.iter().map(ModId::as_str).collect();
                write!(f, "load-order cycle: {}", names.join(" -> "))
            }
            SkipReason::BadPin(error) => write!(f, "manifest error: {error}"),
            SkipReason::PinConflict { dep, key, with } => {
                write!(f, "pins {dep}'s setting {key} to another value than {with} does")
            }
            SkipReason::DeterministicSkip => write!(f, "left out of deterministic runs, as its manifest asks"),
            SkipReason::MissingInterface { interface, major } => {
                write!(f, "uses the interface {interface}@{major}, which no dependency that loads provides")
            }
            SkipReason::InterfaceAmbiguous { interface, major, providers } => {
                let names: Vec<&str> = providers.iter().map(ModId::as_str).collect();
                write!(
                    f,
                    "uses the interface {interface}@{major}, which several dependencies provide: {}",
                    names.join(", ")
                )
            }
        }
    }
}

/// A setting of a dependency held at one value while the mods that pin it are on.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub value: SettingValue,
    /// The mods that pin it, in load order.
    pub by: Vec<ModId>,
}

impl Pin {
    /// The mods that pin it, as one line (`a, b`).
    #[must_use]
    pub fn holders(&self) -> String {
        self.by.iter().map(ModId::as_str).collect::<Vec<_>>().join(", ")
    }
}

/// The pinned settings of one mod, by key.
pub type Pins = BTreeMap<String, Pin>;

/// The result of [`resolve`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LoadPlan {
    /// The mods that load, in order.
    pub order: Vec<ModId>,
    /// The enabled mods that do not, by id.
    pub skipped: BTreeMap<ModId, SkipReason>,
    /// The settings the loading mods pin on their dependencies, by dependency.
    pub pins: BTreeMap<ModId, Pins>,
}

impl LoadPlan {
    /// Takes `id` out of the load order and its pins with it (a live disable).
    pub fn drop_mod(&mut self, id: &ModId) {
        self.order.retain(|kept| kept != id);
        for pins in self.pins.values_mut() {
            for pin in pins.values_mut() {
                pin.by.retain(|by| by != id);
            }
            pins.retain(|_, pin| !pin.by.is_empty());
        }
        self.pins.retain(|_, pins| !pins.is_empty());
    }
}

/// Orders the enabled mods among `available`.
pub fn resolve<'a>(available: impl IntoIterator<Item = &'a Manifest>, choices: &Choices) -> LoadPlan {
    let by_id: BTreeMap<&str, &Manifest> =
        available.into_iter().map(|manifest| (manifest.id.as_str(), manifest)).collect();
    let mut plan = LoadPlan::default();
    let mut active: BTreeSet<&str> = BTreeSet::new();
    for id in choices.enabled() {
        match by_id.get_key_value(id.as_str()) {
            Some((&key, _)) => {
                active.insert(key);
            }
            None => {
                plan.skipped.insert(id.clone(), SkipReason::NotAvailable);
            }
        }
    }
    // Each round either finishes or skips at least one mod, so this ends.
    loop {
        let problem = first_dependency_problem(&active, &by_id, choices, &plan.skipped)
            .or_else(|| first_interface_problem(&active, &by_id));
        if let Some((id, reason)) = problem {
            active.remove(id.as_str());
            plan.skipped.insert(id, reason);
            continue;
        }
        let conflicts = conflicting(&active, &by_id);
        if !conflicts.is_empty() {
            for (id, with) in conflicts {
                active.remove(id.as_str());
                plan.skipped.insert(id, SkipReason::Conflict { with });
            }
            continue;
        }
        match topological(&active, &by_id) {
            Ok(order) => match pins_of(&order, &by_id) {
                Ok(pins) => {
                    plan.order = order.into_iter().map(|id| by_id[id].id.clone()).collect();
                    plan.pins = pins;
                    return plan;
                }
                Err((id, reason)) => {
                    active.remove(id.as_str());
                    plan.skipped.insert(id, reason);
                }
            },
            Err(cycles) => {
                for members in cycles {
                    skip_cycle(&mut active, &mut plan, &by_id, &members);
                }
            }
        }
    }
}

/// Skips every member of one ordering cycle, naming the whole cycle as the reason.
fn skip_cycle<'a>(
    active: &mut BTreeSet<&'a str>,
    plan: &mut LoadPlan,
    by_id: &BTreeMap<&str, &Manifest>,
    members: &[&'a str],
) {
    let ids: Vec<ModId> = members.iter().map(|id| by_id[id].id.clone()).collect();
    for id in members {
        active.remove(id);
        plan.skipped.insert(by_id[id].id.clone(), SkipReason::Cycle { members: ids.clone() });
    }
}

fn first_dependency_problem(
    active: &BTreeSet<&str>,
    by_id: &BTreeMap<&str, &Manifest>,
    choices: &Choices,
    skipped: &BTreeMap<ModId, SkipReason>,
) -> Option<(ModId, SkipReason)> {
    for id in active {
        let manifest = by_id[id];
        for dep in &manifest.dependencies {
            // An optional dependency that is missing, off or left out is simply not there; one that loads must fit.
            if dep.optional && !active.contains(dep.id.as_str()) {
                continue;
            }
            let reason = match by_id.get(dep.id.as_str()) {
                None => SkipReason::MissingDependency { dep: dep.id.clone(), required: dep.version.clone() },
                Some(d) if !dep.version.matches(&d.version) => SkipReason::DependencyVersion {
                    dep: dep.id.clone(),
                    required: dep.version.clone(),
                    found: d.version.clone(),
                },
                Some(d) => match dep.pinned_values(d) {
                    Err(error) => SkipReason::BadPin(error),
                    Ok(_) if !choices.is_enabled(dep.id.as_str()) => {
                        SkipReason::DependencyNotEnabled { dep: dep.id.clone() }
                    }
                    Ok(_) if skipped.contains_key(&dep.id) => SkipReason::DependencySkipped { dep: dep.id.clone() },
                    Ok(_) => continue,
                },
            };
            return Some((manifest.id.clone(), reason));
        }
    }
    None
}

/// The first active mod with a `uses` row of `[[interfaces]]` that does not resolve, with its reason. A row resolves
/// to the one direct dependency that is loading (still active) and provides `name@major`. Two or more such
/// dependencies are ambiguous. None skips the mod, unless the row is optional. A provider dependency whose `optional`
/// flag differs from the row's is a manifest error of the user. Runs after [`first_dependency_problem`] found
/// nothing, so a required dependency is active here.
fn first_interface_problem(active: &BTreeSet<&str>, by_id: &BTreeMap<&str, &Manifest>) -> Option<(ModId, SkipReason)> {
    for id in active {
        let manifest = by_id[id];
        for used in &manifest.interfaces {
            let InterfaceRole::Uses { optional } = used.role else { continue };
            let providers: Vec<&Dependency> = manifest
                .dependencies
                .iter()
                .filter(|dep| active.contains(dep.id.as_str()))
                .filter(|dep| {
                    by_id[dep.id.as_str()].interfaces.iter().any(|row| row.provides() && row.is(&used.name, used.major))
                })
                .collect();
            let reason = match providers.as_slice() {
                [] if optional => continue,
                [] => SkipReason::MissingInterface { interface: used.name.clone(), major: used.major },
                [provider] if provider.optional == optional => continue,
                [provider] => SkipReason::BadPin(ManifestError::InvalidRequirement {
                    field: "interfaces.optional".to_owned(),
                    value: used.to_string(),
                    message: format!("must match the optional flag of the dependency {} that provides it", provider.id),
                }),
                several => SkipReason::InterfaceAmbiguous {
                    interface: used.name.clone(),
                    major: used.major,
                    providers: several.iter().map(|dep| dep.id.clone()).collect(),
                },
            };
            return Some((manifest.id.clone(), reason));
        }
    }
    None
}

/// The pins of the mods of `order`, walked in load order; the first mod that pins a setting to another value than
/// an earlier mod does is answered with its reason instead. Only dependencies that load are pinned: an `optional`
/// one that is installed but off or skipped holds no pin and its manifest does not judge the pin.
fn pins_of(order: &[&str], by_id: &BTreeMap<&str, &Manifest>) -> Result<BTreeMap<ModId, Pins>, (ModId, SkipReason)> {
    let mut pins: BTreeMap<ModId, Pins> = BTreeMap::new();
    for &id in order {
        let manifest = by_id[id];
        for dep in manifest.dependencies.iter().filter(|dep| !dep.settings.is_empty()) {
            if !order.contains(&dep.id.as_str()) {
                continue;
            }
            let Some(dependency) = by_id.get(dep.id.as_str()) else { continue };
            let values =
                dep.pinned_values(dependency).map_err(|error| (manifest.id.clone(), SkipReason::BadPin(error)))?;
            let held = pins.entry(dep.id.clone()).or_default();
            for (key, value) in values {
                match held.get_mut(&key) {
                    Some(pin) if pin.value != value => {
                        let with = pin.by[0].clone();
                        return Err((manifest.id.clone(), SkipReason::PinConflict { dep: dep.id.clone(), key, with }));
                    }
                    Some(pin) => pin.by.push(manifest.id.clone()),
                    None => {
                        held.insert(key, Pin { value, by: vec![manifest.id.clone()] });
                    }
                }
            }
        }
    }
    Ok(pins)
}

/// The mods that enabling `id` brings on with it: its dependencies that are installed in a version it accepts, and
/// theirs; an `optional` dependency is not brought on. A dependency that is missing or of another version is left
/// out, so the load order names it as the reason the mod is skipped. The Mods screen enables these with the mod; a
/// launcher that writes the choices file itself does the same.
pub fn dependency_closure<'a>(manifests: impl IntoIterator<Item = &'a Manifest>, id: &str) -> Vec<ModId> {
    let by_id: BTreeMap<&str, &Manifest> = manifests.into_iter().map(|m| (m.id.as_str(), m)).collect();
    let mut found: Vec<ModId> = Vec::new();
    let mut todo = vec![id];
    while let Some(next) = todo.pop() {
        let Some(manifest) = by_id.get(next) else { continue };
        for dep in manifest.dependencies.iter().filter(|dep| !dep.optional) {
            let fits = by_id.get(dep.id.as_str()).is_some_and(|found| dep.version.matches(&found.version));
            if fits && dep.id.as_str() != id && !found.contains(&dep.id) {
                found.push(dep.id.clone());
                todo.push(dep.id.as_str());
            }
        }
    }
    found
}

/// Every active mod in a conflict, with the first mod (by id) it conflicts with.
fn conflicting(active: &BTreeSet<&str>, by_id: &BTreeMap<&str, &Manifest>) -> Vec<(ModId, ModId)> {
    active
        .iter()
        .filter_map(|a| {
            let manifest = by_id[a];
            active
                .iter()
                .find(|b| *b != a && manifest.conflicts_with(by_id[*b]))
                .map(|b| (manifest.id.clone(), by_id[b].id.clone()))
        })
        .collect()
}

/// The edges `from -> to` ("from loads first") among the active mods.
fn edges<'a>(
    active: &BTreeSet<&'a str>,
    by_id: &BTreeMap<&'a str, &'a Manifest>,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let mut out: BTreeMap<&str, BTreeSet<&str>> = active.iter().map(|id| (*id, BTreeSet::new())).collect();
    for &id in active {
        let manifest = by_id[id];
        let firsts = manifest.dependencies.iter().map(|dep| &dep.id).chain(&manifest.load.after);
        for first in firsts {
            if let Some(&first) = active.get(first.as_str()) {
                out.entry(first).or_default().insert(id);
            }
        }
        for later in &manifest.load.before {
            if let Some(&later) = active.get(later.as_str()) {
                out.entry(id).or_default().insert(later);
            }
        }
    }
    out
}

/// Kahn's algorithm with a (priority, id) queue. `Err` holds the cycles (strongly connected sets of
/// two or more mods, each in id order) when some mods cannot be placed.
fn topological<'a>(
    active: &BTreeSet<&'a str>,
    by_id: &BTreeMap<&'a str, &'a Manifest>,
) -> Result<Vec<&'a str>, Vec<Vec<&'a str>>> {
    let out = edges(active, by_id);
    let mut indegree: BTreeMap<&str, usize> = active.iter().map(|mod_id| (*mod_id, 0)).collect();
    for tos in out.values() {
        for to in tos {
            *indegree.entry(to).or_default() += 1;
        }
    }
    let key = |mod_id: &'a str| (by_id[mod_id].load.priority, mod_id);
    let mut ready: BTreeSet<(i32, &str)> =
        indegree.iter().filter(|(_, n)| **n == 0).map(|(mod_id, _)| key(mod_id)).collect();
    let mut order = Vec::with_capacity(active.len());
    while let Some((_, mod_id)) = ready.pop_first() {
        order.push(mod_id);
        for to in &out[mod_id] {
            let n = indegree.entry(to).or_default();
            *n -= 1;
            if *n == 0 {
                ready.insert(key(to));
            }
        }
    }
    if order.len() == active.len() {
        return Ok(order);
    }
    let placed: BTreeSet<&str> = order.into_iter().collect();
    let left: BTreeSet<&str> = active.difference(&placed).copied().collect();
    let reach: BTreeMap<&str, BTreeSet<&str>> =
        left.iter().map(|mod_id| (*mod_id, reachable_within(&out, &left, mod_id))).collect();
    let mut cycles: Vec<Vec<&str>> = Vec::new();
    for &mod_id in &left {
        if cycles.iter().any(|c| c.contains(&mod_id)) || !reach[mod_id].contains(mod_id) {
            continue;
        }
        cycles.push(
            left.iter()
                .copied()
                .filter(|other| reach[mod_id].contains(other) && reach[other].contains(mod_id))
                .collect(),
        );
    }
    Err(cycles)
}

/// The mods in `left` reachable from `from` along the `out` edges (not counting `from` itself).
fn reachable_within<'a>(
    out: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    left: &BTreeSet<&'a str>,
    from: &'a str,
) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![from];
    while let Some(n) = stack.pop() {
        for to in out[n].iter().filter(|target| left.contains(*target)) {
            if !seen.insert(*to) {
                continue;
            }
            stack.push(to);
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, extra: &str) -> Manifest {
        let head = format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.2.0\"\napi = \"1.0\"\n");
        let text = format!("{head}kind = \"content\"\n{extra}");
        Manifest::parse(&text).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn on(ids: &[&str]) -> Choices {
        let mut choices = Choices::default();
        for id in ids {
            choices.set_enabled(ModId::new(*id).unwrap(), true);
        }
        choices
    }

    fn order(plan: &LoadPlan) -> Vec<&str> {
        plan.order.iter().map(ModId::as_str).collect()
    }

    fn reason<'a>(plan: &'a LoadPlan, id: &str) -> Option<&'a SkipReason> {
        plan.skipped.get(id)
    }

    #[test]
    fn nothing_enabled_loads_nothing() {
        let mods = [m("a", ""), m("b", "")];
        let plan = resolve(&mods, &Choices::default());
        assert!(plan.order.is_empty() && plan.skipped.is_empty());
    }

    #[test]
    fn only_enabled_mods_load_in_id_order_by_default() {
        let mods = [m("c", ""), m("a", ""), m("b", "")];
        let plan = resolve(&mods, &on(&["c", "a"]));
        assert_eq!(order(&plan), ["a", "c"]);
    }

    #[test]
    fn dependencies_first_then_hints_then_priority() {
        let mods = [
            m("app", "[dependencies]\nlib = \"^1\""),
            m("lib", ""),
            m("late", "[load]\npriority = 10"),
            m("early", "[load]\npriority = -10"),
            m("after_app", "[load]\nafter = [\"app\", \"not_enabled\"]"),
            m("zz_before_lib", "[load]\nbefore = [\"lib\"]"),
        ];
        let plan = resolve(&mods, &on(&["app", "lib", "late", "early", "after_app", "zz_before_lib"]));
        assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
        let ordered = order(&plan);
        let pos = |wanted| ordered.iter().position(|x| *x == wanted).unwrap();
        assert_eq!(ordered[0], "early");
        assert_eq!(*ordered.last().unwrap(), "late");
        assert!(pos("zz_before_lib") < pos("lib") && pos("lib") < pos("app") && pos("app") < pos("after_app"));
    }

    #[test]
    fn dependency_problems_skip_the_dependent_only() {
        let mods = [
            m("needs_missing", "[dependencies]\nghost = \"1\""),
            m("needs_new", "[dependencies]\nlib = \"^2\""),
            m("needs_off", "[dependencies]\noff = \"1\""),
            m("lib", ""),
            m("off", ""),
            m("fine", ""),
        ];
        let plan = resolve(&mods, &on(&["needs_missing", "needs_new", "needs_off", "lib", "fine", "not_installed"]));
        assert_eq!(order(&plan), ["fine", "lib"]);
        assert!(
            matches!(reason(&plan, "needs_missing"), Some(SkipReason::MissingDependency { dep, .. }) if dep.as_str() == "ghost")
        );
        assert!(
            matches!(reason(&plan, "needs_new"), Some(SkipReason::DependencyVersion { found, .. }) if *found == Version::new(1, 2, 0))
        );
        assert!(
            matches!(reason(&plan, "needs_off"), Some(SkipReason::DependencyNotEnabled { dep }) if dep.as_str() == "off")
        );
        assert_eq!(reason(&plan, "not_installed"), Some(&SkipReason::NotAvailable));
    }

    #[test]
    fn a_skipped_dependency_skips_its_dependents_transitively() {
        let mods = [
            m("top", "[dependencies]\nmid = \"1\""),
            m("mid", "[dependencies]\nbase = \"1\""),
            m("base", "[dependencies]\nghost = \"1\""),
        ];
        let plan = resolve(&mods, &on(&["top", "mid", "base"]));
        assert!(plan.order.is_empty());
        assert!(matches!(reason(&plan, "base"), Some(SkipReason::MissingDependency { .. })));
        assert!(matches!(reason(&plan, "mid"), Some(SkipReason::DependencySkipped { dep }) if dep.as_str() == "base"));
        assert!(matches!(reason(&plan, "top"), Some(SkipReason::DependencySkipped { dep }) if dep.as_str() == "mid"));
    }

    #[test]
    fn conflicts_skip_both_sides() {
        let mods = [m("a", "conflicts = [\"b\"]"), m("b", ""), m("c", "")];
        let plan = resolve(&mods, &on(&["a", "b", "c"]));
        assert_eq!(order(&plan), ["c"]);
        assert!(matches!(reason(&plan, "a"), Some(SkipReason::Conflict { with }) if with.as_str() == "b"));
        assert!(matches!(reason(&plan, "b"), Some(SkipReason::Conflict { with }) if with.as_str() == "a"));
        // Only one side enabled: no conflict.
        assert_eq!(order(&resolve(&mods, &on(&["a", "c"]))), ["a", "c"]);
    }

    #[test]
    fn cycles_are_reported_and_the_rest_loads() {
        let mods = [
            m("x", "[dependencies]\ny = \"1\""),
            m("y", "[dependencies]\nz = \"1\""),
            m("z", "[load]\nafter = [\"x\"]"),
            m("uses_x", "[dependencies]\nx = \"1\""),
            m("after_z", "[load]\nafter = [\"z\"]"),
            m("free", ""),
            m("p", "[load]\nbefore = [\"q\"]"),
            m("q", "[load]\nbefore = [\"p\"]"),
        ];
        let plan = resolve(&mods, &on(&["x", "y", "z", "uses_x", "after_z", "free", "p", "q"]));
        assert_eq!(order(&plan), ["after_z", "free"], "{:?}", plan.skipped);
        let xyz: Vec<ModId> = ["x", "y", "z"].iter().map(|id_text| ModId::new(*id_text).unwrap()).collect();
        for id in ["x", "y", "z"] {
            assert_eq!(reason(&plan, id), Some(&SkipReason::Cycle { members: xyz.clone() }), "{id}");
        }
        assert!(matches!(reason(&plan, "p"), Some(SkipReason::Cycle { members }) if members.len() == 2));
        assert!(matches!(reason(&plan, "uses_x"), Some(SkipReason::DependencySkipped { dep }) if dep.as_str() == "x"));
        assert_eq!(reason(&plan, "x").unwrap().to_string(), "load-order cycle: x -> y -> z");
    }

    #[test]
    fn the_order_does_not_depend_on_the_input_order() {
        let a = [m("a", ""), m("b", "[load]\nafter = [\"c\"]"), m("c", "")];
        let b = [m("c", ""), m("b", "[load]\nafter = [\"c\"]"), m("a", "")];
        let e = on(&["a", "b", "c"]);
        assert_eq!(resolve(&a, &e), resolve(&b, &e));
        assert_eq!(order(&resolve(&a, &e)), ["a", "c", "b"]);
    }

    /// The dependency the pin tests pin: one bool setting, off by default.
    fn fixes() -> Manifest {
        m("fixes", "[settings.fix]\nkind = \"bool\"\ndefault = false")
    }

    fn pinning(id: &str, fix: &str) -> Manifest {
        m(id, &format!("[dependencies.fixes]\nversion = \"^1\"\nsettings = {{ fix = {fix} }}"))
    }

    /// Behaviour: the plan gathers the pins of the loading mods by dependency and key, with the mods that pin each in
    /// load order; two mods pinning one setting to the same value both load. Why: rules 2 and 4 of the pins; the host
    /// and the launcher read who holds a setting from here.
    #[test]
    fn pins_are_gathered_by_dependency_with_who_pins_them() {
        let mods = [fixes(), pinning("a", "true"), pinning("b", "true")];
        let plan = resolve(&mods, &on(&["fixes", "a", "b"]));
        assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
        let pin = &plan.pins["fixes"]["fix"];
        assert_eq!(pin.value, SettingValue::Bool(true));
        assert_eq!(pin.holders(), "a, b");
    }

    /// Behaviour: a pin the dependency's manifest does not allow skips the dependent as a manifest error naming the
    /// key; the dependency still loads, unpinned. Why: rule 3 of the pins.
    #[test]
    fn a_pin_that_does_not_fit_skips_the_dependent_as_a_manifest_error() {
        let mods =
            [fixes(), pinning("a", "1"), m("b", "[dependencies.fixes]\nversion = \"1\"\nsettings = { nope = 1 }")];
        let plan = resolve(&mods, &on(&["fixes", "a", "b"]));
        assert_eq!(order(&plan), ["fixes"]);
        assert!(plan.pins.is_empty());
        for (id, key) in [("a", "fix"), ("b", "nope")] {
            let skipped = reason(&plan, id);
            assert!(
                matches!(skipped, Some(SkipReason::BadPin(ManifestError::Pin { key: got, .. })) if got == key),
                "{id}: {skipped:?}"
            );
        }
        assert!(
            reason(&plan, "a").unwrap().to_string().starts_with("manifest error: [dependencies.fixes] settings.fix")
        );
    }

    /// Behaviour: two enabled mods pinning one setting to different values is a conflict: the one later in the load
    /// order is skipped naming the earlier, and its own dependents with it; the earlier one's pin holds. Why: rule 4 of
    /// the pins; the dependency can read one value only, and skipping the later mod keeps the earlier load as it was.
    #[test]
    fn two_mods_pinning_one_setting_differently_skip_the_later_one() {
        let mods = [fixes(), pinning("a", "true"), pinning("b", "false"), m("c", "[dependencies]\nb = \"1\"")];
        let plan = resolve(&mods, &on(&["fixes", "a", "b", "c"]));
        assert_eq!(order(&plan), ["fixes", "a"]);
        let skipped = reason(&plan, "b").unwrap();
        assert!(
            matches!(skipped, SkipReason::PinConflict { dep, key, with } if dep.as_str() == "fixes" && key == "fix" && with.as_str() == "a")
        );
        assert_eq!(skipped.to_string(), "pins fixes's setting fix to another value than a does");
        assert!(matches!(reason(&plan, "c"), Some(SkipReason::DependencySkipped { dep }) if dep.as_str() == "b"));
        assert_eq!(plan.pins["fixes"]["fix"].value, SettingValue::Bool(true));
    }

    /// Behaviour: with the dependency off, a mod that pins it is skipped for want of it and pins nothing. Why: rule 5
    /// of the pins; turning the dependency off turns its dependents off, with the reason on their row.
    #[test]
    fn a_dependency_turned_off_turns_its_pinning_dependent_off() {
        let mods = [fixes(), pinning("a", "true")];
        let plan = resolve(&mods, &on(&["a"]));
        assert!(plan.order.is_empty() && plan.pins.is_empty());
        assert_eq!(reason(&plan, "a").unwrap().to_string(), "needs fixes, which is not enabled");
    }

    /// Behaviour: a pin on an `optional` dependency that does not load (installed but not enabled, or skipped) is not
    /// checked and not held: the dependent loads, the plan pins nothing on the absent dependency, and two dependents
    /// pinning it to different values both load. Why: an optional dependency that is not there "does not skip the
    /// mod" (module doc); its pins only mean something while it loads, so checking them against a manifest that is
    /// installed but off skipped a mod for a setting nobody reads.
    #[test]
    fn a_pin_on_an_optional_dependency_that_does_not_load_is_ignored() {
        let optional = |id: &str, settings: &str| {
            m(id, &format!("[dependencies.fixes]\nversion = \"^1\"\noptional = true\nsettings = {{ {settings} }}"))
        };
        let mods = [fixes(), optional("a", "nope = 1"), optional("b", "fix = true"), optional("c", "fix = false")];
        let plan = resolve(&mods, &on(&["a", "b", "c"]));
        assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
        assert_eq!(order(&plan), ["a", "b", "c"]);
        assert!(plan.pins.is_empty(), "{:?}", plan.pins);
        // With the dependency on, the same pins are checked and held as usual.
        let plan = resolve(&mods, &on(&["fixes", "a", "b", "c"]));
        assert!(matches!(reason(&plan, "a"), Some(SkipReason::BadPin(_))), "{:?}", plan.skipped);
        assert!(matches!(reason(&plan, "c"), Some(SkipReason::PinConflict { .. })), "{:?}", plan.skipped);
        assert_eq!(order(&plan), ["fixes", "b"]);
    }

    /// Behaviour: a dependency cycle through a dependency table is still a cycle: every member is skipped and nothing
    /// is pinned. Why: rule 6 of the pins; the table form changes nothing of the ordering.
    #[test]
    fn a_cycle_through_a_pinning_dependency_stays_a_cycle() {
        let mods = [
            m("fixes", "[settings.fix]\nkind = \"bool\"\ndefault = false\n[dependencies]\na = \"1\""),
            pinning("a", "true"),
        ];
        let plan = resolve(&mods, &on(&["fixes", "a"]));
        assert!(plan.order.is_empty() && plan.pins.is_empty());
        assert!(matches!(reason(&plan, "a"), Some(SkipReason::Cycle { .. })));
        assert!(matches!(reason(&plan, "fixes"), Some(SkipReason::Cycle { .. })));
    }

    /// A mod at API 1.3 (where `[[interfaces]]` is read) with `extra` in its manifest.
    fn m13(id: &str, extra: &str) -> Manifest {
        let text =
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.2.0\"\napi = \"1.3\"\nkind = \"content\"\n{extra}");
        Manifest::parse(&text).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// Behaviour: a mod whose required `uses` row names an interface its loading dependency does not provide (no
    /// such row, or another major) is skipped, naming the interface; the dependency still loads.
    /// Why: 6.3a: a used interface is resolved at load on top of the dependency resolution; a user that would talk to
    /// nobody must not run as if it did.
    #[test]
    fn a_used_interface_without_a_provider_skips_the_user() {
        let lib = m13("lib", "[[interfaces]]\nprovides = \"transit.fares@2\"");
        let user = m13("user", "[dependencies]\nlib = \"1\"\n[[interfaces]]\nuses = \"transit.fares@1\"");
        let plan = resolve(&[lib, user], &on(&["lib", "user"]));
        assert_eq!(order(&plan), ["lib"]);
        let missing = SkipReason::MissingInterface { interface: "transit.fares".to_owned(), major: 1 };
        assert_eq!(reason(&plan, "user"), Some(&missing));
        assert_eq!(missing.to_string(), "uses the interface transit.fares@1, which no dependency that loads provides");

        let lib = m13("lib", "[[interfaces]]\nprovides = \"transit.fares@1\"");
        let user = m13("user", "[dependencies]\nlib = \"1\"\n[[interfaces]]\nuses = \"transit.fares@1\"");
        let plan = resolve(&[lib, user], &on(&["lib", "user"]));
        assert_eq!(order(&plan), ["lib", "user"], "the provider goes first and the user loads");
    }

    /// Behaviour: an optional `uses` row (on an optional dependency) loads the mod without the provider: the
    /// provider off, or on but not providing it. A required one with the provider off names the dependency.
    /// Why: 6.3a: `optional` mirrors the dependency's flag; an optional extension must not need what it extends.
    #[test]
    fn an_optional_use_loads_without_the_provider() {
        let user_text = "[dependencies.lib]\nversion = \"1\"\noptional = true\n[[interfaces]]\nuses = \"transit.fares@1\"\noptional = true";
        let lib = m13("lib", "[[interfaces]]\nprovides = \"transit.fares@1\"");
        let plan = resolve(&[lib.clone(), m13("user", user_text)], &on(&["user"]));
        assert_eq!(order(&plan), ["user"]);
        let bare = m13("lib", "");
        let plan = resolve(&[bare, m13("user", user_text)], &on(&["lib", "user"]));
        assert_eq!(order(&plan), ["lib", "user"]);
        let required = m13("user", "[dependencies]\nlib = \"1\"\n[[interfaces]]\nuses = \"transit.fares@1\"");
        let plan = resolve(&[lib, required], &on(&["user"]));
        assert_eq!(reason(&plan, "user"), Some(&SkipReason::DependencyNotEnabled { dep: ModId::new("lib").unwrap() }));
    }

    /// Behaviour: two loading dependencies that both provide the interface a `uses` row names skip the user, naming
    /// both; the providers load.
    /// Why: 6.3a: which provider a user talks to is never a guess of the host.
    #[test]
    fn ambiguous_providers_are_refused() {
        let provides = "[[interfaces]]\nprovides = \"transit.fares@1\"";
        let user = m13("user", "[dependencies]\na = \"1\"\nb = \"1\"\n[[interfaces]]\nuses = \"transit.fares@1\"");
        let plan = resolve(&[m13("a", provides), m13("b", provides), user], &on(&["a", "b", "user"]));
        assert_eq!(order(&plan), ["a", "b"]);
        let providers = vec![ModId::new("a").unwrap(), ModId::new("b").unwrap()];
        let ambiguous = SkipReason::InterfaceAmbiguous { interface: "transit.fares".to_owned(), major: 1, providers };
        assert_eq!(reason(&plan, "user"), Some(&ambiguous));
    }

    /// Behaviour: a required `uses` row whose provider dependency is optional does not load: the flags must match.
    /// Why: 6.3a: `optional` on the row mirrors the dependency's flag, so the two can never disagree silently.
    #[test]
    fn a_use_whose_flag_differs_from_its_dependency_is_a_manifest_error() {
        let lib = m13("lib", "[[interfaces]]\nprovides = \"transit.fares@1\"");
        let user = m13(
            "user",
            "[dependencies]\nother = \"1\"\n[dependencies.lib]\nversion = \"1\"\noptional = true\n[[interfaces]]\nuses = \"transit.fares@1\"",
        );
        let plan = resolve(&[lib, m13("other", ""), user], &on(&["lib", "other", "user"]));
        assert_eq!(order(&plan), ["lib", "other"]);
        assert!(matches!(reason(&plan, "user"), Some(SkipReason::BadPin(_))), "{plan:?}");
    }

    /// Behaviour: two mods that each provide what the other uses, each depending on the other, form a cycle: both
    /// are skipped and the cycle is named (a `uses` row always rides on a dependency edge).
    /// Why: 6.3a: interfaces add no ordering of their own, so the existing cycle refusal covers them.
    #[test]
    fn a_provides_uses_cycle_is_named() {
        let a =
            m13("a", "[dependencies]\nb = \"1\"\n[[interfaces]]\nprovides = \"x@1\"\n[[interfaces]]\nuses = \"y@1\"");
        let b =
            m13("b", "[dependencies]\na = \"1\"\n[[interfaces]]\nprovides = \"y@1\"\n[[interfaces]]\nuses = \"x@1\"");
        let plan = resolve(&[a, b], &on(&["a", "b"]));
        assert!(plan.order.is_empty());
        let members = vec![ModId::new("a").unwrap(), ModId::new("b").unwrap()];
        assert_eq!(reason(&plan, "a"), Some(&SkipReason::Cycle { members: members.clone() }));
        assert_eq!(reason(&plan, "b"), Some(&SkipReason::Cycle { members }));
        assert_eq!(reason(&plan, "a").map(ToString::to_string).as_deref(), Some("load-order cycle: a -> b"));
    }

    /// Behaviour: enabling a mod brings on its dependencies, and theirs, that are installed in a version it accepts; a
    /// missing one or one of another version is left out so the plan names it as the reason. Why: rule 1 of the pins.
    #[test]
    fn the_dependency_closure_holds_the_installed_matching_dependencies() {
        let mods = [
            m("top", "[dependencies]\nmid = \"1\"\nghost = \"1\"\nnew = \"^2\""),
            m("mid", "[dependencies]\nbase = \"1\""),
            m("base", ""),
            m("new", ""),
        ];
        let mut closure = dependency_closure(&mods, "top");
        closure.sort();
        assert_eq!(closure.iter().map(ModId::as_str).collect::<Vec<_>>(), ["base", "mid"]);
        assert!(dependency_closure(&mods, "base").is_empty());
    }
}
