use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::{
    AppTutorialRegistry, EngineString, PersistResourceKey, RegionalCityInterface, VisualEffectTransitionType,
};
use av_win::win::Window;

use crate::region_view::{RegionViewCity, RegionViewIcon, RzRect, TiledCanvasSource, TiledScrollingCanvas};
use av_iface::{
    Matrix3, RegionalCity_PointOfInterest, RegionalCity_PointOfInterestType, Transform, Vector3, VisualEffectInterface,
};

use av_win::Message;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::time::Time;

/// Message that turns on the plaque's animation (-1564505387).
pub const MSG_SIGNPOST_START: u32 = 0xa2bf_8ad5;
/// Frame message of the animation (-1564505395).
pub const MSG_SIGNPOST_UPDATE: u32 = 0xa2bf_8acd;
/// Message that turns off the animation (-1564505386).
pub const MSG_SIGNPOST_STOP: u32 = 0xa2bf_8ad6;
/// Filho animado (GetChildWindowFromIDRecursive(1248002048)).
pub const ID_SIGNPOST: u32 = 0x4a63_0000;

/// `RegionSignpostAnimatorWinProc`: a window procedure, a reference count, the start time,
/// and the animated window.
#[derive(Default)]
pub struct RegionSignpostAnimatorWinProc {
    st: RefCell<SignpostAnimatorState>,
    /// A reference-counted window.
    pub signpost: RefCell<Option<WinRef>>,
}

/// Plain-data members of `RegionSignpostAnimatorWinProc`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone, Default)]
struct SignpostAnimatorState {
    /// The millisecond system time at the start.
    start_ms: u32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<SignpostAnimatorState>();
};

crate::plain_state::plain_state_accessors!(RegionSignpostAnimatorWinProc, st, {
    start_ms / put_start_ms: u32,
});
// Reference counting is handled by the `Rc` field; dropping the animator releases the `Option` field.

impl RegionSignpostAnimatorWinProc {
    /// The vertical offset of the frame: `(parent_h - signpost_h) * (1 - |sin(phase)|)`, where phase is the elapsed time modulo 1500 ms, as a fraction of 1500, times 2π (6.28318).
    /// The sine uses an x86-libm-compatible implementation.
    pub fn bounce_offset(elapsed_ms: u32, parent_h: i32, signpost_h: i32) -> f64 {
        let sine = framework::x86_libm::sin(f64::from((elapsed_ms % 1500).cast_signed()) / 1500.0 * 6.28318);
        let scale = 1.0 - sine.abs();
        f64::from(parent_h.wrapping_sub(signpost_h)) * scale
    }
}

impl WinProcInterface for RegionSignpostAnimatorWinProc {
    /// Answers queries for the `WinProcInterface` and `Object` interfaces.
    fn query_interface(&self, iid: u32) -> bool {
        iid == av_win::ids::IID_IGZUNKNOWN || iid == av_win::ids::IID_IGZWINPROC
    }

    /// Start stores the clock and swaps the held child for the one with id 0x4a630000 (returns true). Frame moves the sign to (0, [`Self::bounce_offset`]) (false). End releases the held child (true). Other messages return false.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        match msg.msg_type {
            MSG_SIGNPOST_START => {
                self.put_start_ms(Time::get_millisecond_system_time());
                let child = win.get_child_window_from_id_recursive(ID_SIGNPOST);
                let same = match (&*self.signpost.borrow(), &child) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    let old = std::mem::replace(&mut *self.signpost.borrow_mut(), child);
                    drop(old);
                }
                true
            }
            MSG_SIGNPOST_UPDATE => {
                let Some(s) = self.signpost.borrow().clone() else { return false };
                let t = Time::get_millisecond_system_time();
                let parent = s.get_parent_win().expect("GetParentWin");
                let offset = Self::bounce_offset(t.wrapping_sub(self.start_ms()), parent.get_h(), s.get_h());
                s.win_move_to(0, offset.trunc_sat::<i32>());
                false
            }
            MSG_SIGNPOST_STOP => {
                let old = self.signpost.borrow_mut().take();
                drop(old);
                true
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// WinRegionView (sheet R4-O1-05a: constructor, Shutdown, destructor, SetArea, invalidation and signposts)
// ---------------------------------------------------------------------------------------------

/// Children of the signpost: city name, mayor, budget, population, commercial jobs, industrial jobs, negative budget (ids 1247092736 + 0..6).
pub const ID_SIGNPOST_CITY_NAME: u32 = 0x4a55_2000;
pub const ID_SIGNPOST_MAYOR_NAME: u32 = 0x4a55_2001;
pub const ID_SIGNPOST_BUDGET: u32 = 0x4a55_2002;
pub const ID_SIGNPOST_POPULATION: u32 = 0x4a55_2003;
pub const ID_SIGNPOST_COMMERCIAL_JOBS: u32 = 0x4a55_2004;
pub const ID_SIGNPOST_INDUSTRIAL_JOBS: u32 = 0x4a55_2005;
pub const ID_SIGNPOST_BUDGET_NEGATIVE: u32 = 0x4a55_2006;
/// The three difficulty marks (1812395168, -1408830268, -871959345): SetFlag(1, level == i).
pub const ID_SIGNPOST_DIFFICULTY: [u32; 3] = [0x6c06_f4a0, 0xac06_f4c4, 0xcc06_f4cf];
/// The approval bar (1247096832), a WinAuraBarInterface (0x4a5d1208).
pub const ID_SIGNPOST_AURA_BAR: u32 = 0x4a55_3000;
/// The child hidden when there is no city (1247150083): SetFlag(2, false).
pub const ID_SIGNPOST_NO_CITY: u32 = 0x4a56_0003;
/// The approval bar's image is a buffer created with (0, 0x46a006b0, 0x14416327, 9, false).
pub const AURA_BAR_IMAGE: (u32, u32, u32) = (0, 0x46a0_06b0, 0x1441_6327);
/// The default cost of founding the city (`InitSignpost`: `l224.f7c = 10000`).
pub const DEFAULT_NEW_CITY_COST: i32 = 10000;
/// The key of the exemplar that gives the cost: {0x6534284a, 0xe7e2c2db, 0xc8e8f6c5} (the 64-bit immediate
/// -1737612258660046774 and the -924256571), requested from spRM with the IID 0xa52160f5, and the
/// propriedade 0x6a9c7718, read through the property value helper.
pub const NEW_CITY_COST_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xc8e8_f6c5 };
pub const NEW_CITY_COST_PROPERTY: u32 = 0x6a9c_7718;
/// Group of the sign windows (`UpdateSignpost`: `movabsq 0x96a006b000000000`, type 0).
pub const SIGNPOST_GROUP: u32 = 0x96a0_06b0;
/// The tutorial signpost: instance -900492477 and id 173349971.
pub const TUTORIAL_SIGNPOST: (u32, u32) = (0xca53_9343, 0x0a55_1c53);
/// The IID used to connect the notification target (a `WinBtnInterface`) when the script is set up.
pub const SETUP_SCRIPT_IID: u32 = 0x8810;

/// Table of two map icon types, 16 bytes each: id at offset 0, the point-of-interest type at offset 4, and the effect name (C string) at offset 8.
pub struct MapIconType {
    pub id: u32,
    pub poi_type: u32,
    pub effect: &'static str,
}
pub const MAP_ICON_TYPES: [MapIconType; 2] = [
    MapIconType { id: 0xebab_b1b0, poi_type: 0, effect: "region_airport" },
    MapIconType { id: 0xebab_b1b1, poi_type: 1, effect: "region_seaport" },
];
/// Projects the city's position and the points onto the region's screen.
pub const UC_X_SX: f32 = f32::from_bits(0x3db5_04f3); // 0.088388346
pub const UC_X_SY: f32 = f32::from_bits(0x3c95_f619); // 0.018305825
pub const UC_Z_SX: f32 = f32::from_bits(0xbd15_f619); // -0.03661165
pub const UC_Z_SY: f32 = f32::from_bits(0x3d35_04f3); // 0.044194173
pub const UC_Y_SY: f32 = f32::from_bits(0xbda9_af0a); // -0.08285339
pub const UC_ZERO: f32 = f32::from_bits(0);
/// Magic constant 12582912.0 (1.5 × 2^23): adding it to a value and subtracting its bit pattern rounds the value to the nearest integer.
pub const UC_MAGIC: f32 = f32::from_bits(0x4b40_0000);

/// Hook used by the `*_with` variants, which call it in place of `InvalidateRegion`, `UpdateSignpost` and `UpdateCity`.
pub type CityHook<'a> = &'a mut dyn FnMut(&Rc<RegionViewCity>);

fn round_magic(v: f32) -> i32 {
    (v + UC_MAGIC).to_bits().wrapping_add(0xb4c0_0000).cast_signed()
}

/// The three slots of `SL::spRenderer` (Render3DInterface) that the regional view calls; the
/// `SlRenderer` takes them to the real renderer.
pub trait RegionViewRenderer {
    /// The redraw request, which invalidates all regions or a single region.
    fn slot_a0(&self);
    /// Shutdown: removes the canvas from the drawing passes (Init puts it there with `slot_100`).
    fn slot_108(&self, canvas: &Rc<TiledScrollingCanvas>);
    /// Init adds the canvas as a view object, with arguments canvas, 0 and 1000.
    fn slot_100(&self, canvas: &Rc<TiledScrollingCanvas>);
}

/// The real `SL::spRenderer` (Render3DInterface) seen through the two slots that the view uses.
struct SlRenderer(Rc<dyn av_iface::Render3DInterface>);
impl RegionViewRenderer for SlRenderer {
    fn slot_a0(&self) {
        self.0.force_full_redraw();
    }
    /// Removes the canvas from the 3D renderer, through the `ViewObject3DInterface` interface.
    fn slot_108(&self, canvas: &Rc<TiledScrollingCanvas>) {
        let o: Rc<dyn av_iface::ViewObject3DInterface> = canvas.clone();
        self.0.remove_view_object(Some(&o));
    }
    /// Adds the canvas to the 3D renderer as an `ViewObject3DInterface` object.
    fn slot_100(&self, canvas: &Rc<TiledScrollingCanvas>) {
        let o: Rc<dyn av_iface::ViewObject3DInterface> = canvas.clone();
        self.0.add_view_object(Some(&o), 0, 1000);
    }
}

/// The renderer is available whenever the region screen is set up; a view made without it (as in unit tests) has none and skips those calls.
fn sl_renderer_opt() -> Option<Rc<dyn RegionViewRenderer>> {
    let r = ctx().try_renderer()?;
    Some(Rc::new(SlRenderer(r)))
}

/// The language utility from the language manager, index 0. The original tests neither.
pub(crate) fn language_utility() -> Rc<dyn av_win::controls::value_support::LanguageUtility> {
    av_win::controls::value_support::language_utility()
        .expect("RZ::LM()->GetLanguageUtility(0) (the original does not test it)")
}

/// cSLBuffer(type, group, instance, color, false).buffer (av_lib's cSLBuffer over `SL::spRM`).
pub fn sl_buffer(t: u32, g: u32, i: u32, color: u32) -> Option<Rc<dyn av_iface::BufferInterface>> {
    ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, color, false).buffer.clone()
}

/// Founding cost defaults to 10000. When the resource manager is present and its `NEW_CITY_COST_KEY` (0xa52160f5) resource lookup succeeds, the value is read from the exemplar's property 0x6a9c7718 instead.
fn new_city_cost() -> i32 {
    let mut cost = DEFAULT_NEW_CITY_COST;
    if let Some(rm) = ctx().try_rm()
        && let Some(exemplar) = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*rm, &NEW_CITY_COST_KEY)
    {
        let holder = exemplar.as_isc_property_holder().expect("AsISCPropertyHolder (the original does not test it)");
        ::av_lib::property::PropertyHelp::get_property_value_sint32(&*holder, NEW_CITY_COST_PROPERTY, &mut cost);
    }
    cost
}
/// CLSID of DrawContext (`COM_DrawContextCLSID`), the class `RenderTile` asks COM for.
pub const CLSID_GZ_DRAW_CONTEXT: u32 = 0x0ae6_320e;

/// Creates the draw context for the second tile loop of rendering, as a `DrawContext`.
/// The port has no global COM object table reaching the graphic crate's factories, so the factory is called directly, the same way the buffer class is created (`gzcom_create_buffer`).
// The class factory shape returns an `Option`; the unit tests of this module depend on it.
#[allow(
    clippy::unnecessary_wraps,
    reason = "the tests check the context is created; the Option is the create-or-fail contract"
)]
fn gzcom_create_draw_context() -> Option<Rc<dyn av_win::draw::DrawContextInterface>> {
    // A fresh context draws into a region tile buffer, never the screen: no damage to report (W1.7).
    Some(Rc::new(av_win::graphic_bind::GCtx(graphic::draw::DrawContext::new(), std::cell::Cell::new(false))))
}

use framework::cast::*;
use framework::x86::cvttsd2si64;

/// Creates a visual effect by name into the slot; whether it was created.
type CreateEffectFn<'a> = dyn FnMut(&str, &mut Option<Rc<dyn VisualEffectInterface>>) -> bool + 'a;

/// `floorf` like the original's `roundss $0x9`.
fn floorf(x: f32) -> f32 {
    x.floor()
}

/// The region view window, with a base window and a tiled scrolling canvas source.
pub struct WinRegionView {
    pub base: Window,
    me: Weak<Self>,
    st: RefCell<RegionViewState>,
    /// A reference-counted buffer. Init loads it, and `RenderTile` uses it.
    pub background: RefCell<Option<Rc<dyn av_iface::BufferInterface>>>,
    /// The selected region view city (selecionada).
    pub selected_city: RefCell<Option<Rc<RegionViewCity>>>,
    /// A list of region view cities.
    pub cities: RefCell<Vec<Rc<RegionViewCity>>>,
    /// The tiled scrolling canvas.
    pub canvas: RefCell<Option<Rc<TiledScrollingCanvas>>>,
    /// A list of reference-counted buffers.
    pub buffers: RefCell<Vec<Option<Rc<dyn av_iface::BufferInterface>>>>,
}

/// Plain-data members of `WinRegionView`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct RegionViewState {
    /// The index of the region. `UpdateSignpost` reads it through `GetNation()->GetRegion()`.
    region_index: u32,
    /// The scroll position.
    scroll_x: i32,
    scroll_y: i32,
    /// The instance and id of the signpost window (`SetSignpostType`); 0 turns the signposts off.
    signpost_instance: u32,
    signpost_id: u32,
    /// The grid and selection colors (read by `RenderTile`).
    grid_color: u32,
    selection_color: u32,
    /// The constructor writes 0 to `byte_1a8`, then 0x00010001 starting at the next byte (so
    /// `signpost_all` and `grid` are on), and 0x0100 four bytes after that (so `tutorial_arrow` is
    /// on).
    byte_1a8: u8,
    /// Signposts on all cities, and also without a city (`SetSignpostMode`).
    signpost_all: bool,
    signpost_empty: bool,
    /// Grid (`EnableGrid`), and labels (`EnableLabels`).
    grid: bool,
    labels: bool,
    labels_selected: bool,
    /// Only in Avenue: a host UI draws the city and mayor names itself, so the map skips its own name
    /// text (the map-mode icons stay). Off unless a host turns it on.
    hosted_labels: bool,
    /// Only in Avenue: a host UI draws the picked tile's highlight itself, so the map skips its
    /// selection tint. Off unless a host turns it on.
    hosted_selection_tint: bool,
    /// The tutorial arrow (`EnableTutorialArrow`).
    tutorial_arrow: bool,
    /// The map mode (`SetMapMode`).
    map_mode: i32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<RegionViewState>();
};

crate::plain_state::plain_state_accessors!(WinRegionView, st, {
    region_index / put_region_index: u32,
    scroll_x / put_scroll_x: i32,
    scroll_y / put_scroll_y: i32,
    signpost_instance / put_signpost_instance: u32,
    signpost_id / put_signpost_id: u32,
    grid_color / put_grid_color: u32,
    selection_color / put_selection_color: u32,
    byte_1a8 / put_byte_1a8: u8,
    signpost_all / put_signpost_all: bool,
    signpost_empty / put_signpost_empty: bool,
    grid / put_grid: bool,
    labels / put_labels: bool,
    labels_selected / put_labels_selected: bool,
    hosted_labels / put_hosted_labels: bool,
    hosted_selection_tint / put_hosted_selection_tint: bool,
    tutorial_arrow / put_tutorial_arrow: bool,
    map_mode / put_map_mode: i32,
});

impl WinRegionView {
    /// Constructs the view on top of a window. Extra state is zeroed; the canvas and image references are null, the buffer list is empty, and the flag bytes get their defaults.
    /// Two fields are left unwritten and start at zero.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            base: Window::new(),
            me: me.clone(),
            st: RefCell::new(RegionViewState {
                region_index: 0,
                scroll_x: 0,
                scroll_y: 0,
                signpost_instance: 0,
                signpost_id: 0,
                grid_color: 0,
                selection_color: 0,
                byte_1a8: 0,
                signpost_all: true,
                signpost_empty: false,
                grid: true,
                labels: false,
                labels_selected: false,
                hosted_labels: false,
                hosted_selection_tint: false,
                tutorial_arrow: true,
                map_mode: 0,
            }),
            background: RefCell::new(None),
            selected_city: RefCell::new(None),
            cities: RefCell::new(Vec::new()),
            canvas: RefCell::new(None),
            buffers: RefCell::new(Vec::new()),
        });
        let w: av_win::win::WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    fn me_win(&self) -> av_win::win::WinRef {
        self.me.upgrade().expect("cSC4WinRegionView vivo")
    }

    fn is_selected(&self, city: &RegionViewCity) -> bool {
        self.selected_city.borrow().as_ref().is_some_and(|s| std::ptr::eq(&raw const **s, city))
    }

    /// Marks every tile of the canvas dirty, clears the per-city flag byte of each city, then calls into the renderer. The canvas is not checked for null.
    pub fn invalidate_all_regions(&self) {
        let canvas = self.canvas.borrow().clone().expect("canvas +0x1a0");
        for t in canvas.tiles.borrow_mut().iter_mut() {
            t.dirty = true;
        }
        for c in self.cities.borrow().iter() {
            // `movb $0, 0x50(city)`: only the low byte.
            c.st.borrow_mut().span_state_50 &= !0xff;
        }
        if let Some(r) = sl_renderer_opt() {
            r.slot_a0();
        }
    }

    /// Clears the selection. For each city, stops each effect (with argument 0) in order and empties the effect list. Then empties the city vector and invalidates all regions.
    pub fn clear_cities(&self) {
        let sel = self.selected_city.borrow_mut().take();
        drop(sel);
        let cities = self.cities.borrow().clone();
        for c in &cities {
            let effects = c.effects.borrow().clone();
            for e in &effects {
                e.stop(VisualEffectTransitionType(0));
            }
            drop(effects);
            // list::clear: the nodes go out from front to back.
            let old = std::mem::take(&mut *c.effects.borrow_mut());
            for e in old {
                drop(e);
            }
        }
        drop(cities);
        self.cities.borrow_mut().clear();
        self.invalidate_all_regions();
    }

    /// If the view is initialised: clears the cities, releases the buffers from last to first, removes the canvas from the renderer, shuts it down and releases it, releases the remaining handle, then shuts down the base window. Always returns true.
    pub fn shutdown_region_view(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.clear_cities();
        loop {
            let b = self.buffers.borrow_mut().pop();
            match b {
                Some(b) => drop(b),
                None => break,
            }
        }
        let canvas = self.canvas.borrow().clone();
        if let Some(c) = canvas {
            if let Some(r) = sl_renderer_opt() {
                r.slot_108(&c);
            }
            c.shutdown();
            let old = self.canvas.borrow_mut().take();
            drop(old);
        }
        let b = self.background.borrow_mut().take();
        drop(b);
        av_win::win::base::shutdown(self);
        true
    }

    /// Sets the window area, then initialises the canvas with the window's width and height in 256×256 tiles. The canvas is not checked for null.
    pub fn set_area_region_view(&self, l: i32, t: i32, r: i32, b: i32) -> bool {
        av_win::win::base::set_area(self, l, t, r, b);
        let canvas = self.canvas.borrow().clone().expect("canvas +0x1a0 (the original does not test)");
        let w = self.get_w();
        let h = self.get_h();
        let me = self.me.upgrade().expect("cSC4WinRegionView vivo");
        canvas.init(w, h, 256, 256, Some(me as Rc<dyn TiledCanvasSource>))
    }

    /// In a tutorial city whose tutorial record item (looked up by the tutorial GUID) is active, the mayor's name is emptied.
    /// The record is fetched from the tutorial registry before anything else.
    pub fn filter_tutorial_mayor_name(city: &dyn RegionalCityInterface, name: &mut EngineString) {
        let app = ctx().sc4();
        let reg = app.get_tutorial_registry();
        Self::filter_tutorial_mayor_name_with(&reg, city, name);
    }

    /// [`Self::filter_tutorial_mayor_name`] with the record already obtained.
    pub fn filter_tutorial_mayor_name_with(
        reg: &AppTutorialRegistry,
        city: &dyn RegionalCityInterface,
        name: &mut EngineString,
    ) {
        if !city.is_tutorial() {
            return;
        }
        let guid = city.get_tutorial_guid();
        let active = reg.get_item(guid).is_some_and(|it| it.active);
        if !active {
            return;
        }
        name.resize(0);
    }

    /// Screen rectangle of a city's image: left is floor(x) minus the scroll x; top is floor(y) minus the scroll y minus the image height; right and bottom are left and top plus the buffer area's size.
    /// Computed in f32 and truncated toward zero.
    pub fn get_region_screen_rect(&self, city: &RegionViewCity) -> RzRect {
        let img = city.img();
        let l = av_iface::types::cvttss2si(floorf(city.x) - self.scroll_x().to_f32_lossy());
        let top_f = floorf(city.y) - self.scroll_y().to_f32_lossy();
        let h = img.height().to_f32_lossy();
        let t = av_iface::types::cvttss2si(top_f - h);
        let a = img.get_buffer_area();
        let r = l.wrapping_add(a.right).wrapping_sub(a.left);
        let a = img.get_buffer_area();
        let b = t.wrapping_add(a.bottom).wrapping_sub(a.top);
        RzRect { l, t, r, b }
    }

    /// Invalidates the image's rectangle in the region (from the screen rectangle, converted back to region space by adding the scroll) on the canvas. Then calls the renderer and updates the signpost.
    pub fn invalidate_region(&self, city: &RegionViewCity) {
        self.invalidate_region_canvas(city);
        self.update_signpost(city);
    }

    /// Returns the rectangle invalidated on the canvas: the part of [`Self::invalidate_region`] before the signpost update.
    pub fn invalidate_region_canvas(&self, city: &RegionViewCity) -> RzRect {
        let img = city.img();
        let (sx, sy) = (self.scroll_x(), self.scroll_y());
        let left_x0 = av_iface::types::cvttss2si(floorf(city.x) - sx.to_f32_lossy());
        let top_f = floorf(city.y) - sy.to_f32_lossy();
        let top_fy = top_f - img.height().to_f32_lossy();
        let top_y = av_iface::types::cvttss2si(top_fy);
        let left_x = left_x0.wrapping_add(sx);
        let top_abs = top_y.wrapping_add(sy);
        let a = img.get_buffer_area();
        let r = RzRect {
            l: left_x,
            t: top_abs,
            r: a.right.wrapping_add(left_x.wrapping_sub(a.left)),
            b: a.bottom.wrapping_add(top_abs.wrapping_sub(a.top)),
        };
        let canvas = self.canvas.borrow().clone().expect("canvas +0x1a0 (the original does not test)");
        canvas.invalidate_rect(r);
        if let Some(r) = sl_renderer_opt() {
            r.slot_a0();
        }
        r
    }

    /// Places the signpost centred horizontally, with its base at the middle of the image's rectangle, and fills in its children.
    /// For a founded city: name, mayor (filtered), difficulty marks, budget (child +2, or child +6 when the budget is negative and that child exists), population and jobs as number strings, and approval = signed mayor rating / 200 + 0.5.
    /// Without a founded city: the cost (10000, or the instance's value) goes in the budget child. Without any city, child 0x4a560003 loses flag 2 and approval is 0.5.
    /// The approval bar (id 0x4a553000) receives the value and the fixed image.
    pub fn init_signpost(&self, city: &RegionViewCity, regional: Option<&Rc<dyn RegionalCityInterface>>) {
        let sp = city.signpost.borrow().clone().expect("signpost +0x48 (the original does not test)");
        let rect = self.get_region_screen_rect(city);
        let cx = rect.r.wrapping_add(rect.l) / 2;
        let cy = rect.b.wrapping_add(rect.t) / 2;
        let w = sp.get_w();
        let x = cx.wrapping_sub(w / 2);
        let h = sp.get_h();
        sp.win_move_to(x, cy.wrapping_sub(h));
        let value: f64;
        if let Some(rc) = regional.filter(|c| c.get_established()) {
            let rc = rc.clone();
            let mut name = EngineString::from_str("");
            let mut mayor = EngineString::from_str("");
            rc.get_city_name(&mut name);
            rc.get_mayor_name(&mut mayor);
            Self::filter_tutorial_mayor_name(&*rc, &mut mayor);
            if let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_CITY_NAME) {
                c.set_caption(name.as_str());
            }
            if let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_MAYOR_NAME) {
                c.set_caption(mayor.as_str());
            }
            for (i, id) in ID_SIGNPOST_DIFFICULTY.iter().enumerate() {
                if let Some(c) = sp.get_child_window_from_id_recursive(*id) {
                    c.set_flag(1, rc.get_difficulty_level() == i.trunc::<i32>());
                }
            }
            if let Some(budget_child) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_BUDGET) {
                let negative_child = sp.get_child_window_from_id_recursive(ID_SIGNPOST_BUDGET_NEGATIVE);
                let budget = rc.get_budget();
                let money = ::av_lib::utility::make_money_string(cvttsd2si64(budget));
                match negative_child {
                    Some(negative_child) if budget < 0.0 => {
                        budget_child.hide_window();
                        negative_child.set_caption(money.as_str());
                        negative_child.show_window();
                    }
                    negative_child => {
                        if let Some(negative_child) = negative_child {
                            negative_child.hide_window();
                        }
                        budget_child.set_caption(money.as_str());
                        budget_child.show_window();
                    }
                }
            }
            let lu = language_utility();
            let mut s = String::new();
            if let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_POPULATION) {
                lu.make_number_string(i64::from(rc.get_population()), &mut s);
                c.set_caption(&s);
            }
            if let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_COMMERCIAL_JOBS) {
                lu.make_number_string(i64::from(rc.get_commercial_jobs()), &mut s);
                c.set_caption(&s);
            }
            if let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_INDUSTRIAL_JOBS) {
                lu.make_number_string(i64::from(rc.get_industrial_jobs()), &mut s);
                c.set_caption(&s);
            }
            let rating = rc.get_mayor_rating().trunc::<i8>();
            value = f64::from(rating) / 200.0 + 0.5;
        } else {
            let cost = new_city_cost();
            if let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_BUDGET) {
                let money = ::av_lib::utility::make_money_string(i64::from(cost));
                c.set_caption(money.as_str());
            }
            if regional.is_none()
                && let Some(c) = sp.get_child_window_from_id_recursive(ID_SIGNPOST_NO_CITY)
            {
                c.set_flag(2, false);
            }
            value = 0.5;
        }
        if let Some(bar) = sp.get_child_as_recursive(ID_SIGNPOST_AURA_BAR, av_iface::IID_WIN_AURA_BAR) {
            let bar: Rc<dyn av_iface::WinAuraBarInterface> =
                crate::win_aura_bar::WinAuraBar::concrete(&bar).expect("cISC4WinAuraBar");
            bar.set_value(value);
            let (t, g, i) = AURA_BAR_IMAGE;
            let img = ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, 9, false);
            if let Some(b) = img.buffer.as_ref() {
                bar.set_image(Some(b));
            }
        }
    }

    /// Removes the previous signpost. Finds the city of the next active tutorial, using the active region's city at its position.
    /// That is the tutorial signpost when the tutorial arrow is on, its position is this city's (not negative) and it is not the selected city. Otherwise a signpost is only created when signposts are enabled and either the all-cities flag or a selected city is set.
    /// The region city at that position must exist (and, outside the tutorial, be founded), unless the empty-city flag is set.
    /// Creates the signpost window (ids 0, 0x96a006b0, instance) as a child of this view, initialises it with [`Self::init_signpost`], connects the notification targets and attaches the animator.
    /// The window manager's focus is saved beforehand and restored at the end, if still valid.
    pub fn update_signpost(&self, city: &RegionViewCity) {
        let old = city.signpost.borrow().clone();
        if let Some(w) = old {
            self.child_delete(&w);
            let o = city.signpost.borrow_mut().take();
            drop(o);
        }
        let (mut gx, mut gy) = (-1i32, -1i32);
        let app = ctx().sc4();
        let reg = app.get_tutorial_registry();
        let nation = app.get_nation().expect("GetNation (the original does not test)");
        let region = nation.get_active_region().expect("GetActiveRegion (the original does not test)");
        if let Some(item) = reg.get_next_active(&*region) {
            let c =
                AppTutorialRegistry::get_regional_city(item.id).expect("GetRegionalCity (the original does not test)");
            c.get_position(&mut gx, &mut gy);
        }
        let cx = (city.f8.trunc::<u32>()).cast_signed();
        let cy = ((city.f8 >> 32) as u32).cast_signed();
        let selected = self.is_selected(city);
        let tutorial = if self.tutorial_arrow() && gx == cx && (gx | gy) >= 0 && gy == cy && !selected {
            true
        } else {
            if self.signpost_instance() == 0 || (!self.signpost_all() && !selected) {
                return;
            }
            false
        };
        let nation = app.get_nation().expect("GetNation (the original does not test)");
        let r = nation.get_region(self.region_index()).expect("GetRegion (the original does not test)");
        let rc = r.get_city(cx, cy);
        match &rc {
            None => {
                if !self.signpost_empty() {
                    return;
                }
            }
            Some(c) => {
                if !tutorial && !c.get_established() && !self.signpost_empty() {
                    return;
                }
            }
        }
        let (instance, id) = if tutorial { TUTORIAL_SIGNPOST } else { (self.signpost_instance(), self.signpost_id()) };
        let key = PersistResourceKey { type_id: 0, group_id: SIGNPOST_GROUP, instance_id: instance };
        let wm = av_win::services::wm().expect("cRZSysServPtr<cIGZWinMgr> (the original does not test)");
        let focus = wm.get_focus();
        let parent = self.me_win();
        let created = ::av_lib::utility::game_create_window_from_script(&key, Some(&parent), id);
        let same = match (&*city.signpost.borrow(), &created) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let o = city.signpost.replace(created);
            drop(o);
        }
        if city.signpost.borrow().is_some() {
            self.init_signpost(city, rc.as_ref());
            let sp = city.signpost.borrow().clone().expect("placa +0x48");
            let target = self.get_notification_target();
            sp.enum_children(av_win::ids::IID_IGZWIN, &mut |_, _, c| setup_script(c, target.as_ref()));
            if let Some(g) = av_win::controls::r#gen::as_win_gen(&*sp) {
                g.set_win_proc(Some(Rc::new(RegionSignpostAnimatorWinProc::default())));
            }
        }
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
    }

    /// Sets the tutorial arrow flag.
    pub fn enable_tutorial_arrow(&self, on: bool) {
        self.put_tutorial_arrow(on);
    }

    /// Returns the selected city, if any.
    pub fn get_selected_city(&self) -> Option<Rc<RegionViewCity>> {
        self.selected_city.borrow().clone()
    }

    /// Sets the all-cities and empty-city signpost flags.
    pub fn set_signpost_mode(&self, all: bool, empty: bool) {
        self.put_signpost_all(all);
        self.put_signpost_empty(empty);
    }

    /// Sets the labels flag and the second label flag, then invalidates all regions.
    pub fn enable_labels(&self, labels: bool, f1ad: bool) {
        self.put_labels(labels);
        self.put_labels_selected(f1ad);
        self.invalidate_all_regions();
    }

    /// Only in Avenue: a host UI draws the names, so the map leaves its city and mayor names out.
    /// The caller draws the map again (`invalidate_all_regions`).
    pub fn set_hosted_labels(&self, hosted: bool) {
        self.put_hosted_labels(hosted);
    }

    /// Only in Avenue: a host UI draws the picked tile's highlight, so the map leaves its selection
    /// tint out. The caller draws the map again (`invalidate_all_regions`).
    pub fn set_hosted_selection_tint(&self, hosted: bool) {
        self.put_hosted_selection_tint(hosted);
    }

    /// Sets the grid flag, then invalidates all regions.
    pub fn enable_grid(&self, on: bool) {
        self.put_grid(on);
        self.invalidate_all_regions();
    }

    /// Sets the map mode, then invalidates all regions.
    pub fn set_map_mode(&self, mode: i32) {
        self.put_map_mode(mode);
        self.invalidate_all_regions();
    }

    /// Searches cities from last to first. A city matches when the point, relative to its image, lies within its area and in an opaque span of its span list.
    /// Spans are found by a lower-bound search over the packed coordinates (unsigned comparison), with an odd index meaning opaque.
    pub fn get_city_at_point(&self, x: i32, y: i32) -> Option<Rc<RegionViewCity>> {
        let cities = self.cities.borrow();
        let last = (cities.len().trunc::<u32>()).wrapping_sub(1).cast_signed();
        if last < 0 {
            return None;
        }
        (0..=last.wrap::<usize>())
            .rev()
            .find(|&idx| self.city_covers_point(&cities[idx], x, y))
            .map(|idx| cities[idx].clone())
    }

    /// Whether the point (view coordinates) lies within the city's area and in an opaque span of its span list.
    /// Spans are found by a lower-bound search over the packed coordinates (unsigned comparison), with an odd index meaning opaque.
    fn city_covers_point(&self, c: &RegionViewCity, x: i32, y: i32) -> bool {
        let (sx, sy) = (self.scroll_x(), self.scroll_y());
        let img = c.img();
        let l = av_iface::types::cvttss2si(floorf(c.x) - sx.to_f32_lossy());
        let h = img.height();
        let px = x.wrapping_sub(l);
        let a = img.get_buffer_area();
        if a.left > px {
            return false;
        }
        let t = av_iface::types::cvttss2si((floorf(c.y) - sy.to_f32_lossy()) - h.to_f32_lossy());
        let py = y.wrapping_sub(t);
        if a.top > py || a.right <= px || a.bottom <= py {
            return false;
        }
        let key = px.wrapping_add(py.wrapping_shl(16)).wrapping_add(1).cast_unsigned();
        let spans = &c.spans;
        let (mut first, mut len) = (0usize, spans.len());
        while len != 0 {
            let half = len / 2;
            if spans[first + half] >= key {
                len = half;
            } else {
                first += half + 1;
                len = len - 1 - half;
            }
        }
        first & 1 != 0
    }

    /// Clears the selection and invalidates the previously selected city.
    pub fn clear_selection(&self) {
        self.clear_selection_with(&mut |c| self.invalidate_region(c));
    }

    /// Like [`Self::clear_selection`], but calls the given hook instead of invalidating the region.
    pub fn clear_selection_with(&self, invalidate: CityHook<'_>) {
        let old = self.selected_city.borrow_mut().take();
        if let Some(c) = old {
            invalidate(&c);
        }
    }

    /// Selects the city at the point via [`Self::get_city_at_point`]. If the selection changed, stores it, invalidates the new city (if any), then the old one (if any).
    pub fn select_city(&self, x: i32, y: i32) {
        self.select_city_with(x, y, &mut |c| self.invalidate_region(c));
    }

    /// Like [`Self::select_city`], but calls the given hook instead of invalidating the region.
    pub fn select_city_with(&self, x: i32, y: i32, invalidate: CityHook<'_>) {
        let new = self.get_city_at_point(x, y);
        let old = self.selected_city.borrow().clone();
        let same = match (&new, &old) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        *self.selected_city.borrow_mut() = new.clone();
        if let Some(c) = &new {
            invalidate(c);
        }
        if let Some(c) = &old {
            invalidate(c);
        }
    }

    /// The image's rectangle in the region's space: left and top are computed as in the screen rectangle, with the scroll added back; right and bottom come from the buffer area's size.
    pub fn get_region_playfield_rect(&self, city: &RegionViewCity) -> RzRect {
        let img = city.img();
        let (sx, sy) = (self.scroll_x(), self.scroll_y());
        let l0 = av_iface::types::cvttss2si(floorf(city.x) - sx.to_f32_lossy());
        let top_f = floorf(city.y) - sy.to_f32_lossy();
        let t0 = av_iface::types::cvttss2si(top_f - img.height().to_f32_lossy());
        let l = sx.wrapping_add(l0);
        let t = t0.wrapping_add(sy);
        let a = img.get_buffer_area();
        let r = l.wrapping_add(a.right).wrapping_sub(a.left);
        let a = img.get_buffer_area();
        let b = t.wrapping_add(a.bottom).wrapping_sub(a.top);
        RzRect { l, t, r, b }
    }

    /// Does nothing if the scroll position is unchanged. Otherwise stores the new position, recenters each signpost horizontally on x with its base at the middle of the region's screen rectangle, and scrolls the canvas to the position.
    pub fn set_scroll_pos(&self, x: i32, y: i32) {
        self.set_scroll_pos_with(x, y, &mut |x, y| {
            let canvas = self.canvas.borrow().clone().expect("canvas +0x1a0 (the original does not test)");
            canvas.scroll_to(x, y);
        });
    }

    /// Variant of [`Self::set_scroll_pos`] that passes the canvas scroll call to the supplied `scroll_to` callback, so it can be observed in tests.
    pub fn set_scroll_pos_with(&self, x: i32, y: i32, scroll_to: &mut dyn FnMut(i32, i32)) {
        if self.scroll_x() == x && self.scroll_y() == y {
            return;
        }
        self.put_scroll_x(x);
        self.put_scroll_y(y);
        let cities = self.cities.borrow().clone();
        for c in &cities {
            let sp = c.signpost.borrow().clone();
            if let Some(sp) = sp {
                let r = self.get_region_screen_rect(c);
                let cx = r.r.wrapping_add(r.l) / 2;
                let cy = r.b.wrapping_add(r.t) / 2;
                let w = sp.get_w();
                let px = cx.wrapping_sub(w / 2);
                let h = sp.get_h();
                sp.win_move_to(px, cy.wrapping_sub(h));
            }
        }
        scroll_to(self.scroll_x(), self.scroll_y());
    }

    /// Stores the signpost instance and id, then updates the signpost of each city in list order.
    pub fn set_signpost_type(&self, instance: u32, id: u32) {
        self.set_signpost_type_with(instance, id, &mut |c| self.update_signpost(c));
    }

    /// Variant of [`Self::set_signpost_type`] that takes the per-city update step as a parameter, for testing.
    pub fn set_signpost_type_with(&self, instance: u32, id: u32, update: CityHook<'_>) {
        self.put_signpost_instance(instance);
        self.put_signpost_id(id);
        let cities = self.cities.borrow().clone();
        for c in &cities {
            update(c);
        }
    }

    /// Appends the city to the list, then invalidates the region and updates the city.
    pub fn add_city(&self, city: Rc<RegionViewCity>) {
        self.add_city_with(city, &mut |c| self.invalidate_region(c), &mut |c| self.update_city(c));
    }

    /// Variant of [`Self::add_city`] where the invalidate and update steps are passed in as parameters, for testing.
    // Called with an owned city by the callers that pass the hooks; the signature stays.
    #[allow(clippy::needless_pass_by_value, reason = "the caller hands over an owned city that the list keeps")]
    pub fn add_city_with(&self, city: Rc<RegionViewCity>, invalidate: CityHook<'_>, update: CityHook<'_>) {
        self.cities.borrow_mut().push(city.clone());
        invalidate(&city);
        update(&city);
    }

    /// Updates one city: runs the prelude, then looks up the matching regional city at the city's coordinates in the region this view shows. If there is none, it stops.
    /// Then updates the city's icons using the effects manager, which is read first and is not null-checked.
    pub fn update_city(&self, city: &RegionViewCity) {
        let em = ctx().try_effects_manager();
        self.update_city_prelude(city);
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation (the original does not test)");
        let region = nation.get_region(self.region_index()).expect("GetRegion (the original does not test)");
        let (cx, cy) = ((city.f8.trunc::<u32>()).cast_signed(), ((city.f8 >> 32) as u32).cast_signed());
        let Some(rc) = region.get_city(cx, cy) else { return };
        self.update_city_icons(city, &mut |t, v| rc.get_points_of_interest(t, v), &mut |name, out| {
            em.as_ref()
                .expect("SL::spEffectsManager (the original does not test)")
                .create_visual_effect_by_name(name, out)
        });
    }

    /// Clears the city's flag byte, empties its icon list, stops and empties its visual effects list, and invalidates all regions.
    pub fn update_city_prelude(&self, city: &RegionViewCity) {
        city.st.borrow_mut().span_state_50 &= !0xff;
        city.icons.borrow_mut().clear();
        let effects = city.effects.borrow().clone();
        for e in &effects {
            e.stop(VisualEffectTransitionType(0));
        }
        drop(effects);
        let old = std::mem::take(&mut *city.effects.borrow_mut());
        drop(old);
        self.invalidate_all_regions();
    }

    /// For each map icon type with a loaded buffer, fetches its points of interest. For each point, places an icon at the projected position (rounded with the 12582912.0 trick) and creates a visual effect by name.
    /// A created effect gets the identity transform with translation (x + (cx << 10), y + 0.0, z + (cy << 10)), is started, and is added to the effects list.
    pub fn update_city_icons(
        &self,
        city: &RegionViewCity,
        poi: &mut dyn FnMut(RegionalCity_PointOfInterestType, &mut Vec<RegionalCity_PointOfInterest>),
        create: &mut CreateEffectFn<'_>,
    ) {
        let (cx, cy) = ((city.f8.trunc::<u32>()).cast_signed(), ((city.f8 >> 32) as u32).cast_signed());
        let fx = cx.wrapping_shl(10).to_f32_lossy();
        let fy = cy.wrapping_shl(10).to_f32_lossy();
        let bx = UC_Z_SX * fy + UC_X_SX * fx;
        let by = UC_Z_SY * fy + UC_X_SY * fx;
        for (i, ty) in MAP_ICON_TYPES.iter().enumerate() {
            if self.buffers.borrow()[i].is_none() {
                continue;
            }
            let mut points = Vec::new();
            poi(RegionalCity_PointOfInterestType(ty.poi_type), &mut points);
            for p in &points {
                let sx = ((p.y * UC_ZERO + p.x * UC_X_SX) + p.z * UC_Z_SX) + bx;
                let sy = ((p.y * UC_Y_SY + p.x * UC_X_SY) + p.z * UC_Z_SY) + by;
                let buf = self.buffers.borrow()[i].clone();
                city.icons.borrow_mut().push(RegionViewIcon { x: round_magic(sx), y: round_magic(sy), buf });
                let mut e: Option<Rc<dyn VisualEffectInterface>> = None;
                if create(ty.effect, &mut e) {
                    let e = e.clone().expect("CreateVisualEffect true without effect");
                    let one = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
                    let t = Transform {
                        generation: 1,
                        flags: 1,
                        rot: Matrix3 {
                            rows: [one, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }],
                        },
                        trans_scale: [p.x + fx, p.y + UC_ZERO, p.z + fy, 1.0],
                    };
                    e.set_effect_transform(&t);
                    e.start(VisualEffectTransitionType(0));
                    city.effects.borrow_mut().push(e);
                }
                drop(e);
            }
        }
    }

    /// Returns the child window at the given cursor position by enumerating the window's children. Used by [`is_point_transparent`].
    fn child_window_for_cursor_pos(&self, x: i32, y: i32) -> Option<WinRef> {
        let mut ctx = ::av_advisors::n_ui::CursorPosCtx { x, y, found: None };
        self.enum_children(av_win::ids::IID_IGZWIN, &mut |_, _, c| {
            ::av_advisors::n_ui::get_child_window_for_cursor_pos_enum_proc(c, &mut ctx)
        });
        ctx.found
    }
}

/// Child-enumeration callback: clears flag 0x8000 on the window. If the window is a button, sets its notification target to the given target. Then recurses into its children. Always returns true.
pub fn setup_script(win: &av_win::win::WinRef, target: Option<&av_win::win::WinRef>) -> bool {
    win.set_flag(0x8000, false);
    if win.query_interface(SETUP_SCRIPT_IID) {
        win.set_notification_target(target);
    }
    win.enum_children(av_win::ids::IID_IGZWIN, &mut |_, _, c| setup_script(c, target));
    true
}

impl WinInterface for WinRegionView {
    av_win::impl_win_plumbing!(base);
    /// Initializes the view: runs the base window init and sets its ID to 0x2ba6bb97.
    /// Creates a tiled scrolling canvas of the given size with 256×256 tiles, returning false if that fails, and registers it with the renderer as a view object (layer 0, order 1000).
    /// Clears flags `0x1_0000` and 0x8000. Loads the background buffer (kept only if it loads) and one map icon buffer for each map icon type, with the icon list resized to two entries.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self);
        self.set_id(0x2ba6_bb97);
        let canvas = TiledScrollingCanvas::new();
        self.canvas.replace(Some(canvas.clone()));
        let me = self.me.upgrade().expect("cSC4WinRegionView vivo");
        if !canvas.init(self.get_w(), self.get_h(), 256, 256, Some(me as Rc<dyn TiledCanvasSource>)) {
            return false;
        }
        if let Some(r) = sl_renderer_opt() {
            r.slot_100(&canvas);
        }
        self.set_flag(0x1_0000, false);
        self.set_flag(0x8000, false);
        if let Some(b) = sl_buffer(0x856d_dbac, 0x6a1e_ed2c, 0x4a28_05ff, 1) {
            self.background.replace(Some(b));
        }
        self.buffers.borrow_mut().resize(2, None);
        for (i, ty) in MAP_ICON_TYPES.iter().enumerate() {
            if let Some(b) = sl_buffer(0x856d_dbac, 0x46a0_06b0, ty.id, 1) {
                self.buffers.borrow_mut()[i] = Some(b);
            }
        }
        true
    }
    // The interface lookup uses the base window's default implementation. AddRef and Release forward to the base window, which owns the reference count.
    // Shuts the view down.
    fn shutdown(&self) -> bool {
        self.shutdown_region_view()
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.set_area_region_view(l, t, r, b);
    }
    /// Returns true, since the frame is drawn by the canvas pass in the 3D renderer.
    /// If there is no shared renderer (only for a view made without the region screen, see [`sl_renderer_opt`]), the canvas renders straight into the window's buffer when the view covers it from the origin, as that pass would.
    fn on_paint(&self) -> bool {
        if sl_renderer_opt().is_some() {
            return true;
        }
        let Some(canvas) = self.canvas.borrow().clone() else { return true };
        if let Some(buf) = self.get_buffer_to_draw_to() {
            let a = self.get_area_absolute();
            if a.left == 0
                && a.top == 0
                && a.right - a.left == buf.width().cast_signed()
                && a.bottom - a.top == buf.height().cast_signed()
            {
                canvas.render(&*buf, 0, 0);
            }
        }
        true
    }
    /// Returns true when the point, converted from window to screen coordinates, has no child window under it.
    fn is_point_transparent(&self, x: i32, y: i32) -> bool {
        let (mut sx, mut sy) = (x, y);
        self.window_to_screen_coordinates(&mut sx, &mut sy);
        self.child_window_for_cursor_pos(sx, sy).is_none()
    }
}

impl TiledCanvasSource for WinRegionView {
    fn render_tile(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, x: i32, y: i32) {
        self.render_tile_region(buf, x, y);
    }
}

impl Drop for WinRegionView {
    /// Shuts the view down. The remaining fields (the map icon buffers, the canvas, the list of cities and the background buffer) are then dropped.
    fn drop(&mut self) {
        self.shutdown_region_view();
    }
}

/// Buffer operations that the av_win buffer trait does not provide: reading the color surface bits and stride, and the tiled blit from the background into the av_win buffer.
/// These are modelled as a separate trait; the behaviour is the same.
pub trait RegionSurface {
    /// Returns the raw pixel bits of the buffer's color surface.
    fn bits(&self, buf: &dyn av_win::draw::BufferInterface) -> *mut u8;
    /// Returns the number of bytes per row of the buffer's color surface.
    fn stride(&self, buf: &dyn av_win::draw::BufferInterface) -> u32;
    /// Tiled blit from `src` into `dst` over `src_rect` and `dst_rect`, at offset `x`, `y`.
    #[allow(clippy::too_many_arguments)]
    fn draw_blt_tiled(
        &self,
        dst: &dyn av_win::draw::BufferInterface,
        src: &dyn av_iface::BufferInterface,
        src_rect: &av_win::draw::Rect,
        dst_rect: &av_win::draw::Rect,
        ox: i32,
        oy: i32,
    );
}

/// [`RegionSurface`] of the graphic buffers wrapped in av_win (`graphic_bind::GBuf`).
pub struct GraphicSurface;

fn graphic_of(buf: &dyn av_win::draw::BufferInterface) -> Rc<dyn av_iface::BufferInterface> {
    buf.graphic_buffer().expect("a Graphic cIGZBuffer")
}

impl RegionSurface for GraphicSurface {
    fn bits(&self, buf: &dyn av_win::draw::BufferInterface) -> *mut u8 {
        graphic_of(buf).get_color_surface_bits()
    }
    fn stride(&self, buf: &dyn av_win::draw::BufferInterface) -> u32 {
        graphic_of(buf).get_color_surface_stride().cast_unsigned()
    }
    fn draw_blt_tiled(
        &self,
        dst: &dyn av_win::draw::BufferInterface,
        src: &dyn av_iface::BufferInterface,
        src_rect: &av_win::draw::Rect,
        dst_rect: &av_win::draw::Rect,
        ox: i32,
        oy: i32,
    ) {
        let d = graphic_of(dst);
        graphic::blt::draw_extra::draw_blt_tiled(&*d, src, src_rect, dst_rect, ox, oy, None);
    }
}

/// Reads the u32 at `base + off` (the raw pointers returned by `bits`).
///
/// # Safety
/// `base + off` inside the locked surface.
unsafe fn px_rd(base: *mut u8, off: usize) -> u32 {
    // SAFETY: the caller guarantees `base + off` is inside the locked surface.
    let p = unsafe { base.add(off) };
    // SAFETY: `p` is inside the surface and read_unaligned needs no alignment.
    unsafe { (p as *const u32).read_unaligned() }
}

/// Writes the u32 at `base + off` (the raw pointers returned by `bits`).
///
/// # Safety
/// `base + off` inside the locked surface.
unsafe fn px_wr(base: *mut u8, off: usize, v: u32) {
    // SAFETY: the caller guarantees `base + off` is inside the locked surface.
    let p = unsafe { base.add(off) };
    // SAFETY: `p` is inside the surface and write_unaligned needs no alignment.
    unsafe { p.cast::<u32>().write_unaligned(v) };
}

/// The 64-bit `cvtsi2ss` of an unsigned (`GetH` zero-extended).
fn u32_to_f32(v: u32) -> f32 {
    v.to_f32_lossy()
}

impl WinRegionView {
    /// Draws the tile at (a3, a4) of the region into the buffer.
    /// 1. Background: tiled blit of the background offset by minus (scroll + tile), or fill black if there is none.
    /// 2. Each city whose image crosses the buffer and has a mask: if its flag is 0, the mask receives the image (the map-mode-1 image in map mode 1, otherwise the other image), the grid tinted with the grid color, and the span list of partial/total alpha pairs. The spans then go to the buffer: a row blit when the first pixel is opaque, otherwise pixel-by-pixel mixing.
    /// 3. Each city again: name and mayor labels in fonts 0x8a8cc984 or 0x8a8cc985, chosen by a per-city value, and, in map mode != 0, the icons through a draw context.
    /// 4. The selected city: its spans tint the buffer with the selection color.
    pub fn render_tile_region(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, tile_x: i32, tile_y: i32) {
        self.render_tile_region_with(buf, tile_x, tile_y, &GraphicSurface);
    }

    /// Variant of [`WinRegionView::render_tile_region`] that takes the buffer surface reads (color surface bits, stride and tiled blit) as the `surf` argument, for testing.
    pub fn render_tile_region_with(
        &self,
        buf: &Rc<dyn av_win::draw::BufferInterface>,
        tile_x: i32,
        tile_y: i32,
        surf: &dyn RegionSurface,
    ) {
        let t: &dyn av_win::draw::BufferInterface = &**buf;

        let bg = self.background.borrow().clone();
        if let Some(bg) = bg {
            let sa = bg.get_buffer_area();
            let da = t.get_buffer_area();
            let ox = self.scroll_x().wrapping_add(tile_x).wrapping_neg();
            let oy = self.scroll_y().wrapping_add(tile_y).wrapping_neg();
            surf.draw_blt_tiled(t, &*bg, &sa, &da, ox, oy);
        } else {
            let c = t.convert_rgb_value_to_native(0, 0, 0);
            t.fill_all(c, None);
        }

        let n = self.cities.borrow().len();
        if n != 0 {
            let mut i = 0usize;
            while i < self.cities.borrow().len() {
                let city = self.cities.borrow()[i].clone();
                self.render_city_image(&city, t, surf, tile_x, tile_y);
                i += 1;
            }
            let mut i = 0usize;
            while i < self.cities.borrow().len() {
                let city = self.cities.borrow()[i].clone();
                self.render_city_labels(&city, buf, tile_x, tile_y);
                i += 1;
            }
        }

        // A host UI that draws its own highlight leaves the classic tint out.
        if self.hosted_selection_tint() {
            return;
        }
        // The selected city, drawn with the selection color (`selection_color`).
        let Some(sel) = self.selected_city.borrow().clone() else { return };
        let (fx, fy) = (sel.x, sel.y);
        let sxf = self.scroll_x().to_f32_lossy();
        let syf = self.scroll_y().to_f32_lossy();
        let img = sel.img();
        let h0 = img.height();
        let sx = self.scroll_x();
        let sy = self.scroll_y();
        let w = img.width().cast_signed();
        let h = img.height().cast_signed();
        if sel.spans_a0.is_empty() {
            return;
        }
        let x0 = av_iface::types::cvttss2si(floorf(fx) - sxf);
        let y0 = av_iface::types::cvttss2si((floorf(fy) - syf) - u32_to_f32(h0));
        let dl = sx.wrapping_sub(tile_x).wrapping_add(x0);
        let dt = sy.wrapping_sub(tile_y).wrapping_add(y0);
        let dr = w.wrapping_add(dl);
        let db = h.wrapping_add(dt);
        let color = self.selection_color();
        let ta = t.get_buffer_area();
        let left = if ta.left < dl { dl } else { ta.left };
        let top = if ta.top < dt { dt } else { ta.top };
        let right = if ta.right <= dr { ta.right } else { dr };
        let bottom = if ta.bottom <= db { ta.bottom } else { db };
        if right <= left || bottom <= top {
            return;
        }
        if !t.lock(0x8080) {
            return;
        }
        let (cr, cg, cb) = ((color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff);
        let f = &sel.spans_a0;
        let last = f.len().wrap::<i64>() - 1;
        let mut k: i64 = 0;
        loop {
            let start = f[k.wrap::<usize>()];
            let end = f.get(k.wrap::<usize>() + 1).copied().unwrap_or(0) & 0xffff;
            let yv = ((start >> 16).cast_signed()).wrapping_add(dt);
            let xs0 = ((start & 0xffff).cast_signed()).wrapping_add(dl);
            let xe0 = (end.cast_signed()).wrapping_add(dl);
            let next = k + 2 + i64::from(xe0.wrapping_sub(xs0));
            if yv >= top && yv < bottom {
                let mut x = if xs0 < left { left } else { xs0 };
                let xe = if xe0 > right { right } else { xe0 };
                if x < xe {
                    let mut vi = k + 2 + i64::from(x.wrapping_sub(xs0));
                    loop {
                        let wv = f.get(vi.wrap::<usize>()).copied().unwrap_or(0);
                        if wv != 0 {
                            let px = t.get_pixel(x.cast_unsigned(), yv.cast_unsigned());
                            let (r, g, b) = t.convert_native_value_to_rgb(px);
                            let (r, g, b) = (u32::from(r), u32::from(g), u32::from(b));
                            let nr = (cr.wrapping_sub(r).wrapping_mul(wv).wrapping_add(0x80) >> 8)
                                .wrapping_add(r)
                                .trunc::<u8>();
                            let ng = (cg.wrapping_sub(g).wrapping_mul(wv).wrapping_add(0x80) >> 8)
                                .wrapping_add(g)
                                .trunc::<u8>();
                            let nb = (cb.wrapping_sub(b).wrapping_mul(wv).wrapping_add(0x80) >> 8)
                                .wrapping_add(b)
                                .trunc::<u8>();
                            let c = t.convert_rgb_value_to_native(nr, ng, nb);
                            t.set_pixel(x.cast_unsigned(), yv.cast_unsigned(), c);
                        }
                        vi += 1;
                        x += 1;
                        if x >= xe {
                            break;
                        }
                    }
                }
            }
            // `cmpq end-4, next; jbe`: a record backwards (end before start) would step backwards
            // in the vector; here it stops.
            if next < 0 || next > last {
                break;
            }
            k = next;
        }
        t.unlock(0x8040);
    }

    /// First-pass step for one city: builds its mask and spans (when its flag is 0) and draws them into the buffer.
    fn render_city_image(
        &self,
        city: &RegionViewCity,
        t: &dyn av_win::draw::BufferInterface,
        surf: &dyn RegionSurface,
        tile_x: i32,
        tile_y: i32,
    ) {
        use av_win::draw::Rect;
        let (fx, fy) = (city.x, city.y);
        let sxf = self.scroll_x().to_f32_lossy();
        let syf = self.scroll_y().to_f32_lossy();
        let img = city.img();
        let h0 = img.height();
        let sx = self.scroll_x();
        let sy = self.scroll_y();
        let w = img.width().cast_signed();
        let h = img.height().cast_signed();
        let ia = img.get_buffer_area();
        let ta = t.get_buffer_area();
        if !(ia.right > ta.left && ia.left < ta.right && ia.bottom > ta.top && ia.top < ta.bottom) {
            return;
        }
        let Some(mask) = city.mask.clone() else { return };
        if city.st.borrow().span_state_50.trailing_zeros() >= 8 {
            self.compose_city_mask(city, &*mask, surf);
        }

        let x0 = av_iface::types::cvttss2si(floorf(fx) - sxf);
        let y0 = av_iface::types::cvttss2si((floorf(fy) - syf) - u32_to_f32(h0));
        let dst_x0 = sx.wrapping_sub(tile_x).wrapping_add(x0);
        let dst_y0 = sy.wrapping_sub(tile_y).wrapping_add(y0);
        let dst_right = w.wrapping_add(dst_x0);
        let dst_bottom = h.wrapping_add(dst_y0);

        let m1 = mask.get_buffer_area();
        let m2 = mask.get_buffer_area();
        let ta = t.get_buffer_area();
        // cmovs looks at the sign of the difference (with wrap-around); cmovg is the signed comparison.
        let neg0 = |d: i32| if d < 0 { 0 } else { d };
        let negd = |d: i32| if d < 0 { d } else { 0 };
        let src_l = if m2.left > m1.left { m2.left } else { m1.left };
        let dl = neg0(m2.left.wrapping_sub(m1.left)).wrapping_add(dst_x0);
        let src_t = if m2.top > m1.top { m2.top } else { m1.top };
        let dt = neg0(m2.top.wrapping_sub(m1.top)).wrapping_add(dst_y0);
        let er = m2.right.wrapping_sub(m1.right);
        let src_r = if er < 0 { m2.right } else { m1.right };
        let dr = negd(er).wrapping_add(dst_right);
        let eb = m2.bottom.wrapping_sub(m1.bottom);
        let src_b = if eb < 0 { m2.bottom } else { m1.bottom };
        let db = negd(eb).wrapping_add(dst_bottom);

        let cl0 = neg0(ta.left.wrapping_sub(dl));
        let left = if ta.left > dl { ta.left } else { dl };
        let ct0 = neg0(ta.top.wrapping_sub(dt));
        let top = if ta.top > dt { ta.top } else { dt };
        let r13 = ta.right.wrapping_sub(dr);
        let right = if r13 < 0 { ta.right } else { dr };
        let ebx = ta.bottom.wrapping_sub(db);
        let bottom = if ebx < 0 { ta.bottom } else { db };
        if right <= left || bottom <= top {
            return;
        }
        if !t.lock(0x8080) {
            return;
        }
        if mask.lock(0x40) {
            let spans = city.st.borrow().mask_spans.clone();
            if !spans.is_empty() {
                let sx0 = cl0.wrapping_add(src_l);
                let sy0 = ct0.wrapping_add(src_t);
                let sx1 = negd(r13).wrapping_add(src_r);
                let sy1 = negd(ebx).wrapping_add(src_b);
                let dxoff = left.wrapping_sub(sx0);
                let mut k = 0usize;
                while k < spans.len() {
                    let start = spans[k];
                    let end = spans.get(k + 1).copied().unwrap_or(0) & 0xffff;
                    k += 2;
                    let mut xa = (start & 0xffff).cast_signed();
                    if xa < sx0 {
                        xa = sx0;
                    }
                    let yv = (start >> 16).cast_signed();
                    let mut xb = end.cast_signed();
                    if sx1 <= xb {
                        xb = sx1;
                    }
                    if yv < sy0 || yv >= sy1 || xb <= xa {
                        continue;
                    }
                    let base = surf.bits(&*mask);
                    let stride = surf.stride(&*mask);
                    let row = stride.wrapping_mul(yv.cast_unsigned()) as usize;
                    let dy = yv.wrapping_sub(sy0).wrapping_add(top);
                    // SAFETY: the mask is locked (Lock 0x40) and [xa, xb) is inside it.
                    let mut p = unsafe { px_rd(base, row + xa.wrap::<usize>() * 4) };
                    if p >= 0xff00_0000 {
                        let src = Rect { left: xa, top: yv, right: xb, bottom: yv.wrapping_add(1) };
                        let dst = Rect {
                            left: xa.wrapping_add(dxoff),
                            top: dy,
                            right: xb.wrapping_add(dxoff),
                            bottom: dy.wrapping_add(1),
                        };
                        t.blt(&*mask, &src, &dst, None);
                        continue;
                    }
                    let mut idx = i64::from(xa);
                    loop {
                        let a = p >> 24;
                        if a != 0 {
                            let x = dxoff.wrapping_add(idx.trunc::<i32>());
                            let px = t.get_pixel(x.cast_unsigned(), dy.cast_unsigned());
                            let (r, g, b) = t.convert_native_value_to_rgb(px);
                            let inv = a ^ 0xff;
                            let clamp = |v: u32| if v >= 0xff { 0xff } else { v };
                            let nr = clamp(
                                (u32::from(r).wrapping_mul(inv).wrapping_add(0x80) >> 8).wrapping_add((p >> 16) & 0xff),
                            );
                            let ng = clamp(
                                (u32::from(g).wrapping_mul(inv).wrapping_add(0x80) >> 8).wrapping_add((p >> 8) & 0xff),
                            );
                            let nb =
                                clamp((u32::from(b).wrapping_mul(inv).wrapping_add(0x80) >> 8).wrapping_add(p & 0xff));
                            let c = t.convert_rgb_value_to_native(nr.trunc::<u8>(), ng.trunc::<u8>(), nb.trunc::<u8>());
                            t.set_pixel(x.cast_unsigned(), dy.cast_unsigned(), c);
                        }
                        idx += 1;
                        if idx >= i64::from(xb) {
                            break;
                        }
                        // SAFETY: idx < xb, inside the locked row.
                        p = unsafe { px_rd(base, row + idx.wrap::<usize>() * 4) };
                    }
                }
            }
            mask.unlock(0x40);
        }
        t.unlock(0x8040);
    }

    /// When the city's flag is 0: copies the image into the mask, tints the grid on top, and redoes the span strips. The flag is set to 1 at the end.
    fn compose_city_mask(
        &self,
        city: &RegionViewCity,
        mask: &dyn av_win::draw::BufferInterface,
        surf: &dyn RegionSurface,
    ) {
        let src =
            if self.map_mode() == 1 && city.map_image.is_some() { city.map_image.clone() } else { city.image.clone() }
                .expect("cSC4RegionViewCity +0x20");
        let grid = self.grid();
        let color = self.grid_color();
        if mask.lock(0x8080) {
            if src.lock(0x800) {
                let a1 = src.get_buffer_area();
                let a2 = src.get_buffer_area();
                let h1 = a1.bottom.wrapping_sub(a1.top);
                let h2 = a2.bottom.wrapping_sub(a2.top);
                let rows = if h2 > h1 { h1 } else { h2 };
                if rows > 0 {
                    let w1 = a1.right.wrapping_sub(a1.left);
                    let w2 = a2.right.wrapping_sub(a2.left);
                    let bytes = i64::from((if w2 > w1 { w1 } else { w2 }).wrapping_shl(2)).wrap::<usize>();
                    for y in 0..rows {
                        let sb = surf.bits(&*src);
                        let ss = surf.stride(&*src);
                        let s = ss.wrapping_mul(y.cast_unsigned()) as usize;
                        let mb = surf.bits(mask);
                        let ms = surf.stride(mask);
                        let m = ms.wrapping_mul(y.cast_unsigned()) as usize;
                        // SAFETY: the two locked surfaces have `rows` rows of `bytes`.
                        let from = unsafe { sb.add(s) };
                        // SAFETY: as above, row `y` of the mask surface.
                        let to = unsafe { mb.add(m) };
                        // SAFETY: both rows hold `bytes` bytes (ptr::copy allows overlap).
                        unsafe { std::ptr::copy(from, to, bytes) };
                    }
                }
                // The Lock(0x800) of the image has no Unlock in the original.
                if grid && !city.grid_spans.is_empty() {
                    src.get_buffer_area();
                    let g = &city.grid_spans;
                    let (cr, cg, cb) = ((color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff);
                    let mut k = 0usize;
                    while k < g.len() {
                        let start = g[k];
                        let end = g.get(k + 1).copied().unwrap_or(0) & 0xffff;
                        k += 2;
                        let base = surf.bits(mask);
                        let stride = surf.stride(mask);
                        let sx = start & 0xffff;
                        if sx < end {
                            let mut off = stride.wrapping_mul(start >> 16) as usize + sx as usize * 4;
                            for _ in 0..(end - sx) {
                                let wgt = u32::from(g.get(k).copied().unwrap_or(0).trunc::<u8>() >> 1);
                                if wgt != 0 {
                                    // SAFETY: the grid span is inside the locked mask.
                                    let c = unsafe { px_rd(base, off) };
                                    let r = (c >> 16) & 0xff;
                                    let gg = (c >> 8) & 0xff;
                                    let b = c & 0xff;
                                    let red =
                                        (cr.wrapping_sub(r).wrapping_mul(wgt).wrapping_add(0x80) >> 8).wrapping_add(r);
                                    let grn = cg.wrapping_sub(gg).wrapping_mul(wgt);
                                    let blu = ((cb.wrapping_sub(b).wrapping_mul(wgt).wrapping_add(0x80)).cast_signed()
                                        >> 8)
                                        .cast_unsigned();
                                    let mid = (gg << 8).wrapping_add(grn).wrapping_add(0x80) & 0xffff_ff00;
                                    let v =
                                        (c & 0xff00_00ff).wrapping_add(blu).wrapping_add(mid).wrapping_add(red << 16);
                                    // SAFETY: the grid span is inside the locked mask.
                                    unsafe { px_wr(base, off, v) };
                                }
                                k += 1;
                                off += 4;
                            }
                        }
                    }
                }
            }
            mask.unlock(0x8080);
        }

        let ma = mask.get_buffer_area();
        let w = ma.right.wrapping_sub(ma.left);
        let h = ma.bottom.wrapping_sub(ma.top);
        if w > 0 && h > 0 {
            city.st.borrow_mut().mask_spans.clear();
            if mask.lock(0x8040) {
                let zero = vec![0u32; w.wrap::<usize>()];
                let mut out = Vec::new();
                let mut yy: u32 = 0;
                for y in 0..i64::from(h) {
                    let base = surf.bits(mask);
                    let stride = surf.stride(mask);
                    let next: Option<(*mut u8, usize)> = if y < i64::from(h - 1) {
                        let nb = surf.bits(mask);
                        let ns = surf.stride(mask);
                        Some((nb, ns.wrapping_mul((y.trunc::<u32>()).wrapping_add(1)) as usize))
                    } else {
                        None
                    };
                    let row = stride.wrapping_mul(y.trunc::<u32>()) as usize;
                    let ys = (y.trunc::<u32>()) << 16;
                    let mut st = 0u32;
                    let mut x = 0i64;
                    while x < i64::from(w) {
                        let xo = row + x.wrap::<usize>() * 4;
                        // SAFETY: (x, y) inside the locked mask; x + 1 only when x < w - 1.
                        let p = unsafe { px_rd(base, xo) };
                        let mut a = p >> 24;
                        if p <= 0xfeff_ffff {
                            let nx = match next {
                                // SAFETY: `nb` is the locked next row of the mask and x < w.
                                Some((nb, no)) => unsafe { px_rd(nb, no + x.wrap::<usize>() * 4) },
                                None => zero[x.wrap::<usize>()],
                            };
                            // SAFETY: x + 1 only when x < w - 1, so the pixel is inside the mask.
                            let rt = if x < i64::from(w - 1) { unsafe { px_rd(base, xo + 4) } } else { 0 };
                            let na = nx >> 24;
                            let inv = na ^ 0xff;
                            let mix = |c: u32, n: u32| (c.wrapping_mul(inv).wrapping_add(0x80) >> 8).wrapping_add(n);
                            let a1 = mix(rt >> 24, na);
                            let r1 = mix((rt >> 16) & 0xff, (nx >> 16) & 0xff);
                            let g1 = mix((rt >> 8) & 0xff, (nx >> 8) & 0xff);
                            let b1 = mix(rt & 0xff, nx & 0xff);
                            let inv2 = a ^ 0xff;
                            let mix2 = |c: u32, n: u32| (c.wrapping_mul(inv2).wrapping_add(0x80) >> 8).wrapping_add(n);
                            a = mix2(a1, a);
                            let mut r = mix2(r1, (p >> 16) & 0xff);
                            let mut g = mix2(g1, (p >> 8) & 0xff);
                            let mut b = mix2(b1, p & 0xff);
                            if a >= 0xff {
                                a = 0xff;
                            }
                            if r >= 0xff {
                                r = 0xff;
                            }
                            if g >= 0xff {
                                g = 0xff;
                            }
                            if b >= 0xff {
                                b = 0xff;
                            }
                            // SAFETY: (x, y) is inside the locked mask.
                            unsafe { px_wr(base, xo, a << 24 | b | (r << 16 | g << 8)) };
                        }
                        let pos = yy.wrapping_add(x.trunc::<u32>());
                        if a == 0 {
                            if st != 0 {
                                out.push(pos);
                                st = 0;
                            }
                        } else {
                            let ns = if a == 0xff { 2 } else { 1 };
                            if st != ns {
                                out.push(pos);
                                if st != 0 {
                                    out.push((x.trunc::<u32>()).wrapping_add(ys));
                                }
                                st = ns;
                            }
                        }
                        x += 1;
                    }
                    if st != 0 {
                        out.push((x.trunc::<u32>()).wrapping_add(yy));
                    }
                    yy = yy.wrapping_add(0x1_0000);
                }
                city.st.borrow_mut().mask_spans = out;
                mask.unlock(0x8040);
            }
        }
        {
            let mut st = city.st.borrow_mut();
            st.span_state_50 = st.span_state_50 & !0xff | 1;
        }
    }

    /// Second-pass step for one city: draws its labels and icons.
    fn render_city_labels(
        &self,
        city: &RegionViewCity,
        buf: &Rc<dyn av_win::draw::BufferInterface>,
        tile_x: i32,
        tile_y: i32,
    ) {
        use av_win::draw::Rect;
        let t: &dyn av_win::draw::BufferInterface = &**buf;
        let x0 = av_iface::types::cvttss2si(floorf(city.x) - self.scroll_x().to_f32_lossy());
        let yf = floorf(city.y) - self.scroll_y().to_f32_lossy();
        let img = city.img();
        let y0 = av_iface::types::cvttss2si(yf - u32_to_f32(img.height()));
        let screen_x = self.scroll_x().wrapping_sub(tile_x).wrapping_add(x0);
        let screen_y = self.scroll_y().wrapping_sub(tile_y).wrapping_add(y0);
        let ia = img.get_buffer_area();
        let r = screen_x.wrapping_sub(ia.left).wrapping_add(ia.right);
        let b = screen_y.wrapping_sub(ia.top).wrapping_add(ia.bottom);
        let ta = t.get_buffer_area();
        if !(r > ta.left && screen_x < ta.right && b > ta.top && screen_y < ta.bottom) {
            return;
        }
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation (the original does not test)");
        let region = nation.get_region(self.region_index()).expect("GetRegion (the original does not test)");
        let Some(rc) = region.get_city((city.f8.trunc::<u32>()).cast_signed(), ((city.f8 >> 32) as u32).cast_signed())
        else {
            return;
        };
        let tut = rc.is_tutorial();
        let show = tut || rc.get_established();
        if show
            && (!self.is_selected(city) || self.labels_selected())
            && (tut || self.labels())
            && !self.hosted_labels()
        {
            let wcm = av_win::services::wcm().expect("RZ::WCM()");
            let x = screen_x.wrapping_add((city.value_b8.trunc::<u32>()).cast_signed());
            let y = screen_y.wrapping_add(((city.value_b8 >> 32) as u32).cast_signed());
            let (name_font, mayor_font) = signpost_font_ids(city.byte_18);
            let font1 = wcm.system_font(name_font).expect("SystemFont");
            let font2 = wcm.system_font(mayor_font).expect("SystemFont");
            t.convert_rgb_value_to_native(60, 83, 140);
            let color = t.convert_rgb_value_to_native(222, 232, 227);
            let mut name = EngineString::new();
            rc.get_city_name(&mut name);
            let mut mayor = EngineString::new();
            rc.get_mayor_name(&mut mayor);
            Self::filter_tutorial_mayor_name(&*rc, &mut mayor);
            let a = img.get_buffer_area();
            let lh = font1.get_line_height();
            let width = a.right.wrapping_sub(a.left).wrapping_shl(2).wrapping_div(3);
            let rect = Rect { left: 0, top: 0, right: width, bottom: lh };
            let ell = wcm.default_text(0x5377_be31).unwrap_or_default();
            let mut nb = name.as_str().as_bytes().to_vec();
            font1.format_for_ellipsis(&mut nb, ell.as_bytes(), &rect, false);
            let mut mb = mayor.as_str().as_bytes().to_vec();
            font2.format_for_ellipsis(&mut mb, ell.as_bytes(), &rect, false);
            let w1 = font1.get_string_width(&nb);
            let w2 = font2.get_string_width(&mb);
            let h1 = font1.get_line_height();
            let h2 = font2.get_line_height();
            let y1 = y.wrapping_sub(h1);
            font1.draw_text_line(buf, x.wrapping_sub(w1 / 2), y1, &nb, color, 0x0800_0000, None, None);
            font2.draw_text_line(buf, x.wrapping_sub(w2 / 2), h2.wrapping_add(y1), &mb, color, 0x0800_0000, None, None);
        }
        if self.map_mode() != 0 {
            let ctx = gzcom_create_draw_context().expect("cIGZDrawContext (the original does not test)");
            ctx.set_target(Some(buf.clone()));
            ctx.set_color(0xffff_ffff);
            ctx.set_blt_modulate(true);
            ctx.set_alpha_blend(1);
            let icons = city.icons.borrow().clone();
            for icon in &icons {
                let ib = icon.buf.clone().expect("cIcon +0x8");
                let a = ib.get_buffer_area();
                let cx = icon.x.wrapping_sub(tile_x).wrapping_sub(a.right.wrapping_sub(a.left) / 2);
                let cy = icon.y.wrapping_sub(tile_y).wrapping_sub(a.bottom.wrapping_sub(a.top) / 2);
                let dst = Rect {
                    left: a.left.wrapping_add(cx),
                    top: a.top.wrapping_add(cy),
                    right: a.right.wrapping_add(cx),
                    bottom: a.bottom.wrapping_add(cy),
                };
                let wb: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(ib));
                ctx.blt(&wb, &a, &dst);
            }
        }
    }
}

/// Renders a tile with the same view, cities and buffers as the reference implementation, printing the log, the pixels and the strips.
/// The system fonts of a city's signpost: the name's and the mayor's, larger for larger size classes. A giant city
/// (class 3) uses the large city's fonts.
pub fn signpost_font_ids(size: u8) -> (i32, i32) {
    let f18 = u32::from(size.min(2)) * 2;
    (0x8a8c_c984u32.wrapping_sub(f18).cast_signed(), 0x8a8c_c985u32.wrapping_sub(f18).cast_signed())
}

#[cfg(test)]
mod render_tile_tests;

#[cfg(test)]
mod tests_giant_signpost {
    use super::signpost_font_ids;

    /// The three original size classes have their own signpost fonts; a giant city (class 3) uses the large city's,
    /// as the game registers no font for a fourth class: asking for one failed the font lookup.
    #[test]
    fn large_city_signpost_uses_the_large_city_fonts() {
        let fonts = |a: u32, b: u32| (a.cast_signed(), b.cast_signed());
        assert_eq!(signpost_font_ids(0), fonts(0x8a8c_c984, 0x8a8c_c985));
        assert_eq!(signpost_font_ids(1), fonts(0x8a8c_c982, 0x8a8c_c983));
        assert_eq!(signpost_font_ids(2), fonts(0x8a8c_c980, 0x8a8c_c981));
        assert_eq!(signpost_font_ids(3), signpost_font_ids(2));
    }
}

#[cfg(test)]
mod tests_renderer;

#[cfg(test)]
mod hosted_tests {
    use super::*;
    use ::av_networks::fakes::{
        FakeApplicationInterface, FakeNationInterface, FakeRegionInterface, FakeRegionalCityInterface, Val,
    };
    use av_iface::{ApplicationInterface, NationInterface, RegionInterface};
    use av_win::draw::BufferInterface as WinBuffer;

    /// With the port-only `hosted_labels` flag on, a tutorial city (whose name the map writes whatever the labels
    /// flag says) draws no classic name or mayor text: the host UI shows it instead. The text path needs the window
    /// class manager's fonts, which this test has none of, so any attempt to draw would panic.
    /// Why: port-only; the region HUD's tags would otherwise show every tutorial city's name twice.
    #[test]
    fn hosted_labels_leave_out_the_classic_names_of_tutorial_cities() {
        let app = FakeApplicationInterface::new("app");
        let nation = FakeNationInterface::new("nation");
        let region = FakeRegionInterface::new("region");
        let rc = FakeRegionalCityInterface::new("rc");
        app.ret("GetNation", Val::obj(nation.clone() as Rc<dyn NationInterface>));
        nation.ret("GetRegion", Val::obj(region.clone() as Rc<dyn RegionInterface>));
        rc.ret("IsTutorial", 1u64).ret("GetEstablished", 0u64);
        region.push("GetCity", Val::obj(rc.clone() as Rc<dyn RegionalCityInterface>));
        ctx().set_app(Some(app.clone() as Rc<dyn ApplicationInterface>));
        let v = WinRegionView::new();
        assert!(!v.hosted_labels() && !v.hosted_selection_tint(), "off by default: the classic map is untouched");
        v.set_hosted_labels(true);
        let img = av_win::testing::MemBuffer::new(6, 5);
        let city = RegionViewCity { image: Some(img as Rc<dyn WinBuffer>), ..Default::default() };
        let target: Rc<dyn WinBuffer> = av_win::testing::MemBuffer::new(16, 16);
        v.render_city_labels(&city, &target, 0, 0);
        ctx().set_app(None);
    }
}

#[cfg(test)]
mod tests_vanilla_background {
    use super::*;
    use av_win::draw::BufferInterface as WinBuffer;
    use std::cell::Cell;

    /// A surface that counts the tiled background blits; no city is drawn, so nothing reads its pixels.
    #[derive(Default)]
    struct CountingSurface {
        tiled_blits: Cell<u32>,
    }

    impl RegionSurface for CountingSurface {
        fn bits(&self, _buf: &dyn av_win::draw::BufferInterface) -> *mut u8 {
            unreachable!("no city is drawn")
        }
        fn stride(&self, _buf: &dyn av_win::draw::BufferInterface) -> u32 {
            unreachable!("no city is drawn")
        }
        fn draw_blt_tiled(
            &self,
            _dst: &dyn av_win::draw::BufferInterface,
            _src: &dyn av_iface::BufferInterface,
            _src_rect: &av_win::draw::Rect,
            _dst_rect: &av_win::draw::Rect,
            _ox: i32,
            _oy: i32,
        ) {
            self.tiled_blits.set(self.tiled_blits.get() + 1);
        }
    }

    /// Behaviour: with the horizon rules on, a region tile is drawn as the original draws it: the
    /// background picture is tiled over the tile once, and nothing fills the tile (no transparent hole for a 3D
    /// layer to show through, which showed as black).
    /// Why: `RenderTile` always blits the region background before the cities; the seamless region only draws inside
    /// an open city, never in the region view.
    #[test]
    fn region_view_background_is_vanilla_with_horizon_rules_on() {
        let _live = framework::clock::deterministic_on_this_thread(false);
        let _on = crate::test_support::publish_rules(framework::extension::RuleSet {
            city_backdrop: true,
            ..framework::extension::RuleSet::default()
        });
        assert!(framework::extension::render_scope::live_view_allows_rules());
        let view = WinRegionView::new();
        let background = graphic::buffer::PixelBuffer::new() as Rc<dyn av_iface::BufferInterface>;
        background.init(4, 4, graphic::color_type::BufferColorType::of(9));
        view.background.replace(Some(background));
        let tile = av_win::testing::MemBuffer::new(8, 8);
        // A sentinel colour: the counting surface leaves it, so any fill of the tile shows.
        tile.fill_all(0x0012_3456, None);
        let target: Rc<dyn WinBuffer> = tile.clone();
        let surface = CountingSurface::default();
        view.render_tile_region_with(&target, 0, 0, &surface);
        assert_eq!(surface.tiled_blits.get(), 1, "the background picture is tiled over the tile");
        assert!(tile.pixels().iter().all(|&p| p & 0x00ff_ffff == 0x0012_3456), "nothing filled the tile");
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<SignpostAnimatorState>();
        assert_plain::<RegionViewState>();
    }
}
