//! The city's people: `advisors`, `notes`, opinion polls, `neighbors` and the news, with their calls.
//!
//! Everything here comes from the same sources the classic windows read: each advisor's current advices, the
//! opinion panel's trend bars and the neighbours simulator's deals. The readings are refreshed a few times a
//! second, not every frame, and served from a cache in between so unchanged state costs next to nothing.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{
    AdviceInterface, AdvisorInterface, NeighborDealInterface, NeighborsSimulator_DealType, NeighborsSimulatorInterface,
    RegionalCityInterface,
};
use av_ui::win_trend_bar::WinTrendBar;
use avenue_ui::state::{AdvisorState, NeighborState, NeighborsState, NewsItem, NoteState, PollState};
use avenue_ui::{AdvisorAction, DealAction, UiCall, UiStateSnapshot};

use crate::view3_d_win::{IID_WIN_TREND_BAR, TREND_BAR_IDS, View3DWin};

/// Frames between two readings of the game.
const REFRESH_FRAMES: u32 = 30;
/// The advisors in the order the theme lists them: the game's advisor id, the role the theme draws and the
/// short name shown under the face.
const ADVISORS: [(i32, &str, &str); 7] = [
    (0x17, "assistant", "Planner"),
    (0x1a, "finance", "Finance"),
    (0x15, "utilities", "Utilities"),
    (0x1b, "safety", "Safety"),
    (0x16, "health", "Health"),
    (0x18, "transport", "Transport"),
    (0x19, "environment", "Environment"),
];
/// Advice flag: the advice is still active.
const ADVICE_ACTIVE: i32 = 2;
/// Advice flag: the player has opened the entry.
const ADVICE_OPEN: i32 = 0x20;
/// Advice flag: the advice never goes to the news ticker.
const ADVICE_NO_TICKER: i32 = 8192;
/// The mood of an advice that is good news.
const MOOD_GOOD: i32 = 5;
/// How many advices the news ticker lists at most.
const NEWS_LIMIT: usize = 12;
/// How many advisor notes stand over the city at most.
const NOTES_LIMIT: usize = 3;
/// A trend bar moves this much or less: the subject is steady.
const TREND_DEAD_ZONE: f32 = 0.01;
/// The opinion subjects by the id of their trend bar: the id the theme uses and the label shown.
const POLLS: [(u32, &str, &str); 6] = [
    (TREND_BAR_IDS[0], "environment", "Environment"),
    (TREND_BAR_IDS[1], "traffic", "Traffic"),
    (TREND_BAR_IDS[2], "health", "Health"),
    (TREND_BAR_IDS[3], "education", "Education"),
    (TREND_BAR_IDS[4], "safety", "Safety"),
    (TREND_BAR_IDS[5], "landValue", "Land value"),
];
/// The neighbour deal kinds, each bought then sold: the label and the unit of the amount.
const DEALS: [(&str, &str); 3] = [("Power", "MW"), ("Water", "gallons"), ("Garbage", "tons")];
/// The first deal type of the game; the others follow in order, the odd ones being sales.
const DEAL_BASE: u32 = 0x4773_ffe0;
/// A deal with any of these flags is cancelled, expired or suspended.
const DEAL_INACTIVE_FLAGS: i32 = 61;

/// What the HUD shows of the people, cached between readings.
#[derive(Default)]
struct People {
    advisors: Vec<AdvisorState>,
    notes: Vec<NoteState>,
    polls: Vec<PollState>,
    news: Vec<NewsItem>,
    neighbors: NeighborsState,
}

/// The last reading, kept between frames.
struct PeopleCache {
    /// The city generation it was read for.
    city: u64,
    /// `None` before the first reading.
    people: Option<People>,
    /// Frames since the reading.
    frames: u32,
}

impl PeopleCache {
    /// Drops what was read for another city.
    fn follow(&mut self, city: u64) {
        if self.city != city {
            *self = PeopleCache { city, people: None, frames: 0 };
        }
    }
}

thread_local! {
    static CACHE: RefCell<PeopleCache> = const { RefCell::new(PeopleCache { city: 0, people: None, frames: 0 }) };
}

/// Fills this area's fields of the HUD's state. Runs every frame: the game is read every few frames only.
pub(super) fn read(view: &View3DWin, snap: &mut UiStateSnapshot) {
    CACHE.with_borrow_mut(|cache| {
        cache.follow(crate::app::city_generation());
        let PeopleCache { people, frames, .. } = cache;
        if people.is_none() || *frames >= REFRESH_FRAMES {
            *people = Some(People { polls: read_polls(view), neighbors: read_neighbors(), ..read_advices() });
            *frames = 0;
        }
        *frames += 1;
        if let Some(p) = people {
            snap.advisors.clone_from(&p.advisors);
            snap.notes.clone_from(&p.notes);
            snap.polls.clone_from(&p.polls);
            snap.news.clone_from(&p.news);
            snap.neighbors.clone_from(&p.neighbors);
        }
    });
}

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(_view: &View3DWin, call: &UiCall) -> bool {
    match call {
        UiCall::AdvisorAct { id, action } => advisor_act(id, *action),
        UiCall::NeighborDeal { id, action } => neighbor_deal(id, *action),
        _ => return false,
    }
    // Show the effect on the next frame.
    CACHE.with_borrow_mut(|cache| cache.frames = REFRESH_FRAMES);
    true
}

// ---------------------------------------------------------------------------------------------
// Advisors, notes and news
// ---------------------------------------------------------------------------------------------

/// One advice as the HUD needs it.
#[derive(Clone, Debug, Default, PartialEq)]
struct AdviceInfo {
    session: i32,
    title: String,
    message: String,
    priority: i32,
    mood: i32,
    active: bool,
    open: bool,
    in_ticker: bool,
}

/// Text without the markup tags the advice texts may carry, and with the whitespace tidied.
fn plain_text(raw: &str) -> String {
    let raw = raw.split('\0').next().unwrap_or("");
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The advisor's advices, the most important first.
fn advices_of(advisor: &Rc<dyn AdvisorInterface>) -> Vec<(Rc<dyn AdviceInterface>, AdviceInfo)> {
    let mut advices: Vec<(Rc<dyn AdviceInterface>, AdviceInfo)> = advisor
        .get_current_advices()
        .into_keys()
        .map(|key| {
            let advice = key.0;
            let info = AdviceInfo {
                session: advice.get_session_id(),
                title: plain_text(advice.get_text_title().to_char()),
                message: plain_text(advice.get_text_message().to_char()),
                priority: advice.get_priority(),
                mood: advice.get_mood(),
                active: advice.check_flags(ADVICE_ACTIVE),
                open: advice.check_flags(ADVICE_OPEN),
                in_ticker: !advice.check_flags(ADVICE_NO_TICKER),
            };
            (advice, info)
        })
        .collect();
    advices.reverse();
    advices
}

/// The advisor's state: the most important active advice is the headline, a new one is fresh. `title` is the
/// game's name for the advisor, `short` the short name under the face.
fn advisor_state(role: &str, short: &str, title: &str, advices: &[AdviceInfo]) -> AdvisorState {
    let top = advices.iter().find(|a| a.active);
    AdvisorState {
        id: role.to_owned(),
        role: role.to_owned(),
        name: short.to_owned(),
        title: if title.is_empty() { format!("{short} advisor") } else { title.to_owned() },
        headline: top.map(|a| a.title.clone()).unwrap_or_default(),
        text: top.map(|a| a.message.clone()).unwrap_or_default(),
        fresh: top.is_some_and(|a| !a.open),
    }
}

/// The notes over the city: the advisors whose top advice is new and as important as the popup threshold.
fn notes_of(states: &[(AdvisorState, Vec<AdviceInfo>)], threshold: i32) -> Vec<NoteState> {
    let mut notes: Vec<(i32, NoteState)> = states
        .iter()
        .filter_map(|(state, advices)| {
            let top = advices.iter().find(|a| a.active)?;
            (!top.open && top.priority >= threshold).then(|| {
                (
                    top.priority,
                    NoteState {
                        id: format!("{}-{}", state.role, top.session),
                        advisor: state.id.clone(),
                        role: state.role.clone(),
                        title: top.title.clone(),
                        by: state.title.clone(),
                        text: top.message.clone(),
                        urgent: top.mood == 0 || top.mood == 1,
                    },
                )
            })
        })
        .collect();
    notes.sort_by_key(|(priority, _)| std::cmp::Reverse(*priority));
    notes.into_iter().map(|(_, n)| n).take(NOTES_LIMIT).collect()
}

/// The ticker's lines: every active advice the ticker lists, the most important first, each title once.
fn news_of(advices: &[AdviceInfo], threshold: i32) -> Vec<NewsItem> {
    let mut listed: Vec<&AdviceInfo> =
        advices.iter().filter(|a| a.active && a.in_ticker && !a.title.is_empty()).collect();
    listed.sort_by_key(|a| std::cmp::Reverse(a.priority));
    let mut news: Vec<NewsItem> = Vec::new();
    for a in listed {
        if news.iter().all(|n| n.title != a.title) {
            news.push(NewsItem { title: a.title.clone(), urgent: a.priority >= threshold, good: a.mood == MOOD_GOOD });
        }
    }
    news.truncate(NEWS_LIMIT);
    news
}

/// Reads the advisors, notes and news from the advisor system.
fn read_advices() -> People {
    let mut people = People::default();
    let Some(system) = ctx().try_city().and_then(|c| c.get_advisor_system()) else { return people };
    let threshold = system.get_advice_popup_priority_threshold();
    let mut states = Vec::new();
    let mut all = Vec::new();
    for (id, role, short) in ADVISORS {
        let Some(advisor) = system.get_advisor(id) else { continue };
        let infos: Vec<AdviceInfo> = advices_of(&advisor).into_iter().map(|(_, info)| info).collect();
        let state = advisor_state(role, short, advisor.get_name().as_str(), &infos);
        all.extend(infos.iter().cloned());
        states.push((state, infos));
    }
    people.notes = notes_of(&states, threshold);
    people.news = news_of(&all, threshold);
    people.advisors = states.into_iter().map(|(state, _)| state).collect();
    people
}

/// The game's advisor id of a role the theme draws.
pub(super) fn advisor_id(role: &str) -> Option<i32> {
    ADVISORS.iter().find(|(_, r, _)| *r == role).map(|(id, ..)| *id)
}

/// The role the theme draws for one of the game's advisor ids.
pub(super) fn role_of(id: i32) -> Option<&'static str> {
    ADVISORS.iter().find(|(i, ..)| *i == id).map(|(_, role, _)| *role)
}

/// The game's advisor of this role, if there is a city.
fn advisor_of(role: &str) -> Option<Rc<dyn AdvisorInterface>> {
    ctx().try_city()?.get_advisor_system()?.get_advisor(advisor_id(role)?)
}

/// What the player does with an advisor's message: open it, or retire it as the classic list's close does.
fn advisor_act(role: &str, action: AdvisorAction) {
    let Some(advisor) = advisor_of(role) else { return };
    let Some((advice, _)) = advices_of(&advisor).into_iter().find(|(_, info)| info.active) else { return };
    match action {
        AdvisorAction::Show => {
            advice.set_flags(ADVICE_OPEN, true);
        }
        AdvisorAction::Dismiss => {
            advisor.retire_advice(Some(&advice));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Opinion polls
// ---------------------------------------------------------------------------------------------

/// Whether a trend bar moved up (1), down (-1) or stayed.
fn poll_trend(change: f32) -> i32 {
    if change > TREND_DEAD_ZONE {
        1
    } else if change < -TREND_DEAD_ZONE {
        -1
    } else {
        0
    }
}

/// One poll from a bar's value and change; the value has two decimals so a steady bar never re-renders.
fn poll_of(id: &str, label: &str, value: f32, change: f32) -> PollState {
    PollState {
        id: id.to_owned(),
        label: label.to_owned(),
        value: (value.clamp(0.0, 1.0) * 100.0).round() / 100.0,
        trend: poll_trend(change),
    }
}

/// Reads the trend bars of the classic opinion panel, in the order the panel has them.
fn read_polls(view: &View3DWin) -> Vec<PollState> {
    let Some(panel) = view.panel_4b0.borrow().clone() else { return Vec::new() };
    POLLS
        .iter()
        .filter_map(|&(bar, id, label)| {
            let window = panel.get_child_as_recursive(bar, IID_WIN_TREND_BAR)?;
            let any: &dyn Any = &*window;
            let bar = any.downcast_ref::<WinTrendBar>()?;
            // The panel's own caption names the subject; the table only stands in when it has none.
            let caption = window.get_caption();
            let label = if caption.is_empty() { label } else { caption.as_str() };
            Some(poll_of(id, label, bar.value.get(), bar.trend.get()))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Neighbours
// ---------------------------------------------------------------------------------------------

/// The theme's id of a neighbour city.
fn city_id(serial: i32) -> String {
    format!("city-{serial}")
}

/// The deal as the theme shows it: the label, what the city does and the signed monthly money.
fn deal_text(kind: usize, amount: i32, cost: i64) -> (String, String, i64) {
    let (label, unit) = DEALS[kind / 2];
    let sells = kind % 2 == 1;
    let verb = if sells { "sell" } else { "buy" };
    (label.to_owned(), format!("You {verb} {amount} {unit} a month"), if sells { cost } else { -cost })
}

/// The deal type of a kind: the kinds count from 0 in the order of `DEALS`, each bought then sold.
fn deal_type(kind: usize) -> NeighborsSimulator_DealType {
    NeighborsSimulator_DealType(DEAL_BASE + u32::try_from(kind).unwrap_or(0))
}

/// The deals with a city that are in force, with their kind.
fn live_deals(
    sim: &Rc<dyn NeighborsSimulatorInterface>,
    city: &Rc<dyn RegionalCityInterface>,
) -> Vec<(usize, Rc<dyn NeighborDealInterface>)> {
    let mut found = Vec::new();
    let mut deals = Vec::new();
    for kind in 0..DEALS.len() * 2 {
        sim.find_deals_of_type_to_city(deal_type(kind), Some(city), &mut deals);
        found.extend(deals.drain(..).filter(|d| !d.check_flags_or(DEAL_INACTIVE_FLAGS)).map(|d| (kind, d)));
    }
    found
}

/// Reads the connected cities and the deals made with them.
fn read_neighbors() -> NeighborsState {
    let Some(sim) = ctx().try_city().and_then(|c| c.get_neighbors_simulator()) else {
        return NeighborsState::default();
    };
    let mut cities = Vec::new();
    sim.get_all_connected_cities(&mut cities, false);
    let mut state = NeighborsState::default();
    for city in &cities {
        let mut name = framework::string::EngineString::default();
        city.get_city_name(&mut name);
        let mut entry = NeighborState {
            id: city_id(city.get_city_serial_number()),
            name: name.as_str().to_owned(),
            detail: "Connected city".to_owned(),
            ..NeighborState::default()
        };
        if let Some((kind, deal)) = live_deals(&sim, city).into_iter().next() {
            (entry.deal, entry.detail, entry.monthly) = deal_text(kind, deal.get_amount(), deal.get_cost());
        }
        state.cities.push(entry);
    }
    state.monthly = sim.get_total_monthly_neighbor_deal_income() - sim.get_total_monthly_neighbor_deal_expense();
    state
}

/// Proposes a deal to a city, or cancels the one in force; reviewing needs no change in the game.
fn neighbor_deal(id: &str, action: DealAction) {
    let Some(sim) = ctx().try_city().and_then(|c| c.get_neighbors_simulator()) else { return };
    let mut cities = Vec::new();
    sim.get_all_connected_cities(&mut cities, false);
    let Some(city) = cities.iter().find(|c| city_id(c.get_city_serial_number()) == id) else { return };
    match action {
        DealAction::Review => {}
        DealAction::Cancel => {
            for (_, deal) in live_deals(&sim, city) {
                deal.cancel();
            }
            sim.mark_deals_dirty();
        }
        DealAction::Propose => {
            // The first kind of deal the neighbour accepts, buying before selling.
            for kind in 0..DEALS.len() * 2 {
                let mut proposal = None;
                if sim.propose_deal(deal_type(kind), Some(city), &mut proposal)
                    && proposal.is_some_and(|deal| deal.activate())
                {
                    sim.mark_deals_dirty();
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advice(title: &str, priority: i32, active: bool, open: bool) -> AdviceInfo {
        AdviceInfo {
            session: priority,
            title: title.to_owned(),
            message: format!("{title} text"),
            priority,
            mood: 3,
            active,
            open,
            in_ticker: true,
        }
    }

    /// Every role the theme draws is one of the game's seven advisors, and back.
    #[test]
    fn roles_and_advisor_ids_map_both_ways() {
        assert_eq!(advisor_id("transport"), Some(0x18));
        assert_eq!(advisor_id("finance"), Some(0x1a));
        assert_eq!(advisor_id("mayor"), None);
        for (id, role, _) in ADVISORS {
            assert_eq!(role_of(id), Some(role));
            assert_eq!(advisor_id(role), Some(id));
        }
        assert_eq!(role_of(0x14), None);
    }

    #[test]
    fn markup_is_stripped_from_advice_texts() {
        assert_eq!(plain_text("Build <b>more</b>\n  parks<br>now"), "Build more parks now");
        assert_eq!(plain_text("cut\0garbage"), "cut");
    }

    #[test]
    fn the_headline_is_the_first_active_advice_and_a_new_one_is_fresh() {
        let list = [advice("Old", 9, false, false), advice("Fire", 5, true, false), advice("Park", 1, true, true)];
        let state = advisor_state("safety", "Safety", "Public Safety Advisor", &list);
        assert_eq!((state.headline.as_str(), state.text.as_str(), state.fresh), ("Fire", "Fire text", true));
        assert_eq!((state.name.as_str(), state.title.as_str()), ("Safety", "Public Safety Advisor"));
        let opened = advisor_state("safety", "Safety", "", &[advice("Fire", 5, true, true)]);
        assert!(!opened.fresh);
        assert_eq!(opened.title, "Safety advisor");
    }

    #[test]
    fn an_advisor_without_advice_has_nothing_to_say() {
        let state = advisor_state("finance", "Finance", "", &[advice("Old", 1, false, false)]);
        assert!(state.headline.is_empty() && state.text.is_empty() && !state.fresh);
    }

    #[test]
    fn notes_are_the_new_important_advices_most_important_first() {
        let role = |r: &str| advisor_state(r, r, "", &[]);
        let states = [
            (role("finance"), vec![advice("Reward", 60, true, false)]),
            (role("safety"), vec![advice("Fire", 90, true, false)]),
            (role("health"), vec![advice("Seen", 95, true, true)]),
            (role("transport"), vec![advice("Minor", 10, true, false)]),
        ];
        let notes = notes_of(&states, 50);
        assert_eq!(notes.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Fire", "Reward"]);
        assert_eq!(notes[0].advisor, "safety");
        assert_eq!(notes[0].by, "safety advisor");
    }

    #[test]
    fn the_news_lists_each_active_title_once_with_urgent_and_good_marked() {
        let mut good = advice("Reward", 20, true, false);
        good.mood = MOOD_GOOD;
        let mut hidden = advice("Hidden", 99, true, false);
        hidden.in_ticker = false;
        let list = [
            advice("Fire", 80, true, false),
            advice("Fire", 70, true, false),
            good,
            hidden,
            advice("Gone", 90, false, false),
        ];
        let news = news_of(&list, 50);
        assert_eq!(news.len(), 2);
        assert_eq!((news[0].title.as_str(), news[0].urgent, news[0].good), ("Fire", true, false));
        assert_eq!((news[1].title.as_str(), news[1].urgent, news[1].good), ("Reward", false, true));
    }

    #[test]
    fn a_poll_has_two_decimals_and_a_dead_zone_for_the_trend() {
        let poll = poll_of("health", "Health", 0.7049, 0.2);
        assert_eq!((poll.value, poll.trend), (0.7, 1));
        let over = poll_of("x", "X", 1.4, -0.2);
        assert_eq!((over.value, over.trend), (1.0, -1));
        assert_eq!(poll_trend(0.005), 0);
    }

    #[test]
    fn a_deal_is_labelled_and_signed_by_its_side() {
        assert_eq!(deal_text(0, 20, 1100), ("Power".to_owned(), "You buy 20 MW a month".to_owned(), -1100));
        assert_eq!(deal_text(3, 4000, 850), ("Water".to_owned(), "You sell 4000 gallons a month".to_owned(), 850));
        assert_eq!(deal_type(5), NeighborsSimulator_DealType(0x4773_ffe5));
    }
}

#[cfg(test)]
mod city_cache_tests {
    use super::*;

    #[test]
    fn another_city_drops_the_last_reading() {
        let mut cache = PeopleCache { city: 1, people: Some(People::default()), frames: 3 };
        cache.follow(1);
        assert!(cache.people.is_some());
        cache.follow(2);
        assert!(cache.people.is_none());
        assert_eq!((cache.city, cache.frames), (2, 0));
    }
}
