//! The island scenario: a ruleset package whose guest founds its own city, keeps its calendar and evaluates its goal.
//!
//! * Founding: on `CityOpened`, a city with no scenario record that the region does not list as founded gets
//!   `FoundCity` with [`CITY_NAME`], [`START_FUNDS`] and the start date [`START`] (the values of `[ruleset] initial`).
//! * Calendar: the scenario lasts [`DEADLINE_MONTHS`]; each month adds one to the city record [`MONTHS`].
//! * Goal `pop10k`: the residential population over [`POPULATION_GOAL`], shown as a progress bar.
//!
//! Everything is in the panel [`PANEL`]; the record is saved with the city, so a reopened city carries on.

use avenue_mod_api::{
    AttachmentType, Codec, Command, Date, Holder, Hook, Hooks, Money, MonthEvent, PanelSpec, Query, QueryReply,
    Registrar, SimHost, TabSpec, UiCommand, UiWidget, WorldEditCommand,
};

/// The founded city's name.
pub const CITY_NAME: &str = "Isle";
/// The founded city's starting funds.
pub const START_FUNDS: i64 = 50_000;
/// The start date: (year, month 1-12, day).
pub const START: (u32, u8, u8) = (2000, 1, 1);
/// How long the scenario lasts, in months.
pub const DEADLINE_MONTHS: u32 = 120;
/// The residents the goal `pop10k` asks for.
pub const POPULATION_GOAL: u32 = 10_000;
/// The goal panel's id.
pub const PANEL: &str = "island_goals";

/// The months the scenario has run in this city; present once the scenario started in it.
pub static MONTHS: AttachmentType<u32> = AttachmentType::new("island-scenario", "months", Codec::U32);

/// The Julian day number of a (proleptic Gregorian) date: the day number the game keeps.
#[must_use]
pub fn julian_day(year: u32, month: u8, day: u8) -> u32 {
    let (year, month, day) = (i64::from(year), i64::from(month), i64::from(day));
    let shift = (14 - month) / 12;
    let (y, m) = (year + 4800 - shift, month + 12 * shift - 3);
    let julian = day + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32_045;
    u32::try_from(julian).unwrap_or(0)
}

/// The command founding the scenario's city.
#[must_use]
pub fn found_city() -> Command {
    let (year, month, day) = START;
    let date = Date { day_number: julian_day(year, month, day), day, month: month - 1, year };
    Command::WorldEdit(WorldEditCommand::FoundCity { name: CITY_NAME.to_owned(), funds: Money(START_FUNDS), date })
}

/// The share of the population goal reached, 0 to 1.
#[must_use]
pub fn goal_progress(population: u32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a share for a progress bar")]
    let share = population.min(POPULATION_GOAL) as f32 / POPULATION_GOAL as f32;
    share
}

fn calendar(months: u32) -> UiWidget {
    UiWidget::Label { id: "calendar".to_owned(), text: format!("Month {months} of {DEADLINE_MONTHS}") }
}

fn goal(population: u32) -> UiWidget {
    UiWidget::Progress {
        id: "pop10k".to_owned(),
        label: "Reach 10,000 residents".to_owned(),
        value: goal_progress(population),
    }
}

/// The goal panel for `months` run and `population` residents.
#[must_use]
pub fn panel(months: u32, population: u32) -> PanelSpec {
    PanelSpec {
        id: PANEL.to_owned(),
        title: "Island scenario".to_owned(),
        tabs: vec![TabSpec {
            id: "goals".to_owned(),
            title: "Goals".to_owned(),
            widgets: vec![calendar(months), goal(population)],
        }],
        width: 320,
        height: 160,
        open: true,
    }
}

/// Whether the region lists the open city as founded; `false` when the host does not say.
fn founded(host: &dyn SimHost) -> bool {
    match host.query(&Query::RegionInfo) {
        QueryReply::Region(region) => region.cities.iter().any(|city| city.current && city.established),
        _ => false,
    }
}

#[derive(Default)]
pub struct Island;

impl Hooks for Island {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CityOpened);
        r.subscribe(Hook::Month);
        r.attachment(&MONTHS);
    }

    fn city_opened(&self, host: &mut dyn SimHost) {
        let months = match MONTHS.get(&*host, Holder::City) {
            Some(months) => months,
            None => {
                if !founded(&*host) {
                    host.command(found_city());
                }
                MONTHS.set(host, Holder::City, 0);
                0
            }
        };
        let population = host.residential_population();
        host.command(Command::Ui(UiCommand::RegisterPanel(panel(months, population))));
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let months = MONTHS.get(&*host, Holder::City).unwrap_or(0).saturating_add(1);
        MONTHS.set(host, Holder::City, months);
        let population = host.residential_population();
        // Registering the panel again under its id replaces it with the new values.
        host.command(Command::Ui(UiCommand::RegisterPanel(panel(months, population))));
        if months == DEADLINE_MONTHS {
            let verdict = if population >= POPULATION_GOAL { "met" } else { "missed" };
            host.log(&format!("the scenario ended: goal pop10k {verdict}"));
        }
    }
}

avenue_mod_api::export!(Island);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_date_is_the_julian_day_of_new_year_2000() {
        assert_eq!(julian_day(2000, 1, 1), 2_451_545);
        assert_eq!(julian_day(2000, 3, 1), 2_451_545 + 31 + 29);
    }

    #[test]
    fn the_goal_progress_is_the_share_of_ten_thousand_capped_at_one() {
        assert_eq!(goal_progress(0), 0.0);
        assert_eq!(goal_progress(2_500), 0.25);
        assert_eq!(goal_progress(20_000), 1.0);
    }
}
