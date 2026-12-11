//! Layer C: the template cities. This test (re)generates each template when missing or stale and
//! checks what its recipe must have produced; the other tests load them with `g.load_template`.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Template, e2e_test, original};

e2e_test!(
    /// FlatEmpty: the whole terrain is set to one height, with no lot and no zone, founded and with a save path; the clear helpers leave a city with no lot.
    fn template_flat_empty(g) {
        let flat = original!("cSTETerrain::SetAltitude(SC4Rect<int>&, float, bool, unsigned int)", "every vertex of the rect gets the height");
        g.load_template(Template::FlatEmpty)?;
        let t = g.city().terrain()?;
        g.ensure(t.min_altitude == t.max_altitude, format!("{flat}: the flat template has altitudes {}..{}", t.min_altitude, t.max_altitude))?;
        g.ensure(t.water_cells == 0, format!("the flat template has {} water cells", t.water_cells))?;
        g.ensure(g.city().lot_count()? == 0, "the flat template has lots")?;
        g.ensure(g.city().zones_in(Area::new(0, 0, 63, 63))?.is_empty(), "the flat template has zones")?;
        g.ensure(g.established()?, "the template is founded")?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Basic: the coal plant powers the zones touching it (zones conduct power), residents move in within 12 months, and the industrial and residential zones are there.
    fn template_basic(g) {
        g.load_template(Template::Basic)?;
        let c = g.city();
        g.ensure(c.power_plant_count()? == 1, format!("power plants: {}", c.power_plant_count()?))?;
        g.ensure(c.powered_cell_count()? > 0, "no powered cell in the basic city")?;
        let zones = c.zone_counts()?;
        g.ensure(zones.get(&Zone::ResLow).copied().unwrap_or(0) > 0 && zones.get(&Zone::IndMedium).copied().unwrap_or(0) > 0, format!("zones {zones:?}"))?;
        g.ensure(c.population()? > 0, "nobody moved into the basic city in 12 months")?;
        g.ensure(c.lot_count()? > 1, "no building grew")?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Traffic: a town of R, C and I blocks on a road grid grows and sends traffic over its roads
    /// (TrafficSimulator's congestion map has non-zero cells after 24 months).
    fn template_traffic(g) {
        g.load_template(Template::Traffic)?;
        let c = g.city();
        g.ensure(c.population()? > 0, "nobody lives in the traffic town")?;
        let cong = c.congestion()?;
        g.ensure(cong.nonzero > 0, format!("no congestion anywhere: {cong:?}"))?;
        g.check_invariants()
    }
);
