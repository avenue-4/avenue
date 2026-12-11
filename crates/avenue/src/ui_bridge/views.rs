//! The map's data views (`dataViews`, `map.dataView`): the overlays the classic data view buttons show.
//!
//! The list is the classic view buttons (the rows of the map-view picker); a view's name and legend come from the
//! game's own data view exemplars and strings. Picking one makes it the map view's base view, as the classic button
//! does, without the data panel: with the HUD on the map view has no panel windows at all, and it paints the view on
//! the city (its marked cells) by itself.

use std::cell::RefCell;

use av_iface::PersistResourceKey;
use av_lib::sl_string::SLString;
use av_ui::win_map_view::WinMapView;
use avenue_ui::state::{DataView, LegendItem};
use avenue_ui::{UiCall, UiStateSnapshot};

use crate::view3_d_win::View3DWin;

/// Resource key parts of a data view exemplar; its instance is `INSTANCE_BASE + view`.
const EXEMPLAR_TYPE: u32 = 0x6534_284a;
const EXEMPLAR_GROUP: u32 = 0x690f_693f;
const INSTANCE_BASE: u32 = 0x4a0b_6800;
/// The text group of the legend titles and rows.
const STRING_GROUP: u32 = 0x6a23_1eaa;
/// Exemplar properties: the legend row colours and row texts.
const PROP_COLORS: u32 = 0x4a0b_47f2;
const PROP_TEXTS: u32 = 0x4a0b_47f3;

/// One classic view button: the HUD's id, its name and the game's view number its press selects.
struct Entry {
    id: &'static str,
    label: &'static str,
    /// The view the button selects, whose exemplar describes it. The desirability and traffic buttons select their
    /// panel's default sub-view: the first desirability view, and congestion while the traffic panel's first button
    /// is on (its state after the panel's first show).
    view: u32,
}

/// The view buttons in the classic picker's order (its "All Off" is the HUD's `'none'`).
const ENTRIES: [Entry; 16] = [
    Entry { id: "fire", label: "Fire hazard", view: 5 },
    Entry { id: "crime", label: "Crime", view: 3 },
    Entry { id: "education", label: "Education", view: 27 },
    Entry { id: "desirability", label: "Desirability", view: 40 },
    Entry { id: "water", label: "Water", view: 10 },
    Entry { id: "power", label: "Power", view: 7 },
    Entry { id: "traffic", label: "Traffic", view: 9 },
    Entry { id: "zones", label: "Zones", view: 30 },
    Entry { id: "land-value", label: "Land value", view: 2 },
    Entry { id: "mayor-rating", label: "Mayor rating", view: 1 },
    Entry { id: "age", label: "Resident average age", view: 32 },
    Entry { id: "health", label: "Health", view: 28 },
    Entry { id: "air-pollution", label: "Air pollution", view: 8 },
    Entry { id: "water-pollution", label: "Water pollution", view: 24 },
    Entry { id: "garbage", label: "Garbage", view: 25 },
    Entry { id: "radiation", label: "Radiation", view: 26 },
];

/// The game's view number the HUD id selects; `'none'` (or an empty id) is view 0, the data view off.
fn view_for(id: &str) -> Option<u32> {
    if id.is_empty() || id == "none" {
        return Some(0);
    }
    ENTRIES.iter().find(|e| e.id == id).map(|e| e.view)
}

/// The HUD id of the entry that paints with the game's view number `view` (a desirability or traffic sub-view
/// belongs to its entry); empty when no data view is painted or the view is not in the list.
fn id_for_view(view: u32) -> &'static str {
    match view {
        0 => "",
        40..=63 => "desirability",
        9 | 76..=85 => "traffic",
        v => ENTRIES.iter().find(|e| e.view == v).map_or("", |e| e.id),
    }
}

/// A CSS colour from a game colour (`0xRRGGBB`).
fn css_color(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0x00ff_ffff)
}

/// The legend rows of a view: the rows that have a colour and a text, in the exemplar's order.
fn legend_rows(colors: &[u32], texts: &[String]) -> Vec<LegendItem> {
    colors
        .iter()
        .enumerate()
        .filter(|(_, c)| **c != 0)
        .filter_map(|(i, c)| {
            let label = texts.get(i)?.trim();
            (!label.is_empty()).then(|| LegendItem { label: label.to_string(), color: css_color(*c) })
        })
        .collect()
}

fn text(instance: u32) -> String {
    SLString::from_ids(STRING_GROUP, instance, true).string.to_char().trim().to_string()
}

/// The unsigned values of an exemplar property.
fn values(holder: &dyn av_iface::PropertyHolderInterface, id: u32) -> Vec<u32> {
    let Some(property) = holder.get_property(id) else { return Vec::new() };
    let value = property.get_property_value();
    let (data, count) = (value.ref_uint32(), value.get_count() as usize);
    if data.is_null() || count == 0 {
        return Vec::new();
    }
    // SAFETY: the variant holds `count` values at `data`.
    unsafe { std::slice::from_raw_parts(data, count) }.to_vec()
}

/// The legend the game gives a view; empty when it has none.
fn legend_of(view: u32) -> Vec<LegendItem> {
    let key =
        PersistResourceKey { type_id: EXEMPLAR_TYPE, group_id: EXEMPLAR_GROUP, instance_id: INSTANCE_BASE + view };
    let Some(exemplar) = av_iface::sl::get_resource::<dyn av_iface::ResExemplarInterface>(&key) else {
        return Vec::new();
    };
    let Some(holder) = exemplar.as_isc_property_holder() else { return Vec::new() };
    let texts: Vec<String> = values(&*holder, PROP_TEXTS).into_iter().map(text).collect();
    legend_rows(&values(&*holder, PROP_COLORS), &texts)
}

/// The list of views, each with the legend the game gives it.
fn build_list() -> Vec<DataView> {
    ENTRIES
        .iter()
        .map(|e| DataView {
            id: e.id.to_string(),
            label: e.label.to_string(),
            note: String::new(),
            legend: legend_of(e.view),
        })
        .collect()
}

thread_local! {
    /// The views as the game describes them: read once, when the first city is up.
    static LIST: RefCell<Option<Vec<DataView>>> = const { RefCell::new(None) };
}

/// The game's map view of the city.
fn map_view(view: &View3DWin) -> Option<std::rc::Rc<WinMapView>> {
    let window = view.map_view.borrow().clone()?;
    WinMapView::concrete(&window)
}

/// The view instance (`INSTANCE_BASE + view`) of the data view the map view paints now; 0 when none is (or the
/// city has no map view).
pub(super) fn current_view_instance(view: &View3DWin) -> u32 {
    map_view(view).map_or(0, |map| map.current_view_instance().cast_unsigned())
}

/// Fills this area's fields of the HUD's state. Runs every frame: keep it cheap.
pub(super) fn read(view: &View3DWin, snap: &mut UiStateSnapshot) {
    if view.map_view.borrow().is_none() {
        return;
    }
    LIST.with_borrow_mut(|list| {
        let list = list.get_or_insert_with(build_list);
        snap.data_views.views.clone_from(list);
    });
    snap.data_views.active = match current_view_instance(view) {
        0 => String::new(),
        i => id_for_view(i.wrapping_sub(INSTANCE_BASE)).to_string(),
    };
}

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(view: &View3DWin, call: &UiCall) -> bool {
    let UiCall::MapDataView(id) = call else { return false };
    match (view_for(id), map_view(view)) {
        (Some(v), Some(map)) => map.select_base_view(v),
        _ => crate::log_line!("avenue: html ui: unknown data view {id:?}"),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The off call (and an empty id) turn the data view off; a listed id selects its own view.
    #[test]
    fn ids_map_to_views() {
        assert_eq!(view_for("none"), Some(0));
        assert_eq!(view_for(""), Some(0));
        assert_eq!(view_for("traffic"), Some(9));
        assert_eq!(view_for("desirability"), Some(40));
        assert_eq!(view_for("land-value"), Some(2));
        assert_eq!(view_for("crime"), Some(3));
        assert_eq!(view_for("nope"), None);
    }

    /// The classic panel's "Zones" button selects view 30 (the exemplar named Zones) and its "Resident Avg. Age"
    /// button view 32: each HUD entry selects the view of the classic button with the same caption.
    #[test]
    fn zones_and_age_select_their_own_views() {
        assert_eq!(view_for("zones"), Some(30));
        assert_eq!(view_for("age"), Some(32));
        assert_eq!(id_for_view(32), "age");
    }

    /// Every entry is found again from the view it selects, and sub-views belong to their entry.
    #[test]
    fn views_map_back_to_ids() {
        for e in &ENTRIES {
            assert_eq!(id_for_view(e.view), e.id);
            assert_eq!(view_for(e.id), Some(e.view));
        }
        assert_eq!(id_for_view(0), "");
        assert_eq!(id_for_view(52), "desirability");
        assert_eq!(id_for_view(80), "traffic");
        assert_eq!(id_for_view(30), "zones");
        assert_eq!(id_for_view(99), "");
    }

    /// Rows without a colour or a text are left out; colours are CSS hex.
    #[test]
    fn legend_skips_empty_rows() {
        let rows = legend_rows(&[0x00ff00, 0, 0x0000ff, 0x123456], &["Low".into(), "Gap".into(), " High ".into()]);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].label.as_str(), rows[0].color.as_str()), ("Low", "#00ff00"));
        assert_eq!((rows[1].label.as_str(), rows[1].color.as_str()), ("High", "#0000ff"));
    }
}
