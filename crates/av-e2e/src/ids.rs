//! Window ids, menu routes and catalog item ids of the city UI, the Rust twin of `scenarios/lua/ui_routes.lua` (`UIR`) and `scenarios/lua/catalog.lua`.
//! Every id is a window of the game's own UI resources (the .dat UI scripts), learned from the window tree after each click; a route is a list of click targets from the main panel down (`a/b` names a window by its ancestors too, as `av_test::ui::parse_target`).
//! The main panel holds the mode tabs; the Mayor tab shows the build bar.
//! A build bar button opens a secondary menu; its buttons open the tertiary menu, a catalog view whose items are drawn rows (picked by item id, `Game::pick`).

use av_test::NETWORK_NAMES;

/// The mode tabs of the main panel (UIR.TAB).
pub mod tab {
    pub const GOD: &str = "0x2988bc85";
    pub const MAYOR: &str = "0xc988bc79";
    pub const MYSIM: &str = "0x4988bc6a";
    pub const VIEWS: &str = "0x8988bc94";
}

/// The speed buttons of the main panel (scenarios/ui/speed_buttons.lua); the button for the current speed is the one toggled on.
pub mod speed {
    pub const SLOW: u32 = 0x6a4f_bb31;
    pub const MEDIUM: u32 = 0x4a4f_bb60;
    pub const FAST: u32 = 0x8998_bbdf;
}

/// Windows of the establish-city dialog (crates/av-ui/src/establish_city_win_proc.rs), shown from the Mayor tab of an unestablished city.
pub mod establish {
    pub const DIALOG: u32 = 0x6a41_4973;
    pub const CITY_NAME: u32 = -1438561857i32 as u32;
    pub const MAYOR_NAME: u32 = -1438561838i32 as u32;
    pub const OK: u32 = 708920510;
    pub const CANCEL: u32 = 1119339347;
}

/// Tool classes `Game::current_tool` answers (av_test::lua::current_tool).
pub mod tool {
    pub const NETWORK: &str = "cSC4ViewInputControlNetworkTool";
    pub const ZONE: &str = "cSC4ViewInputControlZone";
    pub const PLACE_LOT: &str = "cSC4ViewInputControlPlaceLot";
    pub const FLORA: &str = "cSC4ViewInputControlFlora";
    pub const TERRAIN: &str = "cSC4ViewInputControlTerrainScrubber";
    pub const SCROLL: &str = "cSC4ViewInputControlCityScroll";
}

const MAYOR: &str = "0xc988bc79";
const TRANSPORT: &str = "0x69e40a1f/0xa994824d";
const ZONES: &str = "0x69e40a1f/0x0991ee13";
const UTIL: &str = "0x69e40a1f/0xe991ee2f";
const CIVIC: &str = "0x69e40a1f/0x0991ee39";
const LAND: &str = "0x69e40a1f/0x8991ee08";

/// A build menu: the clicks (from the Mayor tab) that show its catalog, or for a tool button
/// that make the tool current (UIR.MENU).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Menu {
    Roads,
    Highways,
    Rail,
    Transit,
    Air,
    Sea,
    ZoneR,
    ZoneC,
    ZoneI,
    Power,
    Water,
    Garbage,
    Police,
    Fire,
    Health,
    Education,
    Parks,
    Landmarks,
    Rewards,
    Trees,
    /// Tool buttons (no catalog): the mayor's terrain brushes.
    Raise,
    Lower,
    Level,
    Bulldoze,
}

impl Menu {
    /// The click targets, in order, from the Mayor tab down.
    pub fn route(self) -> Vec<String> {
        let p = |a: &str, b: &str| vec![MAYOR.to_string(), a.to_string(), b.to_string()];
        let t = |b: &str| p(TRANSPORT, &format!("0xc99237a0/{b}"));
        let z = |b: &str| p(ZONES, &format!("0x69923479/{b}"));
        let u = |b: &str| p(UTIL, &format!("0xe992f711/{b}"));
        let c = |b: &str| p(CIVIC, &format!("0x699306ed/{b}"));
        let l = |b: &str| p(LAND, &format!("0x49923239/{b}"));
        match self {
            Menu::Roads => t("0x6999bf56"),
            Menu::Highways => t("0x00000031"),
            Menu::Rail => t("0x00000029"),
            Menu::Transit => t("0x299237bf"),
            Menu::Air => t("0xe99234b3"),
            Menu::Sea => t("0xa99234a6"),
            Menu::ZoneR => z("0x29920899"),
            Menu::ZoneC => z("0xa998af42"),
            Menu::ZoneI => z("0xc998af00"),
            Menu::Power => u("0x00000035"),
            Menu::Water => u("0x00000039"),
            Menu::Garbage => u("0x00000040"),
            Menu::Police => c("0x00000037"),
            Menu::Fire => c("0x00000038"),
            Menu::Health => c("0x89dd5405"),
            Menu::Education => c("0x00000042"),
            Menu::Parks => c("0x00000003"),
            Menu::Landmarks => c("0x09930709"),
            Menu::Rewards => c("0x00000034"),
            Menu::Trees => l("0x4a22ea06"),
            Menu::Raise => l("0xea32ddbb"),
            Menu::Lower => l("0x4a32ddc7"),
            Menu::Level => l("0xea32dde5"),
            Menu::Bulldoze => vec![MAYOR.to_string(), "0x69e40a1f/0xe999c820".to_string()],
        }
    }

    /// True for the buttons that make a tool current without showing a catalog.
    pub fn is_tool_button(self) -> bool {
        matches!(self, Menu::Raise | Menu::Lower | Menu::Level | Menu::Bulldoze)
    }
}

/// A network the player draws, with its menu and catalog item (UIR.NET).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Net {
    Road,
    OneWayRoad,
    Avenue,
    Street,
    GroundHighway,
    Highway,
    Rail,
    Monorail,
    LightRail,
    Subway,
    PowerLine,
    Pipe,
}

impl Net {
    /// Cells across: the avenue and both highways are two cells wide (a drag along row z lays
    /// rows z-1 and z, measured in tests/roads.rs; the network exemplars' two-tile cross
    /// sections), every other network one.
    pub fn width(self) -> i32 {
        match self {
            Net::Avenue | Net::GroundHighway | Net::Highway => 2,
            _ => 1,
        }
    }

    pub fn menu(self) -> Menu {
        match self {
            Net::Road | Net::OneWayRoad | Net::Avenue | Net::Street => Menu::Roads,
            Net::GroundHighway | Net::Highway => Menu::Highways,
            Net::Rail | Net::Monorail => Menu::Rail,
            Net::LightRail | Net::Subway => Menu::Transit,
            Net::PowerLine => Menu::Power,
            Net::Pipe => Menu::Water,
        }
    }

    /// The catalog item id.
    pub fn item(self) -> u32 {
        match self {
            Net::Road => 0x8c32_9937,
            Net::OneWayRoad => 0x0be0_99c1,
            Net::Avenue => 0x2b73_0c5b,
            Net::Street => 0xea6e_379d,
            Net::GroundHighway => 0x0be0_998f,
            Net::Highway => 0x0000_0031,
            Net::Rail => 0x0000_0029,
            Net::Monorail => 0x4be0_99de,
            Net::LightRail => 0x2b79_e398,
            Net::Subway => 0x2992_37bf,
            Net::PowerLine => 0x0000_0032,
            Net::Pipe => 0x2992_f72c,
        }
    }

    /// The name PlaceNetwork and the dump use (`av_test::NETWORK_NAMES`).
    pub fn name(self) -> &'static str {
        match self {
            Net::Road => "Road",
            Net::OneWayRoad => "OneWayRoad",
            Net::Avenue => "Avenue",
            Net::Street => "Street",
            Net::GroundHighway => "GroundHighway",
            Net::Highway => "Highway",
            Net::Rail => "Rail",
            Net::Monorail => "Monorail",
            Net::LightRail => "LightRail",
            Net::Subway => "Subway",
            Net::PowerLine => "PowerLine",
            Net::Pipe => "Pipe",
        }
    }

    /// The eNetworkType value (the bit position in the dump's `net=` mask).
    pub fn type_index(self) -> usize {
        NETWORK_NAMES.iter().position(|n| *n == self.name()).expect("NETWORK_NAMES lists every Net")
    }
}

/// Zone catalog items: the item id is the PlaceZone type (0 dezones) (UIR.ZONE).
pub mod zone {
    use super::Menu;
    pub const DEZONE: (Menu, u32) = (Menu::ZoneR, 0);
    pub const RES_LOW: (Menu, u32) = (Menu::ZoneR, 1);
    pub const RES_MEDIUM: (Menu, u32) = (Menu::ZoneR, 2);
    pub const RES_HIGH: (Menu, u32) = (Menu::ZoneR, 3);
    pub const COM_LOW: (Menu, u32) = (Menu::ZoneC, 4);
    pub const COM_MEDIUM: (Menu, u32) = (Menu::ZoneC, 5);
    pub const COM_HIGH: (Menu, u32) = (Menu::ZoneC, 6);
    pub const IND_LOW: (Menu, u32) = (Menu::ZoneI, 7);
    pub const IND_MEDIUM: (Menu, u32) = (Menu::ZoneI, 8);
    pub const IND_HIGH: (Menu, u32) = (Menu::ZoneI, 9);
}

/// A few plopped lots (scenarios/lua/catalog.lua: lot configuration ids).
pub mod lot {
    use super::Menu;
    pub const POLICE_KIOSK: (Menu, u32) = (Menu::Police, 0x6bb9_42d7);
    pub const WIND_POWER: (Menu, u32) = (Menu::Power, 0x8a32_e4cb);
    pub const COAL_POWER: (Menu, u32) = (Menu::Power, 0x0200_0002);
    pub const WATER_TOWER: (Menu, u32) = (Menu::Water, 0x0300_0001);
    pub const PLAYGROUND: (Menu, u32) = (Menu::Parks, 0x6a63_6333);
}

/// The budget window (crates/av-ui/src/budget_ui_win_proc.rs): the expand button of the small sheet and the sheet's page buttons.
pub mod budget {
    /// The info panel's budget button (65, ShowMayorSubPanel), shown by the Mayor tab.
    pub const BUTTON: &str = "0xe9889775/0x00000041";
    pub const EXPAND: &str = "0xaa3ac000/0xaa3ac50e";
    pub const TAXES: &str = "0xaa3ac001/0xaa3ac500";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_net_has_a_type_index() {
        for n in [
            Net::Road,
            Net::OneWayRoad,
            Net::Avenue,
            Net::Street,
            Net::GroundHighway,
            Net::Highway,
            Net::Rail,
            Net::Monorail,
            Net::LightRail,
            Net::Subway,
            Net::PowerLine,
            Net::Pipe,
        ] {
            assert!(n.type_index() < NETWORK_NAMES.len());
        }
    }

    #[test]
    fn routes_start_at_the_mayor_tab() {
        assert_eq!(Menu::Roads.route()[0], tab::MAYOR);
        assert_eq!(Menu::Roads.route().len(), 3);
    }
}
