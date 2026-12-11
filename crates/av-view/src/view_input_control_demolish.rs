//! Occupant filter that accepts demolishable occupants. Built on the generic occupant filter in `view_input_control_query.rs`. The destructor has no body.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::*;

use crate::view_input_control_query::{
    OCCUPANT_TYPE_74758926, OCCUPANT_TYPE_BUILDING, OCCUPANT_TYPE_FLORA, OCCUPANT_TYPE_NETWORK, OCCUPANT_TYPE_PROP,
    OccupantFilter, occ_ref, qi_network,
};
use ::av_ui::marked_cell_view::MarkedCellView;
use framework::cast::*;

/// Prop type that can be demolished: signpost.
pub const PROP_TYPE_SIGNPOST: u32 = 0xab72fbb3;
/// Network flags that cannot be demolished in the level-3 view (checked against 8015).
pub const DEMOLISH_LEVEL3_NETWORK_FLAGS: u32 = 0x1f4f;

/// The 3D view global is returned without a null check.
fn view3d() -> Rc<dyn View3DWinInterface> {
    ctx().view3d()
}

/// DemolishableOccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct DemolishableOccupantFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(DemolishableOccupantFilter, base, into_rc);

// The destructor has no body.

impl OccupantFilterInterface for DemolishableOccupantFilter {
    /// Includes occupants by type. The type is compared as signed (`> 0x2781289f`), and only signs are included. Network, building, flora and `0x74758926` occupants are included when `CanRemove(2)` holds. In the level-3 view, a network occupant must not have the flags `0x1f4f`. Prop occupants: only signs are included.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        let t = occ.get_type();
        if (t.cast_signed()) > 0x2781289f {
            match t {
                OCCUPANT_TYPE_BUILDING | OCCUPANT_TYPE_74758926 | OCCUPANT_TYPE_FLORA => {}
                _ => return false,
            }
        } else if t != OCCUPANT_TYPE_NETWORK {
            if t != OCCUPANT_TYPE_PROP {
                return false;
            }
            let Some(prop) = occ.as_prop_occupant() else {
                return false;
            };
            return prop.get_prop_type() == PROP_TYPE_SIGNPOST;
        }
        let level3_ok = if view3d().get_current_view_level() == 3 {
            match qi_network(&**occ) {
                None => true,
                Some(net) => !net.has_any_network_flag(DEMOLISH_LEVEL3_NETWORK_FLAGS),
            }
        } else {
            true
        };
        occ.can_remove(2) & level3_ok
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

// ---------------------------------------------------------------------------------------------
// The demolish view input control (sheet R8-O0-04): the struct, ctor, dtor and OnKeyDown. The
// objects Init stores (`budget_sim` to `occupant_manager`, `marked_cell_view`) are other
// fichas' and stay opaque here.

/// Plain-data state of the demolish tool; holds no COM handles so it stays `Send + Sync`.
#[derive(Clone)]
pub struct DemolishState {
    /// True while a drag is in progress (`OnMouseDownL` .. `OnMouseUpL`).
    pub dragging: bool,
    /// The dragged rectangle (`DoLotPick`'s output).
    pub drag_rect: GridRect<i32>,
    /// The anchor and current cell points, both `i32::MIN` initially.
    pub anchor_cell: GridPoint<i32>,
    pub current_cell: GridPoint<i32>,
    /// The selected region: a rect plus a cell map of bools.
    pub selected_region: Option<Box<CellRegion<i32>>>,
    /// `UpdateSelectedRegion`'s demolition test result; true initially.
    pub can_demolish: bool,
    /// The value of the occupant highlight before `UpdateSelectedRegion` set 5.
    pub saved_highlight: u32,
    /// The demolition cost of the current selection.
    pub demolition_cost: i64,
    /// Whether the occupant picked last is a signpost.
    pub picked_is_signpost: bool,
    /// Four RGBA colors (f32 bits) Init copies from the draw context: the first and second are the
    /// depth-inverted pair, the third and fourth the cell colors.
    pub colors: [u32; 16],
}

impl DemolishState {
    fn new() -> Self {
        let min = GridPoint { x: i32::MIN, y: i32::MIN };
        DemolishState {
            dragging: false,
            drag_rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            anchor_cell: min,
            current_cell: min,
            selected_region: None,
            can_demolish: true,
            saved_highlight: 0,
            demolition_cost: 0,
            picked_is_signpost: false,
            colors: [0; 16],
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<DemolishState>();
};

/// Unlike the original game, the view input control methods are inherent methods (as in the
/// other view input controls of avenue).
pub struct ViewInputControlDemolish {
    pub base: ::av_lib::view_input_control::ViewInputControl,
    /// The budget simulator (set by Init with an added reference; released by Shutdown).
    pub budget_sim: std::cell::RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The city (set by Init), used by `DoCellPick`'s `PositionToCell`.
    pub city: std::cell::RefCell<Option<Rc<dyn CityInterface>>>,
    /// Set by Init.
    pub demolition: std::cell::RefCell<Option<Rc<dyn DemolitionInterface>>>,
    /// Set by Init, taken from the building development sim.
    pub lot_developer: std::cell::RefCell<Option<Rc<dyn LotDeveloperInterface>>>,
    /// Set by Init.
    pub lot_manager: std::cell::RefCell<Option<Rc<dyn LotManager>>>,
    /// The demolishable occupant filter that Init creates; `PickDemolishableOccupant` hands it
    /// to the renderer.
    pub filter: std::cell::RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Set by Init.
    pub occupant_manager: std::cell::RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// Plain-data state (`Send + Sync`), see [`DemolishState`].
    pub st: std::cell::RefCell<DemolishState>,
    /// The picked occupant (`PickDemolishableOccupant`'s output in `DoLotPick`).
    pub picked_occupant: std::cell::RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The occupant that is highlighted.
    pub highlighted_occupant: std::cell::RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// A set of occupants, ordered by address.
    pub selected: std::cell::RefCell<std::collections::BTreeMap<usize, Rc<dyn OccupantInterface>>>,
    /// The `MarkedCellView` that Init creates.
    pub marked_cell_view: std::cell::RefCell<Option<Rc<MarkedCellView>>>,
}

impl Default for ViewInputControlDemolish {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlDemolish {
    /// Starts from the base controller's zeroed state. The two cell points start at `0x80000000`, one flag starts at 0 and another at 1, and the remaining fields, including the empty occupant set, start zeroed. The selection rect keeps its zero default.
    pub fn new() -> Self {
        ViewInputControlDemolish {
            base: ::av_lib::view_input_control::ViewInputControl::new(),
            budget_sim: std::cell::RefCell::default(),
            city: std::cell::RefCell::default(),
            demolition: std::cell::RefCell::default(),
            lot_developer: std::cell::RefCell::default(),
            lot_manager: std::cell::RefCell::default(),
            filter: std::cell::RefCell::default(),
            occupant_manager: std::cell::RefCell::default(),
            st: std::cell::RefCell::new(DemolishState::new()),
            picked_occupant: std::cell::RefCell::default(),
            highlighted_occupant: std::cell::RefCell::default(),
            selected: std::cell::RefCell::default(),
            marked_cell_view: std::cell::RefCell::default(),
        }
    }

    /// Escape (27), while the view is on top and a drag is in progress, ends input and returns true. Otherwise returns false.
    pub fn on_key_down(&self, vkey: u32, _modifiers: u32) -> bool {
        let on_top = self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>());
        if vkey != 27 || !on_top || !self.dragging() {
            return false;
        }
        // Ends the input session. This class overrides the base's virtual end-input hook.
        self.end_input();
        true
    }
}

impl ViewInputControlDemolish {
    /// Returns false without a view. Picks terrain at the screen point, passing the terrain's water-surface display state as the last argument. On a hit, the city's position-to-cell conversion of the point's x and z is written to `cell`. `cell` is untouched on a miss.
    pub fn do_cell_pick(&self, x: i32, y: i32) -> Option<GridPoint<i32>> {
        let view = self.base.view3d.borrow().clone()?;
        let water = ctx().terrain().get_water_surface_display_state();
        let mut pos = [0.0f32; 3];
        if !view.pick_terrain(x, y, &mut pos, water) {
            return None;
        }
        let city = self.city.borrow().clone().expect("+0x48 spCity (Init)");
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        Some(GridPoint { x: cx, y: cz })
    }

    /// The occupant under screen point (`x`, `y`): the renderer picks a model through this
    /// control's view filter and the model's owner is returned when it is an occupant. Also
    /// records whether that occupant is a signpost. `None` without a renderer, when nothing is
    /// hit, or when the hit is not an occupant.
    pub fn pick_demolishable_occupant(&self, x: i32, y: i32) -> Option<Rc<dyn OccupantInterface>> {
        self.st.borrow_mut().picked_is_signpost = false;
        let r = ctx().try_renderer()?.clone();
        let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
        let filter = self.filter.borrow().clone();
        if !r.pick(x, y, filter.as_ref(), &mut model) {
            return None;
        }
        let model = model.expect("a renderer hit always sets the model");
        let owner = model.get_owner()?;
        let occ = av_iface::handle_occupant(&owner)?;
        let sign = occ.as_signpost_occupant().is_some();
        self.st.borrow_mut().picked_is_signpost = sign;
        Some(occ)
    }
}

// ---------------------------------------------------------------------------------------------
// ViewInputControlDemolish (sheet R-O0-09): Init, Shutdown, the selection and the mouse.

/// The control's ID that Init writes (the low half of the u64 0xe1855adc46ddb5f1).
pub const DEMOLISH_CONTROL_ID: u32 = 0x46dd_b5f1;
/// The cursor ID that Init writes (the high half).
pub const DEMOLISH_CURSOR_ID: u32 = 0xe185_5adc;
/// Sound id for the result of a left mouse-down.
pub const SOUND_MOUSE_DOWN: u32 = 0xca5c_328b;
/// `OnMouseUpL`'s sound when the region can't be demolished (`can_demolish` false).
pub const SOUND_CANNOT_DEMOLISH: u32 = 0x495a_6d86;
/// `OnMouseUpL`'s sound when the demolition cost nothing.
pub const SOUND_FREE_DEMOLISH: u32 = 0x8a5e_c5b8;
/// Sound id when the selected region changes size while it is not demolishable.
pub const SOUND_REGION_BAD: u32 = 0xaa62_c9d5;
/// Sound id when the selected region changes size while dragging a demolishable region.
pub const SOUND_REGION_GROW: u32 = 0x0a5c_32ab;
/// The occupant type mask `UpdateSelectedRegion` asks the occupant manager for (0xc772bf98).
pub const DEMOLISH_PICK_OCCUPANT_TYPES: u32 = 0xc772_bf98;
/// Interface id for the power-pole occupant interface, used to recognise power poles.
pub const IID_POWER_POLE_OCCUPANT: u32 = 0xa8c8_6142;

/// The view filter information's `is_occupant_included` check for an occupant: whether the current
/// view filter shows it. The class is av_ui's, `dyn Any` in av_iface (same seam as av_lib's
/// `lot_base_texture_occupant` `view_filter_shows`).
/// The class has no port: whoever sets a view filter keeps an `Rc<dyn OccupantFilterInterface>` inside
/// the `Rc<dyn Any>` (city2.rs, `model_maker.rs`), and that check is its `is_occupant_included`.
fn view_filter_includes(info: &Rc<ViewFilterInformation>, occ: &Rc<dyn OccupantInterface>) -> bool {
    let f = info;
    f.is_occupant_included(Some(occ))
}

/// The marked-cell view, passed to the renderer as its 3D view-object interface. The same object pointer is used for adding and removing.
fn marked_view_object(v: &Rc<MarkedCellView>) -> Rc<dyn ViewObject3DInterface> {
    v.clone() as Rc<dyn ViewObject3DInterface>
}

/// The view filter test: whether the filter includes an occupant.
type FilterIncludes<'a> = dyn Fn(&Rc<ViewFilterInformation>, &Rc<dyn OccupantInterface>) -> bool + 'a;

/// Dependencies that `update_selected_region` and `do_lot_pick` need but cannot yet reach: the 3D view global (no accessor in `av_iface::sl`), the view filter information type (defined in av_ui), and the virtual result-sound hook (its base implementation is still `todo!`). [`DemolishSeams::REAL`] is the production wiring; tests supply fakes.
pub struct DemolishSeams<'a> {
    pub view3d: &'a dyn Fn() -> Rc<dyn View3DWinInterface>,
    pub filter_includes: &'a FilterIncludes<'a>,
    /// `None`: the control's own `PlayResultSound`.
    pub play_sound: Option<&'a dyn Fn(u32)>,
}

impl DemolishSeams<'static> {
    pub const REAL: DemolishSeams<'static> =
        DemolishSeams { view3d: &view3d, filter_includes: &view_filter_includes, play_sound: None };
}

/// Init's colors: `view->GetRenderer()->GetDrawContext()`, then the object the draw context holds,
/// whose values are copied into the colors.
fn draw_context_demolish_colors(view: &dyn View3DWinInterface) -> [u32; 16] {
    let r = view.get_renderer().expect("cISC4View3DWin::GetRenderer (no null check)");
    let dc = r.get_draw_context().expect("GetDrawContext (no null check)");
    // The highlight colors are a vector of 3D vectors. The four colors used are its elements 5, 6, 9 and 10.
    let colors = dc.highlight_colors.borrow();
    let mut out = [0u32; 16];
    for (k, i) in [5usize, 6, 9, 10].into_iter().enumerate() {
        for j in 0..4 {
            out[k * 4 + j] = colors[i][j].to_bits();
        }
    }
    out
}

/// The `SL::spRenderer` as the Render3DInterface it is.
fn renderer_3d() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

fn same_obj<A: ?Sized, B: ?Sized>(a: Option<&Rc<A>>, b: Option<&Rc<B>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        _ => false,
    }
}

/// Union of two integer rects: takes the signed minimum and maximum of each field.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    GridRect { x1: a.x1.min(b.x1), y1: a.y1.min(b.y1), x2: a.x2.max(b.x2), y2: a.y2.max(b.y2) }
}

/// `new CellRegion<int>` with `bounds` and a `BoolCellMap<bool>(w, h, value)`.
fn new_region(bounds: GridRect<i32>, w: u32, h: u32, value: bool) -> CellRegion<i32> {
    let mut cm = framework::landfill_zone::BoolCellMap::new(w, h, value);
    CellRegion {
        bounds,
        unused_10: 0,
        width: cm.size_x,
        height: cm.size_z,
        row_word_count: cm.words,
        rows: std::mem::take(&mut cm.cells),
    }
}

/// The inline `rows[x - x1][(y - y1) >> 5] |= 1 << (y - y1)` (no bounds test; x86 `shl` masks
/// the count).
fn set_region_bit(r: &mut CellRegion<i32>, x: i32, y: i32) {
    let i = x.wrapping_sub(r.bounds.x1).cast_unsigned();
    let j = y.wrapping_sub(r.bounds.y1).cast_unsigned();
    r.rows[i as usize][(j >> 5) as usize] |= 1u32.wrapping_shl(j);
}

/// Area of the region, computed as `(x2 + 1 - x1) * (y2 + 1 - y1)` in 32-bit arithmetic. Both ends are inclusive.
fn region_area(r: &CellRegion<i32>) -> i32 {
    let b = r.bounds;
    b.x2.wrapping_add(1).wrapping_sub(b.x1).wrapping_mul(b.y2.wrapping_add(1).wrapping_sub(b.y1))
}

impl ViewInputControlDemolish {
    fn view(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 SL::spView3D (Init)")
    }
    fn marked_view(&self) -> Rc<MarkedCellView> {
        self.marked_cell_view.borrow().clone().expect("+0xe8 SC4MarkedCellView (Init)")
    }
    fn lot_manager_(&self) -> Rc<dyn LotManager> {
        self.lot_manager.borrow().clone().expect("+0x60 SL::spLotManager (Init)")
    }
    fn dragging(&self) -> bool {
        self.st.borrow().dragging
    }
    fn set_dragging(&self, v: bool) {
        self.st.borrow_mut().dragging = v;
    }
    /// Plays the result sound. This controller does not override the base implementation.
    fn play_result_sound(&self, id: u32) {
        self.base.play_result_sound(id.cast_signed());
    }

    /// Initialises the controller once and returns true straight away if already initialised. Sets the base's ID and cursor ID. If there is no marked-cell view yet, creates one with depth-buffer bypass off, water altitude taken from the terrain's water-surface display state, 16x16 cells, and adds it to the renderer (layer 5, priority 1000) when a renderer exists. If the terrain view exists, turns off automatic cell-cursor updates on it. Then fills each empty global slot with a shared reference: budget sim, city, demolition, the lot developer, lot manager, a new demolishable occupant filter, and occupant manager. Finally takes the four highlight colors from the draw context. Returns true.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(DEMOLISH_CONTROL_ID);
        self.base.cursor_id.set(DEMOLISH_CURSOR_ID);
        self.base.init();
        if self.marked_cell_view.borrow().is_none() {
            let v = Rc::new(MarkedCellView::new());
            *self.marked_cell_view.borrow_mut() = Some(v.clone());
            v.set_should_ignore_depth_buffer(false);
            let water = ctx().terrain().get_water_surface_display_state();
            v.set_should_use_water_altitude(water);
            v.init();
            v.set_cell_size(16.0, 16.0);
            if let Some(r) = renderer_3d() {
                r.add_view_object(Some(&marked_view_object(&v)), 5, 1000);
            }
            if let Some(tv) = ::av_lib::sl_accessor::terrain_view() {
                tv.set_automatic_cell_cursor_update_status(false);
            }
        }
        if self.budget_sim.borrow().is_none() {
            *self.budget_sim.borrow_mut() = ctx().try_budget_sim();
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        if self.demolition.borrow().is_none() {
            *self.demolition.borrow_mut() = ctx().try_demolition();
        }
        if self.lot_developer.borrow().is_none() {
            let sim = ctx().building_development_sim();
            *self.lot_developer.borrow_mut() =
                Some(sim.get_lot_developer().expect("GetLotDeveloper (AddRef without null check)"));
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = ctx().try_lot_manager();
        }
        if self.filter.borrow().is_none() {
            let f: Rc<dyn OccupantFilterInterface> = DemolishableOccupantFilter::default().into_rc();
            *self.filter.borrow_mut() = Some(f);
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        }
        self.st.borrow_mut().colors = draw_context_demolish_colors(&*self.view());
        true
    }

    /// Clears the selected region. If an occupant is highlighted, its highlight is turned off and the stored reference is dropped. Clears the marked cells without a null check, then deletes the region.
    pub fn clear_selected_region(&self) {
        let h = self.highlighted_occupant.borrow().clone();
        if let Some(h) = h {
            let saved = self.st.borrow().saved_highlight;
            h.set_highlight(saved.cast_signed(), false);
            self.st.borrow_mut().saved_highlight = 0;
            let old = self.highlighted_occupant.borrow_mut().take();
            drop(old);
        }
        self.marked_view().clear_marked_cells();
        let old = self.st.borrow_mut().selected_region.take();
        drop(old);
    }

    /// Returns true if not initialised. Otherwise ends input, clears the selected region, removes the marked-cell view from the renderer when present, and releases it. Releases the seven globals in order, then the highlighted and picked occupant references. Clears the view's cost indicator, then runs the base shutdown. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        self.end_input();
        self.clear_selected_region();
        let v = self.marked_cell_view.borrow().clone();
        if let Some(v) = v {
            if let Some(r) = renderer_3d() {
                r.remove_view_object(Some(&marked_view_object(&v)));
            }
            drop(v);
            let old = self.marked_cell_view.borrow_mut().take();
            drop(old);
        }
        drop(self.budget_sim.borrow_mut().take());
        drop(self.city.borrow_mut().take());
        drop(self.demolition.borrow_mut().take());
        drop(self.lot_developer.borrow_mut().take());
        drop(self.lot_manager.borrow_mut().take());
        drop(self.filter.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.picked_occupant.borrow_mut().take());
        drop(self.highlighted_occupant.borrow_mut().take());
        self.view().clear_cost_indicator(false);
        self.base.shutdown();
        true
    }

    /// Returns false without a view. Releases the picked occupant and refills it with the occupant pick. With no occupant, picks the terrain point at the screen position (false on a miss). With one, uses its position. The city cell at that point gives the lot. If the lot is in a demolishable state and its building passes the 3D view's filter (when both exist), the rect is the building's bounding rect. Otherwise, with no occupant, the rect is the cell. A power pole gives its cell, and any other occupant gives its bounding city cells. Returns true.
    pub fn do_lot_pick(&self, x: i32, y: i32) -> Option<GridRect<i32>> {
        self.do_lot_pick_with(x, y, &DemolishSeams::REAL)
    }

    /// Same as [`do_lot_pick`], but using the given seams.
    pub fn do_lot_pick_with(&self, x: i32, y: i32, seams: &DemolishSeams<'_>) -> Option<GridRect<i32>> {
        let view = self.base.view3d.borrow().clone()?;
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        let rect = &mut rect;
        let old = self.picked_occupant.borrow_mut().take();
        drop(old);
        *self.picked_occupant.borrow_mut() = self.pick_demolishable_occupant(x, y);
        let mut pos = [0.0f32; 3];
        let occ = self.picked_occupant.borrow().clone();
        match &occ {
            None => {
                let water = ctx().terrain().get_water_surface_display_state();
                if !view.pick_terrain(x, y, &mut pos, water) {
                    return None;
                }
            }
            Some(o) => o.get_position(&mut pos),
        }
        let (mut cx, mut cz) = (0, 0);
        let city = self.city.borrow().clone().expect("+0x48 spCity (Init)");
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let lot = self.lot_manager_().get_lot(cx, cz, false);
        let info = (seams.view3d)().get_current_view_filter_info();
        let mut from_lot = false;
        if let Some(lot) = &lot
            && lot.is_in_demolishable_state()
        {
            let b = lot.get_building();
            from_lot = match (&info, &b) {
                (Some(i), Some(b)) => (seams.filter_includes)(i, &b.as_occupant()),
                _ => true,
            };
            if from_lot {
                lot.get_bounding_rect(rect);
            }
        }
        if !from_lot {
            match &occ {
                None => *rect = GridRect { x1: cx, y1: cz, x2: cx, y2: cz },
                Some(o) => match o.as_power_pole_occupant() {
                    Some(pole) => {
                        let (mut a, mut b) = (0, 0);
                        pole.get_cell(&mut a, &mut b);
                        *rect = GridRect { x1: a, y1: b, x2: a, y2: b };
                    }
                    None => o.get_bounding_city_cells(rect),
                },
            }
        }
        drop(info);
        Some(*rect)
    }

    /// Recomputes the selection. Uses the drag rect when both points are equal (a lot pick), otherwise the box spanned by the two points. Remembers the old region's area and deletes the region. If the selected cells' lots are in a habitation state of 2 or more and their buildings pass the view filter, lots sticking out of the selection grow it: the region becomes the grown rect with the selection set plus each grown-rect cell whose lot sticks out. Otherwise the region is the plain selection, all set. The cost is reset to 0, then the demolition test runs (region demolition, or occupant demolition for a signpost) and its cost is stored. The old highlight is restored. On a lot pick, the new highlight goes to the lot's building, or else to the first demolishable occupant of the cell when there is no lot, or to the signpost occupant, with highlight 5. The marked cells are coloured by demolishability and the region, the view shows the cost, and a change in area plays a sound.
    pub fn update_selected_region(&self) {
        self.update_selected_region_with(&DemolishSeams::REAL);
    }

    /// Same as [`update_selected_region`], but using the given seams.
    pub fn update_selected_region_with(&self, seams: &DemolishSeams<'_>) {
        let (p, q) = (self.st.borrow().anchor_cell, self.st.borrow().current_cell);
        let (x1, y1, x2, y2, drag) = if p.x == q.x && p.y == q.y {
            let r = self.st.borrow().drag_rect;
            (r.x1, r.y1, r.x2, r.y2, false)
        } else {
            (p.x.min(q.x), p.y.min(q.y), p.x.max(q.x), p.y.max(q.y), true)
        };
        let old = self.st.borrow_mut().selected_region.take();
        let old_area = old.as_deref().map_or(0, region_area);
        drop(old);
        let info = (seams.view3d)().get_current_view_filter_info();
        let info = info;
        let sel = GridRect { x1, y1, x2, y2 };
        let outside = |r: &GridRect<i32>| r.x1 < x1 || r.x2 > x2 || r.y1 < y1 || r.y2 > y2;
        // The lot of a cell when it counts (state >= 2 and the building passes the filter).
        let lot_rect = |x: i32, y: i32| -> Option<GridRect<i32>> {
            let lot = self.lot_manager_().get_lot(x, y, false)?;
            if (lot.get_state().0.cast_signed()) < 2 {
                return None;
            }
            let b = lot.get_building();
            if let (Some(i), Some(b)) = (&info, &b)
                && !(seams.filter_includes)(i, &b.as_occupant())
            {
                return None;
            }
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            Some(r)
        };
        let mut grown = sel;
        let mut grew = false;
        if x1 <= x2 {
            for x in x1..=x2 {
                for y in y1..=y2 {
                    if let Some(r) = lot_rect(x, y)
                        && outside(&r)
                    {
                        grown = union_rect(&grown, &r);
                        grew = true;
                    }
                }
            }
        }
        let region = if grew {
            let w = grown.x2.wrapping_add(1).wrapping_sub(grown.x1).cast_unsigned();
            let h = grown.y2.wrapping_add(1).wrapping_sub(grown.y1).cast_unsigned();
            let mut r = new_region(grown, w, h, false);
            for x in x1..=x2 {
                for y in y1..=y2 {
                    set_region_bit(&mut r, x, y);
                }
            }
            for x in grown.x1..=grown.x2 {
                for y in grown.y1..=grown.y2 {
                    if let Some(lr) = lot_rect(x, y)
                        && outside(&lr)
                    {
                        set_region_bit(&mut r, x, y);
                    }
                }
            }
            r
        } else {
            let w = (1i32.wrapping_sub(x1).wrapping_add(x2)).cast_unsigned();
            let h = (1i32.wrapping_sub(y1).wrapping_add(y2)).cast_unsigned();
            new_region(sel, w, h, true)
        };
        self.st.borrow_mut().selected_region = Some(Box::new(region));
        let mut cost = 0i64;
        self.st.borrow_mut().demolition_cost = 0;
        let demolition = self.demolition.borrow().clone().expect("+0x50 spDemolition (Init)");
        let ok = if !self.st.borrow().picked_is_signpost {
            let reg = self.st.borrow().selected_region.clone();
            demolition.demolish_region(
                false,
                reg.as_deref().unwrap(),
                Demolition_PrivilegeType(1),
                1,
                false,
                None,
                Some(&mut cost),
                None,
                None,
                0,
                0,
            )
        } else {
            let o = self.picked_occupant.borrow().clone();
            demolition.demolish_occupant(
                false,
                o.as_ref(),
                Demolition_PrivilegeType(1),
                1,
                Some(&mut cost),
                false,
                None,
            )
        };
        self.st.borrow_mut().demolition_cost = cost;
        self.st.borrow_mut().can_demolish = ok;
        let h = self.highlighted_occupant.borrow().clone();
        if let Some(h) = h {
            let saved = self.st.borrow().saved_highlight;
            h.set_highlight(saved.cast_signed(), false);
            self.st.borrow_mut().saved_highlight = 0;
            drop(self.highlighted_occupant.borrow_mut().take());
        }
        if !drag {
            if !self.st.borrow().picked_is_signpost {
                let d = self.st.borrow().drag_rect;
                match self.lot_manager_().get_lot(d.x1, d.y1, false) {
                    None => {
                        let om = self.occupant_manager.borrow().clone().expect("+0x70 spOccupantManager (Init)");
                        let mut list = Vec::new();
                        let cell = [d.x1, d.y1];
                        if om.get_occupants_by_standard_city_cells(
                            &mut list,
                            Some(&cell),
                            Some(&cell),
                            DEMOLISH_PICK_OCCUPANT_TYPES,
                            u32::MAX,
                        ) {
                            let filter = self.filter.borrow().clone().expect("+0x68 filter (Init)");
                            for o in &list {
                                if filter.is_occupant_included(Some(o)) {
                                    let cur = self.highlighted_occupant.borrow().clone();
                                    if !same_obj(cur.as_ref(), Some(o)) {
                                        *self.highlighted_occupant.borrow_mut() = Some(o.clone());
                                    }
                                    break;
                                }
                            }
                            om.release_occupant_list(&mut list);
                        }
                        list.clear();
                    }
                    Some(lot) => {
                        if let Some(b) = lot.get_building() {
                            let o = b.as_occupant();
                            let cur = self.highlighted_occupant.borrow().clone();
                            if !same_obj(cur.as_ref(), Some(&o)) {
                                *self.highlighted_occupant.borrow_mut() = Some(o);
                            }
                        }
                    }
                }
            } else {
                let o = self.picked_occupant.borrow().clone();
                let cur = self.highlighted_occupant.borrow().clone();
                if !same_obj(cur.as_ref(), o.as_ref()) {
                    *self.highlighted_occupant.borrow_mut() = o;
                }
            }
            let h = self.highlighted_occupant.borrow().clone();
            if let Some(h) = h {
                self.st.borrow_mut().saved_highlight = h.get_highlight().cast_unsigned();
                h.set_highlight(5, false);
            }
        }
        let c = self.st.borrow().colors;
        let col = |i: usize| -> [f32; 4] { [0, 1, 2, 3].map(|k| f32::from_bits(c[i + k])) };
        let mv = self.marked_view();
        if !self.st.borrow().can_demolish {
            mv.set_cell_color(&col(12));
            mv.set_cell_color_depth_invert(&col(4));
        } else {
            mv.set_cell_color(&col(8));
            mv.set_cell_color_depth_invert(&col(0));
        }
        mv.clear_marked_cells();
        let (region, cost) = {
            let st = self.st.borrow();
            (st.selected_region.clone().unwrap(), st.demolition_cost)
        };
        mv.add_marked_cell_region(&region);
        self.view().set_cost_indicator_with_cost(cost.trunc::<u32>(), 0);
        let area = region_area(&region);
        let sound = |id: u32| match seams.play_sound {
            Some(f) => f(id),
            None => self.play_result_sound(id),
        };
        if old_area != area {
            if !self.st.borrow().can_demolish {
                sound(SOUND_REGION_BAD);
            } else if self.dragging() {
                sound(SOUND_REGION_GROW);
            }
        }
        drop(info);
    }

    /// Stores the cell in the first selection point and sets the dragging flag to the hit result. On a hit: captures the mouse, picks the lot into the rect, copies the first point into the second, empties the occupant, and updates the selection. Plays the mouse-down sound either way and returns true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        let picked = self.do_cell_pick(x, y);
        if let Some(p) = picked {
            self.st.borrow_mut().anchor_cell = p;
        }
        let hit = picked.is_some();
        self.set_dragging(hit);
        if hit {
            self.base.set_capture();
            if let Some(r) = self.do_lot_pick(x, y) {
                self.st.borrow_mut().drag_rect = r;
            }
            let v = self.st.borrow().anchor_cell;
            self.st.borrow_mut().current_cell = v;
            self.selected.borrow_mut().clear();
            self.update_selected_region();
        }
        self.play_result_sound(SOUND_MOUSE_DOWN);
        true
    }

    /// A miss returns true. When not dragging, a change is recorded if the cell differs from the first point, and a picked occupant different from the previous one also counts. On a change, the first point moves to the cell. The second point then becomes the cell. If it already was the cell and nothing changed, returns true without updating. Otherwise updates the selection. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        let Some(cell) = self.do_cell_pick(x, y) else { return true };
        let mut changed = false;
        if !self.dragging() {
            let a = self.st.borrow().anchor_cell;
            changed = !(cell.x == a.x && cell.y == a.y);
            let before = self.picked_occupant.borrow().clone();
            let picked = self.do_lot_pick(x, y);
            if let Some(r) = picked {
                self.st.borrow_mut().drag_rect = r;
            }
            if picked.is_some() && !same_obj(self.picked_occupant.borrow().as_ref(), before.as_ref()) {
                changed = true;
            }
            if changed {
                self.st.borrow_mut().anchor_cell = cell;
            }
            drop(before);
        }
        let b = self.st.borrow().current_cell;
        if cell.x == b.x && cell.y == b.y {
            if !changed {
                return true;
            }
        } else {
            self.st.borrow_mut().current_cell = cell;
        }
        self.update_selected_region();
        true
    }

    /// Returns false when not dragging. Sets the second point to the cell and updates the selection. If the region is not demolishable, clears the cost indicator and plays sound 0x495a6d86. Otherwise the funds drop by the cost and demolition runs: a click (both points equal) on an occupant demolishes the region with that occupant and the screen point, or the occupant alone for a signpost. A drag demolishes the region alone. Clears the cost indicator, passing true. A zero cost plays sound 0x8a5ec5b8. Then clears the selection, ends dragging, and releases mouse capture. Returns true.
    pub fn on_mouse_up_l(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        if !self.dragging() {
            return false;
        }
        if let Some(p) = self.do_cell_pick(x, y) {
            self.st.borrow_mut().current_cell = p;
        }
        self.update_selected_region();
        if !self.st.borrow().can_demolish {
            self.view().clear_cost_indicator(false);
            self.play_result_sound(SOUND_CANNOT_DEMOLISH);
        } else {
            let budget = self.budget_sim.borrow().clone().expect("+0x40 spBudgetSim (Init)");
            let paid = self.st.borrow().demolition_cost;
            budget.set_total_funds(budget.get_total_funds().wrapping_sub(paid));
            let demolition = self.demolition.borrow().clone().expect("+0x50 spDemolition (Init)");
            let (a, b) = (self.st.borrow().anchor_cell, self.st.borrow().current_cell);
            let occ = self.picked_occupant.borrow().clone();
            let mut cost = self.st.borrow().demolition_cost;
            let reg = self.st.borrow().selected_region.clone();
            let reg = reg.as_deref().expect("+0xa0 region (UpdateSelectedRegion)");
            let pr = Demolition_PrivilegeType(1);
            match occ.filter(|_| a.x == b.x && a.y == b.y) {
                Some(o) if !self.st.borrow().picked_is_signpost => {
                    demolition.demolish_region(true, reg, pr, 1, false, None, Some(&mut cost), None, Some(&o), x, y);
                }
                Some(o) => {
                    demolition.demolish_occupant(true, Some(&o), pr, 1, Some(&mut cost), false, None);
                }
                None => {
                    demolition.demolish_region(true, reg, pr, 1, false, None, Some(&mut cost), None, None, 0, 0);
                }
            }
            self.st.borrow_mut().demolition_cost = cost;
            self.view().clear_cost_indicator(true);
            if self.st.borrow().demolition_cost == 0 {
                self.play_result_sound(SOUND_FREE_DEMOLISH);
            }
        }
        self.clear_selected_region();
        self.set_dragging(false);
        self.base.release_capture();
        true
    }

    /// Clears the view's cost indicator, clears the selected region, and returns false.
    pub fn on_mouse_exit(&self) -> bool {
        self.view().clear_cost_indicator(false);
        self.clear_selected_region();
        false
    }

    /// If dragging, stops dragging, releases mouse capture and clears the selected region. Then clears the view's cost indicator without a null check.
    pub fn end_input(&self) {
        if self.dragging() {
            self.set_dragging(false);
            self.base.release_capture();
            self.clear_selected_region();
        }
        self.view().clear_cost_indicator(false);
    }
}

impl Drop for ViewInputControlDemolish {
    /// Releases the set's nodes, then the highlighted occupant, then the picked occupant, and then runs the base drop.
    fn drop(&mut self) {
        self.selected.get_mut().clear();
        self.highlighted_occupant.get_mut().take();
        self.picked_occupant.get_mut().take();
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlDemolish {
    crate::com_macros::view_input_control_faces!(ViewInputControlDemolish);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.base.final_release_with(|| ::av_iface::ViewInputControlInterface::shutdown(self))
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlDemolish);

/// ViewInputControlInterface of `ViewInputControlDemolish`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlDemolish {
    fn init(&self) -> bool {
        ViewInputControlDemolish::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlDemolish::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, win: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, ch: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlDemolish::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlDemolish::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlDemolish::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlDemolish::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlDemolish::on_mouse_exit(self)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<DemolishState>();
    }

    #[test]
    fn initial_state_matches_constructor_contract() {
        let c = ViewInputControlDemolish::new();
        let st = c.st.borrow();
        assert!(!st.dragging);
        assert!(st.can_demolish);
        assert!(!st.picked_is_signpost);
        assert_eq!((st.anchor_cell.x, st.anchor_cell.y), (i32::MIN, i32::MIN));
        assert_eq!((st.current_cell.x, st.current_cell.y), (i32::MIN, i32::MIN));
        assert!(st.selected_region.is_none());
        assert_eq!(st.demolition_cost, 0);
    }

    #[test]
    fn dragging_flag_round_trips() {
        let c = ViewInputControlDemolish::new();
        c.set_dragging(true);
        assert!(c.dragging());
        c.set_dragging(false);
        assert!(!c.dragging());
    }
}
