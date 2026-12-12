//! System binding, transitively: a mod that needs (not optionally) a mod refused when the systems are bound is refused
//! too, naming it; competing replacements of one slot at cold start are all refused with their dependents, and the
//! game's own system stays in place; a live enable that competes leaves the running owner as it was.

use std::path::Path;

use av_mods::{BaseSystem, Linked, ModError, ModId, ModStatus, Mods, Refused, RunState, Timing};
use avenue_mod_api::{
    API, Date, Hook, Hooks, NativeMod, Registrar, SimHost, SystemId, SystemSpec, SystemStepEvent, TickEvent,
};

use crate::support::{Recorder, load};

/// The route slot of the game's catalogue, under a test id.
const ROUTES: BaseSystem<'static> = BaseSystem { id: SystemId(100), name: "traffic.routes@1" };
/// The grant a replacement of the route slot needs.
const GRANT: &str = "replace-traffic-routes";
/// The `[[providers]]` row of the router every replacer here registers.
const PROVIDER: &str = "[[providers]]\nname = \"router\"\nreplaces = \"traffic.routes@1\"\n";

/// The manifest of the native mod `id` at API 1.3, with `capabilities` and `extra` (dependencies, providers) before
/// `[native]`. Leaked, as `Linked` holds a `&'static str`.
fn manifest(id: &str, capabilities: &[&str], extra: &str) -> &'static str {
    let listed = capabilities.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
         capabilities = [{listed}]\n{extra}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

/// A required dependency on `dep`, as a manifest table.
fn needs(dep: &str) -> String {
    format!("[dependencies]\n{dep} = \"1\"\n")
}

/// An optional dependency on `dep`, as a manifest table.
fn may_use(dep: &str) -> String {
    format!("[dependencies.{dep}]\nversion = \"1\"\noptional = true\n")
}

/// Replaces the route slot as `router` and listens to nothing else.
struct Router;

impl Hooks for Router {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
    }
}

/// Adds the system `counter`, listens to `Tick` and `SystemStep` and logs both.
struct Counter;

impl Hooks for Counter {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "counter", replaces: None });
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::SystemStep);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        host.log("tick");
    }
    fn system_step(&self, host: &mut dyn SimHost, e: &mut SystemStepEvent) {
        host.log(&format!("step {}", e.system.0));
    }
}

fn router() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Router) } }
}

fn counter() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Counter) } }
}

fn link(manifest: &'static str, entry: fn() -> NativeMod) -> Linked {
    Linked { locales: &[], manifest, entry }
}

fn id(text: &str) -> ModId {
    ModId::new(text).expect("a valid id")
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

fn tick(mods: &mut Mods) {
    mods.tick(&Recorder::default(), &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut Vec::new());
}

/// Loads the linked mods, all enabled and trusted, and binds them against the route slot.
fn bound(dir: &Path, linked: Vec<Linked>) -> Mods {
    let ids: Vec<String> = linked.iter().map(|l| l.manifest.split('"').nth(1).expect("an id").to_owned()).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut mods = load(dir, linked, &ids, Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    mods
}

/// Behaviour: `lacking` registers a replacement without its grant and is refused at binding; `user` needs it and is
/// refused too with `DependencyRefused` naming `lacking` and its reason, `deep` (needing `user`) likewise naming
/// `user`; neither hears a tick nor steps its added system, and the load reports one `DependencyDown` per mod left
/// off. `relaxed`, whose dependency on `lacking` is optional, keeps running and stepping. Why: a3 report 3A test 7 and
/// contract section 3 item 5; the load already keeps the dependents of a mod that did not load off, and a mod refused
/// when the systems are bound did not load either, so its dependents must not run against it.
#[test]
fn the_dependents_of_a_mod_refused_at_binding_are_refused_naming_it() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        link(manifest("lacking", &["traffic"], ""), router),
        link(manifest("user", &[], &needs("lacking")), counter),
        link(manifest("deep", &[], &needs("user")), counter),
        link(manifest("relaxed", &[], &may_use("lacking")), counter),
    ];
    let mut mods = bound(dir.path(), linked);
    let lacking = Refused::MissingSystemGrant { name: "traffic.routes@1".to_owned(), needed: GRANT.to_owned() };
    assert_eq!(status(&mods, "lacking"), ModStatus::Refused(lacking.clone()));
    assert_eq!(
        status(&mods, "user"),
        ModStatus::Refused(Refused::DependencyRefused { dep: id("lacking"), why: lacking.to_string() })
    );
    let ModStatus::Refused(user) = status(&mods, "user") else { unreachable!("asserted above") };
    assert_eq!(
        status(&mods, "deep"),
        ModStatus::Refused(Refused::DependencyRefused { dep: id("user"), why: user.to_string() })
    );
    assert!(user.to_string().contains("lacking"), "the reason names the dependency: {user}");
    assert_eq!(status(&mods, "relaxed"), ModStatus::Loaded(RunState::Running));
    for (who, dep) in [("user", "lacking"), ("deep", "user")] {
        assert!(
            mods.problems().iter().any(|problem| matches!(
                problem,
                ModError::DependencyDown { id: got, dep: down, .. } if got.as_str() == who && down.as_str() == dep
            )),
            "no diagnostic for {who}: {:?}",
            mods.problems()
        );
    }

    tick(&mut mods);
    assert!(mods.log_lines("user").is_empty() && mods.log_lines("deep").is_empty(), "the refused do not run");
    let relaxed = av_mods::added_system_id(&id("relaxed"), "counter").0;
    assert_eq!(mods.log_lines("relaxed"), ["tick".to_owned(), format!("step {relaxed}")]);
    assert!(!mods.replaces(ROUTES.id));
}

/// Behaviour: two mods replacing the route slot at cold start are both refused with `SystemContested`, each naming
/// the other, whatever order they were discovered in; `metro_ui`, needing `beta`, is refused naming it; nothing holds
/// the slot (the game's own algorithm stays, so a city that does not require the provider still opens) and an
/// unrelated mod keeps running. Why: contract section 3 item 5 and failure matrix row 2: at cold start refuse the
/// conflicting replacements and the packages depending on them, identify both packages, and never pick a
/// priority-based silent winner.
#[test]
fn competing_replacements_at_cold_start_are_all_refused_with_their_dependents() {
    let alpha = manifest("alpha", &[GRANT], PROVIDER);
    let beta = manifest("beta", &[GRANT], PROVIDER);
    let metro_ui = manifest("metro_ui", &[], &needs("beta"));
    let plain = manifest("plain", &[], "");
    let mut outcomes = Vec::new();
    for reversed in [false, true] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut list = vec![link(alpha, router), link(beta, router), link(metro_ui, counter), link(plain, counter)];
        if reversed {
            list.reverse();
        }
        let mods = bound(dir.path(), list);
        assert!(!mods.replaces(ROUTES.id), "no owner: the game's own system stays");
        assert!(mods.is_running("plain"));
        outcomes.push([status(&mods, "alpha"), status(&mods, "beta"), status(&mods, "metro_ui")]);
    }
    let contested = |with: &str| Refused::SystemContested { name: "traffic.routes@1".to_owned(), with: vec![id(with)] };
    let beta_refused = contested("alpha");
    let expected = [
        ModStatus::Refused(contested("beta")),
        ModStatus::Refused(beta_refused.clone()),
        ModStatus::Refused(Refused::DependencyRefused { dep: id("beta"), why: beta_refused.to_string() }),
    ];
    assert_eq!(outcomes, [expected.clone(), expected]);
}

/// Behaviour: with `alpha` bound as the slot's owner, enabling `beta` live (it claims the same slot) is refused naming
/// `alpha`, and `alpha` keeps running and holding the slot. Why: contract section 3 item 5; a live edit that would
/// make two owners is rejected and the previous valid plan stays.
#[test]
fn a_live_enable_that_competes_keeps_the_previous_owner() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let list =
        vec![link(manifest("alpha", &[GRANT], PROVIDER), router), link(manifest("beta", &[GRANT], PROVIDER), router)];
    let mut mods = load(dir.path(), list, &["alpha"], Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    assert!(mods.replaces(ROUTES.id));
    let refused = mods.enable_live("beta").expect_err("two owners of one slot");
    assert!(refused.to_string().contains("alpha"), "it names the owner: {refused}");
    assert!(mods.is_running("alpha") && !mods.is_running("beta"));
    assert!(mods.replaces(ROUTES.id), "the running owner keeps the slot");
}
