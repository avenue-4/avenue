//! Layer D: time. The run helpers (`av_e2e::time`) turn the 3D renderer's frame off while the
//! simulation runs; these tests prove that leaves the simulation as it was and measure the cost of
//! a sim month.

use av_e2e::{e2e_compare, e2e_test, original};

/// Months each run simulates.
const MONTHS: i64 = 3;

e2e_compare!(
    /// The same grown city run MONTHS months with the renderer's frame on and off ends in the same
    /// typed snapshot. The paint pass is the only caller of the renderer's draw in the frame; the switch skips that call but keeps the paint's animation tick (construction progress) and deferred messages, so the city must not notice. Each run is a fresh process (same arena, same seeds).
    fn drawing_off_keeps_the_simulation(g, v) ["draw", "nodraw"] {
        let _cite = original!("cSC4View3DWin::GZPaint", "the renderer's Draw is a leaf of the paint: the animation tick and the deferred messages run before and after it");
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        g.set_draw_while_running(v == "draw");
        let st = g.run_months(MONTHS)?;
        eprintln!("TIME {v}: {} frames, {} ms, {} days, {:.0} ms per sim month", st.frames, st.wall_ms, st.days, st.ms_per_month());
        Ok(format!("{:#?}", g.snapshot()?))
    }
);

e2e_test!(
    /// The cost of a sim month on a new empty city and on a grown one, drawing off (printed; the
    /// README's "Time" table comes from these lines). Also: run_months stops on the first day of
    /// the month, paused.
    fn month_cost(g) {
        g.enter_new_city()?;
        let st = g.run_months(2)?;
        eprintln!("TIME empty city: {} frames, {} ms, {} days, {:.0} ms per sim month", st.frames, st.wall_ms, st.days, st.ms_per_month());
        let d = g.date()?;
        g.ensure(d.day == 1, format!("run_months stopped on {d:?}, not on the first of a month"))?;
        g.ensure(g.paused(), "run_months left the city running")?;
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        let st = g.run_months(2)?;
        eprintln!("TIME Kensington: {} frames, {} ms, {} days, {:.0} ms per sim month", st.frames, st.wall_ms, st.days, st.ms_per_month());
        g.set_draw_while_running(true);
        let st = g.run_months(1)?;
        eprintln!("TIME Kensington drawing on: {} frames, {} ms, {} days, {:.0} ms per sim month", st.frames, st.wall_ms, st.days, st.ms_per_month());
        Ok(())
    }
);
