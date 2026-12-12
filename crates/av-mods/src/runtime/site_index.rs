//! The subscribers of each hook and each decision site, in load order: what a dispatch walks instead of the whole
//! load order. The lists are immutable between rebuilds and rebuilt wherever the running set changes
//! ([`super::mods::Mods::refresh_subscribed`]: a load, a bind, a live enable, disable or reload, a mod switched off)
//! and when the screen changes ([`super::mods::Mods::set_scope`]), since a scoped hook only lists the mods that run
//! on the current screen. A list holds keys: a dispatch still looks each one up, so a load removed since the build
//! (its slot reused under a new generation) is never reached.
//!
//! Membership is what a dispatch could call: a running or throttled load (throttling stays a per-call beat test)
//! with code, that subscribes to the hook or declared the site, and runs on the current screen for a scoped hook. A
//! hook no mod may subscribe to (the provider envelope) is never listed.

use avenue_mod_api::{DecisionSite, Hook, Scope};

use super::mods::{Instance, LoadedMod};
use super::slots::{ModKey, SlotVec};

/// The ordered subscriber lists of one build.
#[derive(Debug)]
pub(crate) struct SiteIndex {
    /// One list per hook, at its wire id.
    by_hook: Box<[Box<[ModKey]>]>,
    /// One list per decision site, at its id.
    by_site: Box<[Box<[ModKey]>]>,
}

impl Default for SiteIndex {
    fn default() -> Self {
        SiteIndex {
            by_hook: std::iter::repeat_with(Box::default).take(Hook::COUNT).collect(),
            by_site: std::iter::repeat_with(Box::default).take(DecisionSite::COUNT).collect(),
        }
    }
}

impl SiteIndex {
    /// The lists of the loads in `order` (load order, never slot order), on the screen `scope`.
    pub(crate) fn build(order: &[ModKey], loaded: &SlotVec<LoadedMod>, scope: Scope) -> SiteIndex {
        let mut by_hook: Vec<Vec<ModKey>> = vec![Vec::new(); Hook::COUNT];
        let mut by_site: Vec<Vec<ModKey>> = vec![Vec::new(); DecisionSite::COUNT];
        for &key in order {
            let Some(load) = loaded.get(key) else { continue };
            if !load.is_active() || matches!(load.instance, Instance::Content) {
                continue;
            }
            let on_screen = load.scopes.contains(&scope);
            for hook in Hook::ALL {
                let listed = hook.is_subscribable() && load.registration.subscribed.contains(hook);
                if listed && (on_screen || !hook.is_scoped()) {
                    by_hook[hook.wire_id() as usize].push(key);
                }
            }
            for site in DecisionSite::ALL {
                if load.registration.decisions.contains(site) {
                    by_site[usize::from(site.id())].push(key);
                }
            }
        }
        SiteIndex {
            by_hook: by_hook.into_iter().map(Vec::into_boxed_slice).collect(),
            by_site: by_site.into_iter().map(Vec::into_boxed_slice).collect(),
        }
    }

    /// The loads that take `hook`, in load order.
    #[inline]
    pub(crate) fn hook(&self, hook: Hook) -> &[ModKey] {
        &self.by_hook[hook.wire_id() as usize]
    }

    /// The loads that answer `site`, in load order.
    #[inline]
    pub(crate) fn site(&self, site: DecisionSite) -> &[ModKey] {
        &self.by_site[usize::from(site.id())]
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::{DecisionSite, Hook, Scope};

    use super::SiteIndex;
    use crate::id::ModId;
    use crate::runtime::mods::{Instance, LoadedMod};
    use crate::runtime::registration::Registration;
    use crate::runtime::slots::{ModKey, SlotVec};
    use crate::runtime::state::{Disabled, RunState};
    use crate::screen::ModStatus;

    struct Nothing;
    impl avenue_mod_api::Hooks for Nothing {
        fn register(&self, _r: &mut dyn avenue_mod_api::Registrar) {}
    }

    fn load(id: &str, hooks: &[Hook], status: RunState) -> LoadedMod {
        let mut registration = Registration::default();
        for &hook in hooks {
            registration.subscribed.insert(hook);
        }
        LoadedMod::new(
            ModId::new(id).expect("a valid id"),
            Instance::Native(std::sync::Arc::new(Nothing)),
            registration,
            ModStatus::Loaded(status),
            None,
        )
    }

    fn put(slots: &mut SlotVec<LoadedMod>, order: &mut Vec<ModKey>, loaded: LoadedMod) -> ModKey {
        let key = slots.insert(loaded);
        order.push(key);
        key
    }

    /// Behaviour: hooks past wire id 63 have lists of their own, and a hook nobody takes has an empty one.
    /// Why: subscriptions are 128 bits wide; an index sized for 64 would drop or alias the later hooks.
    #[test]
    fn hooks_above_63_have_their_own_list() {
        let (mut slots, mut order) = (SlotVec::default(), Vec::new());
        assert!(Hook::RegionButtonPressed.wire_id() > 63 && Hook::TransportMapPalette.wire_id() > 63);
        let key = put(
            &mut slots,
            &mut order,
            load("late", &[Hook::RegionButtonPressed, Hook::TransportMapPalette], RunState::Running),
        );
        let index = SiteIndex::build(&order, &slots, Scope::City);
        assert_eq!(index.hook(Hook::RegionButtonPressed), [key]);
        assert_eq!(index.hook(Hook::TransportMapPalette), [key]);
        assert!(index.hook(Hook::Month).is_empty());
        assert!(index.hook(Hook::Decide).is_empty());
    }

    /// Behaviour: the provider hook is never listed, even for a load whose subscription set holds it, while the
    /// load's other hooks are. Why: provider traffic goes only to the instance bound to a slot; a subscriber walk
    /// must never offer it to a mod.
    #[test]
    fn the_provider_hook_is_never_indexed() {
        let (mut slots, mut order) = (SlotVec::default(), Vec::new());
        let key =
            put(&mut slots, &mut order, load("router", &[Hook::Provider, Hook::RouteCommitted], RunState::Running));
        let index = SiteIndex::build(&order, &slots, Scope::City);
        assert!(index.hook(Hook::Provider).is_empty());
        assert_eq!(index.hook(Hook::RouteCommitted), [key]);
    }

    /// Behaviour: a throttled mod stays listed (its beat is tested per call), a switched-off one is left out, and the
    /// lists keep the order given, not the slot order. Why: a throttled mod still gets its lifecycle hooks and
    /// cancellables; a disabled one gets nothing.
    #[test]
    fn a_throttled_mod_stays_indexed_and_a_disabled_one_does_not() {
        let mut slots = SlotVec::default();
        let throttled = slots.insert(load("throttled", &[Hook::Tick], RunState::Throttled(2)));
        let off = slots.insert(load("off", &[Hook::Tick], RunState::Disabled(Disabled::Overrun)));
        let running = slots.insert(load("running", &[Hook::Tick], RunState::Running));
        let index = SiteIndex::build(&[running, off, throttled], &slots, Scope::City);
        assert_eq!(index.hook(Hook::Tick), [running, throttled]);
    }

    /// Behaviour: a scoped hook lists only the mods that run on the given screen; an unscoped hook lists them all;
    /// a decision site lists its declarers.
    #[test]
    fn scoped_hooks_follow_the_screen_and_sites_their_declarers() {
        let (mut slots, mut order) = (SlotVec::default(), Vec::new());
        let city = put(&mut slots, &mut order, load("city", &[Hook::Key, Hook::Month], RunState::Running));
        let mut both = load("both", &[Hook::Key, Hook::Month], RunState::Running);
        both.scopes.push(Scope::Region);
        both.registration.decisions.insert(DecisionSite::CursorType);
        let both = put(&mut slots, &mut order, both);
        let region = SiteIndex::build(&order, &slots, Scope::Region);
        assert_eq!(region.hook(Hook::Key), [both]);
        assert_eq!(region.hook(Hook::Month), [city, both]);
        assert_eq!(region.site(DecisionSite::CursorType), [both]);
        assert!(region.site(DecisionSite::AccidentProbability).is_empty());
        assert_eq!(SiteIndex::build(&order, &slots, Scope::City).hook(Hook::Key), [city, both]);
    }
}
