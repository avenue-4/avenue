//! The query tool's card (`queryTarget`): what the game's query dialog shows for the clicked building, zone or
//! neighbour connection, pinned to the clicked thing.
//!
//! With the HUD on, the query tool opens no dialog window: it keeps a query card instead
//! ([`ViewInputControlQuery::query_card`]), the dialog's layout and what it is about. The card is built from what
//! the dialog is built from:
//! - the rows: the dialog's UI script, run through the game's script interpreter into a description (no window is
//!   created); a label is the script's caption string (else its caption), and each value goes with the label on its
//!   line;
//! - the values: the dialog's own value functions (its control value table, or the cell dialogs' function) writing
//!   into a value sheet, detached text, meter, edit, slider and button objects with the layout's ids that never join
//!   the window tree; they run when the card opens and again whenever the game refreshes the dialog's values;
//! - over a building, the building's name, its zone kind and wealth class (the query tip's line) and its most
//!   pressing headline, from the same building and lot getters the query tip uses;
//! - the point the card stands on: the queried building, or the zone or connection cell, projected on the screen.
//!
//! `query.close` (and a tool cancel while the card is up) ends the card through the query tool.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{BuildingOccupant_PurposeType, BuildingOccupant_WealthType, OccupantInterface};
use av_win::{WinInterface, WinRef};
use avenue_ui::state::{QueryRow, QueryTarget};
use avenue_ui::{UiCall, UiStateSnapshot};
use framework::cast::*;
use framework::variant::VariantValue;
use script::ui::{UIScriptService, WinProp, WinTree};

use crate::iface::ResourceKey;
use crate::view_input_control_query::{
    CellInfo, PARAM_PERFORMANCE_METER, QUERY_DIALOG_GROUP, QUERY_TEXT_GROUP, QueryCard, QueryCardSubject,
    SIMOLEON_SYMBOL, ViewInputControlQuery, call_control_value, safe_get_altitude, tip_developer_text_08,
    zone_has_query_dialog_21d,
};
use crate::view3_d_win::View3DWin;

/// The dialog control the game writes the building's name into.
const NAME_CONTROL: u32 = 0x1000;
/// The dialog control that shows a grown building's wealth as one to three simoleon signs.
const WEALTH_METER: u32 = 0x1053;
/// The controls the game fills with a value carry this bit in their id.
const VALUE_BIT: u32 = 0x1000;
/// The id of a query dialog's top window; its caption is the dialog's.
const DIALOG_ID: u32 = 0x1000_0005;

/// The query tip's building categories, which name its zone texts.
const CATEGORY_RESIDENTIAL: u32 = 0x1000;
const CATEGORY_COMMERCIAL: u32 = 0x1001;
const CATEGORY_INDUSTRIAL: u32 = 0x1002;

// The pinned card's size, in logical pixels, as the theme lays it out: half its width, the gap from its bottom
// edge down to the point (the tail), the plate without rows, and one row.
const CARD_HALF_WIDTH: f32 = 160.0;
const CARD_GAP: f32 = 70.0;
const CARD_BASE: f32 = 140.0;
const CARD_ROW: f32 = 23.0;
/// The room kept free above the pinned card.
const CARD_MARGIN: f32 = 12.0;

/// What a window of a dialog's layout is, by the interface its script gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A static text: a label, or a value the game writes.
    Text,
    /// The name's edit field.
    Edit,
    /// A picture: a meter the game fills, the wealth signs, or decoration.
    Picture,
    /// A funding slider.
    Slider,
    /// A button.
    Button,
    /// A frame, a rule or another container.
    Other,
}

/// The kind of a window whose script interface is `iid`.
fn kind_of(iid: u32) -> Kind {
    match iid {
        av_win::ids::IID_IGZWINTEXT => Kind::Text,
        av_win::ids::IID_IGZWINTEXTEDIT => Kind::Edit,
        av_win::ids::IID_IGZWINBMP => Kind::Picture,
        av_win::ids::IID_IGZWINSLIDER => Kind::Slider,
        av_win::ids::IID_IGZWINBTN => Kind::Button,
        _ => Kind::Other,
    }
}

/// One window of a dialog's layout, as its UI script describes it.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: u32,
    kind: Kind,
    /// The script's text: its caption string, else its caption.
    caption: String,
    /// The window's place in the dialog, in pixels from the dialog's top left corner.
    left: i32,
    top: i32,
    bottom: i32,
    /// Whether the script shows the window.
    visible: bool,
    /// The item of the window's parent.
    parent: Option<usize>,
}

/// One readable control of a dialog and where it is, in pixels.
#[derive(Clone, Debug, PartialEq)]
struct Control {
    id: u32,
    shows: Shows,
    left: i32,
    top: i32,
    bottom: i32,
}

/// What a control shows.
#[derive(Clone, Debug, PartialEq)]
enum Shows {
    /// A label, or a value the game wrote.
    Text(String),
    /// A meter, filled to a level 0..=1.
    Meter(f32),
}

impl Control {
    fn text(&self) -> Option<&str> {
        match &self.shows {
            Shows::Text(text) => Some(text.trim()),
            Shows::Meter(_) => None,
        }
    }
}

/// What the card shows of a building, from the same getters the query tip uses.
#[derive(Clone, Debug, Default, PartialEq)]
struct Building {
    name: String,
    /// `res`, `com` or `ind` for a grown building, `building` otherwise.
    kind: &'static str,
    /// The zone and wealth class ("Low Wealth Residential").
    sub: String,
    /// The building's most pressing headline.
    status: String,
    /// The wealth class, 1..=3; 0 when the building has none.
    wealth: u32,
}

// ---- Pure conversions -----------------------------------------------------------------------------------------------

/// The windows of a layout the script interpreter described, in the script's order, with their place in the dialog
/// and their text; `strings` loads a caption string (group, instance).
fn items_of(tree: &WinTree, strings: &dyn Fn(u32, u32) -> Option<String>) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut index = BTreeMap::new();
    // A window whose script names no interface has its class's.
    let class_interfaces = script::ui::legacy_control::clsid_to_iid_map();
    for (_, w) in tree.walk() {
        let desc = tree.win(w);
        let parent = desc.parent.and_then(|p| index.get(&p).copied());
        let (origin_left, origin_top) = parent.map_or((0, 0), |p: usize| (items[p].left, items[p].top));
        let (left, top, height) = match (desc.area, desc.position, desc.size) {
            (Some([l, t, _, b]), _, _) => (l, t, b - t),
            (None, position, size) => {
                let (x, y) = position.unwrap_or_default();
                (x, y, size.map_or(0, |(_, h)| h))
            }
        };
        let iid = match desc.props.get(&script::ids::WINPROP_IID) {
            Some(WinProp::Variant(VariantValue::Uint32(iid))) => *iid,
            _ => class_interfaces.get(&desc.clsid).copied().unwrap_or_default(),
        };
        let caption_string = match desc.props.get(&script::ids::WINPROP_CAPTION_RES) {
            Some(WinProp::Bytes(b)) if b.len() == 8 => {
                let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                (word(0) != 0 || word(4) != 0).then(|| strings(word(0), word(4))).flatten()
            }
            _ => None,
        };
        let caption = caption_string.or_else(|| desc.caption.clone()).unwrap_or_default();
        let top = origin_top + top;
        index.insert(w, items.len());
        items.push(Item {
            id: desc.id,
            kind: kind_of(iid),
            caption,
            left: origin_left + left,
            top,
            bottom: top + height,
            visible: desc.flags & av_win::flags::VISIBLE != 0,
            parent,
        });
    }
    items
}

/// Whether an item shows: it and every window above it are visible; `own` tells an item's own visibility.
fn shown(items: &[Item], i: usize, own: &dyn Fn(usize) -> bool) -> bool {
    let mut at = Some(i);
    while let Some(i) = at {
        if !own(i) {
            return false;
        }
        at = items[i].parent;
    }
    true
}

/// Whether the game fills the control with a value (its name excepted).
fn is_value(id: u32) -> bool {
    id < 0x1_0000 && id & VALUE_BIT != 0 && id != NAME_CONTROL
}

/// Whether two controls stand on the same line: the middle of one is within the other's height.
fn same_line(a: &Control, b: &Control) -> bool {
    let within = |c: &Control, middle2: i32| (c.top * 2..=c.bottom * 2).contains(&middle2);
    within(a, b.top + b.bottom) || within(b, a.top + a.bottom)
}

/// A meter's level as the card shows it, in hundredths.
fn level_of(value: f32) -> f32 {
    (value.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

/// The dialog's rows, top to bottom: each label with the value on its line to its right. A label without a value
/// (a heading) is a row of its own; so is a value without a label.
fn rows_of(controls: &[Control]) -> Vec<QueryRow> {
    let values: Vec<&Control> = controls.iter().filter(|c| is_value(c.id)).collect();
    let mut taken = vec![false; values.len()];
    let mut rows: Vec<(i32, i32, QueryRow)> = Vec::new();
    let labels = controls.iter().filter(|c| !is_value(c.id) && c.id != NAME_CONTROL);
    for label in labels {
        let Some(text) = label.text().filter(|t| !t.is_empty()) else { continue };
        let mut row = QueryRow { label: text.to_owned(), ..QueryRow::default() };
        let value = values
            .iter()
            .enumerate()
            .filter(|(i, v)| !taken[*i] && v.left > label.left && same_line(label, v))
            .min_by_key(|(_, v)| v.left);
        if let Some((i, value)) = value {
            taken[i] = true;
            fill(&mut row, value);
        }
        rows.push((label.top, label.left, row));
    }
    for (value, _) in values.iter().zip(&taken).filter(|(_, taken)| !**taken) {
        let mut row = QueryRow::default();
        fill(&mut row, value);
        if !row.value.is_empty() || row.level.is_some() {
            rows.push((value.top, value.left, row));
        }
    }
    rows.sort_by_key(|(top, left, _)| (*top, *left));
    rows.into_iter().map(|(_, _, row)| row).collect()
}

fn fill(row: &mut QueryRow, value: &Control) {
    match &value.shows {
        Shows::Text(text) => text.trim().clone_into(&mut row.value),
        Shows::Meter(level) => row.level = Some(level_of(*level)),
    }
}

/// The card's title: the building's name, else the name the dialog shows, else the dialog's caption, else its
/// first line when that line is a heading (which then leaves the rows).
fn title_of(names: [&str; 3], rows: &mut Vec<QueryRow>) -> String {
    if let Some(name) = names.iter().map(|n| n.trim()).find(|n| !n.is_empty()) {
        return name.to_owned();
    }
    let heading = rows.first().is_some_and(|r| r.value.is_empty() && r.level.is_none());
    if heading { rows.remove(0).label } else { String::new() }
}

/// A wealth class as the classic dialog draws it: one simoleon sign per class.
fn wealth_signs(wealth: u32) -> String {
    SIMOLEON_SYMBOL.repeat(usize::try_from(wealth.min(3)).unwrap_or_default())
}

/// The card's zone kind and the query tip's category of a grown building's developer type.
fn developer_kind(developer: u32) -> Option<(&'static str, u32)> {
    match developer >> 12 {
        1 => Some(("res", CATEGORY_RESIDENTIAL)),
        3 => Some(("com", CATEGORY_COMMERCIAL)),
        4 => Some(("ind", CATEGORY_INDUSTRIAL)),
        _ => None,
    }
}

/// The first of the building's headlines (the game lists the most pressing first, one a line).
fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_owned()
}

/// Where the card stands: the queried thing's point on the screen, in whole pixels, when the card pinned above it
/// fits on the screen; otherwise (0, 0), which docks the card at the top right.
fn pin(point: Option<(f32, f32)>, rows: usize, screen: (f32, f32)) -> (f32, f32) {
    let Some((x, y)) = point else { return (0.0, 0.0) };
    let above = CARD_GAP + CARD_BASE + CARD_ROW * rows.to_f32_lossy() + CARD_MARGIN;
    let fits = x >= CARD_HALF_WIDTH && x <= screen.0 - CARD_HALF_WIDTH && y >= above && y <= screen.1;
    if fits { (x.round(), y.round()) } else { (0.0, 0.0) }
}

/// The card's kind for a dialog opened on a cell: a zone's (airport, seaport, landfill) or a neighbour connection's.
/// `zone` is the cell's zone, `None` for a cell past the city's edge (a neighbour connection's far side).
fn cell_kind(zone: Option<u32>) -> &'static str {
    if zone.is_some_and(zone_has_query_dialog_21d) { "zone" } else { "network" }
}

// ---- The layout and the value sheet ----------------------------------------------------------------------------------

/// The script service's view of the resource manager: the layout's bytes.
struct Layouts(Rc<dyn crate::iface::PersistResourceManagerInterface>);

impl script::ui::ScriptResources for Layouts {
    fn exists(&self, key: &ResourceKey) -> bool {
        self.0.test_for_key(key)
    }
    fn load(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        self.0.get_resource_data(key)
    }
}

/// The dialog layout `instance`: its UI script, run through the game's script interpreter into a description. The
/// captions load as the script host loads them (the caption string's text resource).
fn layout(instance: u32) -> Option<Vec<Item>> {
    let rm = crate::sl::rm()?;
    let key = ResourceKey { type_id: 0, group_id: QUERY_DIALOG_GROUP, instance_id: instance };
    let mut tree = WinTree::new();
    let mut service = UIScriptService::new();
    service.init();
    service.set_legacy_parent(None);
    service.execute_script_resource(&mut tree, &Layouts(rm.clone()), &key)?;
    let strings = |group: u32, instance: u32| {
        let key = ResourceKey { type_id: crate::sl::TYPE_LTEXT, group_id: group, instance_id: instance };
        rm.get_resource_data(&key).and_then(|b| av_win::script_props::ltext_from_bytes(&b))
    };
    Some(items_of(&tree, &strings))
}

/// The objects the dialog's value functions write into: one detached control per layout window with an id, of the
/// window's kind, starting with the script's text and visibility. They sit under a sheet whose parent stands for the
/// dialog (a value function may look up its neighbours there), and none of them joins the window tree.
struct Sheet {
    sheet: WinRef,
    /// The control of each item; `None` for an item without an id.
    controls: Vec<Option<WinRef>>,
    _dialog: WinRef,
}

impl Sheet {
    fn new(items: &[Item]) -> Sheet {
        let dialog: WinRef = av_win::win::new_gzwin();
        let sheet: WinRef = av_win::win::new_gzwin();
        dialog.child_add(&sheet);
        let controls = items
            .iter()
            .map(|item| {
                if item.id == 0 {
                    return None;
                }
                let control: WinRef = match item.kind {
                    Kind::Text => av_win::controls::text::new_text(),
                    Kind::Edit => av_win::controls::text_edit::new_text_edit(0),
                    Kind::Picture => av_win::controls::bmp::WinBMP::new(),
                    Kind::Slider => av_win::controls::slider::WinSlider::new(),
                    Kind::Button => av_win::controls::btn::WinBtn::new(),
                    Kind::Other => av_win::win::new_gzwin(),
                };
                control.set_id(item.id);
                control.set_caption(&item.caption);
                control.set_flag(av_win::flags::VISIBLE, item.visible);
                sheet.child_add(&control);
                Some(control)
            })
            .collect();
        Sheet { sheet, controls, _dialog: dialog }
    }

    /// Runs the dialog's value functions for the card's subject. The first pass sets every control, as the dialog
    /// does when it opens; a refresh leaves the edit field and the buttons alone, as the dialog's refresh does.
    fn fill(&self, items: &[Item], subject: &QueryCardSubject, first: bool) {
        let win: &dyn WinInterface = &*self.sheet;
        for item in items.iter().filter(|i| i.id != 0) {
            if !first && matches!(item.kind, Kind::Edit | Kind::Button) {
                continue;
            }
            match subject {
                QueryCardSubject::Occupant(occupant) => {
                    call_control_value(Some(win), item.id, true, Some(occupant));
                }
                QueryCardSubject::Cells(cells) => {
                    for cell in cells {
                        ViewInputControlQuery::set_or_get_control_value(win, item.id, true, cell);
                    }
                }
            }
        }
    }

    /// The controls the dialog would show, with what the game wrote into them.
    fn controls(&self, items: &[Item]) -> Vec<Control> {
        let own = |i: usize| self.controls[i].as_ref().map_or(items[i].visible, |c| c.is_visible());
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            if !shown(items, i, &own) {
                continue;
            }
            let control = self.controls[i].as_ref();
            let shows = match item.kind {
                Kind::Text => Some(Shows::Text(control.map_or_else(|| item.caption.clone(), |c| c.get_caption()))),
                Kind::Edit => ViewInputControlQuery::edit_control_text(Some(&*self.sheet), item.id)
                    .map(|(text, _)| Shows::Text(text.as_str().to_owned())),
                // A picture the game fills (the wealth signs) is a value with nothing to read but its place.
                Kind::Picture => control
                    .and_then(meter_of)
                    .map(Shows::Meter)
                    .or_else(|| is_value(item.id).then(|| Shows::Text(String::new()))),
                Kind::Slider | Kind::Button | Kind::Other => None,
            };
            if let Some(shows) = shows {
                out.push(Control { id: item.id, shows, left: item.left, top: item.top, bottom: item.bottom });
            }
        }
        out
    }
}

/// The level the game set on a meter.
fn meter_of(window: &WinRef) -> Option<f32> {
    let value = window.get_param(PARAM_PERFORMANCE_METER)?;
    let level = match &*value.borrow() {
        VariantValue::Float32(level) => Some(*level),
        _ => None,
    };
    level
}

// ---- State kept between frames ---------------------------------------------------------------------------------------

/// The card shown, with what it was built from.
struct Open {
    /// The query card it stands for.
    query: QueryCard,
    /// The city view it was opened in.
    view: u64,
    items: Vec<Item>,
    sheet: Sheet,
    /// The card, without its point.
    card: QueryTarget,
    /// Where the queried thing stands in the world.
    anchor: Option<[f32; 3]>,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// Whether two query cards are the same query: the same layout about the same thing.
fn same_query(a: &QueryCard, b: &QueryCard) -> bool {
    a.layout == b.layout
        && match (&a.subject, &b.subject) {
            (QueryCardSubject::Occupant(a), QueryCardSubject::Occupant(b)) => {
                std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
            }
            (QueryCardSubject::Cells(a), QueryCardSubject::Cells(b)) => a == b,
            _ => false,
        }
}

/// Fills this area's fields of the HUD's state. Runs every frame: keep it cheap (the card is built when the query
/// opens and again when the game refreshes the dialog's values).
pub(super) fn read(view: &View3DWin, snap: &mut UiStateSnapshot) {
    let Some(query) = ViewInputControlQuery::query_card() else {
        OPEN.set(None);
        return;
    };
    let here = view.as_igz_win().map_or(0, |w| w.win().handle());
    let open = OPEN.with_borrow(|o| o.as_ref().map(|o| (same_query(&o.query, &query), o.query.revision, o.view)));
    match open {
        // A card left open in another city view is over.
        Some((_, _, opened_in)) if opened_in != here => {
            ViewInputControlQuery::end_query_card();
            OPEN.set(None);
            return;
        }
        Some((true, revision, _)) if revision == query.revision => {}
        Some((true, _, _)) => OPEN.with_borrow_mut(|o| {
            if let Some(o) = o {
                o.sheet.fill(&o.items, &query.subject, false);
                o.card = card_of(&o.sheet, &o.items, &query.subject);
                o.query.revision = query.revision;
            }
        }),
        _ => {
            let open = open_card(query, here);
            // A layout that does not load opens no dialog in the classic game either: the query ends.
            if open.is_none() {
                ViewInputControlQuery::end_query_card();
            }
            OPEN.set(open);
        }
    }
    let screen = (view.get_w().to_f32_lossy(), view.get_h().to_f32_lossy());
    snap.query_target = OPEN.with_borrow(|o| {
        o.as_ref().map(|o| {
            let mut card = o.card.clone();
            (card.x, card.y) = pin(o.anchor.and_then(on_screen), card.rows.len(), screen);
            card
        })
    });
}

/// Builds the card of a query that just opened.
fn open_card(query: QueryCard, view: u64) -> Option<Open> {
    let items = layout(query.layout)?;
    let sheet = Sheet::new(&items);
    sheet.fill(&items, &query.subject, true);
    let card = card_of(&sheet, &items, &query.subject);
    let anchor = anchor(&query.subject);
    Some(Open { query, view, items, sheet, card, anchor })
}

/// The card of a query, from its value sheet.
fn card_of(sheet: &Sheet, items: &[Item], subject: &QueryCardSubject) -> QueryTarget {
    let building = match subject {
        QueryCardSubject::Occupant(occupant) => Some(building_of(occupant)),
        QueryCardSubject::Cells(_) => None,
    };
    let mut controls = sheet.controls(items);
    if let Some(wealth) = building.as_ref().map(|b| b.wealth).filter(|w| *w > 0) {
        for control in controls.iter_mut().filter(|c| c.id == WEALTH_METER) {
            control.shows = Shows::Text(wealth_signs(wealth));
        }
    }
    let shown_name = controls.iter().find(|c| c.id == NAME_CONTROL).and_then(Control::text).unwrap_or_default();
    let mut rows = rows_of(&controls);
    let caption = items.iter().find(|i| i.id == DIALOG_ID).map(|i| i.caption.as_str()).unwrap_or_default();
    let building = building.unwrap_or_default();
    let title = title_of([&building.name, shown_name, caption], &mut rows);
    let kind = match subject {
        QueryCardSubject::Occupant(_) => building.kind,
        QueryCardSubject::Cells(cells) => {
            let inside = |c: &&CellInfo| ctx().try_city().is_some_and(|city| city.cell_is_in_bounds(c.x, c.z));
            let zone =
                cells.first().filter(inside).and_then(|c| ctx().try_zone_manager().map(|z| z.get_zone_type(c.x, c.z)));
            cell_kind(zone.map(i32::cast_unsigned))
        }
    };
    QueryTarget { title, kind: kind.to_owned(), sub: building.sub, status: building.status, rows, x: 0.0, y: 0.0 }
}

/// The building's name, kind, class and headline.
fn building_of(occupant: &Rc<dyn OccupantInterface>) -> Building {
    let mut building = Building { kind: "building", ..Building::default() };
    let mut name = framework::string::EngineString::default();
    if ViewInputControlQuery::get_occupant_name(Some(occupant), &mut name) {
        name.as_str().clone_into(&mut building.name);
    }
    let mut headlines = framework::string::EngineString::default();
    ViewInputControlQuery::get_building_occupant_headlines_text(occupant, &mut headlines);
    building.status = first_line(headlines.as_str());
    let (Some(lots), Some(development)) = (ctx().try_lot_manager(), ctx().try_building_development_sim()) else {
        return building;
    };
    let Some(lot) = lots.get_occupant_lot(Some(occupant)) else { return building };
    // Only a building type with a profile has a zone and a wealth class.
    let Some(profile) = development.get_building_profile_ptr(lot.get_building_type(false).cast_unsigned()) else {
        return building;
    };
    let wealth = ViewInputControlQuery::get_building_wealth(&*lot);
    let developer = development
        .get_developer_type(BuildingOccupant_PurposeType(profile.purpose), BuildingOccupant_WealthType(wealth))
        .0;
    if let Some((kind, category)) = developer_kind(developer) {
        building.kind = kind;
        building.wealth = wealth;
        if let Some(text) = tip_developer_text_08(category, developer) {
            building.sub = crate::sl::load_string(QUERY_TEXT_GROUP, text).unwrap_or_default().trim().to_owned();
        }
    }
    building
}

/// Where the queried thing stands in the world: the building, or the middle of the queried cell on the ground.
fn anchor(subject: &QueryCardSubject) -> Option<[f32; 3]> {
    let cell: CellInfo = match subject {
        QueryCardSubject::Occupant(occupant) => {
            let mut point = [0.0; 3];
            occupant.get_position(&mut point);
            return Some(point);
        }
        QueryCardSubject::Cells(cells) => *cells.first()?,
    };
    let city = ctx().try_city()?;
    let (mut x, mut z) = (0.0, 0.0);
    city.cell_center_to_position(cell.x, cell.z, &mut x, &mut z);
    let y = city.get_terrain().map_or(0.0, |t| safe_get_altitude(&*t, x, z));
    Some([x, y, z])
}

/// A point of the world on the city view, in logical pixels.
fn on_screen(point: [f32; 3]) -> Option<(f32, f32)> {
    ctx().try_view_utilities()?;
    let mut point = point;
    ctx().try_view_utility_statics()?.project_point_to_viewport_coordinates_2d(&mut point);
    (point[0].is_finite() && point[1].is_finite()).then_some((point[0], point[1]))
}

// ---- Calls -----------------------------------------------------------------------------------------------------------

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(_view: &View3DWin, call: &UiCall) -> bool {
    match call {
        // The query tool's own end of a query; false when no card is open (a tool cancel then cancels the tool).
        UiCall::QueryClose | UiCall::ToolCancel => ViewInputControlQuery::end_query_card(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u32, text: &str, left: i32, top: i32) -> Control {
        Control { id, shows: Shows::Text(text.to_owned()), left, top, bottom: top + 18 }
    }

    fn row(label: &str, value: &str) -> QueryRow {
        QueryRow { label: label.to_owned(), value: value.to_owned(), ..QueryRow::default() }
    }

    /// The classic residential dialog: labels on the left, the values the game wrote on the right of the same
    /// line, a heading line, the wealth meter. The card keeps the dialog's lines in order.
    #[test]
    fn each_value_goes_with_the_label_on_its_line() {
        let controls = vec![
            text(0, "Commute", 269, 378),
            text(0x1057, "Medium", 453, 378),
            text(0x1076, "Yes", 453, 206),
            text(0, "Powered", 269, 206),
            text(0, "Desirability Factors:", 269, 252),
            text(0, "", 453, 252),
            text(0, "Wealth", 269, 152),
            Control { id: 0x1053, shows: Shows::Meter(0.4567), left: 523, top: 153, bottom: 169 },
            text(0x1051, "11/12", 453, 134),
            text(0, "Current Occupancy", 269, 134),
            text(NAME_CONTROL, "White Cottages", 270, 84),
        ];
        let wealth = QueryRow { label: "Wealth".to_owned(), level: Some(0.46), ..QueryRow::default() };
        assert_eq!(
            rows_of(&controls),
            vec![
                row("Current Occupancy", "11/12"),
                wealth,
                row("Powered", "Yes"),
                row("Desirability Factors:", ""),
                row("Commute", "Medium"),
            ]
        );
    }

    /// A value the game wrote without a label beside it still shows; an empty one does not.
    #[test]
    fn a_value_without_a_label_is_a_row_of_its_own() {
        let controls = vec![text(0x1011, "1,250", 300, 40), text(0x1012, " ", 300, 60), text(0, "Usage", 20, 80)];
        assert_eq!(rows_of(&controls), vec![row("", "1,250"), row("Usage", "")]);
    }

    /// Only the controls the game fills with a value are values: the name, labels and the dialog itself are not.
    #[test]
    fn values_are_the_controls_the_game_fills() {
        assert!(is_value(0x1051));
        assert!(is_value(0x1211));
        assert!(!is_value(NAME_CONTROL));
        assert!(!is_value(0));
        assert!(!is_value(0x1000_0005));
    }

    /// The building's own name wins; a dialog without one is titled by its caption or its heading line.
    #[test]
    fn the_title_comes_from_the_name_then_the_dialog() {
        let mut rows = vec![row("Landfill", ""), row("Usage", "20%")];
        assert_eq!(title_of(["White Cottages", "White", ""], &mut rows), "White Cottages");
        assert_eq!(title_of(["", " Small Shops ", "Caption"], &mut rows), "Small Shops");
        assert_eq!(title_of(["", "", "Caption"], &mut rows), "Caption");
        assert_eq!(rows.len(), 2);
        assert_eq!(title_of(["", "", ""], &mut rows), "Landfill");
        assert_eq!(rows, vec![row("Usage", "20%")]);
        assert_eq!(title_of(["", "", ""], &mut rows), "");
    }

    /// The classic dialog draws a building's wealth as one to three simoleon signs.
    #[test]
    fn wealth_is_one_sign_per_class() {
        assert_eq!(wealth_signs(1), "\u{a7}");
        assert_eq!(wealth_signs(3), "\u{a7}\u{a7}\u{a7}");
        assert_eq!(wealth_signs(9), "\u{a7}\u{a7}\u{a7}");
        assert_eq!(wealth_signs(0), "");
    }

    /// Residential, commercial and industrial developer types give the zone tag and the tip's category.
    #[test]
    fn developer_types_name_the_zone() {
        assert_eq!(developer_kind(0x1020), Some(("res", CATEGORY_RESIDENTIAL)));
        assert_eq!(developer_kind(0x3330), Some(("com", CATEGORY_COMMERCIAL)));
        assert_eq!(developer_kind(0x4300), Some(("ind", CATEGORY_INDUSTRIAL)));
        assert_eq!(developer_kind(0), None);
    }

    /// The card's status line is the building's most pressing headline.
    #[test]
    fn the_status_is_the_first_headline() {
        assert_eq!(first_line("Commute too long\nNot enough water"), "Commute too long");
        assert_eq!(first_line("\n  Abandoned \n"), "Abandoned");
        assert_eq!(first_line(""), "");
    }

    /// A shop dialog's script, shortened: the frame, a label and the value the game writes on its line, the hidden
    /// abandonment note, the wealth signs, the name field and the historical button.
    const SHOP: &str = r#"
        <LEGACY clsid=GZWinGen iid=IGZWinGen id=0x10000005 area=(257,74,549,517) caption="Commercial">
        <CHILDREN>
           <LEGACY clsid=GZWinGen iid=IGZWinGen id=0x10000005 area=(0,0,292,440)>
           <CHILDREN>
              <LEGACY clsid=GZWinTextEdit iid=IGZWinTextEdit id=0x00001000 area=(20,10,270,30) caption="Shop">
              <LEGACY clsid=GZWinText iid=IGZWinText id=0x00001079 area=(12,41,280,59) caption="Abandoned." winflag_visible=no>
              <LEGACY clsid=GZWinText iid=IGZWinText id=0x00000002 area=(12,70,120,88) caption="?" captionres={ea5524eb,00000001}>
              <LEGACY clsid=GZWinText iid=IGZWinText id=0x00001056 area=(150,70,280,88) caption="0">
              <LEGACY clsid=GZWinText iid=IGZWinText id=0x00000003 area=(12,90,120,108) caption="Wealth:">
              <LEGACY clsid=GZWinBMP iid=IGZWinBMP id=0x00001053 area=(150,90,200,108)>
              <LEGACY clsid=GZWinBtn iid=IGZWinBtn id=0x0000107a area=(12,400,280,420) caption="Make Historical">
           </CHILDREN>
        </CHILDREN>
    "#;

    /// The shop's layout: what the game's script interpreter describes, with the caption strings loaded.
    fn shop_items() -> Vec<Item> {
        let mut tree = WinTree::new();
        let mut service = UIScriptService::new();
        service.init();
        assert!(service.execute_script_string(&mut tree, SHOP).is_some());
        let strings = |group: u32, instance: u32| ((group, instance) == (0xea55_24eb, 1)).then(|| "Land Value:".into());
        items_of(&tree, &strings)
    }

    /// Each window of the layout keeps its script order, its kind, its text (the caption string over the caption)
    /// and its place in the dialog, summed down from its parents.
    #[test]
    fn the_layout_is_the_dialog_script() {
        let items = shop_items();
        let ids: Vec<u32> = items.iter().map(|i| i.id).collect();
        assert_eq!(ids, [DIALOG_ID, DIALOG_ID, 0x1000, 0x1079, 2, 0x1056, 3, 0x1053, 0x107a]);
        assert_eq!(items[0].caption, "Commercial");
        let kinds: Vec<Kind> = items[2..].iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [Kind::Edit, Kind::Text, Kind::Text, Kind::Text, Kind::Text, Kind::Picture, Kind::Button]);
        let label = &items[4];
        assert_eq!(label.caption, "Land Value:");
        assert_eq!((label.left, label.top, label.bottom), (257 + 12, 74 + 70, 74 + 88));
        assert_eq!(label.parent, Some(1));
        assert!(!items[3].visible, "the abandonment note starts hidden");
    }

    /// The value sheet holds one detached control per window with an id, starting as the script has it; what the
    /// game writes into the sheet becomes the card's rows: hidden controls, buttons and frames are left out, each
    /// value goes with the label on its line, and the name field gives the name.
    #[test]
    fn the_value_sheet_gives_the_rows() {
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let items = shop_items();
        let sheet = Sheet::new(&items);
        assert!(sheet.sheet.get_parent_win().is_some(), "a value function may look up the dialog");
        let main = wm.get_main_window().expect("the main window");
        assert!(main.get_child_window_from_id_recursive(0x1056).is_none(), "the sheet joins no window tree");
        // What a value function writes: the land value's text.
        sheet.controls[5].as_ref().expect("the land value control").set_caption("\u{a7}42");
        let controls = sheet.controls(&items);
        let shown: Vec<u32> = controls.iter().map(|c| c.id).collect();
        assert_eq!(shown, [0x1000, 2, 0x1056, 3, 0x1053]);
        assert_eq!(controls[0].text(), Some("Shop"));
        assert_eq!(rows_of(&controls), vec![row("Land Value:", "\u{a7}42"), row("Wealth:", "")]);
        // A note the game shows joins the card.
        sheet.controls[3].as_ref().expect("the note").set_flag(av_win::flags::VISIBLE, true);
        assert!(sheet.controls(&items).iter().any(|c| c.id == 0x1079));
    }

    /// A neighbour connection's cell can lie past the city's edge, where no zone can be read: its card is a
    /// network's. Inside the city, the zones with a dialog of their own (airport, seaport, landfill) make zone cards.
    #[test]
    fn a_cell_outside_the_city_is_a_network() {
        assert_eq!(cell_kind(None), "network");
        assert_eq!(cell_kind(Some(0)), "network");
    }

    /// The same query (same layout, about the same thing) keeps its card; another layout or cell opens a new one.
    #[test]
    fn a_query_is_its_layout_and_subject() {
        let cell = |x| CellInfo { x, ..CellInfo::default() };
        let card = |layout, cells| QueryCard { layout, subject: QueryCardSubject::Cells(cells), revision: 0 };
        assert!(same_query(&card(1, vec![cell(3)]), &card(1, vec![cell(3)])));
        assert!(!same_query(&card(1, vec![cell(3)]), &card(2, vec![cell(3)])));
        assert!(!same_query(&card(1, vec![cell(3)]), &card(1, vec![cell(4)])));
    }

    /// The card stands on the point when it fits above it on the screen; else it docks (0, 0).
    #[test]
    fn the_card_pins_only_where_it_fits() {
        let screen = (1600.0, 1200.0);
        assert_eq!(pin(Some((800.4, 900.6)), 5, screen), (800.0, 901.0));
        assert_eq!(pin(None, 5, screen), (0.0, 0.0));
        // Too close to an edge, too high for its rows, or off the screen.
        assert_eq!(pin(Some((40.0, 900.0)), 5, screen), (0.0, 0.0));
        assert_eq!(pin(Some((1590.0, 900.0)), 5, screen), (0.0, 0.0));
        assert_eq!(pin(Some((800.0, 300.0)), 14, screen), (0.0, 0.0));
        assert_eq!(pin(Some((800.0, 1300.0)), 5, screen), (0.0, 0.0));
    }
}
