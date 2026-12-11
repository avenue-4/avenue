//! The UI crawler on London/Kensington: a depth-limited search over the visible enabled buttons
//! (see `av_e2e::crawl`), then a coverage report in `target/av-e2e/crawl/`. Fails on a panic or a
//! modal window nothing ends (the child dies; `actions.log` names the last click), on a click
//! that breaks an invariant, and when the crawl reaches next to nothing.

use av_e2e::crawl::{Options, crawl};
use av_e2e::{e2e_test, ids};

e2e_test!(
    #[cfg_attr(debug_assertions, ignore = "release only: the depth-3 crawl takes ~3 min in release and passes the 900 s slow-timeout in debug; in debug the 40-click crawl leaves 5 states it cannot undo (>10%). Run with tools/sc4 test -p av-e2e --release")]
    fn crawl_the_city_view(g) {
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        let mut opts = Options::from_env(("London", "City - Kensington.sc4", "Kensington"));
        // A placement tool is three clicks from the city view (a tab, a column button that opens
        // a flyout, the flyout's item), so the default search is three deep, the mayor tab first.
        // The deep search takes ~3 minutes in release and passes the 900 s slow-timeout in a
        // debug build (each action is ~10x slower), so a debug build crawls two deep with a
        // smaller cap and checks the tools only in the release run (`tools/sc4 test -p av-e2e
        // --release`, the crate's documented fast path).
        let release = !cfg!(debug_assertions);
        if std::env::var_os("SC4E2E_CRAWL_DEPTH").is_none() {
            opts.depth = if release { 3 } else { 2 };
        }
        if std::env::var_os("SC4E2E_CRAWL_CAP").is_none() {
            opts.cap = if release { 200 } else { 40 };
        }
        opts.first = vec![u32::from_str_radix(ids::tab::MAYOR.trim_start_matches("0x"), 16).map_err(|e| e.to_string())?];
        let out = opts.out.clone();
        let depth = opts.depth;
        let report = crawl(g, opts)?;
        eprintln!("{}\nreport: {}", report.text().lines().take(6).collect::<Vec<_>>().join("\n"), out.join("report.md").display());
        // Pitfall 9: the crawl must reach what a player reaches from the city view, not just "something".
        // It has to cover the four tabs of the control panel (`av_e2e::ids::tab`), the placement tools a mayor's menus start (network, zone, and lot tools), and no click may crash or leave the view in a state the crawl cannot return from.
        g.ensure(report.actions >= 10, format!("the crawl made {} actions (depth {depth}): the city view's buttons were not found", report.actions))?;
        g.ensure(report.windows.values().filter(|(k, _)| *k == "btn").count() >= 30, format!("the crawl saw {} buttons (a city view has more than 30)", report.windows.values().filter(|(k, _)| *k == "btn").count()))?;
        for tab in [ids::tab::GOD, ids::tab::MAYOR, ids::tab::MYSIM, ids::tab::VIEWS] {
            let id = u32::from_str_radix(tab.trim_start_matches("0x"), 16).map_err(|e| e.to_string())?;
            g.ensure(report.windows.contains_key(&id), format!("the crawl never saw the tab {tab}"))?;
        }
        if depth >= 3 {
            for tool in [ids::tool::NETWORK, ids::tool::ZONE, ids::tool::PLACE_LOT] {
                g.ensure(report.tools.iter().any(|t| t == tool), format!("the crawl never reached the tool {tool}; reached {:?}", report.tools))?;
            }
        }
        g.ensure(report.crashed.is_empty(), format!("clicks that crashed: {:?}", report.crashed))?;
        g.ensure(report.unrestored * 10 <= report.actions, format!("{} of {} clicks left a state the crawl could not undo", report.unrestored, report.actions))?;
        g.check_state()
    }
);
