//! housing-market: a replacement of the game's tax and economy modifier update (`economy.demand@1`) with a housing
//! market of the three residential wealths, a monthly housing levy moved through the city's balanced ledger, and the
//! rent history kept in the city's record.
//!
//! Every number is an integer (`i64` intermediates, division truncating toward zero); modifiers are milli (1000 is
//! the factor 1.0), as the slot carries them.
//!
//! # The market of a residential block (0x1010, 0x1020, 0x1030)
//!
//! With `supply` and `demand` the block's `supply` and `demand_value`, negatives read as 0:
//!
//! ```text
//! vacancy_milli = 500                                          when supply == 0 (no market yet: neutral)
//!               = clamp(1000 - demand * 1000 / supply, 0, 1000) otherwise
//! occupied      = min(demand, supply)
//! ```
//!
//! # The modifiers (every block)
//!
//! ```text
//! floor    = max(neutral_floor_milli, 100)
//! x        = tax_max_milli * 100 / floor                  (the game's "highest tax * 0.1 / floor", in milli)
//! over     = x - 100                                      (0 when the highest tax is the neutral rate)
//! curve    = clamp(1000 - 20 * over, 200, 1600)  when over >= 0
//!          = clamp(1000 - 10 * over, 200, 1600)  otherwise
//! pressure = (vacancy_milli - 500) / 2                    residential blocks only, else 0
//! tax      = clamp(curve + ordinance_factor_milli - 1000 + pressure, -10000, 10000)
//! economy  = clamp(nation_economy_milli + stored_economy_milli, -10000, 10000)
//! ```
//!
//! A tight market (few vacancies, high rents) holds residential demand back by up to 0.25; an empty one lifts it by
//! up to 0.25. The economy modifier is the game's own (nation plus stored).
//!
//! # Rents and the levy (each month)
//!
//! The market of the latest update is kept in the module. Each month, per wealth `w` with base rents `[40, 80,
//! 160]` per unit (last month's rent from the history; the base rent when there is none):
//!
//! ```text
//! target_w = base_w * (1500 - vacancy_milli_w) / 1000
//! rent_w   = last_w + (target_w - last_w) / 4
//! levy     = (occupied_1 * rent_1 + occupied_2 * rent_2 + occupied_3 * rent_3) * 50 / 1000
//! ```
//!
//! The new rents are appended to the history (the last 12 months), saved on the city as the record
//! `housing-market/rents`, and a levy above zero is posted as the ledger transaction `housing_levy`:
//! `[CityFunds +levy, households -levy]`. Before the first update of a session there is no market and the month
//! posts nothing.

use std::cell::Cell;

use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
use avenue_mod_api::provider::economy::{Answer, DemandBlockAnswer, DemandModel};
use avenue_mod_api::provider::schema::{DemandBlockFacts, DemandModifiersRecord, MODIFIER_LIMIT_MILLI};
use avenue_mod_api::provider::sdk::ProviderError;
use avenue_mod_api::wire::{from_bytes, to_bytes};
use avenue_mod_api::{
    AttachmentType, Codec, Command, EconomyCommand, Holder, Hook, Hooks, MonthEvent, Registrar, SimHost, SystemSpec,
};

/// The residential demand types, by wealth.
pub const RESIDENTIAL: [u32; 3] = [0x1010, 0x1020, 0x1030];
/// The base rent of a unit per month, by wealth.
pub const BASE_RENT: [i64; 3] = [40, 80, 160];
/// The levy, per mille of the rent roll.
pub const LEVY_PER_MILLE: i64 = 50;
/// The months of rent history kept.
pub const HISTORY_MONTHS: usize = 12;
/// The ledger line of the levy.
pub const LEVY_LINE: &str = "housing_levy";
/// The account the levy is taken from.
pub const HOUSEHOLDS: &str = "households";

/// The rents of past months, oldest first.
pub type RentHistory = Vec<[i64; 3]>;

/// The rent history on the city: each month's three rents, as one wire list of `i64`.
static RENTS: AttachmentType<RentHistory> = AttachmentType::new(
    "housing-market",
    "rents",
    Codec {
        encode: |history| to_bytes(&history.iter().flatten().copied().collect::<Vec<i64>>()),
        decode: |bytes| {
            let flat: Vec<i64> = from_bytes(bytes).ok()?;
            let (months, rest) = flat.as_chunks::<3>();
            rest.is_empty().then(|| months.to_vec())
        },
    },
);

/// The market of one residential wealth.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Market {
    pub vacancy_milli: i64,
    pub occupied: i64,
}

thread_local! {
    /// The residential markets of the latest modifier update; `None` before the first one of the session.
    static LATEST: Cell<Option<[Market; 3]>> = const { Cell::new(None) };
}

/// The market of a block.
#[must_use]
pub fn market(block: &DemandBlockFacts) -> Market {
    let supply = i64::from(block.supply.max(0));
    let demand = i64::from(block.demand_value.max(0));
    let vacancy_milli = if supply == 0 { 500 } else { (1000 - demand * 1000 / supply).clamp(0, 1000) };
    Market { vacancy_milli, occupied: demand.min(supply) }
}

/// The answer for one block, given the neutral floor.
#[must_use]
pub fn block_answer(neutral_floor_milli: i32, block: &DemandBlockFacts) -> DemandBlockAnswer {
    let limit = i64::from(MODIFIER_LIMIT_MILLI);
    let floor = i64::from(neutral_floor_milli).max(100);
    let over = i64::from(block.tax_max_milli) * 100 / floor - 100;
    let slope = if over >= 0 { 20 } else { 10 };
    let curve = (1000 - slope * over).clamp(200, 1600);
    let pressure = if RESIDENTIAL.contains(&block.demand_type) { (market(block).vacancy_milli - 500) / 2 } else { 0 };
    let tax = curve + i64::from(block.ordinance_factor_milli) - 1000 + pressure;
    let economy = i64::from(block.nation_economy_milli) + i64::from(block.stored_economy_milli);
    DemandBlockAnswer {
        demand: block.demand,
        tax_modifier_milli: narrow(tax.clamp(-limit, limit)),
        economy_modifier_milli: narrow(economy.clamp(-limit, limit)),
    }
}

/// A value already clamped to the slot's range.
fn narrow(value: i64) -> i32 {
    i32::try_from(value).unwrap_or_default()
}

/// The rents of this month from last month's and the markets.
#[must_use]
pub fn next_rents(last: [i64; 3], markets: &[Market; 3]) -> [i64; 3] {
    std::array::from_fn(|w| {
        let target = BASE_RENT[w] * (1500 - markets[w].vacancy_milli) / 1000;
        last[w] + (target - last[w]) / 4
    })
}

/// The levy of a month.
#[must_use]
pub fn levy(rents: &[i64; 3], markets: &[Market; 3]) -> i64 {
    let roll: i64 = rents.iter().zip(markets).map(|(rent, market)| rent.saturating_mul(market.occupied)).sum();
    roll.saturating_mul(LEVY_PER_MILLE) / 1000
}

/// The ledger transaction of a levy.
#[must_use]
pub fn levy_transaction(amount: i64) -> LedgerTransaction {
    LedgerTransaction {
        line: LEVY_LINE.to_owned(),
        entries: vec![
            LedgerEntry { account: LedgerAccount::CityFunds, amount },
            LedgerEntry { account: LedgerAccount::Mod { name: HOUSEHOLDS.to_owned() }, amount: -amount },
        ],
    }
}

/// The mod instance: the replacement it implements, the month, and the rent record.
#[derive(Default)]
pub struct HousingMarket;

impl Hooks for HousingMarket {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "housing_market", replaces: Some("economy.demand@1") });
        r.subscribe(Hook::Month);
        r.attachment(&RENTS);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let Some(markets) = LATEST.with(Cell::get) else { return };
        let mut history = RENTS.get(&*host, Holder::City).unwrap_or_default();
        let last = history.last().copied().unwrap_or(BASE_RENT);
        let rents = next_rents(last, &markets);
        history.push(rents);
        let excess = history.len().saturating_sub(HISTORY_MONTHS);
        history.drain(..excess);
        RENTS.set(host, Holder::City, history);
        let amount = levy(&rents, &markets);
        if amount > 0 {
            host.command(Command::Economy(EconomyCommand::PostLedger { transaction: levy_transaction(amount) }));
        }
    }
}

/// The demand model: answers every block and keeps the residential markets for the month.
#[derive(Default)]
pub struct Rents;

impl DemandModel for Rents {
    fn modifiers(
        &mut self,
        facts: &DemandModifiersRecord,
        out: &mut Vec<DemandBlockAnswer>,
    ) -> Result<Answer, ProviderError> {
        out.extend(facts.blocks.iter().map(|block| block_answer(facts.neutral_floor_milli, block)));
        let markets = RESIDENTIAL.map(|kind| {
            facts
                .blocks
                .iter()
                .find(|block| block.demand_type == kind)
                .map_or(Market { vacancy_milli: 500, occupied: 0 }, market)
        });
        LATEST.with(|latest| latest.set(Some(markets)));
        Ok(Answer::Values)
    }
}

avenue_mod_api::export!(HousingMarket, economy = Rents);

#[cfg(test)]
mod tests {
    use super::*;
    use avenue_mod_api::provider::economy::DemandHarness;

    fn residential(demand_type: u32, supply: i32, demand_value: i32) -> DemandBlockFacts {
        DemandBlockFacts {
            demand: 0x2_0000 | demand_type,
            demand_type,
            tax_max_milli: 9_000,
            ordinance_factor_milli: 1_000,
            supply,
            demand_value,
            ..DemandBlockFacts::default()
        }
    }

    /// Behaviour: through a real frame, an over-demanded block loses 0.25, a half-empty one keeps the curve, and a
    /// block without supply is neutral; the month's market is kept for the levy.
    #[test]
    fn the_rent_pressure_follows_vacancy() {
        let blocks = vec![residential(0x1010, 100, 150), residential(0x1020, 100, 50), residential(0x1030, 0, 10)];
        let facts = DemandModifiersRecord { neutral_floor_milli: 9_000, blocks, ..DemandModifiersRecord::default() };
        let answer = DemandHarness::new(economy_entry()()).ask(&facts).expect("a valid answer");
        let taxes: Vec<i32> = answer.values.iter().map(|value| value.tax_modifier_milli).collect();
        assert_eq!(taxes, [750, 1000, 1000]);
        let kept = LATEST.with(Cell::get).expect("the markets are kept");
        assert_eq!(kept[0], Market { vacancy_milli: 0, occupied: 100 });
        assert_eq!(levy(&BASE_RENT, &kept), (100 * 40 + 50 * 80) * 50 / 1000);
    }
}
