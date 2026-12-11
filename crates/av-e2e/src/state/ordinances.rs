//! The ordinances: the simulator (which holds the list and the monthly totals) and each ordinance in it.
//! The simulator keeps its ordinances in a map by id; [`City::ordinances`] enumerates them. The enumeration call returns the total count, so a first call with room for 0 ids sizes the buffer.

use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::OrdinanceSimulatorInterface;

use super::setup::Setup;
use super::{City, R};
use crate::{leaf_diff, snapshot};

/// The id of an ordinance, listed by name in `SC4ORDINANCES` in scenarios/lua/catalog.lua.
///
/// The UI toggles an ordinance from the budget window's ORDINANCES page. Each row has a check button with id 300 + row (rows up to 199), which only records the wish in the window (`ordinance_on[idx][1]`). The page's accept button, id 205, then calls [`Setup::ordinance_on`] for every row whose state changed and closes the window. Button 206 cancels, 207 restores the deals, and 109 restores the start settings. Only ordinances that are available appear as rows; the page is built from the available-ordinances list in `init_ordinance_budget_with`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrdinanceId(pub u32);

impl OrdinanceId {
    /// "Ordinance - Car Smogging" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const CAR_SMOGGING: OrdinanceId = OrdinanceId(0xc2bf1e04);
    /// "Ordinance - Carpool Incentive" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const CARPOOL_INCENTIVE: OrdinanceId = OrdinanceId(0xa2bf1ddc);
    /// "Ordinance - Clean Air" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const CLEAN_AIR: OrdinanceId = OrdinanceId(0xa2bf1e43);
    /// "Ordinance - CPR Training" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const CPR_TRAINING: OrdinanceId = OrdinanceId(0x00d0723d);
    /// "Ordinance - Free Clinics" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const FREE_CLINICS: OrdinanceId = OrdinanceId(0x40d07236);
    /// "Ordinance - Gambling" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const GAMBLING: OrdinanceId = OrdinanceId(0xa0d07129);
    /// "Ordinance - Junior Sports" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const JUNIOR_SPORTS: OrdinanceId = OrdinanceId(0x815b4cef);
    /// "Ordinance - Landfill Gas Recovery" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const LANDFILL_GAS_RECOVERY: OrdinanceId = OrdinanceId(0x22f6e80c);
    /// "Ordinance - Neighborhood Watch" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const NEIGHBORHOOD_WATCH: OrdinanceId = OrdinanceId(0x62bf1db9);
    /// "Ordinance - Nuclear Free Zone" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const NUCLEAR_FREE_ZONE: OrdinanceId = OrdinanceId(0xe0d0722e);
    /// "Ordinance - Paper Reduction" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const PAPER_REDUCTION: OrdinanceId = OrdinanceId(0x22f6e81b);
    /// "Ordinance - Power Conservation" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const POWER_CONSERVATION: OrdinanceId = OrdinanceId(0x82b9999b);
    /// "Ordinance - Pro-reading campaign" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const PRO_READING_CAMPAIGN: OrdinanceId = OrdinanceId(0xe0d07233);
    /// "Ordinance - Shuttle Service" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const SHUTTLE_SERVICE: OrdinanceId = OrdinanceId(0xa2bf1de5);
    /// "Ordinance - Smoke Detectors" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const SMOKE_DETECTORS: OrdinanceId = OrdinanceId(0x62bf1daa);
    /// "Ordinance - Tire Recycling" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const TIRE_RECYCLING: OrdinanceId = OrdinanceId(0xc2f6e81f);
    /// "Ordinance - Tourist Promotion" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const TOURIST_PROMOTION: OrdinanceId = OrdinanceId(0x62f6e7cf);
    /// "Ordinance - Trash Presorting" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const TRASH_PRESORTING: OrdinanceId = OrdinanceId(0x42bf1e18);
    /// "Ordinance - Water Conservation" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const WATER_CONSERVATION: OrdinanceId = OrdinanceId(0x02bf1dfa);
    /// "Ordinance - Youth Curfew" (scenarios/lua/catalog.lua SC4ORDINANCES, property 0x28ebbc30).
    pub const YOUTH_CURFEW: OrdinanceId = OrdinanceId(0xc2bf1dc5);
}

leaf_diff!(OrdinanceId, OrdinanceRow);

/// One ordinance of the simulator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrdinanceRow {
    /// The ordinance's name.
    pub name: String,
    /// Whether the player may enact it.
    pub available: bool,
    /// Whether it is enacted.
    pub on: bool,
    /// Whether the conditions allow it.
    pub enabled: bool,
    /// The monthly money of the ordinance, negative for an expense. The simulator sums these into its monthly expense and income.
    pub monthly_adjusted_income: i64,
}

snapshot! {
    /// The ordinances of the city.
    pub struct OrdinanceState {
        /// Every ordinance the simulator knows, by id.
        pub ordinances: BTreeMap<OrdinanceId, OrdinanceRow>,
        pub monthly_expense: i64,
        pub monthly_income: i64,
    }
}

impl City {
    fn ordinance_sim(&self) -> R<Rc<dyn OrdinanceSimulatorInterface>> {
        self.get("ordinance simulator", |c| c.get_ordinance_simulator())
    }

    /// Every ordinance id, ascending.
    pub fn ordinance_ids(&self) -> R<Vec<OrdinanceId>> {
        let sim = self.ordinance_sim()?;
        let mut room = 0u32;
        let total = sim.get_ordinance_id_array(&mut [], &mut room);
        let mut ids = vec![0u32; total.max(0) as usize];
        let mut room = ids.len() as u32;
        sim.get_ordinance_id_array(&mut ids, &mut room);
        ids.truncate(room as usize);
        let mut v: Vec<OrdinanceId> = ids.into_iter().map(OrdinanceId).collect();
        v.sort();
        Ok(v)
    }

    /// Whether the ordinance is on. `Err` for an unknown id.
    pub fn ordinance_is_on(&self, id: OrdinanceId) -> R<bool> {
        self.known(id)?;
        Ok(self.ordinance_sim()?.is_ordinance_on(id.0))
    }

    /// Whether the ordinance is available. `Err` for an unknown id.
    pub fn ordinance_is_available(&self, id: OrdinanceId) -> R<bool> {
        self.known(id)?;
        Ok(self.ordinance_sim()?.is_ordinance_available(id.0))
    }

    /// Whether the ordinance is enabled. `Err` for an unknown id.
    pub fn ordinance_is_enabled(&self, id: OrdinanceId) -> R<bool> {
        self.known(id)?;
        Ok(self.ordinance_sim()?.is_ordinance_enabled(id.0))
    }

    /// The ordinance's monthly money (negative = cost).
    pub fn ordinance_monthly(&self, id: OrdinanceId) -> R<i64> {
        Ok(self.ordinance(id)?.get_monthly_adjusted_income())
    }

    /// The money the monthly step books for the ordinance while it is on (negative = cost): the
    /// residential population times the income factor, plus the constant. `Err` for an unknown id.
    pub fn ordinance_current_monthly(&self, id: OrdinanceId) -> R<i64> {
        Ok(self.ordinance(id)?.get_current_monthly_income())
    }

    /// The one-time money of turning the ordinance on (a cost is negative). `Err` for an unknown id.
    pub fn ordinance_enactment(&self, id: OrdinanceId) -> R<i64> {
        Ok(self.ordinance(id)?.get_enactment_income())
    }

    pub fn ordinance_monthly_expense(&self) -> R<i64> {
        Ok(self.ordinance_sim()?.get_ordinance_monthly_expense())
    }

    pub fn ordinance_monthly_income(&self) -> R<i64> {
        Ok(self.ordinance_sim()?.get_ordinance_monthly_income())
    }

    fn ordinance(&self, id: OrdinanceId) -> R<Rc<dyn av_iface::Ordinance>> {
        self.ordinance_sim()?
            .get_ordinance_by_id(id.0)
            .ok_or_else(|| format!("the ordinance simulator has no ordinance {:#010x}", id.0))
    }

    fn known(&self, id: OrdinanceId) -> R<()> {
        self.ordinance(id).map(|_| ())
    }

    /// The ordinances snapshot.
    pub fn ordinances(&self) -> R<OrdinanceState> {
        let sim = self.ordinance_sim()?;
        let mut rows = BTreeMap::new();
        for id in self.ordinance_ids()? {
            let o = self.ordinance(id)?;
            rows.insert(
                id,
                OrdinanceRow {
                    name: o.get_name().as_str().to_string(),
                    available: o.is_available(),
                    on: o.is_on(),
                    enabled: o.is_enabled(),
                    monthly_adjusted_income: o.get_monthly_adjusted_income(),
                },
            );
        }
        Ok(OrdinanceState {
            ordinances: rows,
            monthly_expense: sim.get_ordinance_monthly_expense(),
            monthly_income: sim.get_ordinance_monthly_income(),
        })
    }
}

impl Setup<'_> {
    /// Makes the ordinance available (or not; turning it off first switches it off), and posts the availability message. `Err` for an unknown id.
    pub fn ordinance_available(&self, id: OrdinanceId, available: bool) -> R<()> {
        let sim = City.ordinance_sim()?;
        City.known(id)?;
        if sim.set_ordinance_available(id.0, available) {
            Ok(())
        } else {
            Err(format!("SetOrdinanceAvailable({:#x}) refused", id.0))
        }
    }

    /// The call the ordinances page's accept button makes (see [`OrdinanceId`]); it adds the enactment (or retractment) income to the pending money. It does not check availability: pair with [`Setup::ordinance_available`].
    pub fn ordinance_on(&self, id: OrdinanceId, on: bool) -> R<()> {
        let sim = City.ordinance_sim()?;
        City.known(id)?;
        if sim.set_ordinance_on(id.0, on) { Ok(()) } else { Err(format!("SetOrdinanceOn({:#x}) refused", id.0)) }
    }

    /// Sets the flag directly on the ordinance, bypassing the simulator's message and on-state handling.
    pub fn ordinance_force_available(&self, id: OrdinanceId, available: bool) -> R<()> {
        City.ordinance(id)?.force_available(available);
        Ok(())
    }

    /// Sets the on-flag directly on the ordinance, with no message and no pending income.
    pub fn ordinance_force_on(&self, id: OrdinanceId, on: bool) -> R<()> {
        City.ordinance(id)?.force_on(on);
        Ok(())
    }
}
