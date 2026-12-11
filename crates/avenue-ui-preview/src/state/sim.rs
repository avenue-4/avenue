//! A city that runs by itself: a deterministic clock that moves the date, the funds, the population, the demand and
//! the news, at the speed the HUD picked. Only while the preview is asked to simulate.
//!
//! Time is counted in whole millionths of a day, so the same seconds give the same city however they are sliced
//! into frames.

use super::{PreviewCityState, strings};

/// Game days per real second at each speed (paused, slow, normal, fast).
pub const DAYS_PER_SECOND: [f32; 4] = [0.0, 1.0, 3.0, 8.0];
/// The clock's unit: a millionth of a day.
const TICKS_PER_DAY: u64 = 1_000_000;
/// The demand's daily random step, at most.
const DEMAND_STEP: f32 = 0.02;
/// The news turns every this many days.
const NEWS_DAYS: u64 = 10;
/// The demand walk's seed: the same city every run.
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// The running city's clock.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimClock {
    /// Whether the city runs by itself.
    pub on: bool,
    /// The part of a day run so far, in millionths.
    pub carry: u64,
    /// The population's growth not yet whole.
    pub growth_carry: f64,
    /// The demand's random walk (xorshift); 0 until the first day.
    pub seed: u64,
    /// Days run since the clock was turned on.
    pub days: u64,
}

impl SimClock {
    /// The next number of the demand's walk, from -1 to 1.
    fn next(&mut self) -> f32 {
        if self.seed == 0 {
            self.seed = SEED;
        }
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        #[allow(clippy::cast_precision_loss)]
        let unit = (x >> 40) as f32 / (1u64 << 24) as f32;
        unit * 2.0 - 1.0
    }
}

/// The days of `month` in `year`.
#[must_use]
pub fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Runs the city for `dt` seconds at the HUD's speed. True when the snapshot changed.
pub(super) fn advance(state: &mut PreviewCityState, dt: f32) -> bool {
    let speed = usize::from(state.snapshot.speed.min(3));
    if !state.world.sim.on || DAYS_PER_SECOND[speed] == 0.0 || dt <= 0.0 {
        return false;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ticks = (f64::from(dt) * f64::from(DAYS_PER_SECOND[speed]) * TICKS_PER_DAY as f64).round() as u64;
    let clock = &mut state.world.sim;
    clock.carry += ticks;
    let days = clock.carry / TICKS_PER_DAY;
    clock.carry %= TICKS_PER_DAY;
    for _ in 0..days {
        run_day(state);
    }
    if days > 0 {
        relabel_date(state);
    }
    days > 0
}

/// One day of the city: the date, the month's money at its end, the population, the demand, the news.
fn run_day(state: &mut PreviewCityState) {
    let snapshot = &mut state.snapshot;
    let clock = &mut state.world.sim;
    clock.days += 1;
    let date = &mut snapshot.date;
    date.day += 1;
    if date.day > days_in_month(date.year, date.month) {
        date.day = 1;
        date.month += 1;
        if date.month > 12 {
            date.month = 1;
            date.year += 1;
        }
        snapshot.funds.balance += snapshot.funds.monthly_net;
    }
    #[allow(clippy::cast_precision_loss)]
    let daily = snapshot.city.growth as f64 / 30.0;
    clock.growth_carry += daily;
    let whole = clock.growth_carry.trunc();
    clock.growth_carry -= whole;
    #[allow(clippy::cast_possible_truncation)]
    let grown = whole as i64;
    snapshot.city.population = (snapshot.city.population + grown).max(0);
    let rci = &mut snapshot.rci;
    for value in [&mut rci.residential, &mut rci.commercial, &mut rci.industrial] {
        *value = (*value + clock.next() * DEMAND_STEP).clamp(-1.0, 1.0);
    }
    if clock.days % NEWS_DAYS == 0 && !snapshot.news.is_empty() {
        snapshot.news.rotate_left(1);
    }
}

/// Writes the date's label in the state's language.
pub(super) fn relabel_date(state: &mut PreviewCityState) {
    let date = &state.snapshot.date;
    let label = strings(state.world.locale).date_label(date.year, date.month, date.day);
    state.snapshot.date.label = label;
}

/// Sets the date (month 1..=12, the day kept within the month) and its label.
pub fn set_date(state: &mut PreviewCityState, year: i32, month: i32) {
    let date = &mut state.snapshot.date;
    date.year = year;
    date.month = month.clamp(1, 12);
    date.day = date.day.clamp(1, days_in_month(year, date.month));
    relabel_date(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Locale;
    use crate::mods::SampleMods;
    use avenue_ui::UiCall;

    fn running() -> (PreviewCityState, SampleMods) {
        let mut state = PreviewCityState::sample();
        state.world.sim.on = true;
        (state, SampleMods::new())
    }

    /// Two cities run the same way for the same time are the same city: the clock has no wall clock and no
    /// randomness of its own.
    #[test]
    fn simulation_is_deterministic() {
        let (mut first, _) = running();
        let (mut second, _) = running();
        for _ in 0..300 {
            first.advance(1.0 / 30.0);
        }
        for _ in 0..30 {
            second.advance(1.0 / 3.0);
        }
        assert_eq!(first.snapshot, second.snapshot);
        assert_ne!(first.snapshot.date, PreviewCityState::sample().snapshot.date, "ten seconds moved the date");
    }

    /// The date moves by the speed's days; paused, nothing moves; at a month's end the month's net is booked; the
    /// population grows by the city's growth.
    #[test]
    fn the_clock_runs_at_the_picked_speed() {
        let (mut state, mut mods) = running();
        state.apply(&UiCall::SimSetSpeed(0), &mut mods);
        let before = state.snapshot.clone();
        assert!(!state.advance(5.0));
        assert_eq!(state.snapshot, before);
        state.apply(&UiCall::SimSetSpeed(1), &mut mods);
        assert!(state.advance(1.0));
        assert_eq!((state.snapshot.date.month, state.snapshot.date.day), (9, 26));
        assert_eq!(state.snapshot.date.label, "Sep 26, 2015");
        let balance = state.snapshot.funds.balance;
        state.advance(5.0);
        assert_eq!((state.snapshot.date.month, state.snapshot.date.day), (10, 1));
        assert_eq!(state.snapshot.funds.balance, balance + state.snapshot.funds.monthly_net);
        assert!(state.snapshot.city.population > before.city.population);
        let rci = &state.snapshot.rci;
        for value in [rci.residential, rci.commercial, rci.industrial] {
            assert!((-1.0..=1.0).contains(&value));
        }
    }

    /// Without the switch the city stands still.
    #[test]
    fn a_city_not_simulated_stands_still() {
        let mut state = PreviewCityState::sample();
        assert!(!state.advance(10.0));
        assert_eq!(state.snapshot, PreviewCityState::sample().snapshot);
    }

    /// The date set by hand is relabelled in the state's language; the day is kept within the month.
    #[test]
    fn set_date_relabels() {
        let (mut state, mods) = running();
        state.snapshot.date.day = 31;
        set_date(&mut state, 2020, 2);
        assert_eq!((state.snapshot.date.year, state.snapshot.date.month, state.snapshot.date.day), (2020, 2, 29));
        assert_eq!(state.snapshot.date.label, "Feb 29, 2020");
        state.set_locale(Locale::De, &mods);
        assert!(state.snapshot.date.label.starts_with("29."), "{}", state.snapshot.date.label);
        set_date(&mut state, 2021, 13);
        assert_eq!(state.snapshot.date.month, 12);
    }
}
