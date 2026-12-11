//! The typed API a script sees: its TypeScript declarations (`api.d.ts`, served to agents as the resource
//! `av_qa://api.d.ts` and printed by `av_qa api`) and the JavaScript prelude that defines the objects.

use av_e2e::ids::{budget, establish, lot, speed, tab, tool, zone};
use serde_json::{Value, json};

use crate::host::{MENUS, NETS, SESSION_OPS};
use crate::live::LIVE_OPS;

/// The declarations of every global a script has.
pub const API_DTS: &str = include_str!("api.d.ts");

const PRELUDE: &str = include_str!("prelude.js");

/// A menu item id pair as the script passes it to `pick`: `[menu, item]`.
fn item((menu, id): (av_e2e::Menu, u32)) -> Value {
    json!([format!("{menu:?}"), id])
}

/// The ids of crates/av-e2e/src/ids.rs, by module, plus the names of the menus, networks and zones.
pub fn ids() -> Value {
    json!({
        "tab": { "GOD": tab::GOD, "MAYOR": tab::MAYOR, "MYSIM": tab::MYSIM, "VIEWS": tab::VIEWS },
        "speed": { "SLOW": speed::SLOW, "MEDIUM": speed::MEDIUM, "FAST": speed::FAST },
        "establish": {
            "DIALOG": establish::DIALOG, "CITY_NAME": establish::CITY_NAME, "MAYOR_NAME": establish::MAYOR_NAME,
            "OK": establish::OK, "CANCEL": establish::CANCEL,
        },
        "tool": {
            "NETWORK": tool::NETWORK, "ZONE": tool::ZONE, "PLACE_LOT": tool::PLACE_LOT, "FLORA": tool::FLORA,
            "TERRAIN": tool::TERRAIN, "SCROLL": tool::SCROLL,
        },
        "zone": {
            "DEZONE": item(zone::DEZONE), "RES_LOW": item(zone::RES_LOW), "RES_MEDIUM": item(zone::RES_MEDIUM),
            "RES_HIGH": item(zone::RES_HIGH), "COM_LOW": item(zone::COM_LOW), "COM_MEDIUM": item(zone::COM_MEDIUM),
            "COM_HIGH": item(zone::COM_HIGH), "IND_LOW": item(zone::IND_LOW), "IND_MEDIUM": item(zone::IND_MEDIUM),
            "IND_HIGH": item(zone::IND_HIGH),
        },
        "lot": {
            "POLICE_KIOSK": item(lot::POLICE_KIOSK), "WIND_POWER": item(lot::WIND_POWER),
            "COAL_POWER": item(lot::COAL_POWER), "WATER_TOWER": item(lot::WATER_TOWER),
            "PLAYGROUND": item(lot::PLAYGROUND),
        },
        "budget": { "BUTTON": budget::BUTTON, "EXPAND": budget::EXPAND, "TAXES": budget::TAXES },
        "menus": MENUS.iter().map(|m| format!("{m:?}")).collect::<Vec<_>>(),
        "nets": NETS.iter().map(|n| n.name()).collect::<Vec<_>>(),
        "zones": (0..=15).map(|v| format!("{:?}", av_e2e::state::Zone::from_raw(v))).collect::<Vec<_>>(),
    })
}

/// The prelude with the operation lists, the ids and the default session filled in.
pub fn prelude(default_session: &str) -> String {
    PRELUDE
        .replace("__SESSION_OPS__", &json!(SESSION_OPS).to_string())
        .replace("__LIVE_OPS__", &json!(LIVE_OPS).to_string())
        .replace("__IDS__", &ids().to_string())
        .replace("__DEFAULT_SESSION__", &json!(default_session).to_string())
}

/// A short summary of the API for the tool's description (the full declarations are the resource).
pub fn summary() -> String {
    let mut session_ops: Vec<&str> = SESSION_OPS.to_vec();
    session_ops.sort_unstable();
    format!(
        "Runs a short TypeScript script against Avenue (the Rust SimCity 4 port) and returns its answer: what it \
         returns (or its last expression) as JSON, after its console.log lines. Sandbox: no fs, network, timers, \
         require or import. Globals: `game` (the session named by the `session` argument, default \"default\": a \
         headless game kept alive between calls), `qa` (session(name, opts), sessions(), close(name), live(name, \
         opts) for a hidden windowed game, record(name, game) to write crates/av-e2e/tests/qa_<name>.rs), \
         `ids` (window and catalog ids), `console`. Session \
         methods: {}. Live methods: {}. Read the resource av-qa://api.d.ts for the types. Example: \
         `game.template(\"basic\"); game.runMonths(2); ({{ pop: game.population(), date: game.date() }})`.",
        session_ops.join(", "),
        LIVE_OPS.join(", ")
    )
}
