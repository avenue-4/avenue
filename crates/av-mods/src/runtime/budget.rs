//! Time accounting: what a call is charged, the end-of-step check against each mod's share, the levels a mod that
//! overruns climbs, and the admission of shares.

use super::disable;
use super::limits::{CALL_FUEL, SHARE_CAP, STEP_DOWN_CLEAN_STEPS, Timing};
use super::mods::Mods;
use super::slots::ModKey;
use super::state::{Disabled, Refused, RunState};
use crate::narrow::lossy_f64;
use crate::screen::ModStatus;

/// The microseconds a call is charged. `Play` charges the wall time; `Deterministic` charges a wasm call by its
/// fuel and a native call nothing, so the same run repeats.
pub(crate) fn charge_of(timing: Timing, elapsed_us: u64, fuel: Option<u64>) -> u64 {
    match timing {
        Timing::Play => elapsed_us,
        Timing::Deterministic => fuel.map_or(0, |used| used.saturating_mul(1000).div_ceil(CALL_FUEL)),
    }
}

/// The shares admitted so far, one entry per loaded mod that declared one. Each entry is held by the mod's key, so an
/// unload or a reload gives its share back ([`Budget::release`]) and the total stays flat across any number of them.
#[derive(Default)]
pub(crate) struct Budget {
    shares: Vec<(ModKey, f32)>,
}

impl Budget {
    /// The admitted total. Summed in `f64` from the entries each time, so releasing and re-admitting the same shares
    /// in another order gives the same total (no drift from a running `f32` sum).
    pub fn admitted(&self) -> f32 {
        lossy_f32_of(self.total_without(None))
    }

    fn total_without(&self, skip: Option<ModKey>) -> f64 {
        self.shares.iter().filter(|(key, _)| Some(*key) != skip).map(|(_, share)| f64::from(*share)).sum()
    }

    /// Whether `share` would be admitted once `replacing` (the old load of a mod being reloaded) gave its own back.
    pub fn check(&self, replacing: Option<ModKey>, share: Option<f32>) -> Result<(), Refused> {
        let Some(asked) = share else { return Ok(()) };
        if !asked.is_finite() || asked < 0.0 || self.total_without(replacing) + f64::from(asked) > f64::from(SHARE_CAP)
        {
            return Err(Refused::ShareNotAdmitted { asked });
        }
        Ok(())
    }

    /// Admits a declared share for `key` against what the earlier mods already took. A mod that declares none is
    /// admitted and holds no entry.
    pub fn admit(&mut self, key: ModKey, share: Option<f32>) -> Result<(), Refused> {
        self.check(None, share)?;
        self.release(key);
        if let Some(asked) = share {
            self.shares.push((key, asked));
        }
        Ok(())
    }

    /// Gives back the share `key` holds; nothing when it holds none.
    pub fn release(&mut self, key: ModKey) {
        self.shares.retain(|(holder, _)| *holder != key);
    }

    /// How many mods hold a share.
    #[cfg(test)]
    pub fn holders(&self) -> usize {
        self.shares.len()
    }
}

/// `f64` to `f32`, rounding: a total of at most a few `f32` shares.
#[allow(clippy::cast_possible_truncation, reason = "a sum of f32 values below SHARE_CAP")]
fn lossy_f32_of(value: f64) -> f32 {
    value as f32
}

/// Whether a charge is above the mod's share of a step of `budget_ms` milliseconds.
fn over_share(share: f32, budget_ms: f32, charge_us: u64) -> bool {
    lossy_f64(charge_us) > f64::from(share) * f64::from(budget_ms) * 1000.0
}

/// The next level up: running, throttled to one step in 2, in 4, then off.
pub(crate) fn escalate(state: &RunState) -> RunState {
    match state {
        RunState::Running => RunState::Throttled(2),
        RunState::Throttled(2) => RunState::Throttled(4),
        RunState::Throttled(_) => RunState::Disabled(Disabled::Overrun),
        RunState::Disabled(why) => RunState::Disabled(why.clone()),
    }
}

/// The next level down: throttled to one step in 4, in 2, then running. Running and disabled stay.
pub(crate) fn step_down(state: &RunState) -> RunState {
    match state {
        RunState::Throttled(every) if *every > 2 => RunState::Throttled(2),
        RunState::Throttled(_) => RunState::Running,
        other => other.clone(),
    }
}

impl Mods {
    /// The start of a `tick`: each mod with a share is compared with its charge since the previous `tick`, and
    /// the charges are cleared. An overrun moves the mod one level up; [`STEP_DOWN_CLEAN_STEPS`] clean steps in a
    /// row move a throttled mod one level back down. `budget_ms` is kept for the next comparison.
    pub(crate) fn settle_step(&mut self, budget_ms: f32) {
        let previous = self.session.budget_ms;
        // A step length that is not a positive finite number would exempt every mod; keep the last good one.
        let budget_ms = if budget_ms.is_finite() && budget_ms > 0.0 { budget_ms } else { previous };
        for at in 0..self.order.len() {
            let key = self.order[at];
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            loaded.stats.last_step_us = u32::try_from(loaded.charge_us).unwrap_or(u32::MAX);
            let over = match (loaded.share, &loaded.status) {
                (Some(share), ModStatus::Loaded(RunState::Running | RunState::Throttled(_))) => {
                    over_share(share, previous, loaded.charge_us)
                }
                _ => false,
            };
            loaded.charge_us = 0;
            if !over {
                if let ModStatus::Loaded(level @ RunState::Throttled(_)) = &loaded.status {
                    loaded.clean_steps += 1;
                    if loaded.clean_steps >= STEP_DOWN_CLEAN_STEPS {
                        let next = step_down(level);
                        loaded.push_log(format!("stepped down to {next:?} after {STEP_DOWN_CLEAN_STEPS} clean steps"));
                        loaded.status = ModStatus::Loaded(next);
                        loaded.clean_steps = 0;
                    }
                }
                continue;
            }
            loaded.clean_steps = 0;
            loaded.stats.overruns += 1;
            let ModStatus::Loaded(level) = &loaded.status else { continue };
            match escalate(level) {
                RunState::Disabled(why) => disable(&mut self.session, key, loaded, why),
                next => loaded.status = ModStatus::Loaded(next),
            }
        }
        self.session.budget_ms = budget_ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_levels_go_one_two_four_then_off() {
        let two = escalate(&RunState::Running);
        assert_eq!(two, RunState::Throttled(2));
        let four = escalate(&two);
        assert_eq!(four, RunState::Throttled(4));
        assert_eq!(escalate(&four), RunState::Disabled(Disabled::Overrun));
    }

    #[test]
    fn the_levels_step_back_down_four_two_running() {
        assert_eq!(step_down(&RunState::Throttled(4)), RunState::Throttled(2));
        assert_eq!(step_down(&RunState::Throttled(2)), RunState::Running);
        assert_eq!(step_down(&RunState::Running), RunState::Running);
        let off = RunState::Disabled(Disabled::Overrun);
        assert_eq!(step_down(&off), off);
    }

    /// A mod throttled to 4 with a share, charged nothing step after step.
    fn throttled_mods() -> Mods {
        use crate::id::ModId;
        use crate::runtime::mods::{Instance, LoadedMod};
        use crate::runtime::registration::Registration;
        let mut mods = Mods::none();
        let mut loaded = LoadedMod::new(
            ModId::new("slow").expect("a valid id"),
            Instance::Content,
            Registration::default(),
            ModStatus::Loaded(RunState::Throttled(4)),
            None,
        );
        loaded.share = Some(0.01);
        mods.push_loaded(loaded);
        mods.session.budget_ms = 10.0;
        mods
    }

    fn first(mods: &mut Mods) -> &mut crate::runtime::mods::LoadedMod {
        let key = mods.order[0];
        mods.loaded.get_mut(key).expect("the first mod")
    }

    fn level(mods: &Mods) -> ModStatus {
        mods.loaded.get(mods.order[0]).expect("the first mod").status.clone()
    }

    /// Behaviour: switching a mod off gives its declared share back, so the total never leaks by toggling.
    #[test]
    fn disabling_a_mod_releases_its_share() {
        let mut mods = throttled_mods();
        let key = mods.order[0];
        mods.session.budget.admit(key, Some(0.01)).expect("admitted");
        assert_eq!((mods.session.budget.holders(), mods.admitted_share()), (1, 0.01));
        let loaded = mods.loaded.get_mut(key).expect("the mod");
        disable(&mut mods.session, key, loaded, Disabled::Overrun);
        assert_eq!((mods.session.budget.holders(), mods.admitted_share()), (0, 0.0));
        // Disabling again (or a mod that holds none) changes nothing.
        let loaded = mods.loaded.get_mut(key).expect("the mod");
        disable(&mut mods.session, key, loaded, Disabled::Overrun);
        assert_eq!(mods.session.budget.holders(), 0);
    }

    /// Behaviour: a mod switched off by the end-of-step check (not only by a panic) frees its share for the others.
    #[test]
    fn an_overrun_switch_off_frees_the_share_for_a_new_mod() {
        let mut mods = throttled_mods();
        let key = mods.order[0];
        mods.session.budget.admit(key, Some(SHARE_CAP)).expect("admitted");
        let other = ModKey::DANGLING;
        assert!(mods.session.budget.check(None, Some(0.01)).is_err(), "the cap is taken");
        first(&mut mods).charge_us = 1_000_000;
        mods.settle_step(10.0);
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Disabled(Disabled::Overrun)));
        assert!(mods.session.budget.admit(other, Some(0.01)).is_ok(), "the share came back");
    }

    #[test]
    fn sustained_clean_steps_step_a_throttled_mod_down_to_running() {
        let mut mods = throttled_mods();
        for _ in 0..STEP_DOWN_CLEAN_STEPS - 1 {
            mods.settle_step(10.0);
        }
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Throttled(4)), "not one step early");
        mods.settle_step(10.0);
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Throttled(2)));
        for _ in 0..STEP_DOWN_CLEAN_STEPS {
            mods.settle_step(10.0);
        }
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Running));
        for _ in 0..STEP_DOWN_CLEAN_STEPS {
            mods.settle_step(10.0);
        }
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Running), "running is the floor");
    }

    #[test]
    fn an_overrun_resets_the_clean_run() {
        let mut mods = throttled_mods();
        for _ in 0..STEP_DOWN_CLEAN_STEPS - 1 {
            mods.settle_step(10.0);
        }
        // 0.01 of 10 ms is 100 us; 200 us is over. Throttled(4) escalates to off, so start from 2 here.
        first(&mut mods).status = ModStatus::Loaded(RunState::Throttled(2));
        first(&mut mods).charge_us = 200;
        mods.settle_step(10.0);
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Throttled(4)));
        assert_eq!(first(&mut mods).clean_steps, 0);
        for _ in 0..STEP_DOWN_CLEAN_STEPS - 1 {
            mods.settle_step(10.0);
        }
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Throttled(4)), "the count started again");
        mods.settle_step(10.0);
        assert_eq!(level(&mods), ModStatus::Loaded(RunState::Throttled(2)));
    }

    #[test]
    fn a_charge_is_over_when_it_passes_the_share_of_the_budget() {
        assert!(over_share(0.01, 10.0, 150));
        assert!(!over_share(0.01, 10.0, 50));
    }

    fn keys(count: usize) -> Vec<ModKey> {
        let mut slots = super::super::slots::SlotVec::default();
        (0..count).map(|n| slots.insert(n)).collect()
    }

    #[test]
    fn shares_are_admitted_in_order_until_the_cap() {
        let [a, b, c, d, e] = keys(5)[..] else { unreachable!() };
        let mut budget = Budget::default();
        assert_eq!(budget.admit(a, Some(0.03)), Ok(()));
        assert_eq!(budget.admit(b, Some(0.03)), Err(Refused::ShareNotAdmitted { asked: 0.03 }));
        assert_eq!(budget.admit(c, None), Ok(()));
        assert!(budget.admit(d, Some(f32::NAN)).is_err());
        assert!(budget.admit(e, Some(-0.01)).is_err());
        assert_eq!(budget.holders(), 1);
    }

    /// The leak this ledger fixes: a share admitted at load was never given back, so a mod unloaded and loaded again
    /// was refused once its old share plus its new one passed the cap.
    #[test]
    fn a_released_share_is_given_back_and_the_total_stays_flat() {
        let mut slots = super::super::slots::SlotVec::default();
        let a = slots.insert(());
        let b = slots.insert(());
        let mut budget = Budget::default();
        budget.admit(a, Some(0.02)).expect("fits");
        let flat = budget.admitted();
        let mut key = slots.insert(());
        budget.admit(key, Some(0.03)).expect("fits exactly");
        let full = budget.admitted();
        for _ in 0..50 {
            budget.release(key);
            assert_eq!(budget.admitted(), flat);
            slots.remove(key);
            key = slots.insert(());
            budget.admit(key, Some(0.03)).expect("the released share is free again");
            assert_eq!(budget.admitted(), full);
        }
        assert_eq!(budget.holders(), 2);
        assert!(budget.check(Some(key), Some(0.03)).is_ok(), "a reload may reuse its own share");
        assert!(budget.check(None, Some(0.03)).is_err(), "a second copy may not");
        budget.release(b);
        assert_eq!(budget.holders(), 2, "releasing a key with no share changes nothing");
    }

    #[test]
    fn deterministic_time_comes_from_fuel_rounded_up() {
        assert_eq!(charge_of(Timing::Deterministic, 999, None), 0);
        assert_eq!(charge_of(Timing::Deterministic, 999, Some(20_000)), 1);
        assert_eq!(charge_of(Timing::Deterministic, 999, Some(20_001)), 2);
        assert_eq!(charge_of(Timing::Play, 999, Some(20_000)), 999);
    }
}
