//! The simulation speed accelerator keys resume a paused city and the pause command stops it again.
//!
//! The accelerator table (crates/av-win/tests/fixtures/key_accelerator_res.expected, recorded from
//! the original) maps vkey 0x31/0x32/0x33 with modifier 2 (ctrl) to SimSpeedSlow 0x6a935cb0 /
//! SimSpeedMedium 0x6a935cb2 / SimSpeedFast 0x6a935cb5, and vkey 0x03 and 0xc0 (ctrl+`) to
//! SimSpeedPause 0x6a935cad. Plain 1..5 are the zoom keys, not speeds.

use av_e2e::{e2e_test, original};

e2e_test!(
    /// While paused, the date stands still; ctrl+3 (SimSpeedFast) resumes it and the date advances, and the pause command stops it again.
    /// The speed commands map to SetSimSpeed and resume a paused simulation, while SimSpeedPause toggles the pause.
    fn speed_key_resumes_and_pause_stops_the_clock(g) {
        let cmd = original!("cSC4View3DWin::ProcessCommand", "SimSpeedFast sets speed 2 and resumes a paused simulation; SimSpeedPause toggles the pause");
        g.enter_new_city()?;
        g.pause();
        g.frames(5);
        g.ensure(g.paused(), "the city is paused")?;
        let d0 = g.date()?;
        g.frames(200);
        g.ensure(g.date()? == d0, format!("{cmd}: the date moved while paused"))?;

        g.key("ctrl+3")?;
        g.ensure(!g.paused(), format!("{cmd}: ctrl+3 left the city paused"))?;
        g.wait_until("the date to advance after the speed key", 3000, |g| g.date().is_ok_and(|d| d.day_number > d0.day_number))?;

        // TODO(e2e-ui): the pause keys are vkey 0x03 and ctrl+` (0xc0); sc4test's key_scancode has
        // no name for either, so the command the key maps to is run through the kernel.
        g.k.exec("SimSpeedPause");
        g.frames(5);
        g.ensure(g.paused(), format!("{cmd}: SimSpeedPause did not pause the city"))?;
        let d1 = g.date()?;
        g.frames(200);
        g.ensure(g.date()? == d1, format!("{cmd}: the date moved after the pause command"))?;
        g.check_state()
    }
);
