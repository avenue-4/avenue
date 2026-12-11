//! The exhaustive crawl of the HUD's menus: every mode, build category, group and action key, in both layouts, with
//! what each click must lead to. A wrong or dead control is noted and the crawl goes on, so one run names them all.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use av_e2e::Game;
use av_iface::prelude::ctx;
use av_test::ui::{self, Btn, Op};
use avenue::ui_bridge;
use avenue_ui::{QueryNode, Rect, UiAction, UiCall};

/// Where the crawl is: one of the two layouts of the city HUD, or the region view.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Horizontal,
    Vertical,
    Region,
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Layout::Horizontal => "horizontal",
            Layout::Vertical => "vertical",
            Layout::Region => "region",
        }
    }

    /// The rail of build keys.
    fn rail(self) -> &'static str {
        match self {
            Layout::Horizontal => ".keys.build",
            Layout::Vertical => ".side-menu",
            Layout::Region => ".hanger",
        }
    }

    /// The plate that holds the demand meters and the mayor keys.
    fn dock(self) -> &'static str {
        match self {
            Layout::Horizontal => ".bar",
            Layout::Vertical => ".vdock",
            Layout::Region => ".hanger",
        }
    }

    /// The plate that lists a menu's items.
    fn catalog(self) -> &'static str {
        match self {
            Layout::Horizontal => "section.tray",
            Layout::Vertical => "section.side-cat",
            Layout::Region => ".region-pop",
        }
    }
}

/// One group of a build menu: its id and words of which at least one item's name holds one, so that an empty group
/// or one showing another group's catalog is caught.
struct Group {
    id: &'static str,
    words: &'static [&'static str],
}

const fn group(id: &'static str, words: &'static [&'static str]) -> Group {
    Group { id, words }
}

struct Menu {
    id: &'static str,
    groups: &'static [Group],
}

const MAYOR: &[Menu] = &[
    Menu {
        id: "zones",
        groups: &[
            group("residential", &["Residential"]),
            group("commercial", &["Commercial"]),
            group("industrial", &["Industr", "Agricult"]),
            group("other", &["Dezone", "De-zone", "De-Zone"]),
        ],
    },
    Menu {
        id: "transport",
        groups: &[
            group("roads", &["Road"]),
            group("highways", &["Highway"]),
            group("rail", &["Rail"]),
            group("misc", &["Bus", "Subway"]),
            group("airports", &["Air"]),
            group("seaports", &["Seaport", "Ferry", "Marina"]),
        ],
    },
    Menu {
        id: "utilities",
        groups: &[
            group("power", &["Power"]),
            group("water", &["Water"]),
            group("garbage", &["Landfill", "Recycl", "Waste", "Incinerat"]),
        ],
    },
    Menu {
        id: "civic",
        groups: &[
            group("police", &["Police", "Jail"]),
            group("fire", &["Fire"]),
            group("health", &["Clinic", "Hospital", "Medical"]),
            group("education", &["School", "College", "Library"]),
            group("parks", &["Park", "Playground", "Plaza", "Garden"]),
            group("landmarks", &["Hollywood Sign"]),
            group("rewards", &["Mayor's House"]),
        ],
    },
    Menu { id: "landscape", groups: &[group("trees", &["Tree"]), group("terrain", &["Raise Terrain"])] },
    Menu { id: "emergency", groups: &[group("dispatch", &["Dispatch"])] },
];

/// The menu only an unfounded city has.
const TERRAFORM: Menu =
    Menu { id: "terraform", groups: &[group("terraform", &["Mountain"]), group("effects", &["Erode"])] };

const GOD: &[Menu] = &[
    Menu { id: "disasters", groups: &[group("disasters", &["Fire", "Tornado", "Meteor", "Volcano"])] },
    Menu { id: "daynight", groups: &[group("day-and-night", &["Day", "Night"])] },
];

const MY_SIM: &[Menu] = &[Menu {
    id: "drive",
    groups: &[
        group("vehicles", &["Police Car"]),
        group("aircraft", &["Helicopter"]),
        group("watercraft", &["Boat"]),
        group("microphone", &["Microphone"]),
    ],
}];

/// What the crawl has verified, and what was wrong.
#[derive(Default)]
pub struct Report {
    pub failures: Vec<String>,
    /// Counts by what was verified, per layout.
    counts: BTreeMap<(&'static str, &'static str), usize>,
    /// Every item clicked and the tool it started.
    log: String,
}

impl Report {
    fn count(&mut self, layout: Layout, what: &'static str, n: usize) {
        *self.counts.entry((layout.name(), what)).or_default() += n;
    }

    /// The coverage numbers, the items clicked and the failures, as a text.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for ((layout, what), n) in &self.counts {
            let _ = writeln!(out, "{layout} {what}: {n}");
        }
        out.push_str(&self.log);
        for failure in &self.failures {
            let _ = writeln!(out, "FAIL {failure}");
        }
        out
    }
}

/// A tile of a catalog: what its click asks for.
#[derive(Clone)]
struct Item {
    kind: String,
    id: String,
    label: String,
    locked: bool,
}

fn nodes(selector: &str) -> Vec<QueryNode> {
    ui_bridge::query(selector).unwrap_or_default()
}

fn shown(selector: &str) -> usize {
    nodes(selector).iter().filter(|n| n.rect.width > 0.0 && n.rect.height > 0.0).count()
}

fn click_actions(node: &QueryNode) -> Vec<UiAction> {
    node.actions
        .iter()
        .filter_map(|a| a.strip_prefix("click="))
        .filter_map(UiAction::decode)
        .flat_map(UiAction::flatten)
        .collect()
}

/// The value a click gives the HUD's local `name`.
fn sets(node: &QueryNode, name: &str) -> Option<String> {
    click_actions(node).into_iter().find_map(|action| match action {
        UiAction::SetLocal { key, value } if key == name => value.as_str().map(str::to_owned),
        UiAction::SetLocals(pairs) => {
            pairs.iter().find(|(key, _)| key == name).and_then(|(_, value)| value.as_str().map(str::to_owned))
        }
        _ => None,
    })
}

fn item_of(node: &QueryNode) -> Option<Item> {
    click_actions(node).into_iter().find_map(|action| match action {
        UiAction::Call(UiCall::ToolSelect { kind, id }) => Some(Item {
            kind,
            id,
            label: node.text.trim().to_owned(),
            locked: node.class.split_whitespace().any(|c| c == "locked"),
        }),
        _ => None,
    })
}

/// The tools an item of this kind may start.
fn tools_for(kind: &str) -> &'static [&'static str] {
    match kind {
        "lot" => &["cSC4ViewInputControlPlaceLot"],
        "network" => {
            &["cSC4ViewInputControlNetworkTool", "cSC4ViewInputControlNetworkIntxTool", "cSC4ViewInputControlTollBooth"]
        }
        "zone" => &["cSC4ViewInputControlZone"],
        "flora" => &["cSC4ViewInputControlFlora"],
        "landscape" | "brush" | "terrain" => {
            &["cSC4ViewInputControlTerrainScrubber", "cSC4ViewInputControlLevelTerrain"]
        }
        "disaster" => &["cSC4ViewInputControlTorch", "cSC4ViewInputControlEffectDisaster"],
        "command" => &["cSC4ViewInputControlDispatch"],
        "vehicle" => &["cSC4ViewInputControlPlayerDrive", "cSC4ViewInputControlCitySituations"],
        _ => &[],
    }
}

pub struct Crawler<'g, 'r> {
    pub g: &'g Game,
    pub layout: Layout,
    pub report: &'r mut Report,
}

impl Crawler<'_, '_> {
    fn fail(&mut self, what: impl AsRef<str>) {
        let line = format!("[{}] {}", self.layout.name(), what.as_ref());
        self.report.failures.push(line);
    }

    fn check(&mut self, ok: bool, what: impl AsRef<str>) -> bool {
        if !ok {
            self.fail(what);
        }
        ok
    }

    /// Clicks the first shown element, scrolling `list` until the element is inside it: a list that scrolls down
    /// (the vertical catalog, the graphs) or across (the tray's row of tiles), as the wheel moves either. A control
    /// that is not there is a failure, not the end of the crawl.
    fn click_in(&mut self, list: Option<&str>, selector: &str) -> bool {
        // A one-column catalog of a big group is many wheel notches long.
        for _ in 0..400 {
            let Some(node) = nodes(selector).into_iter().find(|n| n.rect.width > 0.0 && n.rect.height > 0.0) else {
                self.fail(format!("no element {selector}"));
                return false;
            };
            let (x, y) = node.rect.center();
            let view = list
                .and_then(|l| nodes(l).into_iter().find(|n| n.rect.width > 0.0 && n.rect.height > 0.0))
                .map(|n| n.rect);
            let past = |v: &Rect| (y > v.y + v.height - 1.0 || x > v.x + v.width - 1.0, y < v.y + 1.0 || x < v.x + 1.0);
            if let Some(view) = view.filter(|v| past(v) != (false, false)) {
                // A notch down scrolls a list down, or a row across to the right.
                let notch = if past(&view).0 { -1.0 } else { 1.0 };
                let (lx, ly) = view.center();
                let ops = [(0, Op::Move(lx as i32, ly as i32)), (1, Op::Wheel(notch))];
                if ui::schedule(ops).and_then(|()| self.g.settle(3)).is_err() || !self.wait_still(selector) {
                    break;
                }
                continue;
            }
            let (x, y) = (x.round() as i32, y.round() as i32);
            self.g.note(format!("crawl click {selector} at {x},{y}"));
            let clicked = ui::schedule(ui::click_ops(x, y, Btn::Left)).and_then(|()| self.g.settle(4));
            return match clicked {
                Ok(()) => true,
                Err(e) => {
                    self.fail(format!("clicking {selector}: {e}"));
                    false
                }
            };
        }
        self.fail(format!("{selector} cannot be scrolled into {list:?}"));
        false
    }

    /// Waits for a gliding list to come to rest: the element is where it was a frame before.
    fn wait_still(&mut self, selector: &str) -> bool {
        let top = || nodes(selector).first().map(|n| (n.rect.x, n.rect.y));
        let mut before = top();
        for _ in 0..120 {
            if self.g.settle(1).is_err() {
                return false;
            }
            let now = top();
            if now == before {
                return true;
            }
            before = now;
        }
        false
    }

    fn click(&mut self, selector: &str) -> bool {
        self.click_in(None, selector)
    }

    /// Clicks a key of the build rail (which scrolls in the vertical layout).
    fn rail_key(&mut self, key: &str) -> bool {
        let list = (self.layout == Layout::Vertical).then_some(".side-menu .side-list");
        let selector = format!("{} [data-key={key}]", self.layout.rail());
        self.click_in(list, &selector)
    }

    pub fn set_mode(&mut self, mode: &str) {
        let button = format!(".modes button[data-mode={mode}]");
        if self.click(&button) {
            self.g.frames(5);
            let on = shown(&format!("{button}.on")) == 1 && shown(".modes button.on") == 1;
            self.check(on, format!("mode {mode}: its button is not the lit one"));
            self.report.count(self.layout, "mode buttons", 1);
        }
    }

    /// The one menu that is open, by id, must be `menu` and nothing else.
    fn assert_open(&mut self, menu: &str) -> bool {
        let catalog = self.layout.catalog();
        let mut ok = shown(catalog) == 1 && shown(&format!("{catalog}[data-menu={menu}]")) == 1;
        if self.layout == Layout::Vertical {
            ok &= shown("section.side-sub") == 1 && shown(&format!("section.side-sub[data-menu={menu}]")) == 1;
        }
        self.check(ok, format!("key {menu}: it did not open its own menu, and only that one"))
    }

    fn group_buttons(&self, menu: &str) -> String {
        match self.layout {
            Layout::Vertical => format!("section.side-sub[data-menu={menu}] button"),
            _ => format!("section.tray[data-menu={menu}] .groups button"),
        }
    }

    /// The group buttons the open menu offers, in order; the side-by-side zones tray has runs instead.
    fn offered_groups(&self, menu: &str) -> Vec<String> {
        let selector = self.group_buttons(menu);
        let key = format!("group-{menu}");
        nodes(&selector).iter().filter_map(|n| sets(n, &key)).collect()
    }

    fn items_in(&self, scope: &str) -> Vec<Item> {
        nodes(&format!("{scope} .tile")).iter().filter_map(item_of).collect()
    }

    /// Every item of the picked group: both catalogs hold them all, the vertical list down and the tray's row
    /// across, scrolled to the one a click needs.
    fn group_items(&self, menu: &str, group: &str) -> Vec<Item> {
        self.items_in(&format!("{}[data-menu={menu}] [data-group={group}]", self.layout.catalog()))
    }

    /// The list that scrolls the open menu's tiles: the vertical catalog's body, or the tray's row of tiles (the
    /// picked group's, or the zones' one row of runs).
    fn tile_list(&self, menu: &str) -> Option<String> {
        match self.layout {
            Layout::Vertical => Some("section.side-cat .cat-body".to_owned()),
            Layout::Horizontal => Some(format!("section.tray[data-menu={menu}] .tray-body .tiles")),
            Layout::Region => None,
        }
    }

    /// Picks one item and checks the tool it starts and that its tile, and no other, is lit.
    fn pick_item(&mut self, menu: &str, group: &str, item: &Item) {
        let what = format!("{menu}/{group} {} {} {:?}", item.kind, item.id, item.label);
        // Start from the query tool, so that the item's own click is what changes the tool.
        if !self.rail_key("query") {
            return;
        }
        let catalog = self.layout.catalog();
        let scope = format!("{catalog}[data-menu={menu}] [data-group={group}]");
        let tile = format!("{scope} .tile[data-item=\"{}\"]", item.id);
        let night = ctx().try_clock_24_hour().map(|c| c.get_visual_time_mode().0);
        ui_bridge::clear_calls();
        let list = self.tile_list(menu);
        if !self.click_in(list.as_deref(), &tile) {
            return;
        }
        self.g.frames(3);
        let calls = ui_bridge::recent_calls();
        self.check(
            calls.iter().filter(|c| c.name == "tool.select").count() == 1 && calls.iter().all(|c| c.wired),
            format!("{what}: calls {calls:?}"),
        );
        let tool = self.g.current_tool().unwrap_or_default();
        let _ = writeln!(self.report.log, "[{}] {what} -> {tool}", self.layout.name());
        if item.kind == "button" && menu == "daynight" {
            let now = ctx().try_clock_24_hour().map(|c| c.get_visual_time_mode().0);
            let wanted = avenue::view3_d_win::DAY_NIGHT_BUTTONS
                .iter()
                .find(|(button, _)| format!("{button:#x}") == item.id)
                .map(|(_, mode)| *mode);
            self.check(now == wanted, format!("{what}: day/night mode {night:?} -> {now:?}, want {wanted:?}"));
        } else {
            let right = item.kind == "button" || tools_for(&item.kind).contains(&tool.as_str());
            self.check(right && !tool.is_empty(), format!("{what}: started {tool:?}"));
            self.check(tool != "cSC4ViewInputControlQuery", format!("{what}: no tool of its own"));
            let lit = nodes(&format!("{catalog}[data-menu={menu}] .tile.on"));
            let lit: Vec<String> = lit.iter().filter_map(item_of).map(|i| i.id).collect();
            self.check(lit == [item.id.clone()], format!("{what}: the lit tiles are {lit:?}"));
        }
        self.report.count(self.layout, "items picked", 1);
    }

    /// Opens every menu of the mode, every group of each, and picks items of every kind in every group.
    fn menus(&mut self, mode: &str, menus: &[&Menu]) {
        let keys: Vec<String> =
            nodes(&format!("{} .key", self.layout.rail())).iter().filter_map(|n| sets(n, "cat")).collect();
        let wanted: BTreeSet<&str> = menus.iter().map(|m| m.id).collect();
        let offered: BTreeSet<&str> = keys.iter().map(String::as_str).collect();
        self.check(offered == wanted, format!("mode {mode}: build keys {offered:?}, want {wanted:?}"));
        for menu in menus {
            if shown(&format!("{}[data-menu={}]", self.layout.catalog(), menu.id)) == 0 && !self.rail_key(menu.id) {
                continue;
            }
            if !self.assert_open(menu.id) {
                continue;
            }
            self.report.count(self.layout, "categories", 1);
            self.menu_groups(menu);
            // The same key again closes the menu.
            if self.rail_key(menu.id) {
                let open = shown(self.layout.catalog()) + shown("section.side-sub");
                self.check(open == 0, format!("key {}: a second click leaves a menu open", menu.id));
            }
        }
    }

    fn menu_groups(&mut self, menu: &Menu) {
        let side_by_side = self.layout == Layout::Horizontal && menu.id == "zones";
        let wanted: Vec<&str> = menu.groups.iter().map(|g| g.id).collect();
        if side_by_side {
            let runs = shown("section.tray[data-menu=zones] .zg");
            self.check(runs == wanted.len(), format!("zones: {runs} runs, want {wanted:?}"));
        } else if wanted.len() > 1 || self.layout == Layout::Vertical {
            let offered = self.offered_groups(menu.id);
            self.check(offered == wanted, format!("{}: groups {offered:?}, want {wanted:?}", menu.id));
        }
        for group in menu.groups {
            let catalog = self.layout.catalog();
            if !side_by_side && (wanted.len() > 1 || self.layout == Layout::Vertical) {
                let button = self.group_buttons(menu.id);
                if !self.click(&format!("{button}[data-group={}]", group.id)) {
                    continue;
                }
                let lit = shown(&format!("{button}.on"));
                let right = shown(&format!("{button}[data-group={}].on", group.id));
                self.check(lit == 1 && right == 1, format!("{}/{}: its button is not lit", menu.id, group.id));
            }
            let listed = format!("{catalog}[data-menu={}] div[data-group]", menu.id);
            let here = shown(&format!("{catalog}[data-menu={}] div[data-group={}]", menu.id, group.id));
            if !self.check(
                here == 1 && (side_by_side || shown(&listed) == 1),
                format!("{}/{}: the catalog does not list this group", menu.id, group.id),
            ) {
                continue;
            }
            self.report.count(self.layout, "groups", 1);
            let items = self.group_items(menu.id, group.id);
            self.report.count(self.layout, "items listed", items.len());
            let names: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
            let _ = writeln!(self.report.log, "[{}] {}/{}: {names:?}", self.layout.name(), menu.id, group.id);
            let named = names.iter().any(|n| group.words.iter().any(|w| n.contains(w)));
            self.check(named, format!("{}/{}: none of {:?} among {names:?}", menu.id, group.id, group.words));
            // The first and the last unlocked item of every kind the group has.
            let mut picks: Vec<&Item> = Vec::new();
            let kinds: BTreeSet<&str> = items.iter().map(|i| i.kind.as_str()).collect();
            for kind in kinds {
                let mut open = items.iter().filter(|i| i.kind == kind && !i.locked);
                picks.extend(open.next());
                picks.extend(open.next_back());
            }
            for item in picks {
                self.pick_item(menu.id, group.id, item);
            }
        }
    }

    /// The query and bulldoze keys start their own tools.
    fn tool_keys(&mut self, mode: &str) {
        for (key, tool) in [("bulldoze", "cSC4ViewInputControlDemolish"), ("query", "cSC4ViewInputControlQuery")] {
            ui_bridge::clear_calls();
            if self.rail_key(key) {
                self.g.frames(3);
                let now = self.g.current_tool().unwrap_or_default();
                self.check(now == tool, format!("mode {mode}: the {key} key started {now}"));
                let rail = self.layout.rail();
                let lit = shown(&format!("{rail} [data-key={key}].on"));
                let both = shown(&format!("{rail} [data-key=query].on, {rail} [data-key=bulldoze].on"));
                self.check(lit == 1 && both == 1, format!("mode {mode}: the {key} key is not the lit tool key"));
                self.report.count(self.layout, "tool keys", 1);
            }
        }
    }

    /// The open mayor panel must be `view`, alone; none when `view` is empty.
    fn assert_panel(&mut self, view: &str, after: &str) {
        let all = shown("[data-panel]");
        let ok = if view.is_empty() { all == 0 } else { all == 1 && shown(&format!("[data-panel={view}]")) == 1 };
        let open: Vec<String> = nodes("[data-panel] .panel-title").into_iter().map(|n| n.text).collect();
        self.check(ok, format!("{after}: want the panel {view:?}, open: {open:?}"));
    }

    fn mayor_keys(&mut self, mode: &str) {
        let views: &[&str] = if mode == "mysim" {
            &["mysim", "advisors"]
        } else {
            &["advisors", "opinion", "data", "graphs", "neighbors"]
        };
        let dock = self.layout.dock();
        for view in views {
            let key = format!("{dock} .keys.mayor [data-key={view}]");
            if self.click(&key) {
                self.assert_panel(view, &format!("{mode}: key {view}"));
                self.report.count(self.layout, "action buttons", 1);
                self.click(&key);
                self.assert_panel("", &format!("{mode}: key {view} again"));
            }
        }
        if self.click(&format!("{dock} button.rci")) {
            self.assert_panel("demand", &format!("{mode}: the demand meters"));
            self.report.count(self.layout, "action buttons", 1);
            self.click("[data-panel] .panel-head .k");
            self.assert_panel("", "the panel's close key");
        }
        if self.click(".k[data-key=message-log]") {
            self.assert_panel("advisors", &format!("{mode}: the message log"));
            self.report.count(self.layout, "action buttons", 1);
            self.click(".k[data-key=message-log]");
            self.assert_panel("", "the message log again");
        }
    }

    /// The controls inside the mayor panels.
    fn panels(&mut self) {
        let dock = self.layout.dock();
        let key = |view: &str| format!("{dock} .keys.mayor [data-key={view}]");

        // Every data view paints its own view in the game: the map block's picker then names it.
        if self.click(&key("data")) {
            let views: Vec<(String, String)> = nodes("[data-panel=data] .pick button")
                .iter()
                .filter_map(|n| {
                    click_actions(n).into_iter().find_map(|a| match a {
                        UiAction::Call(UiCall::MapDataView(id)) => Some((id, n.text.trim().to_owned())),
                        _ => None,
                    })
                })
                .collect();
            self.check(views.len() == 16, format!("{} data views, want 16", views.len()));
            for (id, label) in &views {
                if self.click(&format!("[data-panel=data] button[data-view-id={id}]")) {
                    self.g.frames(3);
                    let named = shown(&format!(".map-view[title=\"Map view: {label}\"]"));
                    let lit = shown(&format!("[data-panel=data] button[data-view-id={id}].on"));
                    self.check(named == 1 && lit == 1, format!("data view {id}: not the one the map shows"));
                    self.report.count(self.layout, "panel controls", 1);
                    self.click(&format!("[data-panel=data] button[data-view-id={id}]"));
                    self.g.frames(3);
                    let off = shown(".map-view[title=\"Map view: City\"]");
                    self.check(off == 1, format!("data view {id}: a second click leaves a view painted"));
                }
            }
            self.click(&key("data"));
        }

        // The map block's own picker.
        let ids: Vec<String> = views_of_map_pop(self);
        for id in ids {
            if self.click(".map-view") && self.click(&format!(".map-pop button[data-view-id={id}]")) {
                self.g.frames(3);
                self.check(shown(".map-pop") == 0, format!("map picker {id}: the list stays open"));
                if self.click(".map-view") {
                    let lit = shown(&format!(".map-pop button[data-view-id={id}].on"));
                    self.check(lit == 1, format!("map picker {id}: not the painted view"));
                    self.report.count(self.layout, "panel controls", 1);
                    self.click(".map-pop .pick button:first-child");
                }
            }
        }

        if self.click(&key("graphs")) {
            let graphs: Vec<String> =
                nodes("[data-panel=graphs] .pick button").iter().filter_map(|n| sets(n, "graph")).collect();
            self.check(!graphs.is_empty(), "no graphs");
            for id in graphs {
                let list = Some("[data-panel=graphs] .panel-body");
                if self.click_in(list, &format!("[data-panel=graphs] .pick button[data-graph={id}]")) {
                    let drawn = shown(&format!("[data-panel=graphs] .plotbox[data-graph={id}]"));
                    self.check(drawn == 1 && shown(".plotbox") == 1, format!("graph {id}: another is drawn"));
                    self.report.count(self.layout, "panel controls", 1);
                }
            }
            self.click(&key("graphs"));
        }

        if self.click(&key("advisors")) {
            for role in ["finance", "utilities", "safety", "health", "transport", "environment", "assistant"] {
                if self.click(&format!("button.adv[data-advisor={role}]")) {
                    let lit = shown(&format!("button.adv[data-advisor={role}].on"));
                    self.check(lit == 1 && shown("button.adv.on") == 1, format!("advisor {role}: not picked"));
                    self.report.count(self.layout, "panel controls", 1);
                }
            }
            self.click(&key("advisors"));
        }
    }

    fn budget(&mut self) {
        let key = format!("{} .keys.mayor [data-key=budget]", self.layout.dock());
        if !self.click(&key) {
            return;
        }
        self.check(shown(".budget") == 1 && shown(".scrim") == 0, "the budget key did not open the budget");
        self.report.count(self.layout, "action buttons", 1);
        for (tab, page) in
            [("taxes", ".budget .grid.taxes"), ("services", ".budget .grid.services"), ("loans", ".budget .grid.loans")]
        {
            if self.click(&format!(".budget [data-tab={tab}]")) {
                let grids = shown(".budget .pages .grid");
                self.check(shown(page) == 1 && grids == 1, format!("budget tab {tab}: not its page"));
                self.report.count(self.layout, "panel controls", 1);
            }
        }
        self.click(".budget [data-tab=overview]");
        self.check(shown(".budget .grid.taxes") == 1 && shown(".budget .grid.services") == 1, "budget overview");
        // "Ask advisors about the budget" leaves the budget for the finance advisor.
        if self.click(".budget button.ask") {
            self.check(shown(".budget") == 0, "ask advisors: the budget window stays over the advisors");
            self.assert_panel("advisors", "ask advisors about the budget");
            let finance = shown("button.adv[data-advisor=finance].on");
            self.check(finance == 1, "ask advisors about the budget: another advisor speaks");
            self.report.count(self.layout, "panel controls", 1);
            self.click("[data-panel] .panel-head .k");
        }
        if shown(".budget") == 1 {
            self.click(".budget .win-close");
        }
        self.check(shown(".budget") == 0, "the budget does not close");
    }

    fn options_and_dialogs(&mut self) {
        let options = ".k[data-key=options]";
        let entry = |nth: u8| format!(".options-pop button:nth-child({nth})");
        // Game options and its tabs.
        if self.click(options) && self.click(&entry(3)) {
            self.check(shown(".win.options") == 1, "Game options did not open the options");
            for tab in ["audio", "game", "display"] {
                if self.click(&format!(".options [data-tab={tab}]")) {
                    let lit = shown(&format!(".options [data-tab={tab}].on"));
                    self.check(lit == 1, format!("options tab {tab}: not lit"));
                    self.report.count(self.layout, "panel controls", 1);
                }
            }
            self.click(".options .win-close");
            self.check(shown(".options") == 0, "the options do not close");
            self.report.count(self.layout, "action buttons", 1);
        }
        for (nth, name) in [(4, "exit"), (5, "quit")] {
            if self.click(options) && self.click(&entry(nth)) {
                let right = shown(&format!(".dialog[data-dialog={name}], [data-win={name}]"));
                let titles: Vec<String> = nodes(".scrim").into_iter().map(|n| n.text).collect();
                let wanted = if name == "exit" { "Exit to the region?" } else { "Quit Avenue?" };
                self.check(
                    titles.len() == 1 && titles[0].contains(wanted),
                    format!("options entry {name}: dialogs {titles:?} ({right})"),
                );
                self.click(".scrim .win-foot .btn");
                self.check(shown(".scrim") == 0 && self.g.in_city(), format!("{name}: Stay did not stay"));
                self.report.count(self.layout, "action buttons", 1);
            }
        }
        for (nth, name) in [(1, "save"), (2, "snapshot")] {
            if self.click(options) {
                ui_bridge::clear_calls();
                if self.click(&entry(nth)) {
                    self.g.frames(5);
                    let calls = ui_bridge::recent_calls();
                    let one = calls.len() == 1 && calls[0].name == "game.command" && calls[0].wired;
                    self.check(one, format!("options entry {name}: calls {calls:?}"));
                    self.check(shown(".options-pop") == 0 && shown(".scrim") == 0, format!("{name}: left open"));
                    self.report.count(self.layout, "action buttons", 1);
                }
            }
        }
    }

    /// Speed, camera, day and night, radio and hiding the console.
    fn strip_and_map_keys(&mut self) {
        for speed in [1, 2, 3, 0] {
            if self.click(&format!("button[data-speed=\"{speed}\"]")) {
                self.g.frames(3);
                let lit = shown(&format!("button[data-speed=\"{speed}\"].on"));
                self.check(
                    self.g.paused() == (speed == 0) && lit == 1,
                    format!("speed {speed}: paused {}, speed {:?}", self.g.paused(), self.g.speed()),
                );
                self.report.count(self.layout, "action buttons", 1);
            }
        }
        let pips = || shown(".map-pips b.on");
        let before = pips();
        if self.click("[data-cam=zoom-in]") {
            self.g.frames(10);
            let zoomed = pips();
            self.check(zoomed == before + 1 || before == 6, format!("zoom in: pips {before} -> {zoomed}"));
            self.click("[data-cam=zoom-out]");
            self.g.frames(10);
            self.check(pips() == before || before == 6, format!("zoom out: pips {zoomed} -> {}", pips()));
            self.report.count(self.layout, "action buttons", 2);
        }
        for turn in ["rotate-ccw", "rotate-cw"] {
            ui_bridge::clear_calls();
            if self.click(&format!("[data-cam={turn}]")) {
                self.g.frames(10);
                let calls = ui_bridge::recent_calls();
                self.check(calls.len() == 1 && calls[0].wired, format!("{turn}: calls {calls:?}"));
                self.report.count(self.layout, "action buttons", 1);
            }
        }
        let mode = || ctx().try_clock_24_hour().map(|c| c.get_visual_time_mode().0);
        let before = mode();
        if self.click(".k[data-key=day-night]") {
            self.g.frames(3);
            self.check(mode() != before, format!("the day and night key left the mode at {before:?}"));
            self.click(".k[data-key=day-night]");
            self.click(".k[data-key=day-night]");
            self.report.count(self.layout, "action buttons", 1);
        }
        for radio in ["radio-toggle", "radio-toggle", "radio-next"] {
            ui_bridge::clear_calls();
            if self.click(&format!(".k[data-key={radio}]")) {
                let calls = ui_bridge::recent_calls();
                self.check(calls.len() == 1 && calls[0].wired, format!("{radio}: calls {calls:?}"));
                self.report.count(self.layout, "action buttons", 1);
            }
        }
        if self.click(".k[data-key=hide]") {
            let left = shown(".mapblock") + shown(self.layout.rail());
            self.check(left == 0 && shown(".unhide") == 1, "hide: the console stays");
            self.click(".unhide .k");
            self.check(shown(".mapblock") == 1 && shown(".unhide") == 0, "show: the console does not come back");
            self.report.count(self.layout, "action buttons", 2);
        }
    }

    /// One question or window of the region: it opens alone, shows its title, and the control closes it again.
    fn region_dialog(&mut self, open: &[&str], title: &str, close: &str) {
        for step in open {
            if !self.click(step) {
                return;
            }
        }
        let scrims: Vec<String> = nodes(".scrim").into_iter().map(|n| n.text).collect();
        self.check(scrims.len() == 1 && scrims[0].contains(title), format!("{open:?}: want {title:?}, got {scrims:?}"));
        self.click(close);
        self.check(shown(".scrim") == 0, format!("{title}: {close} does not close it"));
        self.report.count(self.layout, "action buttons", 1);
    }

    /// A key that makes exactly one wired call.
    fn one_call(&mut self, selector: &str, name: &str) {
        ui_bridge::clear_calls();
        if self.click(selector) {
            self.g.frames(5);
            let calls = ui_bridge::recent_calls();
            let one = calls.len() == 1 && calls[0].name == name && calls[0].wired;
            self.check(one, format!("{selector}: calls {calls:?}, want one wired {name}"));
            self.report.count(self.layout, "action buttons", 1);
        }
    }

    /// The region view's keys, lists, questions and city card. The answers that would create or destroy a region or
    /// a city are not given.
    pub fn region(&mut self) {
        let key = |name: &str| format!(".hanger [data-key={name}]");
        self.one_call(&key("save"), "region.act");
        self.check(shown(".saved") == 1, "save: no confirmation");
        for toggle in ["names", "borders"] {
            let on = || shown(&format!(".hanger [data-key={toggle}].on"));
            let before = on();
            self.one_call(&key(toggle), "region.act");
            let tags = shown(".tag");
            self.check(on() != before, format!("{toggle}: the key did not toggle"));
            if toggle == "names" {
                self.check((tags > 0) == (on() == 1), format!("names {}: {tags} tags", on()));
            }
            self.one_call(&key(toggle), "region.act");
            self.check(on() == before, format!("{toggle}: the key did not toggle back"));
        }
        for radio in ["radio-toggle", "radio-toggle", "radio-next"] {
            self.one_call(&format!(".k[data-key={radio}]"), "game.command");
        }
        if self.click(&key("options")) {
            self.check(shown(".win.options") == 1 && shown(".dialog") == 0, "the options key did not open options");
            for tab in ["audio", "game", "display"] {
                if self.click(&format!(".options [data-tab={tab}]")) {
                    let lit = shown(&format!(".options [data-tab={tab}].on"));
                    self.check(lit == 1, format!("options tab {tab}: not lit"));
                    self.report.count(self.layout, "panel controls", 1);
                }
            }
            self.click(".options .win-close");
            self.check(shown(".options") == 0, "the options do not close");
            self.report.count(self.layout, "action buttons", 1);
        }
        self.region_dialog(&[&key("quit")], "Quit Avenue?", ".scrim .win-foot .btn");
        let region = key("region");
        self.region_dialog(&[&region, "[data-key=new-region]"], "New region", ".scrim .win-foot .btn");
        if self.click(&region) {
            let delete = shown("[data-key=delete-region]");
            self.click(&region);
            if delete == 1 {
                self.region_dialog(&[&region, "[data-key=delete-region]"], "Delete ", ".scrim .win-foot .btn");
            }
        }
        // Each listed region opens that region.
        if self.click(&region) {
            let listed: Vec<(String, String)> = nodes(".region-pop [data-region]")
                .iter()
                .filter_map(|n| {
                    click_actions(n).into_iter().find_map(|a| match a {
                        UiAction::Call(UiCall::RegionAct { id, .. }) => Some((id, n.text.clone())),
                        _ => None,
                    })
                })
                .collect();
            let current = nodes(".region-pop [data-region].on").first().map(|n| n.text.clone()).unwrap_or_default();
            self.click(&region);
            let back = listed.iter().find(|(_, text)| *text == current).map(|(id, _)| id.clone());
            let mut order: Vec<&(String, String)> =
                listed.iter().filter(|(_, text)| *text != current).take(2).collect();
            order.extend(listed.iter().find(|(id, _)| Some(id) == back.as_ref()));
            for (id, text) in order {
                if shown(".region-pop") == 0 {
                    self.click(&region);
                }
                if self.click(&format!(".region-pop [data-region=\"{id}\"]")) {
                    self.g.frames(20);
                    let title = nodes(".s-region b").first().map(|n| n.text.clone()).unwrap_or_default();
                    self.check(
                        !title.is_empty() && text.starts_with(&title),
                        format!("region {text:?}: shows {title:?}"),
                    );
                    self.report.count(self.layout, "regions opened", 1);
                }
            }
            if shown(".region-pop") == 1 {
                self.click(&region);
            }
        }
        // A city's tag picks that city; its card closes again.
        let tags: Vec<(String, String)> = nodes(".tag")
            .iter()
            .filter(|n| n.rect.y > 150.0 && n.rect.y < 600.0 && n.rect.x > 0.0 && n.rect.x < 900.0)
            .filter_map(|n| {
                click_actions(n).into_iter().find_map(|a| match a {
                    UiAction::Call(UiCall::RegionAct { id, .. }) => Some((id, n.text.clone())),
                    _ => None,
                })
            })
            .collect();
        if let Some((id, text)) = tags.first() {
            if self.click(&format!(".tag[data-city=\"{id}\"] .plate")) {
                self.g.frames(5);
                let name = nodes(".card-pin .q-title b").first().map(|n| n.text.clone()).unwrap_or_default();
                self.check(!name.is_empty() && text.starts_with(&name), format!("tag {text:?}: card of {name:?}"));
                self.one_call("[data-key=unpick]", "region.act");
                self.check(shown(".card-pin .q-title") == 0, "unpick: the card stays");
            }
        } else {
            self.fail("no city tag to pick");
        }
    }

    /// The God menus of a city not yet founded, terraform tools included.
    pub fn unfounded_city(&mut self) {
        self.set_mode("god");
        let menus: Vec<&Menu> = std::iter::once(&TERRAFORM).chain(GOD).collect();
        self.menus("god", &menus);
    }

    /// The whole HUD of a founded city in this layout.
    pub fn city(&mut self) {
        for (mode, menus) in [("god", GOD), ("mysim", MY_SIM), ("mayor", MAYOR)] {
            self.set_mode(mode);
            self.menus(mode, &menus.iter().collect::<Vec<_>>());
            self.tool_keys(mode);
            self.mayor_keys(mode);
        }
        self.panels();
        self.budget();
        self.options_and_dialogs();
        self.strip_and_map_keys();
    }
}

fn views_of_map_pop(crawler: &mut Crawler<'_, '_>) -> Vec<String> {
    if !crawler.click(".map-view") {
        return Vec::new();
    }
    let ids = nodes(".map-pop button")
        .iter()
        .filter_map(|n| {
            click_actions(n).into_iter().find_map(|a| match a {
                UiAction::Call(UiCall::MapDataView(id)) if id != "none" => Some(id),
                _ => None,
            })
        })
        .collect();
    crawler.click(".map-view");
    ids
}
