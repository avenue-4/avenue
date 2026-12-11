//! Headless e2e runs are deterministic: the same growth case played in two fresh processes grows
//! the same city. Every e2e test that compares two runs (a community fix off and on, a save and a
//! reload, drawing on and off) relies on it.
//!
//! `SC4E2E_DET_TRACE=1` also writes one line per simulation step to
//! `<target>/av-e2e/artifacts/<test>/<variant>.steps` (the step trace of `av_test::step_trace`
//! with the game thread's arena fingerprint), to find the first step where two runs part.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

use av_e2e::state::Zone;
use av_e2e::templates::lots;
use av_e2e::{Game, Net, e2e_compare, original};

/// Months played after the layout is drawn: enough for the zones to fill with houses, shops and
/// factories (the commercial zones grow their first lots in the second month).
const MONTHS: u32 = 6;

/// The Traffic template's layout (templates.rs), drawn on a new flattened tile: two coal plants,
/// two water towers, a grid of roads every 8 cells with pipes beside them, and R, C and I blocks.
fn traffic_layout(g: &Game) -> Result<(), String> {
    let s = g.setup();
    let (w, h) = g.city().size_cells()?;
    let sea = g.city().terrain()?.sea_level;
    s.flatten(0, 0, w as i32 - 1, h as i32 - 1, sea + 30.0)?;
    s.place_lot(lots::COAL_POWER, 8, 4, 0)?;
    s.place_lot(lots::COAL_POWER, 50, 4, 0)?;
    s.place_lot(lots::WATER_TOWER, 30, 3, 0)?;
    s.place_lot(lots::WATER_TOWER, 31, 3, 0)?;
    for k in 0..7 {
        let c = 6 + 8 * k;
        s.place_network(Net::Road, c, 6, c, 54)?;
        s.place_network(Net::Road, 6, c, 54, c)?;
        s.place_network(Net::Pipe, c + 1, 6, c + 1, 54)?;
    }
    s.place_network(Net::Pipe, 30, 3, 30, 6)?;
    for bx in 0..6 {
        for bz in 0..6 {
            let (x1, z1) = (7 + 8 * bx, 7 + 8 * bz);
            let zone = match (bx + bz) % 3 {
                0 => Zone::ResLow,
                1 => Zone::ComLow,
                _ => Zone::IndMedium,
            };
            s.place_zone(zone, x1, z1, x1 + 6, z1 + 6)?;
        }
    }
    Ok(())
}

/// The per-step trace of `SC4E2E_DET_TRACE=1` (see the module doc), kept in memory and written
/// by [`write_steps`].
fn install_step_trace() -> Option<Rc<RefCell<String>>> {
    std::env::var_os("SC4E2E_DET_TRACE")?;
    let buf = Rc::new(RefCell::new(String::new()));
    let b = buf.clone();
    av_ui::simulator::e2e::set_before_step(Some(Rc::new(move |step| {
        let line = av_test::step_trace::line(step).unwrap_or_default();
        let mut b = b.borrow_mut();
        let _ = writeln!(b, "{line} arena={:016x}/{}", av_test::arena::sequence(), av_test::arena::allocations());
    })));
    Some(buf)
}

fn write_steps(g: &Game, variant: &str, buf: Option<Rc<RefCell<String>>>) {
    av_ui::simulator::e2e::set_before_step(None);
    if let Some(buf) = buf {
        let dir = g.out();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("{variant}.steps")), buf.borrow().as_bytes());
    }
}

/// Plays `months` months one at a time; after each, the date, every lot and the city dump.
fn play_months(g: &Game, months: u32) -> Result<String, String> {
    let mut text = String::new();
    for m in 1..=months {
        g.run_months(1)?;
        let dump = avenue::city_dump::dump_current_city(0, avenue::city_dump::DumpOptions::default())
            .ok_or("no city to dump")?;
        let lots = g.city().lots()?;
        let _ = writeln!(text, "== month {m}: {:?}, {} lots", g.date()?, lots.len());
        for l in &lots {
            let _ = writeln!(text, "lot {l:?}");
        }
        text.push_str(&dump);
    }
    Ok(text)
}

e2e_compare!(
    /// Behaviour: a new tile with the Traffic template's layout, played MONTHS months in each of two fresh processes, ends with the same lots (place, size, configuration, zone, state, building, population) and the same city dump, month by month.
    /// Why: the original's simulation is a function of its saved state, the commands it is given and its random sources; the test kernel's deterministic mode fixes the clock, `time()`, `rand()` and the allocation order, so nothing else may reach the simulation. A run that depends on the process (hash seeds, thread timing, wall-clock budgets, file names) cannot tell a fix from noise.
    fn traffic_layout_grows_the_same_city_twice(g, v) ["first", "second"] {
        let _grow = original!("cSC4ZoneDeveloper::DoDevelopment", "the lots a zone develops follow the simulation state and its random sources only");
        let trace = install_step_trace();
        g.enter_new_city_named("DetGrowth")?;
        traffic_layout(g)?;
        let text = play_months(g, MONTHS)?;
        write_steps(g, v, trace);
        Ok(text)
    }
);

/// Months played on the loaded template.
const TEMPLATE_MONTHS: u32 = 2;

e2e_compare!(
    /// Behaviour: the Basic template played TEMPLATE_MONTHS months in two fresh processes ends with the same lots and the same city dump, also when the first process finds the stored template stale and grows it again before playing.
    /// Why: a template stands for a saved city: every test that loads it must start from the city the file holds, whether this process or an earlier one grew it. The original's simulation after a load is a function of the file and the commands, so two loads of the same file in fresh processes play the same months.
    fn template_plays_the_same_months_whoever_grew_it(g, v) ["grows", "loads"] {
        let _load = original!("cSC4City::LoadCity", "the simulation after a load starts from the state the file holds");
        if v == "grows" {
            // SAFETY: the child runs this one test; the game thread is the only one that reads the environment here.
            unsafe { std::env::set_var("SC4E2E_REBUILD_TEMPLATES", "1") };
        }
        let loaded = g.load_template(av_e2e::Template::Basic);
        // SAFETY: as above.
        unsafe { std::env::remove_var("SC4E2E_REBUILD_TEMPLATES") };
        loaded?;
        let trace = install_step_trace();
        let text = play_months(g, TEMPLATE_MONTHS)?;
        write_steps(g, v, trace);
        Ok(text)
    }
);
