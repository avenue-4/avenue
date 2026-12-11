//! The growth-stage cell filters only read the configuration of the lot on the cell: asking them
//! must never shut that configuration down, whatever reference count the configuration keeps.
use super::*;
use av_testkit::api::{FakeLotConfigurationInterface, FakeLotInterface, FakeLotManager};
use framework::refcount::RefCount;

/// A lot configuration whose last release shuts it down (id 0, growth stage 1), as
/// LotConfiguration's does. Its count starts at 0: the lot that holds it owns it through the
/// `Rc`, not through the count.
struct Config {
    ref_count: RefCount,
    id: Cell<i32>,
    stage: Cell<i32>,
}
impl Object for Config {
    framework::count_op!(ref_count => |c: &Config| {
        c.id.set(0);
        c.stage.set(1);
    });
}
impl FakeLotConfigurationInterface for Config {
    fn get_id(&self) -> i32 {
        self.id.get()
    }
    fn get_growth_stage(&self) -> i32 {
        self.stage.get()
    }
}

/// A lot with a zone type that holds its configuration.
struct Lot {
    zone: i32,
    config: Rc<Config>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        Some(self.config.clone() as Rc<dyn LotConfigurationInterface>)
    }
    fn get_zone_type(&self) -> i32 {
        self.zone
    }
}

/// A lot manager with the same lot on every cell.
struct Lots(Rc<Lot>);
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, _x: i32, _z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        Some(self.0.clone() as Rc<dyn LotInterface>)
    }
}

/// Puts a lot with a configuration of the given id and growth stage on every cell.
fn city(zone: i32, id: i32, stage: i32) -> Rc<Config> {
    let config = Rc::new(Config { ref_count: RefCount::new(0), id: Cell::new(id), stage: Cell::new(stage) });
    let lot = Rc::new(Lot { zone, config: config.clone() });
    ctx().set_lot_manager(Some(Rc::new(Lots(lot)) as Rc<dyn LotManager>));
    config
}

/// Behaviour: the low, medium and high growth-stage filters read the lot's configuration and
/// leave it as it was: same id, same growth stage, for a filter that answers true and for one
/// that answers false.
/// Why: in the original every lot holds a counted reference on its configuration, so the
/// filter's own reference never is the last one; a configuration the filters shut down reads
/// growth stage 1, and the lot developer then decides the lot needs no water and keeps a lot the
/// original abandons (Fulham, lot 35,37, the first day after loading).
#[test]
fn growth_stage_filters_leave_the_lot_configuration_alive() {
    const ID: i32 = 0x9000_0120_u32.cast_signed();
    for (zone, stage, low, medium, high) in [(1, 5, false, true, false), (8, 2, true, false, true)] {
        let config = city(zone, ID, stage);
        let (l, m, h) = (
            AmbienceCellFilterIsLowGrowthStage::create(),
            AmbienceCellFilterIsMediumGrowthStage::create(),
            AmbienceCellFilterIsHighGrowthStage::create(),
        );
        assert_eq!(l.is_true_cell(35, 37), low, "zone {zone}, stage {stage}: low");
        assert_eq!(m.is_true_cell(35, 37), medium, "zone {zone}, stage {stage}: medium");
        assert_eq!(h.is_true_cell(35, 37), high, "zone {zone}, stage {stage}: high");
        assert_eq!(config.id.get(), ID, "zone {zone}: the configuration keeps its id");
        assert_eq!(config.stage.get(), stage, "zone {zone}: the configuration keeps its growth stage");
        ctx().set_lot_manager(None);
    }
}
