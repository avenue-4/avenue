//! Recorded by `qa.record` (crates/av-qa, docs/QA.md) from a QA session of 6 steps.
//! Edit it like any e2e test; keep the Behaviour and Why lines true.

use av_e2e::qa;
use av_e2e::state::Zone;
use av_e2e::{Template, e2e_test};

e2e_test!(
    /// Behaviour: a low-density residential zone placed on a founded flat tile is still that zone after five
    /// simulated days.
    /// Why: the av_qa recorder's smoke test (docs/QA.md): a recorded session replays through the same Game calls
    /// and reads the same values.
    fn record_smoke(g) {
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(250000)?;
        g.setup().place_zone(Zone::ResLow, 20, 20, 23, 23)?;
        g.run_days(5)?;
        // The session read ResLow.
        qa::expect_read(g, "zone", Some("21,21"), "==", "ResLow")?;
        // The session read true.
        qa::expect_read(g, "established", None, "==", "true")?;
        Ok(())
    }
);
