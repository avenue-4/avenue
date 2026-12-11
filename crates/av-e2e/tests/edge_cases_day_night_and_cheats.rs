//! Bug hunt: the day/night modes on a populated city and the cheat codes.
//!
//! 1. Day/Night: on the grown Basic city, F5 (Day Only), F6 (Night Only) and F7 (Night & Day), the
//!    KEYCFG bindings of EnableDayOnly / EnableNightOnly / EnableDayAndNight, each set the 24-hour
//!    clock's visual time mode (1, 2, 0). Under each mode the city renders frames, runs days with
//!    drawing on, zooms in and out, and takes a shot: the night-lighting paths (B0434). A burst of
//!    mode commands in consecutive frames ends on the last one. Back on the starting mode the
//!    invariants hold.
//! 2. Cheat box: Control X (KEYCFG binding of OpenCheatCodeDialog 0x2a9496c9) opens the cheat code
//!    box, and `weaknesspays` typed into it adds 1000 to the funds.
//! 3. Cheat stress: real cheats through the box's own Enter path (the cheat code manager, then the
//!    command server when no cheat matched): `weaknesspays` (+1000 exactly), `whererufrom
//!    NewAvenue` and `hellomynameis MayorTest` (city and mayor names), `SimDate 01 01 2005` (the
//!    date when the debug-only cheat is registered, unchanged otherwise), `stopwatch` bare (no
//!    change), `stopwatch pause` and `stopwatch resume` (the 24-hour clock pauses, then runs), `you don't deserve it` (reward items enabled), `tastyzots`,
//!    `zoneria`, `fightthepower`, `howdryiam`; then malformed input: empty, `not_a_real_cheat 123`
//!    and a 300-character string. No input may panic; the state stays clean and saves the same.
//!
//! Each test boots its own game in a child process and skips without game data.

mod common;

use av_e2e::input::Script;
use av_e2e::{Game, Menu, e2e_test, original};
use av_iface::prelude::ctx;
use common::menu_items;

/// Cheat ids the simulators register (`DoesCheatCodeMatch` answers them).
mod cheat {
    /// The `WeaknessPays` cheat adds 1000 to the budget funds.
    pub const ADD_1000: u32 = 1_253_603_174;
    /// The `WhereRUFrom` cheat sets the city name to its first argument.
    pub const CITY_NAME: u32 = 0xea73_fcc2;
    /// The `HelloMyNameIs` cheat sets the mayor name to its first argument.
    pub const MAYOR_NAME: u32 = 0xea73_fcd8;
    /// The "You don't deserve it" cheat grants every reward.
    pub const ALL_REWARDS: u32 = 1_250_043_198;
    /// The `SimDate` cheat is only registered when debug functionality is enabled.
    pub const SIM_DATE: u32 = -1971798273i32 as u32;
}

/// The 24-hour clock's visual time mode: 0 day and night, 1 day only, 2 night only. None outside a city.
fn visual_mode() -> Option<u32> {
    ctx().try_clock_24_hour().map(|c| c.get_visual_time_mode().0)
}

/// Whether the 24-hour clock is paused (the Stopwatch cheat toggles it).
fn clock_paused() -> Option<bool> {
    ctx().try_clock_24_hour().map(|c| c.is_paused())
}

/// The lighting manager's time of day (for the trail only).
fn time_of_day() -> Option<f32> {
    ctx().try_lighting_manager().map(|l| l.get_time_of_day())
}

/// Runs `cmd` and checks its status.
fn exec(g: &Game, cmd: &str) -> Result<(), String> {
    let r = g.k.exec(cmd);
    g.ensure(r.status == 0, format!("{cmd}: status {}", r.status))?;
    g.frames(3);
    Ok(())
}

/// Sets the visual mode with `key`; when the key does not, the failure is recorded and the
/// command `cmd` sets it so the scenario goes on. Then the mode must be `want`.
fn day_night(g: &Game, key: &str, cmd: &str, want: u32, key_failures: &mut Vec<String>) -> Result<(), String> {
    let set = original!(
        "cSC4View3DWin::DoDayNightMenu",
        "EnableDayAndNight, EnableDayOnly and EnableNightOnly set the 24-hour clock's visual mode 0, 1 and 2"
    );
    g.key(key)?;
    g.frames(4);
    let got = visual_mode();
    if got != Some(want) {
        key_failures.push(format!("{key}: mode {got:?}, want {want}"));
        exec(g, cmd)?;
    }
    let got = visual_mode();
    g.ensure(got == Some(want), format!("{set}: after {key} / {cmd} the visual mode is {got:?}, not {want}"))?;
    g.note(format!("{cmd}: mode {want}, time of day {:?}", time_of_day()));
    Ok(())
}

/// Frames, a few drawn sim days, zooms in and out, and a shot under the current mode.
fn render_round(g: &Game, shot: &str) -> Result<(), String> {
    g.frames(20);
    g.set_draw_while_running(true);
    g.run_days(3)?;
    g.set_draw_while_running(false);
    for zoom in ["Zoom5", "Zoom1", "ZoomOut", "Zoom3"] {
        exec(g, zoom)?;
        g.frames(6);
    }
    g.shot(shot)?;
    g.check_state()
}

/// The cheat code box's Enter on `text`: empty text closes the box, otherwise the cheat code
/// manager matches it (and sends the cheat to its targets), and when no cheat matched the command
/// server runs it. Returns the matched id (0 for none). The box itself does not open in the
/// port (see `ctrl_x_opens_the_cheat_code_box`), so this is its body without the window.
fn enter_cheat(g: &Game, text: &str) -> Result<u32, String> {
    let enter = original!(
        "cSC4CheatCodeEntryDialog::DoMessage",
        "Enter in the cheat box: empty text closes it; else DoDefaultCheatCodeProcessing, and with no cheat id ExecuteCommand"
    );
    let shown: String = text.chars().take(40).collect();
    if text.is_empty() {
        g.note(format!("{enter}: empty text, the box closes"));
        return Ok(0);
    }
    let mut id = 0u32;
    ctx().ccm().do_default_cheat_code_processing(text, &mut id);
    let status =
        if id == 0 { Some(ctx().command_server().execute_command(text, text.len() as u32, None)) } else { None };
    g.frames(4);
    g.note(format!("cheat {shown:?} ({} chars): id 0x{id:08x}, command server {status:?}", text.len()));
    g.check_state()?;
    Ok(id)
}

e2e_test!(
    /// F5, F6 and F7 set the visual time mode to day only, night only and day and night; the city
    /// renders, runs and zooms under each; a burst of mode commands ends on the last one; back on
    /// the starting mode the invariants hold.
    fn day_night_modes_render_a_populated_city(g) {
        let mode = original!(
            "cSC424HourClock::SetVisualTimeMode",
            "the visual time mode is the last one set; GetVisualTimeMode answers it"
        );
        g.basic_city()?;
        let pop = g.city().population()?;
        g.ensure(pop > 0, format!("the Basic city has population {pop}"))?;
        let Some(start) = visual_mode() else {
            return g.err("no 24-hour clock in the city");
        };
        g.note(format!("starting visual mode {start}, population {pop}"));
        let mut key_failures = Vec::new();
        day_night(g, "f5", "EnableDayOnly", 1, &mut key_failures)?;
        render_round(g, "day_only.png")?;
        day_night(g, "f6", "EnableNightOnly", 2, &mut key_failures)?;
        render_round(g, "night_only.png")?;
        day_night(g, "f7", "EnableDayAndNight", 0, &mut key_failures)?;
        render_round(g, "day_and_night.png")?;
        // A burst: one command per frame, night last.
        for cmd in ["EnableDayOnly", "EnableNightOnly", "EnableDayAndNight", "EnableDayOnly", "EnableNightOnly"] {
            let r = g.k.exec(cmd);
            g.ensure(r.status == 0, format!("{cmd}: status {}", r.status))?;
            g.frames(1);
        }
        g.frames(10);
        g.ensure(visual_mode() == Some(2), format!("{mode}: after the burst the mode is {:?}, not 2", visual_mode()))?;
        g.shot("night_after_burst.png")?;
        // Back to the starting mode before the save comparison.
        let back = match start {
            1 => "EnableDayOnly",
            2 => "EnableNightOnly",
            _ => "EnableDayAndNight",
        };
        exec(g, back)?;
        g.ensure(visual_mode() == Some(start), format!("{mode}: {back} left the mode at {:?}", visual_mode()))?;
        g.check_invariants()?;
        g.ensure(key_failures.is_empty(), format!("the KEYCFG keys (0x6a9362ef) did not set the mode: {key_failures:?}"))?;
        g.finish()
    }
);

e2e_test!(
    /// Control X opens the cheat code box; `weaknesspays` typed into it and Enter add 1000 to the
    /// funds. Fails while cWinApp::ProcessCommand's cheat dialog branch is not ported.
    fn ctrl_x_opens_the_cheat_code_box(g) {
        let open = original!(
            "cWinSC4App::ProcessCommand",
            "OpenCheatCodeDialog (0x2a9496c9, Control X) shows the modal cSC4CheatCodeEntryDialog"
        );
        let add = original!(
            "cSC4BudgetSimulator::DoMessage",
            "the WeaknessPays cheat adds 1000 to the funds"
        );
        g.basic_city()?;
        g.pause();
        let f0 = g.funds()?;
        // The box is modal: the typing and the Enter go in the same schedule as the key.
        g.schedule(
            Script::new().key("ctrl+x").wait(8).text("weaknesspays").wait(2).key("enter").wait(6).close_any_modal().ops(),
        )?;
        g.settle(10)?;
        // Without the box the letters reached the city view: drop any tool they picked.
        g.cancel()?;
        g.frames(3);
        g.check_state()?;
        let f1 = g.funds()?;
        g.ensure(
            f1 == f0 + 1000,
            format!("{open} / {add}: funds {f0} -> {f1} after Control X, weaknesspays, Enter (want +1000)"),
        )?;
        g.finish()
    }
);

e2e_test!(
    /// Real cheats and malformed input through the cheat box's Enter path on a paused city:
    /// exact effects where the original has one, no panic for any input, clean state and an
    /// identical second save.
    fn cheat_codes_stress(g) {
        let matcher = original!(
            "cGZCheatCodeManager::DoesCheatCodeMatch",
            "the lower-cased text matches a cheat when it starts with the cheat's code"
        );
        let city = original!(
            "cSC4City::DoMessage",
            "WhereRUFrom sets the city name and HelloMyNameIs the mayor name to the first argument"
        );
        let date = original!(
            "cSC4Simulator::DoCheatCode",
            "SimDate m d [y] sets the simulator date"
        );
        let stopwatch = original!(
            "cSC424HourClock::DoMessage",
            "the Stopwatch cheat pauses (`stopwatch pause`) and resumes (`stopwatch resume`) the 24-hour clock"
        );
        let rewards = original!(
            "cSC4View3DWin::ProcessCheatCode",
            "You don't deserve it turns on every reward; TastyZots and Zoneria toggle the realistic filter"
        );
        let budget = original!(
            "cSC4BudgetSimulator::DoMessage",
            "the WeaknessPays cheat adds 1000 to the funds"
        );
        g.basic_city()?;
        g.pause();
        g.frames(3);

        // weaknesspays: +1000 exactly on a paused city.
        let f0 = g.funds()?;
        let id = enter_cheat(g, "weaknesspays")?;
        g.ensure(id == cheat::ADD_1000, format!("{matcher}: weaknesspays matched 0x{id:08x}"))?;
        let f1 = g.funds()?;
        g.ensure(f1 == f0 + 1000, format!("{budget}: funds {f0} -> {f1} after weaknesspays (want +1000)"))?;

        // whererufrom / hellomynameis.
        let name0 = g.city().name()?;
        let mayor0 = g.city().mayor_name()?;
        let id = enter_cheat(g, "whererufrom NewAvenue")?;
        g.ensure(id == cheat::CITY_NAME, format!("{matcher}: whererufrom matched 0x{id:08x}"))?;
        let name1 = g.city().name()?;
        g.ensure(name1 == "NewAvenue", format!("{city}: the city name is {name1:?} (was {name0:?})"))?;
        let id = enter_cheat(g, "hellomynameis MayorTest")?;
        g.ensure(id == cheat::MAYOR_NAME, format!("{matcher}: hellomynameis matched 0x{id:08x}"))?;
        let mayor1 = g.city().mayor_name()?;
        g.ensure(mayor1 == "MayorTest", format!("{city}: the mayor name is {mayor1:?} (was {mayor0:?})"))?;

        // SimDate: registered only with debug functionality; otherwise the text goes to the
        // command server and the date stays.
        let d0 = g.date()?;
        let id = enter_cheat(g, "SimDate 01 01 2005")?;
        let d1 = g.date()?;
        if id == cheat::SIM_DATE {
            // Deterministic mode: the date lands on the typed day or one after it (B0423).
            g.ensure(
                d1.year == 2005 && d1.month == 1 && (1..=2).contains(&d1.day),
                format!("{date}: SimDate 01 01 2005 gave {d1:?} (was {d0:?})"),
            )?;
        } else {
            g.ensure(
                d1.day_number == d0.day_number,
                format!("SimDate unregistered (id 0x{id:08x}) but the date moved {d0:?} -> {d1:?}"),
            )?;
        }

        // The stopwatch takes a word rather than toggling: it needs at least two arguments, and compares the lowered second word with "pause" (pauses), "resume" (unpauses) and "magnify" (sets the time magnification from the value that follows). A bare `stopwatch` changes nothing.
        let p0 = clock_paused();
        let id0 = enter_cheat(g, "stopwatch")?;
        let p_bare = clock_paused();
        let id = enter_cheat(g, "stopwatch pause")?;
        let p1 = clock_paused();
        let id2 = enter_cheat(g, "stopwatch RESUME")?;
        let p2 = clock_paused();
        g.note(format!(
            "stopwatch ids 0x{id0:08x}/0x{id:08x}/0x{id2:08x}: clock paused {p0:?} -> bare {p_bare:?} -> pause {p1:?} -> resume {p2:?}"
        ));
        if id != 0 {
            g.ensure(p_bare == p0, format!("{stopwatch}: a bare stopwatch moved paused {p0:?} -> {p_bare:?}"))?;
            g.ensure(p1 == Some(true), format!("{stopwatch}: `stopwatch pause` left paused={p1:?}"))?;
            g.ensure(p2 == Some(false), format!("{stopwatch}: `stopwatch resume` left paused={p2:?}"))?;
        }

        // you don't deserve it: reward items enabled.
        let enabled0 = menu_items(g, Menu::Rewards)?.iter().filter(|c| c.enabled).count();
        g.cancel()?;
        let id = enter_cheat(g, "you don't deserve it")?;
        g.ensure(id == cheat::ALL_REWARDS, format!("{matcher}: you don't deserve it matched 0x{id:08x}"))?;
        let after = menu_items(g, Menu::Rewards)?;
        let enabled1 = after.iter().filter(|c| c.enabled).count();
        g.cancel()?;
        g.note(format!("reward rows enabled {enabled0} -> {enabled1} of {}", after.len()));
        g.ensure(enabled1 > 0 && enabled1 >= enabled0, format!("{rewards}: enabled reward rows {enabled0} -> {enabled1}"))?;

        // The toggles and the building cheats: no panic, the city keeps running.
        for text in ["tastyzots", "zoneria", "tastyzots", "zoneria", "fightthepower", "howdryiam"] {
            enter_cheat(g, text)?;
        }
        g.shot("after_toggles.png")?;
        g.run_days(5)?;

        // Malformed input: no panic, no cheat for the garbage.
        let long: String = "xq".repeat(150);
        for text in ["", "not_a_real_cheat 123", long.as_str(), "   ", "weaknesspays extra args 1 2 3"] {
            enter_cheat(g, text)?;
        }
        // The manager itself also gets the empty string the box never passes it.
        let mut id = 0u32;
        ctx().ccm().do_default_cheat_code_processing("", &mut id);
        g.ensure(id == 0, format!("{matcher}: the empty string matched 0x{id:08x}"))?;
        let mut id = 0u32;
        ctx().ccm().do_default_cheat_code_processing(&long, &mut id);
        g.ensure(id == 0, format!("{matcher}: 300 characters of garbage matched 0x{id:08x}"))?;

        g.run_days(5)?;
        g.ensure(g.city().name()? == "NewAvenue", "the city name did not survive five days")?;
        // Not check_invariants: the renamed city saves under another file name.
        g.check_state()?;
        g.check_second_save_identical()?;
        g.finish()
    }
);
