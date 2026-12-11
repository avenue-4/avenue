//! The build menus (`buildMenu`) from the game's catalog, and `tool.select` for their items.
//!
//! Each menu of the HUD is one classic tool menu and each of its groups one button of it; a group's items are what
//! that button shows in the classic game: a catalog of the game's exemplars, a building menu, the earned vehicles, or
//! the plain buttons of a menu script. The menus are read whole from the game when a city opens or gets established;
//! each simulated month the groups that follow the city (rewards earned, limits reached, ordinances passed) are read
//! again, one a frame. Their pictures are encoded for the painter the first time they are read.
//!
//! An item is selected through the call the classic menu makes for it: catalog items through
//! [`View3DWin::invoke_catalog_item_command`], plain buttons through
//! [`View3DWin::handle_button_activated`], the very handler of the classic buttons.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};
use std::time::Instant;

use av_advisors::n_ui::{create_catalog_item_list, create_catalog_view};
use av_advisors::win_catalog_view::WinCatalogView;
use av_iface::prelude::ctx;
use av_iface::{CatalogItemInterface, PersistResourceKey, ViewInputControlInterface};
use av_win::Message;
use av_win::message::{msg, vk};
use av_win::win::{WinMessageFilter, WinRef};
use avenue_ui::state::{BuildCategory, BuildGroup, BuildItem, KeyHint, ToolState};
use avenue_ui::{UiCall, UiInput, UiKey, UiStateSnapshot};
use framework::cast::*;

use super::hud::HudWin;
use super::pictures;
use crate::view3_d_win::{self as v3d, BUILDING_MENU_ID, MenuStep, UI_GROUP, UTILITIES_ORDINANCE, View3DWin};

// ---- The menus -----------------------------------------------------------------------------------------------------

/// The buttons of the classic menus the HUD's groups stand for.
mod button {
    // The main panels: the keys that open the classic menus.
    pub const ZONES: u32 = 0x0991_ee13;
    pub const TRANSPORT: u32 = 0xa994_824d;
    pub const UTILITIES: u32 = 0xe991_ee2f;
    pub const CIVIC: u32 = 0x0991_ee39;
    pub const LANDSCAPE: u32 = 0x8991_ee08;
    pub const EMERGENCY: u32 = 0x6991_ee42;
    pub const TERRAFORM: u32 = 0x49e9_5d2b;
    pub const TERRAIN_EFFECTS: u32 = 0x8a32_dddb;
    pub const DISASTERS: u32 = 0x69b9_324a;
    pub const DAY_NIGHT: u32 = 0xa9ed_5617;
    // The zoning menu.
    pub const RESIDENTIAL: u32 = 0x2992_0899;
    pub const COMMERCIAL: u32 = 0xa998_af42;
    pub const INDUSTRIAL: u32 = 0xc998_af00;
    // The transportation menu.
    pub const ROADS: u32 = 0x6999_bf56;
    pub const HIGHWAYS: u32 = 0x31;
    pub const RAIL: u32 = 0x29;
    pub const MISC_TRANSPORT: u32 = 0x2992_37bf;
    pub const AIRPORTS: u32 = 0xe992_34b3;
    pub const SEAPORTS: u32 = 0xa992_34a6;
    // The utilities menu.
    pub const POWER: u32 = 0x35;
    pub const WATER: u32 = 0x39;
    pub const SANITATION: u32 = 0x40;
    // The civic menu.
    pub const POLICE: u32 = 0x37;
    pub const FIRE: u32 = 0x38;
    pub const HEALTH: u32 = 0x89dd_5405;
    pub const EDUCATION: u32 = 0x42;
    pub const PARKS: u32 = 0x03;
    pub const LANDMARKS: u32 = 0x0993_0709;
    pub const REWARDS: u32 = 0x34;
    // The mayor's landscape menu.
    pub const RAISE: u32 = 0xea32_ddbb;
    pub const LOWER: u32 = 0x4a32_ddc7;
    pub const FLORA: u32 = 0x4a22_ea06;
    pub const LEVEL: u32 = 0xea32_dde5;
    // The terraform menu of an unestablished city.
    pub const MOUNTAINS: u32 = 0xc992_31da;
    pub const VALLEYS: u32 = 0x1522_31f3;
    pub const GOD_LEVEL: u32 = 0x2992_3215;
    pub const FORESTS: u32 = 0x8992_31e6;
    pub const FAUNA: u32 = 0x6a3d_638c;
    // The terrain effects menu.
    pub const ERODE: u32 = 0x0aa4_4502;
    pub const SMOOTH: u32 = 0x0aa4_4503;
    pub const RAISE_LEVEL: u32 = 0x0aa4_4504;
    pub const LOWER_LEVEL: u32 = 0x0aa4_4505;
    // The day and night menu.
    pub const DAY: u32 = 0xca35_cb76;
    pub const NIGHT: u32 = 0xca35_cb78;
    pub const CYCLE: u32 = 0xca35_cb74;
    // The MySim panel.
    pub const MICROPHONE: u32 = 0xebf9_e342;
}

/// The menu scripts that hold the plain buttons the HUD shows as items.
mod script {
    pub const MAYOR_LANDSCAPE: u32 = 0x0992_3283;
    pub const TERRAFORM: u32 = 0xe992_3283;
    pub const TERRAIN_EFFECTS: u32 = 0xaaa4_4448;
    pub const DAY_NIGHT: u32 = 0xaa35_6502;
    pub const MY_SIM: u32 = 0xaa1f_1f57;
}

/// The disasters catalog: its exemplar group, item type and the property its exemplars have.
const DISASTER_CATALOG: (u32, u32, u32) = (699_844_208, v3d::CAT_DISASTER, 0x8a41_6a99);

/// The exemplar group of the network tools and zones a building menu lists before its buildings.
const NETWORK_CATALOG_GROUP: u32 = 0x2a38_58e4;

/// Where a group's items come from: the classic button whose menu lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// A button of the zoning menu: its zone catalog.
    Zoning(u32),
    /// A button of a landscape menu: its landscape or flora catalog.
    Landscape(u32),
    /// A button of the transportation menu: its building menu.
    Transport(u32),
    /// A button of the utilities menu: its building menu.
    Utilities(u32),
    /// A button of the civic menu: its building menu.
    Civic(u32),
    /// The disasters catalog.
    Disasters,
    /// The earned vehicles of one automata manager: 0 cars, 1 aircraft, 2 watercraft.
    Vehicles(usize),
    /// Plain buttons of a menu script, one item each.
    Buttons { script: u32, ids: &'static [u32] },
    /// Tools the game starts by key command (the dispatch tools): the command's id, label and tooltip.
    Commands(&'static [(u32, &'static str, &'static str)]),
}

/// The kind of an item that runs a key command of the game.
const COMMAND: &str = "command";
/// The key commands of the fire and police dispatch tools.
const CMD_DISPATCH_FIRE: u32 = 0x6a93_5d39;
const CMD_DISPATCH_POLICE: u32 = 0xca93_5dbd;

/// When a menu is in the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Always,
    /// Only before the city is established (the terraform tools).
    Unestablished,
}

struct GroupSpec {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    sources: &'static [Source],
}

struct MenuSpec {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    mode: &'static str,
    side_by_side: bool,
    when: When,
    /// The usage the classic menu's tooltips explain, as key and what it does.
    hints: &'static [(&'static str, &'static str)],
    groups: &'static [GroupSpec],
}

const fn group(id: &'static str, label: &'static str, icon: &'static str, sources: &'static [Source]) -> GroupSpec {
    GroupSpec { id, label, icon, sources }
}

/// The HUD's build menus, mode by mode, in the order of the classic panels' buttons.
static MENUS: &[MenuSpec] = &[
    MenuSpec {
        id: "zones",
        label: "Zones",
        icon: "c-zones",
        mode: "mayor",
        side_by_side: true,
        when: When::Always,
        hints: &[("Drag", "zone"), ("Hold", "fill the area")],
        groups: &[
            group("residential", "Residential", "c-res", &[Source::Zoning(button::RESIDENTIAL)]),
            group("commercial", "Commercial", "c-com", &[Source::Zoning(button::COMMERCIAL)]),
            group("industrial", "Industrial", "c-ind", &[Source::Zoning(button::INDUSTRIAL)]),
        ],
    },
    MenuSpec {
        id: "transport",
        label: "Transport",
        icon: "c-road",
        mode: "mayor",
        side_by_side: false,
        when: When::Always,
        hints: &[("Drag", "lay"), ("Shift", "straight and diagonal"), ("Ctrl", "precise")],
        groups: &[
            group("roads", "Roads", "c-road", &[Source::Transport(button::ROADS)]),
            group("highways", "Highways", "c-highway", &[Source::Transport(button::HIGHWAYS)]),
            group("rail", "Rail", "c-rail", &[Source::Transport(button::RAIL)]),
            group("misc", "Mass Transit", "c-bus", &[Source::Transport(button::MISC_TRANSPORT)]),
            group("airports", "Airports", "c-airport", &[Source::Transport(button::AIRPORTS)]),
            group("seaports", "Seaports", "c-seaport", &[Source::Transport(button::SEAPORTS)]),
        ],
    },
    MenuSpec {
        id: "utilities",
        label: "Utilities",
        icon: "c-utilities",
        mode: "mayor",
        side_by_side: false,
        when: When::Always,
        hints: &[("Drag", "lines and pipes")],
        groups: &[
            group("power", "Power", "c-power", &[Source::Utilities(button::POWER)]),
            group("water", "Water", "c-water", &[Source::Utilities(button::WATER)]),
            group("garbage", "Garbage", "c-garbage", &[Source::Utilities(button::SANITATION)]),
        ],
    },
    MenuSpec {
        id: "civic",
        label: "Civic",
        icon: "c-civic",
        mode: "mayor",
        side_by_side: false,
        when: When::Always,
        hints: &[],
        groups: &[
            group("police", "Police", "c-police", &[Source::Civic(button::POLICE)]),
            group("fire", "Fire", "c-fire", &[Source::Civic(button::FIRE)]),
            group("health", "Health", "c-health", &[Source::Civic(button::HEALTH)]),
            group("education", "Education", "c-edu", &[Source::Civic(button::EDUCATION)]),
            group("parks", "Parks", "c-park", &[Source::Civic(button::PARKS)]),
            group("landmarks", "Landmarks", "c-landmark", &[Source::Civic(button::LANDMARKS)]),
            group("rewards", "Rewards", "c-reward", &[Source::Civic(button::REWARDS)]),
        ],
    },
    MenuSpec {
        id: "landscape",
        label: "Landscape",
        icon: "c-trees",
        mode: "mayor",
        side_by_side: false,
        when: When::Always,
        hints: &[],
        groups: &[
            group("trees", "Trees", "c-trees", &[Source::Landscape(button::FLORA)]),
            group(
                "terrain",
                "Terrain",
                "c-terrain",
                &[Source::Buttons {
                    script: script::MAYOR_LANDSCAPE,
                    ids: &[button::RAISE, button::LOWER, button::LEVEL],
                }],
            ),
        ],
    },
    MenuSpec {
        id: "terraform",
        label: "Terraform",
        icon: "c-terrain",
        mode: "god",
        side_by_side: false,
        when: When::Unestablished,
        hints: &[],
        groups: &[
            group(
                "terraform",
                "Terraform",
                "c-terrain",
                &[
                    Source::Landscape(button::MOUNTAINS),
                    Source::Landscape(button::VALLEYS),
                    Source::Landscape(button::GOD_LEVEL),
                    Source::Buttons { script: script::TERRAFORM, ids: &[button::FORESTS] },
                    Source::Landscape(button::FAUNA),
                ],
            ),
            group(
                "effects",
                "Effects",
                "c-raise",
                &[Source::Buttons {
                    script: script::TERRAIN_EFFECTS,
                    ids: &[button::ERODE, button::SMOOTH, button::RAISE_LEVEL, button::LOWER_LEVEL],
                }],
            ),
        ],
    },
    MenuSpec {
        id: "emergency",
        label: "Emergency",
        icon: "c-emergency",
        mode: "mayor",
        side_by_side: false,
        when: When::Always,
        hints: &[("Click", "send the nearest crew")],
        groups: &[group(
            "dispatch",
            "Dispatch",
            "c-emergency",
            &[Source::Commands(&[
                (CMD_DISPATCH_POLICE, "Police Dispatch", "Send a police car to a spot."),
                (CMD_DISPATCH_FIRE, "Fire Dispatch", "Send a fire truck to a spot."),
            ])],
        )],
    },
    MenuSpec {
        id: "disasters",
        label: "Disasters",
        icon: "c-emergency",
        mode: "god",
        side_by_side: false,
        when: When::Always,
        hints: &[],
        groups: &[group("disasters", "Disasters", "c-emergency", &[Source::Disasters])],
    },
    MenuSpec {
        id: "daynight",
        label: "Day/Night",
        icon: "c-god",
        mode: "god",
        side_by_side: false,
        when: When::Always,
        hints: &[],
        groups: &[group(
            "day-and-night",
            "Day and night",
            "c-god",
            &[Source::Buttons { script: script::DAY_NIGHT, ids: &[button::DAY, button::NIGHT, button::CYCLE] }],
        )],
    },
    MenuSpec {
        id: "drive",
        label: "U Drive It",
        icon: "c-mysim",
        mode: "mysim",
        side_by_side: false,
        when: When::Always,
        hints: &[],
        groups: &[
            group("vehicles", "Vehicles", "c-bus", &[Source::Vehicles(0)]),
            group("aircraft", "Aircraft", "c-plane", &[Source::Vehicles(1)]),
            group("watercraft", "Watercraft", "c-ship", &[Source::Vehicles(2)]),
            group(
                "microphone",
                "Microphone",
                "c-mysim",
                &[Source::Buttons { script: script::MY_SIM, ids: &[button::MICROPHONE] }],
            ),
        ],
    },
];

/// The classic menus the key bar's own keys open (`tool.select({ kind: 'menu' | 'emergency', id })`), by the key.
const CLASSIC_MENUS: [(&str, u32); 10] = [
    ("zones", button::ZONES),
    ("transport", button::TRANSPORT),
    ("utilities", button::UTILITIES),
    ("civic", button::CIVIC),
    ("landscape", button::LANDSCAPE),
    ("emergency", button::EMERGENCY),
    ("terraform", button::TERRAFORM),
    ("effects", button::TERRAIN_EFFECTS),
    ("disasters", button::DISASTERS),
    ("daynight", button::DAY_NIGHT),
];

/// The kind an item takes in the HUD for each catalog item type of the game.
const KINDS: [(&str, u32); 9] = [
    ("lot", v3d::CAT_LOT),
    ("network", v3d::CAT_NETWORK),
    ("zone", v3d::CAT_ZONE),
    ("disaster", v3d::CAT_DISASTER),
    ("flora", v3d::CAT_FLORA),
    ("landscape", v3d::CAT_LANDSCAPE_ON),
    ("brush", v3d::CAT_LANDSCAPE_OFF),
    ("terrain", v3d::CAT_GLOBAL_TERRAIN),
    ("vehicle", v3d::CAT_VEHICLE),
];
/// The kind of an item that is a plain classic button.
const BUTTON: &str = "button";

fn kind_of(item_type: u32) -> Option<&'static str> {
    KINDS.iter().find(|(_, t)| *t == item_type).map(|(k, _)| *k)
}

fn item_type_of(kind: &str) -> Option<u32> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, t)| *t)
}

/// An id as the HUD writes it: lower-case hex.
fn id_text(id: u32) -> String {
    format!("{id:#x}")
}

/// An id the HUD sent back: hex with `0x`, or decimal.
fn parse_id(text: &str) -> Option<u32> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// Moves the items found in more than one group of a side-by-side menu into one group of their own at its end (the
/// zones' de-zone tool, which every zone catalog lists), so each shows once.
fn pull_shared(groups: &mut Vec<BuildGroup>) {
    let mut seen = BTreeSet::new();
    let mut shared = BTreeSet::new();
    for item in groups.iter().flat_map(|g| &g.items) {
        let key = (item.kind.clone(), item.id.clone());
        if !seen.insert(key.clone()) {
            shared.insert(key);
        }
    }
    if shared.is_empty() {
        return;
    }
    let mut other =
        BuildGroup { id: "other".into(), label: "Other".into(), icon: "c-dezone".into(), items: Vec::new() };
    for group in groups.iter_mut() {
        group.items.retain(|item| {
            let key = (item.kind.clone(), item.id.clone());
            if !shared.contains(&key) {
                return true;
            }
            if !other.items.iter().any(|o| o.kind == item.kind && o.id == item.id) {
                other.items.push(item.clone());
            }
            false
        });
    }
    groups.push(other);
}

// ---- Classic menu scripts ------------------------------------------------------------------------------------------

/// A button of a classic menu script, as far as the HUD needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ScriptButton {
    id: u32,
    /// The inline tooltip: a title, then `|` and the description.
    tip: String,
    /// The tooltip's localized text (group, instance), which wins over the inline one.
    tip_res: Option<(u32, u32)>,
    /// The button's picture strip (group, instance).
    image: Option<(u32, u32)>,
    /// The button's width: one frame of its picture strip.
    width: u32,
}

/// The `name=value` pairs of one script tag up to its `>`, and the text after it. A value is a quoted string, a
/// braced or parenthesized list (without its brackets) or a bare word.
fn tag_attributes(text: &str) -> (Vec<(&str, &str)>, &str) {
    let bytes = text.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        match bytes.get(i) {
            None => return (attrs, ""),
            Some(b'>') => return (attrs, &text[i + 1..]),
            Some(_) => {}
        }
        let start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b'>' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = &text[start..i];
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        let close = match bytes.get(i) {
            Some(b'"') => Some(b'"'),
            Some(b'{') => Some(b'}'),
            Some(b'(') => Some(b')'),
            _ => None,
        };
        let value = match close {
            Some(close) => {
                let from = i + 1;
                let to =
                    bytes[from.min(bytes.len())..].iter().position(|&b| b == close).map_or(bytes.len(), |p| from + p);
                i = (to + 1).min(bytes.len());
                &text[from.min(to)..to]
            }
            None => {
                let from = i;
                while i < bytes.len() && bytes[i] != b'>' && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                &text[from..i]
            }
        };
        attrs.push((name, value));
    }
}

/// Two hex numbers written `a,b` (a resource's group and instance).
fn hex_pair(value: &str) -> Option<(u32, u32)> {
    let (a, b) = value.split_once(',')?;
    Some((u32::from_str_radix(a.trim(), 16).ok()?, u32::from_str_radix(b.trim(), 16).ok()?))
}

/// The windows of a menu script that have an id, with their tooltip, picture and width.
fn script_buttons(text: &str) -> Vec<ScriptButton> {
    const TAG: &str = "<LEGACY";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(TAG) {
        let (attrs, after) = tag_attributes(&rest[at + TAG.len()..]);
        rest = after;
        let value = |name: &str| attrs.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| *v);
        let Some(id) = value("id").and_then(parse_id) else { continue };
        let width = value("area")
            .map(|a| a.split(',').map(|n| n.trim().parse::<i32>().unwrap_or(0)).collect::<Vec<_>>())
            .filter(|a| a.len() == 4)
            .map_or(0, |a| a[2].saturating_sub(a[0]).max(0).cast_unsigned());
        out.push(ScriptButton {
            id,
            tip: value("tiptext").unwrap_or_default().to_owned(),
            tip_res: value("tipres").and_then(hex_pair),
            image: value("image").and_then(hex_pair),
            width,
        });
    }
    out
}

/// A tooltip's title and description (`Title|Description`).
fn split_tip(tip: &str) -> (String, String) {
    match tip.split_once('|') {
        Some((title, text)) => (title.trim().to_owned(), text.trim().to_owned()),
        None => (tip.trim().to_owned(), String::new()),
    }
}

/// The frame of a picture strip (frames `frame_width` wide side by side) that shows its button or item at rest: the
/// second of a strip of four or eight, the only one of a single picture.
fn rest_frame(image_width: u32, frame_width: u32) -> (u32, u32) {
    let frames = if frame_width == 0 { 1 } else { ((image_width + frame_width / 2) / frame_width).max(1) };
    (u32::from(frames > 1), frames)
}

// ---- Reading the game ----------------------------------------------------------------------------------------------

#[derive(Default)]
struct Cache {
    /// The city generation the menus were read for and whether the city was established then: the menus are read
    /// whole again when either changes.
    city: Option<(u64, bool)>,
    /// The simulated month the menus were last brought up to date for.
    month: i32,
    menus: Vec<BuildCategory>,
    /// The menus of one mode as the HUD gets them: filtered once, until the menus are read again.
    shown: Option<(String, Vec<BuildCategory>)>,
    /// The groups (menu, group) still to read again for the month: one a frame, so a new month costs no frame much.
    stale: Vec<(usize, usize)>,
    /// The tool the HUD last started and how the HUD names it, while it is the view's current tool.
    selected: Option<(Weak<dyn ViewInputControlInterface>, ToolState)>,
}

impl Cache {
    /// Whether the menus must be read whole for `city`. Another city also drops everything kept for the last one.
    fn follow(&mut self, city: (u64, bool)) -> bool {
        if self.city == Some(city) {
            return false;
        }
        if self.city.is_some_and(|(generation, _)| generation != city.0) {
            *self = Cache::default();
        }
        self.city = Some(city);
        true
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Encodes a picture of the game for the painter, once per address; the address, or empty without a picture.
fn keep_picture(url: String, picture: impl FnOnce() -> Option<Vec<u8>>) -> String {
    if pictures::has(&url) {
        return url;
    }
    match picture() {
        Some(png) => {
            pictures::store(url.clone(), png);
            url
        }
        None => String::new(),
    }
}

fn png_of(buffer: &dyn graphic::BufferInterface, frame: u32, count: u32) -> Option<Vec<u8>> {
    let (width, height, rgba) = pictures::buffer_rgba(buffer, frame, count)?;
    pictures::encode_png(width, height, &rgba)
}

/// One catalog item of the game as an item of the HUD; None for an item type the HUD cannot select.
fn catalog_item(item: &dyn CatalogItemInterface) -> Option<BuildItem> {
    let kind = kind_of(item.get_item_type().cast_unsigned())?;
    let id = id_text(item.get_item_id().cast_unsigned());
    let cost = item.get_cost();
    let cost = if cost == 0 {
        String::new()
    } else {
        let mut money = framework::string::EngineString::default();
        ::av_lib::utility::make_money_string_lm(i64::from(cost), &mut money);
        money.as_str().to_owned()
    };
    let art = match item.get_icon() {
        // A catalog icon is a strip of square frames, the item at rest second (the HUD dims a locked item itself).
        Some(icon) => keep_picture(pictures::item_url(kind, &id), || {
            let (frame, count) = rest_frame(icon.width(), icon.height());
            png_of(&*icon, frame, count)
        }),
        None => String::new(),
    };
    Some(BuildItem {
        kind: kind.to_owned(),
        id,
        label: item.get_name().as_str().trim().to_owned(),
        cost,
        hotkey: String::new(),
        art,
        hint: item.get_description().as_str().trim().to_owned(),
        locked: !item.get_enabled(),
    })
}

/// The items of a catalog view, in its order.
fn catalog_items(view: &WinCatalogView) -> Vec<BuildItem> {
    view.items.borrow().iter().filter_map(|item| catalog_item(&**item)).collect()
}

/// The catalog a zoning or landscape button opens, as the classic menu builds it.
fn steps_catalog(steps: &[MenuStep]) -> Vec<BuildItem> {
    steps
        .iter()
        .filter_map(|step| match *step {
            MenuStep::Catalog { kind, a4, a5, .. } => Some((kind, a4, a5)),
            _ => None,
        })
        .flat_map(|(kind, a4, a5)| {
            let (group, _, _) = v3d::catalog_view_call(kind, a4);
            catalog_items(&create_catalog_view(group, a5, 0, a4))
        })
        .collect()
}

/// The items of the building menu a classic button opens, gathered and ordered the way
/// [`View3DWin::create_building_menu`] does: the network tools and zones it names, then its buildings.
fn building_items(view: &View3DWin, call: &v3d::BuildingMenuCall) -> Vec<BuildItem> {
    let owner = WinCatalogView::new();
    let mut list = Vec::new();
    if call.a5 != 0 {
        create_catalog_item_list(&mut list, &*owner, NETWORK_CATALOG_GROUP, v3d::CAT_NETWORK, 0, call.a5);
    }
    if call.a6 > 0 {
        create_catalog_item_list(&mut list, &*owner, NETWORK_CATALOG_GROUP, v3d::CAT_ZONE, 0, call.a6.cast_unsigned());
    }
    view.add_buildings_to_item_list(0, &call.a, &call.b, &mut list);
    list.iter().filter_map(|(_, item)| catalog_item(&**item)).collect()
}

/// The plain buttons of a menu script, labelled and pictured as the classic menu shows them.
fn button_items(script: u32, ids: &[u32]) -> Vec<BuildItem> {
    let key = crate::iface::ResourceKey { type_id: 0, group_id: UI_GROUP, instance_id: script };
    let Some(bytes) = crate::sl::rm().and_then(|rm| rm.get_resource_data(&key)) else { return Vec::new() };
    let buttons = script_buttons(&String::from_utf8_lossy(&bytes));
    ids.iter()
        .filter_map(|id| buttons.iter().find(|b| b.id == *id))
        .map(|b| {
            let tip = b.tip_res.and_then(|(group, instance)| crate::sl::sl_string(group, instance));
            let (label, hint) = split_tip(tip.as_deref().unwrap_or(&b.tip));
            let id = id_text(b.id);
            let art = match b.image {
                Some((group, instance)) => keep_picture(pictures::item_url(BUTTON, &id), || {
                    let key = PersistResourceKey { type_id: 0x856d_dbac, group_id: group, instance_id: instance };
                    let buffer = ::av_lib::sl_buffer::SLBuffer::from_key(&key, 1, false).buffer.clone()?;
                    buffer.set_transparency(buffer.convert_rgb_value_to_native(255, 0, 255));
                    let (frame, count) = rest_frame(buffer.width(), b.width);
                    png_of(&*buffer, frame, count)
                }),
                None => String::new(),
            };
            BuildItem { kind: BUTTON.to_owned(), id, label, art, hint, ..BuildItem::default() }
        })
        .collect()
}

fn source_items(view: &View3DWin, source: Source) -> Vec<BuildItem> {
    match source {
        Source::Zoning(id) => steps_catalog(&v3d::zoning_menu_steps(id)),
        Source::Landscape(id) => steps_catalog(&v3d::landscape_menu_steps(id)),
        Source::Transport(id) => building_items(view, &v3d::transport_menu_call(id)),
        Source::Utilities(id) => {
            let ordinance = || ctx().ordinance_sim().is_ordinance_on(UTILITIES_ORDINANCE);
            v3d::utilities_menu_call(id, ordinance).map_or_else(Vec::new, |call| building_items(view, &call))
        }
        Source::Civic(id) => {
            let (set, _) = v3d::building_menu_set(i64::from(id));
            let call = v3d::BuildingMenuCall {
                menu: BUILDING_MENU_ID,
                a: set,
                b: BTreeSet::new(),
                a5: 0,
                a6: -1,
                image: 0,
                state: 0,
            };
            building_items(view, &call)
        }
        Source::Disasters => {
            let (group, item_type, required) = DISASTER_CATALOG;
            catalog_items(&create_catalog_view(group, item_type, 0, required))
        }
        Source::Vehicles(which) => {
            let c = ctx();
            let manager =
                [c.try_vehicle_manager(), c.try_aircraft_manager(), c.try_watercraft_manager()][which].clone();
            let Some(manager) = manager else { return Vec::new() };
            let mut items = Vec::new();
            view.add_automata_to_item_list(&*manager, &mut items);
            items.sort_by_key(|(order, _)| *order);
            items.iter().filter_map(|(_, item)| catalog_item(&**item)).collect()
        }
        Source::Buttons { script, ids } => button_items(script, ids),
        Source::Commands(commands) => commands
            .iter()
            .map(|&(id, label, hint)| BuildItem {
                kind: COMMAND.to_owned(),
                id: id_text(id),
                label: label.to_owned(),
                hint: hint.to_owned(),
                ..BuildItem::default()
            })
            .collect(),
    }
}

/// Whether a source's items follow the city (rewards earned, limits reached, ordinances passed): the catalogs and
/// buttons stay as they are for a city.
fn follows_the_city(source: &Source) -> bool {
    matches!(source, Source::Transport(_) | Source::Utilities(_) | Source::Civic(_) | Source::Vehicles(_))
}

/// The groups of the read menus to read again each month, as (menu, group): those whose items follow the city.
fn changing_groups(menus: &[BuildCategory]) -> Vec<(usize, usize)> {
    menus
        .iter()
        .enumerate()
        .filter_map(|(m, menu)| Some((m, MENUS.iter().find(|spec| spec.id == menu.id)?)))
        .flat_map(|(m, spec)| {
            spec.groups
                .iter()
                .enumerate()
                .filter(|(_, g)| g.sources.iter().any(follows_the_city))
                .map(move |(g, _)| (m, g))
        })
        .collect()
}

fn group_items(view: &View3DWin, spec: &GroupSpec) -> Vec<BuildItem> {
    spec.sources.iter().flat_map(|s| source_items(view, *s)).collect()
}

/// Reads one group of the read menus again.
fn refresh_group(view: &View3DWin, menus: &mut [BuildCategory], (m, g): (usize, usize)) {
    let Some(menu) = menus.get_mut(m) else { return };
    let Some(spec) = MENUS.iter().find(|spec| spec.id == menu.id).and_then(|spec| spec.groups.get(g)) else {
        return;
    };
    if let Some(group) = menu.groups.get_mut(g) {
        group.items = group_items(view, spec);
    }
}

/// Reads every menu of the city from the game.
fn read_menus(view: &View3DWin, established: bool) -> Vec<BuildCategory> {
    MENUS
        .iter()
        .filter(|m| m.when == When::Always || !established)
        .map(|menu| {
            let mut groups: Vec<BuildGroup> = menu
                .groups
                .iter()
                .map(|g| BuildGroup {
                    id: g.id.to_owned(),
                    label: g.label.to_owned(),
                    icon: g.icon.to_owned(),
                    items: group_items(view, g),
                })
                .collect();
            if menu.side_by_side {
                pull_shared(&mut groups);
            }
            BuildCategory {
                id: menu.id.to_owned(),
                label: menu.label.to_owned(),
                icon: menu.icon.to_owned(),
                mode: menu.mode.to_owned(),
                side_by_side: menu.side_by_side,
                fresh: false,
                groups,
                hints: menu
                    .hints
                    .iter()
                    .map(|(key, text)| KeyHint { key: (*key).into(), text: (*text).into() })
                    .collect(),
            }
        })
        .collect()
}

/// The ids of the input controls behind the query and bulldoze keys.
const CONTROL_QUERY: u32 = 0xc7af_928e;
const CONTROL_ROUTE_QUERY: u32 = 0xc7af_928f;
const CONTROL_DEMOLISH: u32 = 0x46dd_b5f1;

/// The tool of the key bar a view input control is, if it is one of those.
fn key_tool(control: u32) -> Option<ToolState> {
    let (kind, name) = match control {
        CONTROL_QUERY | CONTROL_ROUTE_QUERY => ("query", "Query"),
        CONTROL_DEMOLISH => ("bulldoze", "Bulldoze"),
        _ => return None,
    };
    Some(ToolState { kind: kind.into(), id: kind.into(), name: name.into() })
}

/// Fills this area's fields of the HUD's state. Runs every frame: keep it cheap.
///
/// The menus are read whole when the city opens or gets established; each new simulated month, the groups whose
/// items follow the city are read again, one a frame. Otherwise the menus of the current mode are copied from the
/// last read. `activeTool` is the item the HUD last started while it is still the view's tool, else the query or
/// bulldoze tool when that is current.
pub(super) fn read(view: &View3DWin, snap: &mut UiStateSnapshot) {
    let Some(city) = ctx().try_city() else { return };
    let this_city = (crate::app::city_generation(), city.get_established());
    let month = snap.date.year * 12 + snap.date.month;
    CACHE.with_borrow_mut(|cache| {
        if cache.follow(this_city) {
            let started = Instant::now();
            cache.menus = read_menus(view, this_city.1);
            cache.shown = None;
            let items: usize = cache.menus.iter().flat_map(|m| &m.groups).map(|g| g.items.len()).sum();
            crate::log_line!("avenue: html ui: build menus read: {items} items in {:?}", started.elapsed());
            cache.month = month;
            cache.stale.clear();
        } else if cache.month != month && cache.stale.is_empty() {
            cache.month = month;
            cache.stale = changing_groups(&cache.menus);
        }
        if let Some(group) = cache.stale.pop() {
            refresh_group(view, &mut cache.menus, group);
            cache.shown = None;
        }
        let mode = if snap.city.mode.is_empty() { "mayor" } else { snap.city.mode.as_str() };
        if cache.shown.as_ref().is_none_or(|(shown, _)| shown != mode) {
            let menus = cache.menus.iter().filter(|m| m.mode == mode).cloned().collect();
            cache.shown = Some((mode.to_owned(), menus));
        }
        if let Some((_, menus)) = &cache.shown {
            snap.build_menu.clone_from(menus);
        }
        if snap.active_tool.is_none()
            && let Some((tool, state)) = &cache.selected
        {
            let current = view.get_current_view_input_control();
            if tool.upgrade().zip(current).is_some_and(|(a, b)| same_tool(&a, &b)) {
                snap.active_tool = Some(state.clone());
            } else {
                cache.selected = None;
            }
        }
        if snap.active_tool.is_none() {
            snap.active_tool = view.get_current_view_input_control().and_then(|tool| key_tool(tool.get_id()));
        }
    });
}

// ---- Running the HUD's calls ---------------------------------------------------------------------------------------

/// The item of the read menus with this kind and id.
fn find_item(kind: &str, id: &str) -> Option<BuildItem> {
    CACHE.with_borrow(|cache| {
        cache
            .menus
            .iter()
            .flat_map(|m| &m.groups)
            .flat_map(|g| &g.items)
            .find(|i| i.kind == kind && i.id == id)
            .cloned()
    })
}

/// A classic button pressed: the same handler the classic menus' buttons reach, anchored on the panel that holds the
/// button when it is one of the main panel's (the menus it opens stand next to it).
fn press(view: &View3DWin, id: u32) {
    let me: Option<WinRef> = view.me.upgrade().map(|v| v as WinRef);
    let anchor = view
        .main_panel
        .borrow()
        .clone()
        .and_then(|main| main.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN))
        .and_then(|b| b.get_parent_win());
    let Some(anchor) = anchor.or(me) else { return };
    view.handle_button_activated(Some(&anchor), &Message::new(0, 0, u64::from(id), 0));
}

/// Whether the item just picked is now the lit one: it started a tool (`changed`), or it re-armed the tool the HUD
/// itself had started (`rearmed`: one brush control serves every terrain item). Day and night arm no tool.
fn takes_light(kind: &str, number: u32, changed: bool, rearmed: bool) -> bool {
    let day_night = kind == BUTTON && v3d::DAY_NIGHT_BUTTONS.iter().any(|(button, _)| *button == number);
    !day_night && (changed || rearmed)
}

/// Starts an item's tool with `start` and remembers the item as the active one while that tool stays current.
fn start_item(view: &View3DWin, item: BuildItem, number: u32, start: impl FnOnce()) {
    let before = view.get_current_view_input_control();
    start();
    let Some(tool) = view.get_current_view_input_control() else { return };
    let changed = !before.as_ref().is_some_and(|b| same_tool(b, &tool));
    let rearmed = CACHE.with_borrow(|cache| {
        cache.selected.as_ref().and_then(|(t, _)| t.upgrade()).is_some_and(|t| same_tool(&t, &tool))
    });
    if takes_light(&item.kind, number, changed, rearmed) {
        let state = ToolState { kind: item.kind, id: item.id, name: item.label };
        CACHE.with_borrow_mut(|cache| cache.selected = Some((Rc::downgrade(&tool), state)));
    }
}

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(view: &View3DWin, call: &UiCall) -> bool {
    let UiCall::ToolSelect { kind, id } = call else { return false };
    if kind == "menu" || kind == "emergency" {
        let Some(&(_, button)) = CLASSIC_MENUS.iter().find(|(key, _)| key == id) else { return false };
        press(view, button);
        return true;
    }
    if kind == COMMAND {
        let Some(item) = find_item(kind, id) else { return false };
        if let Some(command) = parse_id(&item.id).filter(|_| !item.locked) {
            start_item(view, item, command, || {
                ctx().command_server().execute_command_id(command);
            });
        }
        return true;
    }
    let is_item = kind == BUTTON || item_type_of(kind).is_some();
    if !is_item {
        return false;
    }
    let Some(item) = find_item(kind, id) else {
        crate::log_line!("avenue: html ui: tool.select: no {kind} {id} in the build menus");
        return true;
    };
    let Some(number) = parse_id(&item.id) else { return true };
    if item.locked {
        return true;
    }
    // The classic catalog gives the view the keyboard before it starts the item's tool.
    if let (Some(wm), Some(me)) = (av_win::services::wm(), view.me.upgrade()) {
        let me: WinRef = me;
        wm.set_focus(Some(&me));
    }
    start_item(view, item, number, || match item_type_of(kind) {
        Some(item_type) => view.invoke_catalog_item_command(item_type, number, true),
        None => press(view, number),
    });
    true
}

fn same_tool(a: &Rc<dyn ViewInputControlInterface>, b: &Rc<dyn ViewInputControlInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

// ---- Typing into the HUD's text fields ------------------------------------------------------------------------------

/// The keys held down that change what a key message means.
#[derive(Clone, Copy, Default)]
struct Held {
    /// Control, or Command on a Mac.
    command: bool,
    /// The full stop key.
    period: bool,
}

/// Turns key messages into the session's typing events.
#[derive(Default)]
struct Typing {
    /// The first bytes of a character longer than one byte (UTF-8 arrives a byte at a time).
    pending: Vec<u8>,
    /// A full stop that may turn out to be the Delete key, which sends the same character first.
    stop: bool,
}

impl Typing {
    /// What one key message did: the typed characters and the editing keys. Every other message gives nothing.
    fn read(&mut self, kind: u32, code: u32, held: Held) -> Vec<UiInput> {
        let mut inputs = Vec::new();
        if std::mem::take(&mut self.stop) {
            if kind == msg::KEY_DOWN && code == vk::DELETE {
                return vec![UiInput::Key(UiKey::Delete)];
            }
            inputs.push(UiInput::Char('.'));
        }
        match kind {
            // Delete's code is the full stop's: without the full stop key down, wait for the next message.
            msg::CHARACTER if code == vk::DELETE && self.pending.is_empty() && !held.period => self.stop = true,
            msg::CHARACTER => {
                self.pending.push(code.trunc::<u8>());
                match std::str::from_utf8(&self.pending) {
                    Ok(text) => {
                        inputs.extend(text.chars().map(UiInput::Char));
                        self.pending.clear();
                    }
                    Err(e) if e.error_len().is_none() && self.pending.len() < 4 => {}
                    Err(_) => self.pending.clear(),
                }
            }
            msg::KEY_DOWN => {
                let key = match code {
                    vk::BACK => Some(UiKey::Backspace),
                    vk::DELETE => Some(UiKey::Delete),
                    vk::LEFT => Some(UiKey::Left),
                    vk::RIGHT => Some(UiKey::Right),
                    vk::HOME => Some(UiKey::Home),
                    vk::END => Some(UiKey::End),
                    vk::RETURN => Some(UiKey::Enter),
                    vk::ESCAPE => Some(UiKey::Escape),
                    KEY_A if held.command => Some(UiKey::SelectAll),
                    _ => None,
                };
                inputs.extend(key.map(UiInput::Key));
            }
            _ => {}
        }
        inputs
    }
}

/// Virtual keys `av_win` has no names for: A, the two Command keys and the full stop.
const KEY_A: u32 = 65;
const KEY_COMMAND_LEFT: u32 = 91;
const KEY_COMMAND_RIGHT: u32 = 92;
const KEY_PERIOD: u32 = 190;

/// The keys the window manager has seen go down and not yet up.
fn held() -> Held {
    let Some(wm) = av_win::services::wm() else { return Held::default() };
    let down = |key| wm.keyboard().is_key_down(key);
    Held { command: down(vk::CONTROL) || down(KEY_COMMAND_LEFT) || down(KEY_COMMAND_RIGHT), period: down(KEY_PERIOD) }
}

/// The window manager's key filter that gives the keyboard to a text field of the HUD (the build menu's search)
/// while one has it. The filter sees every key before the game's hotkeys do, and takes them all while a field is
/// being edited, so typing a name never builds, pauses or scrolls anything.
pub(super) struct TextKeys {
    hud: Weak<HudWin>,
    typing: RefCell<Typing>,
}

impl TextKeys {
    pub(super) fn new(hud: &Rc<HudWin>) -> Rc<dyn WinMessageFilter> {
        Rc::new(TextKeys { hud: Rc::downgrade(hud), typing: RefCell::default() })
    }
}

impl WinMessageFilter for TextKeys {
    fn do_message(&self, _win: Option<&WinRef>, m: &mut Message) -> bool {
        if m.msg_type != msg::KEY_FILTER_PRE {
            return false;
        }
        let Some(hud) = self.hud.upgrade() else { return false };
        let Ok(mut session) = hud.session.try_borrow_mut() else { return false };
        if session.editing().is_none() {
            return false;
        }
        let code = m.envelope().map_or(0, |key| key.borrow().p1.trunc::<u32>());
        for input in self.typing.borrow_mut().read(m.p2.trunc::<u32>(), code, held()) {
            session.input(&input);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3_d_win::CatalogKind;

    /// Typed characters reach the field one byte at a time and an accented one waits for its second byte; the editing
    /// keys edit; other keys give nothing (and are still taken, so no hotkey sees them).
    #[test]
    fn typing_turns_keyboard_messages_into_field_edits() {
        let mut typed = Typing::default();
        let mut send = |kind, code| typed.read(kind, code, Held::default());
        assert_eq!(send(msg::CHARACTER, u32::from(b'a')), [UiInput::Char('a')]);
        assert_eq!(send(msg::CHARACTER, 0xc3), []);
        assert_eq!(send(msg::CHARACTER, 0xa9), [UiInput::Char('\u{e9}')]);
        for (code, key) in [
            (vk::BACK, UiKey::Backspace),
            (vk::ESCAPE, UiKey::Escape),
            (vk::RETURN, UiKey::Enter),
            (vk::LEFT, UiKey::Left),
            (vk::RIGHT, UiKey::Right),
            (vk::HOME, UiKey::Home),
            (vk::END, UiKey::End),
        ] {
            assert_eq!(send(msg::KEY_DOWN, code), [UiInput::Key(key)]);
        }
        assert_eq!(send(msg::KEY_DOWN, u32::from(b'A')), [], "a letter's key down types nothing by itself");
        assert_eq!(send(msg::KEY_UP, vk::BACK), []);
        // A stray continuation byte is dropped, not kept for the next character.
        assert_eq!(send(msg::CHARACTER, 0xa9), []);
        assert_eq!(send(msg::CHARACTER, u32::from(b'b')), [UiInput::Char('b')]);
    }

    /// The window reports Delete as the character 46 (a full stop's code) followed by the key down of Delete: it deletes
    /// and types nothing. A full stop typed from any other key still arrives.
    #[test]
    fn delete_is_not_typed_as_a_full_stop() {
        let mut typed = Typing::default();
        let mut send = |kind, code, held| typed.read(kind, code, held);
        let none = Held::default();
        assert_eq!(send(msg::CHARACTER, vk::DELETE, none), []);
        assert_eq!(send(msg::KEY_DOWN, vk::DELETE, none), [UiInput::Key(UiKey::Delete)]);
        let period = Held { period: true, ..none };
        assert_eq!(send(msg::CHARACTER, u32::from(b'.'), period), [UiInput::Char('.')], "from the full stop key");
        // A layout with the full stop elsewhere: it is typed when the next message shows it was not Delete.
        assert_eq!(send(msg::CHARACTER, u32::from(b'.'), none), []);
        assert_eq!(send(msg::KEY_UP, 65, none), [UiInput::Char('.')]);
        assert_eq!(send(msg::CHARACTER, u32::from(b'.'), none), []);
        assert_eq!(send(msg::CHARACTER, u32::from(b'x'), none), [UiInput::Char('.'), UiInput::Char('x')]);
    }

    /// Command or Control with A selects the field's text.
    #[test]
    fn command_a_selects_all() {
        let mut typed = Typing::default();
        let command = Held { command: true, ..Held::default() };
        assert_eq!(typed.read(msg::KEY_DOWN, u32::from(b'A'), command), [UiInput::Key(UiKey::SelectAll)]);
        assert_eq!(typed.read(msg::KEY_DOWN, u32::from(b'B'), command), []);
    }

    fn item(kind: &str, id: &str) -> BuildItem {
        BuildItem { kind: kind.into(), id: id.into(), label: id.into(), ..BuildItem::default() }
    }

    fn group_of(id: &str, items: &[(&str, &str)]) -> BuildGroup {
        BuildGroup { id: id.into(), items: items.iter().map(|(k, i)| item(k, i)).collect(), ..BuildGroup::default() }
    }

    /// Every zone catalog of the game ends with the de-zone tool; side by side it shows once, in a group of its own.
    #[test]
    fn items_shared_by_side_by_side_groups_move_to_one_group_at_the_end() {
        let mut groups = vec![
            group_of("residential", &[("zone", "0x1"), ("zone", "0x2"), ("zone", "0x0")]),
            group_of("commercial", &[("zone", "0x4"), ("zone", "0x0")]),
            group_of("industrial", &[("zone", "0x7"), ("zone", "0x0")]),
        ];
        pull_shared(&mut groups);
        let ids: Vec<Vec<&str>> = groups.iter().map(|g| g.items.iter().map(|i| i.id.as_str()).collect()).collect();
        assert_eq!(ids, vec![vec!["0x1", "0x2"], vec!["0x4"], vec!["0x7"], vec!["0x0"]]);
        assert_eq!(groups[3].id, "other");

        let mut plain = vec![group_of("a", &[("zone", "0x1")]), group_of("b", &[("zone", "0x2")])];
        pull_shared(&mut plain);
        assert_eq!(plain.len(), 2);
    }

    /// The HUD's kinds are the catalog item types `InvokeCatalogItemCommand` knows, and ids go both ways.
    #[test]
    fn kinds_and_ids_map_to_the_game_and_back() {
        assert_eq!(kind_of(v3d::CAT_LOT), Some("lot"));
        assert_eq!(kind_of(v3d::CAT_NETWORK), Some("network"));
        assert_eq!(kind_of(v3d::CAT_ZONE), Some("zone"));
        assert_eq!(kind_of(0x1234), None);
        for (kind, item_type) in KINDS {
            assert_eq!(item_type_of(kind), Some(item_type));
        }
        assert_eq!(item_type_of(BUTTON), None);
        assert_eq!(id_text(0x6a2b_245f), "0x6a2b245f");
        assert_eq!(parse_id("0x6a2b245f"), Some(0x6a2b_245f));
        assert_eq!(parse_id("41"), Some(41));
        assert_eq!(parse_id("road"), None);
        assert_eq!(parse_id(&id_text(u32::MAX)), Some(u32::MAX));
    }

    /// A classic menu script: the buttons' ids, localized tooltips, picture strips and widths.
    #[test]
    fn menu_script_buttons_are_read_with_their_tooltip_and_picture() {
        let text = "# Generated by UI editor\n\
            <LEGACY clsid=0x89e1567c iid=IGZWinGen id=0xc99237a0 area=(11,147,131,520) caption=\"\" >\n\
            <CHILDREN>\n\
            <LEGACY clsid=GZWinBtn iid=IGZWinBtn id=0x6999bf56 area=(68,8,115,45) image={46a006b0,14215e50} \
            tiptext=\"Build Roads|Create roads with a click and a drag.\nHold down the shift key > for more.\" \
            tipres={6a231eaa,aa51543e} align=center >\n\
            <LEGACY clsid=GZWinBtn iid=IGZWinBtn id=0x00000031 area=(68,58,115,95) tiptext=\"Highways\" >\n\
            </CHILDREN>\n";
        let buttons = script_buttons(text);
        assert_eq!(buttons.len(), 3);
        assert_eq!(buttons[0].id, 0xc992_37a0);
        assert_eq!(buttons[0].width, 120);
        let roads = &buttons[1];
        assert_eq!(roads.id, 0x6999_bf56);
        assert_eq!(roads.image, Some((0x46a0_06b0, 0x1421_5e50)));
        assert_eq!(roads.tip_res, Some((0x6a23_1eaa, 0xaa51_543e)));
        assert_eq!(roads.width, 47);
        assert_eq!(
            split_tip(&roads.tip),
            (
                "Build Roads".to_owned(),
                "Create roads with a click and a drag.\nHold down the shift key > for more.".to_owned()
            )
        );
        assert_eq!(buttons[2], ScriptButton { id: 0x31, tip: "Highways".into(), width: 47, ..ScriptButton::default() });
        assert_eq!(split_tip("Highways"), ("Highways".to_owned(), String::new()));
    }

    /// Rewards, limits and ordinances change the building menus and earned vehicles month by month; the catalogs
    /// of zones, landscape and disasters and the plain buttons stay as they are.
    #[test]
    fn only_groups_that_follow_the_city_are_read_again_each_month() {
        let menu = |id: &str| BuildCategory { id: id.into(), ..BuildCategory::default() };
        let menus = [menu("zones"), menu("transport"), menu("landscape"), menu("utilities"), menu("unknown")];
        let groups = changing_groups(&menus);
        let transport: Vec<_> = (0..6).map(|g| (1, g)).collect();
        assert_eq!(groups[..6], transport[..]);
        assert_eq!(groups[6..], [(3, 0), (3, 1), (3, 2)]);
        let drive = changing_groups(&[menu("drive")]);
        assert_eq!(drive, [(0, 0), (0, 1), (0, 2)]);
    }

    /// Button pictures and catalog icons are strips of frames side by side (disabled, at rest, pressed, under the
    /// mouse); the one at rest is the second of four or eight.
    #[test]
    fn a_button_or_item_at_rest_is_the_second_frame_of_its_strip() {
        assert_eq!(rest_frame(188, 47), (1, 4));
        assert_eq!(rest_frame(376, 47), (1, 8));
        assert_eq!(rest_frame(176, 44), (1, 4));
        assert_eq!(rest_frame(47, 47), (0, 1));
        assert_eq!(rest_frame(44, 0), (0, 1));
    }

    /// The lit tile is the item the player picked last. One brush control serves several terrain items, so an item
    /// that re-arms the HUD's own tool takes the light; a dispatch command takes it like any item. The day and night
    /// buttons arm no tool and leave the light where it is.
    #[test]
    fn the_item_picked_last_takes_the_light() {
        let day = v3d::DAY_NIGHT_BUTTONS[0].0;
        assert!(takes_light("landscape", 1, true, false), "a new tool");
        assert!(takes_light("landscape", 2, false, true), "the same brush, another item");
        assert!(takes_light(BUTTON, button::ERODE, false, true), "a terrain effect on the same brush");
        assert!(takes_light(COMMAND, CMD_DISPATCH_FIRE, true, false));
        assert!(!takes_light("lot", 3, false, false), "nothing started");
        assert!(!takes_light(BUTTON, day, false, true), "day and night arm nothing");
    }

    /// The query and bulldoze keys light while their tool is current, whoever started it.
    #[test]
    fn the_query_and_bulldoze_tools_light_their_keys() {
        let kind = |id| key_tool(id).map(|t| t.kind);
        assert_eq!(kind(CONTROL_QUERY).as_deref(), Some("query"));
        assert_eq!(kind(CONTROL_ROUTE_QUERY).as_deref(), Some("query"));
        assert_eq!(kind(CONTROL_DEMOLISH).as_deref(), Some("bulldoze"));
        assert_eq!(kind(1), None);
    }

    /// The menus stand for the classic buttons: each of their buttons opens a building menu or a catalog there.
    #[test]
    fn every_menu_group_is_a_classic_menu_button() {
        for menu in MENUS {
            assert!(["god", "mayor", "mysim"].contains(&menu.mode), "{}", menu.id);
            for g in menu.groups {
                assert!(!g.sources.is_empty(), "{}/{}", menu.id, g.id);
                for source in g.sources {
                    match *source {
                        Source::Zoning(id) => assert!(
                            v3d::zoning_menu_steps(id).iter().any(|s| matches!(s, MenuStep::Catalog { .. })),
                            "{id:#x}"
                        ),
                        Source::Landscape(id) => assert!(
                            v3d::landscape_menu_steps(id).iter().any(|s| matches!(s, MenuStep::Catalog { .. })),
                            "{id:#x}"
                        ),
                        Source::Transport(id) => assert_ne!(v3d::transport_menu_call(id).state, 0, "{id:#x}"),
                        Source::Utilities(id) => assert!(v3d::utilities_menu_call(id, || false).is_some(), "{id:#x}"),
                        Source::Civic(id) => assert!(!v3d::building_menu_set(i64::from(id)).0.is_empty(), "{id:#x}"),
                        Source::Disasters | Source::Vehicles(_) | Source::Buttons { .. } | Source::Commands(_) => {}
                    }
                }
            }
        }
        assert!(matches!(
            v3d::landscape_menu_steps(button::FLORA)[0],
            MenuStep::Catalog { kind: CatalogKind::Flora, .. }
        ));
    }
}

#[cfg(test)]
mod city_cache_tests {
    use super::*;

    #[test]
    fn another_city_drops_the_menus_kept() {
        let mut cache = Cache::default();
        assert!(cache.follow((1, false)));
        cache.stale.push((0, 0));
        assert!(!cache.follow((1, false)));
        assert!(cache.follow((1, true)), "establishing reads the menus again");
        assert_eq!(cache.stale.len(), 1);
        assert!(cache.follow((2, true)));
        assert!(cache.stale.is_empty());
    }
}
