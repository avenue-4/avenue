//! Constructor and helpers that build the window's controls (text, buttons, slider, combo) and store the department or individual item in the window parameters.
//! The window's init, update and message-handling methods are defined separately and add the fields and list types used here.
//! The department or item object is stored as a raw pointer value in a variant (type 15) without taking a reference, so the object has no owner. The pointer is resolved back through a weak registry of the window ([`PtrRegistry`]), which the window's methods set and read. A dangling pointer resolves to `None` instead of causing undefined behaviour.

use av_iface::prelude::ctx;
use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::combo::{WinComboInterface, as_combo};
use av_win::controls::flat_rect::{CLSID_GZWINFLATRECT, as_flat_rect};
use av_win::controls::text::{WinTextInterface, as_text};
use av_win::controls::text_edit::query_text_edit;
use av_win::draw::Rect;
use av_win::ids::CLSID_GZWIN_COMBO;
use av_win::win::{WinInterface, WinRef};
use framework::EngineString;
use framework::variant::VariantValue;

/// Interface ID returned by query-interface beyond the base unknown interface.
pub const IID_SUB_BUDGET_WINDOW_22E85D8E: u32 = 0x22e85d8e;

/// Parameter key under which the window stores its department or item.
pub const PARAM_BUDGET_OBJECT: u32 = 0x4bfee088;
/// Variant type tag for a const void pointer (`VoidPtr`).
const VARIANT_VOID_PTR: u16 = 15;

/// Group of the image buttons' images (cSLBuffer(0, 0x46a006b0, instance, 1, false)).
const IMAGE_BUTTON_GROUP: u32 = 0x46a0_06b0;
/// Font id for the combo box, resolved through the system font.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const FONT_COMBO: i32 = 0x4a80_9917u32 as i32;
/// Font for image button 2 when it shows a label.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const FONT_IMAGE_BUTTON2: i32 = 0x4a80_9919u32 as i32;
/// SetSoundID(0, ...) of image buttons 1 and 2.
const SOUND_IMAGE_BUTTON1: u32 = 0x8a5c_324a;
const SOUND_IMAGE_BUTTON2: u32 = 0x4a5c_31d7;
/// Child id that is requested in `add_combo_box` and released without being used.
const COMBO_CHILD_UNUSED: u32 = 0x5343_0d98;
/// Cursor of the text buttons: WM()->GetCursorManager()->GetCursor(17).
const CURSOR_TEXT_BUTTON: u32 = 17;
/// Text of `str_1d0` set in the constructor: a string built from 0x6a3ff01c and 0x8a5796d1, with
/// the flag true.
const CTOR_STRING_GROUP: u32 = 0x6a3f_f01c;
const CTOR_STRING_INSTANCE: u32 = 0x8a57_96d1;

/// Slider list entry (16 bytes): the slider ID and the department. The department is held with a reference count increment, which is released when the list is cleared.
#[derive(Clone, Default)]
pub struct SliderInfo {
    /// Slider ID (0xabcdf00 + n)
    pub id: u32,
    /// Reference-counted handle to the department budget.
    pub dept: Option<Rc<dyn DepartmentBudgetInterface>>,
}
/// Restore entry (16 bytes) for a department. Restoring the start settings sets the department's funding percentage to 0.
#[derive(Clone, Default)]
pub struct BudgetRestoreInfo {
    /// Saved `Percentage`.
    pub funding: Percentage,
    /// Pointer to the department budget.
    pub dept: Option<Rc<dyn DepartmentBudgetInterface>>,
}
/// Restore entry (16 bytes) for an individual. Restoring the start settings sets the occupant funding level twice, once with the flag false and once with it true.
#[derive(Clone, Default)]
pub struct IndividualRestoreInfo {
    /// Pointer to the property holder.
    pub item: Option<Rc<dyn PropertyHolderInterface>>,
    /// Funding level 0.
    pub level0: f32,
    /// Funding level 1.
    pub level1: f32,
}
/// Combo entry (24 bytes): the combo ID followed by the agreement, which is reference-counted. When the neighbour budget is initialised, the first 16 bytes are copied as a block and the agreement's count is incremented.
#[derive(Clone, Default)]
pub struct ComboInfo {
    /// Combo ID (0xabce100 + n)
    pub id: u32,
    /// The original copies what was left on the stack (a string left over from the last construction,
    /// unused); this port writes 0.
    pub stack_leftover_8: u64,
    /// Reference-counted handle to the neighbor deal.
    pub deal: Option<Rc<dyn NeighborDealInterface>>,
}
/// Neighbour city entry (8 bytes): the serial number of the city on the other side of the deal, and the deal's type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NDCityList {
    /// Serial number of the city on the other side of the deal.
    pub city_serial: u32,
    /// Agreement type (0x4773ffe0..e5)
    pub deal_type: u32,
}
/// Neighbour deal list entry (16 bytes): the deal is read when the window is destroyed. The first field is filled by the neighbour budget update.
#[derive(Clone, Default)]
pub struct NDList {
    pub deal_type: u32,
    /// Pointer to the neighbor deal.
    pub deal: Option<Rc<dyn NeighborDealInterface>>,
}

/// SubBudgetWindow (sizeof 0x230). Fields with no known role follow the sc4skel name
/// (`f<offset>`); R7-O0-30b gives the types and names that the window methods need.
pub struct SubBudgetWindow {
    st: RefCell<SubBudgetState>,
    pub window: RefCell<Option<WinRef>>,
    /// Window of the content area (parent of the segments and of the list texts).
    pub content_win_ref: RefCell<Option<WinRef>>,
    /// Window of the empty window's background.
    pub empty_background_win: RefCell<Option<WinRef>>,
    /// Window of the empty window's text area.
    pub empty_text_win: RefCell<Option<WinRef>>,
    /// The individual budget window that is opened from this window.
    /// Reference-counted handle to the individual budget window.
    pub individual_window: RefCell<Option<Rc<SubBudgetWindow>>>,
    /// A list of `SliderInfo`.
    pub sliders: RefCell<Vec<SliderInfo>>,
    /// A list of `BudgetRestoreInfo`.
    pub budget_restore: RefCell<Vec<BudgetRestoreInfo>>,
    /// A list of `IndividualRestoreInfo`.
    pub individual_restore: RefCell<Vec<IndividualRestoreInfo>>,
    /// A list of `ComboInfo`.
    pub combos: RefCell<Vec<ComboInfo>>,
    /// A list of `NDCityList`.
    pub nd_city_lists: RefCell<Vec<NDCityList>>,
    /// A list of `NDList`.
    pub nd_lists: RefCell<Vec<NDList>>,
    /// A list of unsigned integers.
    pub vector_d8: RefCell<Vec<u32>>,
    /// A list of unsigned integers: the IDs of the available ordinances.
    pub ordinance_ids: RefCell<Vec<u32>>,
    /// Two bytes per ordinance: the result of checking whether the ordinance is on, run twice.
    pub ordinance_on: RefCell<Vec<[u8; 2]>>,
    /// A string.
    pub str_130: RefCell<EngineString>,
    /// A string.
    pub str_158: RefCell<EngineString>,
    /// A string.
    pub str_180: RefCell<EngineString>,
    /// A string.
    pub str_1a8: RefCell<EngineString>,
    /// A string (the text set in the constructor).
    pub str_1d0: RefCell<EngineString>,
    /// A list of reference-counted handles to neighbor deals.
    pub neighbor_deals: RefCell<Vec<Rc<dyn NeighborDealInterface>>>,
    /// Port plumbing (no field of the original): the departments whose address
    /// `set_window_department` wrote into a `VoidPtr` parameter.
    departments_by_address: PtrRegistry<dyn DepartmentBudgetInterface>,
    /// Port plumbing: the same for `set_window_indiv_item`'s items.
    items_by_address: PtrRegistry<dyn PropertyHolderInterface>,
}

/// Plain-data members of `SubBudgetWindow`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct SubBudgetState {
    /// Reference counter.
    ref_count: i32,
    initialized: u8,
    group_id: i32,
    department_id: i32,
    yearly_mode: i32,
    total_height: u32,
    total_width: u32,
    row_height: u32,
    total: u64,
    income_list_top: u32,
    expense_list_top: u32,
    ordinance_count: u32,
    /// Set to 1 in the constructor.
    value_multiplier: u64,
    income_scroll: u32,
    expense_scroll: u32,
    income_row_count: u32,
    expense_row_count: u32,
    updating: u8,
    /// The constructor does not initialize it; 0 here.
    budget_purpose: u32,
    /// The constructor does not initialize it; 0 here.
    second_purpose: u32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<SubBudgetState>();
};

crate::plain_state::plain_state_accessors!(SubBudgetWindow, st, {
    ref_count / put_ref_count: i32,
    initialized / put_initialized: u8,
    group_id / put_group_id: i32,
    department_id / put_department_id: i32,
    yearly_mode / put_yearly_mode: i32,
    total_height / put_total_height: u32,
    total_width / put_total_width: u32,
    row_height / put_row_height: u32,
    total / put_total: u64,
    income_list_top / put_income_list_top: u32,
    expense_list_top / put_expense_list_top: u32,
    ordinance_count / put_ordinance_count: u32,
    value_multiplier / put_value_multiplier: u64,
    income_scroll / put_income_scroll: u32,
    expense_scroll / put_expense_scroll: u32,
    income_row_count / put_income_row_count: u32,
    expense_row_count / put_expense_row_count: u32,
    updating / put_updating: u8,
    budget_purpose / put_budget_purpose: u32,
    second_purpose / put_second_purpose: u32,
});

/// Weak address -> object registry, for the `VoidPtr` of the window parameters (see the module doc).
pub struct PtrRegistry<T: ?Sized> {
    map: RefCell<HashMap<usize, Weak<T>>>,
}

impl<T: ?Sized> PtrRegistry<T> {
    fn new() -> Self {
        Self { map: RefCell::new(HashMap::default()) }
    }
    /// The address that goes in the `VoidPtr` (the object's, like the original's `const void*`).
    fn register(&self, obj: &Rc<T>) -> usize {
        let addr = Rc::as_ptr(obj).cast::<()>() as usize;
        let mut m = self.map.borrow_mut();
        // order-free: a pure predicate (drops dead weak entries)
        m.retain(|_, w| w.strong_count() > 0);
        m.insert(addr, Rc::downgrade(obj));
        addr
    }
    fn resolve(&self, addr: usize) -> Option<Rc<T>> {
        self.map.borrow().get(&addr).and_then(Weak::upgrade)
    }
}

/// `new VariantValue(const void*)`: `VoidPtr` with the address.
fn void_ptr_variant(addr: usize) -> av_win::rz::SharedVariant {
    Rc::new(RefCell::new(VariantValue::VoidPtr(addr)))
}

/// Shared body of `get_window_department` and `get_window_indiv_item`: finds the child window by
/// ID recursively, then gets the parameter `PARAM_BUDGET_OBJECT` (0x4bfee088). If its type is 15,
/// its value is read as a void pointer.
fn window_void_ptr(win: &dyn WinInterface, id: u32) -> Option<usize> {
    let child = win.get_child_window_from_id_recursive(id)?;
    let v = child.get_param(PARAM_BUDGET_OBJECT)?;
    let v = v.borrow();
    if v.type_id() == VARIANT_VOID_PTR
        && let VariantValue::VoidPtr(p) = *v
    {
        return Some(p);
    }
    None
}

/// Common body of `set_window_department` / `set_window_indiv_item`: on the child `id`,
/// SetParam(0x4bfee088, new VariantValue(ptr)); without the child, nothing.
fn set_window_void_ptr(win: &dyn WinInterface, id: u32, addr: impl FnOnce() -> usize) {
    let Some(child) = win.get_child_window_from_id_recursive(id) else { return };
    child.set_param(PARAM_BUDGET_OBJECT, Some(void_ptr_variant(addr())));
}

fn wcm() -> Rc<dyn av_win::ctrl_mgr::WinCtrlMgrInterface> {
    av_win::services::wcm().expect("RZ::WCM()")
}

/// Converts the red, green and blue values r, g, b to a native color value through
/// `convert_rgb_value_to_native` on the graphics service.
fn gs_rgb(r: u8, g: u8, b: u8) -> u32 {
    av_win::services::gs().expect("RZ::GS()").convert_rgb_value_to_native(r, g, b)
}

/// The BufferInterface of a cSLBuffer's graphic seen as av_win's (the same object in the original).
fn graphic_buffer(buf: &Rc<dyn graphic::buffer::BufferInterface>) -> Rc<dyn av_win::draw::BufferInterface> {
    Rc::new(av_win::graphic_bind::GBuf(buf.clone()))
}

impl SubBudgetWindow {
    /// Creates the window with all fields zeroed, the state field set to 1, the five strings empty and the list empty. The title field is set from the localized string in resource group 0x6a3ff01c, instance 0x8a5796d1.
    pub fn new() -> Rc<Self> {
        let s = Self::blank();
        let sl = ::av_lib::sl_string::SLString::from_ids(CTOR_STRING_GROUP, CTOR_STRING_INSTANCE, true);
        *s.str_1d0.borrow_mut() = EngineString::from_str(sl.string.as_str());
        Rc::new(s)
    }

    /// Same initial state as `new`, but without reading the localized text resource. Used to build a value without the framework.
    pub fn blank() -> Self {
        Self {
            st: RefCell::new(SubBudgetState {
                ref_count: 0,
                initialized: 0,
                group_id: 0,
                department_id: 0,
                yearly_mode: 0,
                total_height: 0,
                total_width: 0,
                row_height: 0,
                total: 0,
                income_list_top: 0,
                expense_list_top: 0,
                ordinance_count: 0,
                value_multiplier: 1,
                income_scroll: 0,
                expense_scroll: 0,
                income_row_count: 0,
                expense_row_count: 0,
                updating: 0,
                budget_purpose: 0,
                second_purpose: 0,
            }),
            window: RefCell::new(None),
            content_win_ref: RefCell::new(None),
            empty_background_win: RefCell::new(None),
            empty_text_win: RefCell::new(None),
            individual_window: RefCell::new(None),
            sliders: RefCell::new(Vec::new()),
            budget_restore: RefCell::new(Vec::new()),
            individual_restore: RefCell::new(Vec::new()),
            combos: RefCell::new(Vec::new()),
            nd_city_lists: RefCell::new(Vec::new()),
            nd_lists: RefCell::new(Vec::new()),
            vector_d8: RefCell::new(Vec::new()),
            ordinance_ids: RefCell::new(Vec::new()),
            ordinance_on: RefCell::new(Vec::new()),
            str_130: RefCell::new(EngineString::new()),
            str_158: RefCell::new(EngineString::new()),
            str_180: RefCell::new(EngineString::new()),
            str_1a8: RefCell::new(EngineString::new()),
            str_1d0: RefCell::new(EngineString::new()),
            neighbor_deals: RefCell::new(Vec::new()),
            departments_by_address: PtrRegistry::new(),
            items_by_address: PtrRegistry::new(),
        }
    }

    /// Fills the combo box `id`, found recursively under the window, with the amount options of the neighbour deal.
    /// The item text depends on `format`: 0 and 1 use localized strings formatted with Sprintf; 2 uses the value multiplied by a float scale property of the exemplar; any other format gives empty text. `mode` selects the path taken.
    /// The `ComboInfo` argument is not read. If the combo cannot be found, the function panics before the city is looked up.
    #[allow(clippy::too_many_arguments)]
    pub fn set_combo_box(
        &self,
        win: &dyn WinInterface,
        id: u32,
        deal_type: u32,
        deal: &dyn NeighborDealInterface,
        format: u32,
        mode: i32,
        _info: &mut ComboInfo,
    ) -> u32 {
        let combo = win.get_child_as_recursive(id, av_win::controls::combo::IID_IGZWINCOMBO);
        set_combo_box_with(combo.as_ref().map(|w| w as &dyn ComboTarget), deal_type, deal, format, mode)
    }

    /// Creates a combo box with the given id, 120 wide and 15 high at (x, y), with fixed colours and not editable, and adds it as a child of `parent`. The final argument is unused.
    /// The child id 0x53430d98 is looked up, reference-counted and released without being used. If the combo cannot be created, the function panics.
    /// Always returns 0.
    pub fn add_combo_box(&self, parent: &dyn WinInterface, id: u32, x: u32, y: u32, _unused: i32) -> u32 {
        let w = av_win::com::create_window(CLSID_GZWIN_COMBO).expect("GZCOM CreateInstance(cGZWinCombo)");
        let combo = as_combo(&*w).expect("cIGZWinCombo");
        w.set_id(id);
        w.set_area(
            x.cast_signed(),
            y.cast_signed(),
            x.wrapping_add(120).cast_signed(),
            y.wrapping_add(15).cast_signed(),
        );
        combo.set_font(wcm().system_font(FONT_COMBO));
        combo.set_font_color(0, w.make_fill_color(63, 73, 103));
        combo.set_font_color(2, w.make_fill_color(255, 255, 255));
        combo.set_highlight_color(w.make_fill_color(17, 34, 102));
        w.set_fill_color_native(w.make_fill_color(222, 232, 227));
        combo.set_drop_down_outline_color(w.make_fill_color(0, 0, 0));
        w.set_flag(av_win::flags::PRIVATE_BUFFER, true);
        w.set_flag(av_win::flags::SORTABLE, false);
        w.set_flag(av_win::flags::ALPHA_BLEND, true);
        combo.set_editable(false);
        let _unused_child = w.get_child_window_from_id_recursive(COMBO_CHILD_UNUSED);
        if let Some(te) = combo.get_text_edit() {
            te.set_fill_color_native(te.make_fill_color(222, 232, 227));
            if let Some(t) = query_text_edit(&*te) {
                t.set_font_color_idx(0, te.make_fill_color(63, 73, 103));
            }
        }
        parent.child_add(&w);
        0
    }

    /// Creates a slider with the given id, direction, min, max and initial value. It has no private buffer and alpha enabled, sits at (x, y) with width w and height 14, is not sortable, and is added as a child.
    /// The slider's release result is not used.
    #[allow(clippy::too_many_arguments)]
    pub fn add_slider(
        &self,
        parent: &dyn WinInterface,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        direction: i32,
        min: i32,
        max: i32,
        value: i32,
    ) {
        let s = wcm().create_slider(id, direction, min, max, value).expect("WCM CreateSlider");
        s.set_flag(av_win::flags::PRIVATE_BUFFER, false);
        s.set_flag(av_win::flags::ALPHA_BLEND, true);
        s.set_area(x.cast_signed(), y.cast_signed(), w.wrapping_add(x).cast_signed(), y.wrapping_add(14).cast_signed());
        s.set_flag(av_win::flags::SORTABLE, false);
        parent.child_add(&s);
    }

    /// Stores the department on child `id` (found recursively) as a void-pointer parameter. Does nothing if the child is missing.
    pub fn set_window_department(
        &self,
        win: &dyn WinInterface,
        id: u32,
        dept: Option<&Rc<dyn DepartmentBudgetInterface>>,
    ) {
        set_window_void_ptr(win, id, || dept.map_or(0, |d| self.departments_by_address.register(d)));
    }

    /// Returns the department stored on child `id` as a void-pointer parameter. Returns `None` if there is no child, no such parameter, or the parameter has a different variant type.
    /// The pointer is resolved through the window's registry, so a dead object gives `None`.
    pub fn get_window_department(&self, win: &dyn WinInterface, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        let p = window_void_ptr(win, id)?;
        self.departments_by_address.resolve(p)
    }

    /// Same as [`Self::set_window_department`], but stores the property holder item.
    pub fn set_window_indiv_item(
        &self,
        win: &dyn WinInterface,
        id: u32,
        item: Option<&Rc<dyn PropertyHolderInterface>>,
    ) {
        set_window_void_ptr(win, id, || item.map_or(0, |d| self.items_by_address.register(d)));
    }

    /// Same as [`Self::get_window_department`], but returns the stored item.
    pub fn get_window_indiv_item(&self, win: &dyn WinInterface, id: u32) -> Option<Rc<dyn PropertyHolderInterface>> {
        let p = window_void_ptr(win, id)?;
        self.items_by_address.resolve(p)
    }

    /// Adds a text label with the given font and RGB colour, sized to fit its text, and returns its measured width. Its area is (right, top, 1000, bottom) of the adjusted area.
    /// Positioning depends on `align`: 6 right-aligns, moving the label left by its width from x; 0 moves it to (x, y); 99 sets the area to the parent's width minus 2x by the parent's height minus y, moves to (x, y) and sets alignment 0; any other value leaves the position unchanged.
    #[allow(clippy::too_many_arguments)]
    pub fn add_text(
        &self,
        parent: &dyn WinInterface,
        id: u32,
        x: i32,
        y: i32,
        text: &str,
        align: u32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    ) -> i32 {
        let w = wcm().create_label(id, text).expect("WCM CreateLabel");
        let t = as_text(&*w).expect("cIGZWinText");
        w.set_id(id);
        t.set_font(wcm().system_font(font.cast_signed()));
        t.set_text_color_native(gs_rgb(r, g, b));
        t.fit_window_to_text(false, false);
        let width = w.get_w();
        let a = w.get_area();
        w.set_area(a.right, a.top, 1000, a.bottom);
        let mut align = align;
        match align {
            6 => {
                let ww = w.get_w();
                w.win_move_to(x.wrapping_sub(ww), y);
            }
            0 => w.win_move_to(x, y),
            99 => {
                let pw = parent.get_w();
                let ph = parent.get_h();
                w.set_area(x, y, pw.wrapping_sub(x << 1), ph.wrapping_sub(y));
                w.win_move_to(x, y);
                align = 0;
            }
            _ => {}
        }
        t.set_alignment(align);
        w.set_flag(av_win::flags::SORTABLE, false);
        w.set_flag(av_win::flags::ACCEPT_FOCUS, false);
        parent.child_add(&w);
        width
    }

    /// Adds a text label with the system font and RGB colour, placed at (x, y) with width w and the line height as its height. Sets the alignment to `align` and returns w.
    #[allow(clippy::too_many_arguments)]
    pub fn add_fixed_text(
        &self,
        parent: &dyn WinInterface,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        text: &str,
        align: u32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    ) -> i32 {
        let f = wcm().system_font(font.cast_signed());
        let win = wcm().create_label(id, text).expect("WCM CreateLabel");
        let t = as_text(&*win).expect("cIGZWinText");
        win.set_id(id);
        t.set_text_color_native(gs_rgb(r, g, b));
        if let Some(f) = f {
            t.set_font(Some(f.clone()));
            let h = f.get_line_height();
            win.set_area_rect(&Rect::new(x, y, w.wrapping_add(x), h.wrapping_add(y)));
        }
        t.set_alignment(align);
        win.set_flag(av_win::flags::SORTABLE, false);
        win.set_flag(av_win::flags::ACCEPT_FOCUS, false);
        parent.child_add(&win);
        w
    }

    /// Adds a text button with no image. Flags 0x80 and 0x10 are set and 0x20 cleared, and the button style is 2.
    /// Colour index 0 uses the given RGB value and index 2 is black. If a font is given it is applied and the area is (x, y, x+w, y+line height).
    /// Sets the caption style and system cursor 17. Returns w.
    #[allow(clippy::too_many_arguments)]
    pub fn add_text_button(
        &self,
        parent: &dyn WinInterface,
        id: u32,
        x: i32,
        y: i32,
        w: i32,
        caption: &str,
        cap_style: i32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    ) -> i32 {
        let f = wcm().system_font(font.cast_signed());
        let win = wcm().create_button(id, caption, None, None, 0).expect("WCM CreateButton");
        let btn = as_btn(&*win).expect("cIGZWinBtn");
        win.set_id(id);
        btn.set_btn_flag(0x80, true);
        btn.set_btn_flag(0x10, true);
        btn.set_btn_flag(0x20, false);
        btn.set_style(2, None, None);
        btn.set_font_color(0, gs_rgb(r, g, b));
        btn.set_font_color(2, gs_rgb(0, 0, 0));
        if let Some(f) = f {
            btn.set_font(Some(f.clone()));
            let h = f.get_line_height();
            win.set_area_rect(&Rect::new(x, y, w.wrapping_add(x), h.wrapping_add(y)));
        }
        btn.set_caption_style(cap_style);
        let cursor = av_win::services::wm()
            .expect("RZ::WM()")
            .get_cursor_manager()
            .expect("GetCursorManager")
            .get_cursor(CURSOR_TEXT_BUTTON);
        win.set_cursor(cursor, true);
        win.set_flag(av_win::flags::SORTABLE, false);
        win.set_flag(av_win::flags::ACCEPT_FOCUS, false);
        parent.child_add(&win);
        w
    }

    /// Adds a style-4 button showing `image`. Without an image it is 26x16. With an image but no button, nothing happens.
    /// Flags `0x1_0000`, 0x20000, 0x40000 and 4 are set, and flag 4 on the button is cleared. It uses a fixed sound, sets the checked state, moves to (x, y) and is added as a child.
    /// The `char` argument is not used.
    #[allow(clippy::too_many_arguments)]
    pub fn add_image_button1(
        &self,
        parent: &dyn WinInterface,
        id: u32,
        x: i32,
        y: i32,
        image: u32,
        _c: i8,
        checked: bool,
    ) {
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0, IMAGE_BUTTON_GROUP, image, 1, false);
        let win = match &sl.buffer {
            None => {
                let w = wcm().create_button_style(4, id, "", None, None, 0).expect("WCM CreateButton");
                w.set_size(26, 16);
                w
            }
            Some(buf) => {
                let area = buf.get_buffer_area();
                match wcm().create_button_style(4, id, "", Some(graphic_buffer(buf)), Some(&area), 0) {
                    Some(w) => w,
                    None => return,
                }
            }
        };
        let btn = as_btn(&*win).expect("cIGZWinBtn");
        btn.set_btn_flag(4, false);
        win.set_flag(av_win::flags::PRIVATE_BUFFER, true);
        win.set_flag(av_win::flags::PRIVATE_BUFFER_TRANSPARENT, true);
        win.set_flag(av_win::flags::PRIVATE_BUFFER_ERASE, true);
        win.set_flag(av_win::flags::ALPHA_BLEND, true);
        btn.set_btn_flag(4, false);
        btn.set_sound_id(0, SOUND_IMAGE_BUTTON1);
        btn.set_checked(checked);
        win.win_move_to(x, y);
        parent.child_add(&win);
    }

    /// Adds a style-2 button showing the image. Its area matches the image, or 26x16 if there is no image.
    /// If `caption_on` is set, the label is turned on (button flag 4) with its own font and flags. It uses a fixed sound and colours (63,73,103) and (102,102,102).
    /// A magenta flat rectangle (id + 256, outline 64) the size of the button is added at (x, y). The button is parented to it at (0, 0).
    #[allow(clippy::too_many_arguments)]
    pub fn add_image_button2(
        &self,
        parent: &dyn WinInterface,
        id: u32,
        x: i32,
        y: i32,
        image: u32,
        _c: i8,
        caption_on: bool,
    ) {
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0, IMAGE_BUTTON_GROUP, image, 1, false);
        let win = match &sl.buffer {
            None => {
                let w = wcm().create_button_style(2, id, "", None, None, 0).expect("WCM CreateButton");
                w.set_size(26, 16);
                w
            }
            Some(buf) => {
                let area = buf.get_buffer_area();
                let w = wcm()
                    .create_button_style(2, id, "", Some(graphic_buffer(buf)), Some(&area), 0)
                    .expect("WCM CreateButton");
                w.set_area_rect(&buf.get_buffer_area());
                w
            }
        };
        let btn = as_btn(&*win).expect("cIGZWinBtn");
        if caption_on {
            win.set_flag(av_win::flags::PRIVATE_BUFFER, false);
            win.set_flag(av_win::flags::PRIVATE_BUFFER_TRANSPARENT, true);
            win.set_flag(av_win::flags::PRIVATE_BUFFER_ERASE, true);
            win.set_flag(av_win::flags::SORTABLE, false);
            btn.set_font(wcm().system_font(FONT_IMAGE_BUTTON2));
        }
        btn.set_btn_flag(4, caption_on);
        btn.set_sound_id(0, SOUND_IMAGE_BUTTON2);
        btn.set_font_color(0, win.make_fill_color(63, 73, 103));
        btn.set_font_color(2, win.make_fill_color(63, 73, 103));
        btn.set_font_color(1, win.make_fill_color(102, 102, 102));
        win.set_flag(av_win::flags::ALPHA_BLEND, true);
        win.win_move_to(x, y);
        if let Some(fw) = av_win::com::create_window(CLSID_GZWINFLATRECT) {
            let flat = as_flat_rect(&*fw).expect("cIGZWinFlatRect");
            fw.set_area_rect(&win.get_area());
            fw.win_move_to(x, y);
            win.win_move_to(0, 0);
            fw.set_flag(av_win::flags::PRIVATE_BUFFER, false);
            fw.set_flag(av_win::flags::PRIVATE_BUFFER_TRANSPARENT, false);
            fw.set_flag(av_win::flags::PRIVATE_BUFFER_ERASE, false);
            fw.set_flag(av_win::flags::SORTABLE, false);
            fw.set_id(id.wrapping_add(256));
            flat.iface_set_fill_color_rgb3(255, 0, 255);
            flat.set_outline_flags(64);
            parent.child_add(&fw);
            fw.child_add(&win);
        }
    }
}

/// cSLString(0x6a3ff01c, ...) of `set_comboBox`: the group and the instances.
pub const COMBO_TEXT_GROUP: u32 = 0x6a3f_f01c;
/// Text id for items in mode 0.
pub const COMBO_TEXT_MODE0: u32 = 0xca57_93c0;
/// Text id for the single item in mode 2 and for agreements without a quantity.
pub const COMBO_TEXT_NA: u32 = 0xca57_93c1;
/// Text id for the first item in the other modes.
pub const COMBO_TEXT_OTHER: u32 = 0x2a57_94a0;
/// Text id for item formats 0 and 1.
pub const COMBO_FORMAT0: u32 = 0xaa57_9b3a;
pub const COMBO_FORMAT1: u32 = 0x6a57_9c00;
/// Exemplars read by spRM (`GetResource`, IID cISCResExemplar): type 0x6534284a.
pub const COMBO_DEAL_EXEMPLAR: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x7a4a_8458, instance_id: 0x6a46_9021 };
pub const COMBO_SCALE_EXEMPLAR: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xc911_e35b };
/// Float property holding the multiplier for format 2.
pub const PROP_COMBO_SCALE: u32 = 0x0913_5482;
/// First agreement type in the switch.
pub const DEAL_TYPE_BASE: u32 = 0x4773_ffe0;
/// Int property of the minimum increment per type (0..1, 2..3, 4..5).
pub const PROP_DEAL_STEP: [u32; 3] = [0xea46_932c, 0x6a46_9337, 0x8a46_933d];
/// Flags OR-ed in when checking the agreement's flags.
pub const DEAL_FLAGS_FIXED: i32 = 0x300;

/// Looks up the resource for the key with type 0xa52160f5 through `rm_get`. This is the exemplar
/// `set_comboBox` reads.
fn combo_get_resource(key: &PersistResourceKey) -> Option<Rc<dyn ResExemplarInterface>> {
    av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*ctx().rm(), key)
}

/// Reads a float property from the exemplar's property holder. `None` when it is missing.
fn combo_prop_f32(res: &dyn ResExemplarInterface, id: u32) -> Option<f32> {
    let h = res.as_isc_property_holder()?;
    let p = h.get_property(id)?;
    let mut out = 0.0f32;
    (p.get_property_value().get_val_float32(&mut out) & 0xff != 0).then_some(out)
}

/// Reads an integer property from the exemplar's property holder. `None` when it is missing.
fn combo_prop_i32(res: &dyn ResExemplarInterface, id: u32) -> Option<i32> {
    let h = res.as_isc_property_holder()?;
    let p = h.get_property(id)?;
    let mut out = 0i32;
    (p.get_property_value().get_val_sint32(&mut out) & 0xff != 0).then_some(out)
}

/// Gets the neighbors simulator from the city (`get_neighbors_simulator`), then asks it for the
/// maximum deal amount for the given type and city.
fn combo_deal_max_amount(deal_type: u32, city: Option<&Rc<dyn RegionalCityInterface>>) -> f64 {
    let city_sim = ctx().city();
    let ns = city_sim.get_neighbors_simulator().expect("GetNeighborsSimulator");
    ns.get_deal_max_amount(deal_type.cast_signed(), city)
}

/// Returns the localized text for the given group and instance ids.
fn combo_sl_string(group: u32, instance: u32) -> String {
    ::av_lib::sl_string::SLString::from_ids(group, instance, true).string.as_str().to_owned()
}

/// The calls `set_comboBox` makes on the WinComboInterface (an abstraction of the combo window, not of a service).
pub trait ComboTarget {
    /// Turns flag 2 of the window on or off, through the window interface (`AsWin()`).
    fn set_enabled(&self, on: bool);
    /// Removes all strings from the list.
    fn remove_all_strings(&self);
    /// Inserts the text into the list at index -2.
    fn insert_string(&self, text: &str, index: i32);
    /// Sets the selection to the given index, without notifying.
    fn set_selection(&self, index: i32, notify: bool);
}

impl ComboTarget for WinRef {
    fn set_enabled(&self, on: bool) {
        self.set_flag(av_win::flags::ENABLED, on);
    }
    fn remove_all_strings(&self) {
        as_combo(&**self).expect("cIGZWinCombo").remove_all_strings();
    }
    fn insert_string(&self, text: &str, index: i32) {
        as_combo(&**self).expect("cIGZWinCombo").insert_string(text, index);
    }
    fn set_selection(&self, index: i32, notify: bool) {
        as_combo(&**self).expect("cIGZWinCombo").set_selection(index, notify);
    }
}

use framework::x86::cvttsd2si as cvttsd2si32;

use framework::x86::cvttss2si64;

/// Formats `v` into the printf-style `fmt` and returns the resulting string.
fn sprintf_int(fmt: &str, v: i32) -> String {
    unsafe extern "C" {
        fn snprintf(buf: *mut std::ffi::c_char, n: usize, fmt: *const std::ffi::c_char, ...) -> std::ffi::c_int;
    }
    let Ok(f) = std::ffi::CString::new(fmt) else { return String::new() };
    let mut buf = vec![0u8; 1024];
    // SAFETY: `buf` is a writable 1024-byte buffer whose length is passed, `f` is a NUL-terminated format string, and the single variadic argument is the int that the format expects.
    let n = unsafe { snprintf(buf.as_mut_ptr().cast(), buf.len(), f.as_ptr(), v as std::ffi::c_int) };
    buf.truncate((n.max(0).wrap::<usize>()).min(1023));
    String::from_utf8_lossy(&buf).into_owned()
}

/// The text of one combo box item, chosen by the format code.
fn combo_item_text(format: u32, v: i32, scale: f32) -> String {
    match format {
        0 => sprintf_int(&combo_sl_string(COMBO_TEXT_GROUP, COMBO_FORMAT0), v),
        1 => sprintf_int(&combo_sl_string(COMBO_TEXT_GROUP, COMBO_FORMAT1), v),
        // cvtsi2ss, mulss, cvttss2si 64-bit; the "%d" reads the low 32 bits.
        2 => format!("{}", cvttss2si64(v.to_f32_lossy() * scale).trunc::<i32>()),
        _ => String::new(),
    }
}

/// Body of the combo box setup; returns 0.
/// Fetches the two exemplars (the second is never released and leaks), the scale float (1.0 when absent) and the child combo window.
/// The deal maximum is converted to an integer; a value <= 0 becomes the amount. The minimum step comes from the first exemplar by type; step = max(maximum/10, minimum).
/// Sets flag 2, clears all strings and sets the inc amount2 to 0. Then by mode: 0 -> item 0xca5793c0, inc amount = step, selection 0; 2 -> item 0xca5793c1, selection 0, flag 2 cleared, and it ends; any other mode -> item 0x2a5794a0 and, if flag 0x300 is set, step = maximum = amount, inc amounts set to step, selection 1.
/// Without flag 0x300, step = the inc amount (0 if it equals the amount and is above the minimum). With step 0, inc amount = maximum/10 and, if |maximum| < 10, item 0xca5793c1, selection 0, flag 2 cleared, and it ends. Otherwise selection = amount / step.
/// The maximum becomes the unsigned max(maximum, selection*step), and at least the step.
/// Items: with amount != 0 and maximum/inc amount >= 16 (unsigned), the coarse step is maximum/10 and is set as inc amount2; values go step by step up to the amount, then coarse by coarse above it up to the maximum. Otherwise values go step by step up to the maximum (do-while). Negative values are not added.
/// Finally SetSelection(selection, false).
/// Step 0 in the simple loop (or a negative step) never terminates.
fn set_combo_box_with(
    combo: Option<&dyn ComboTarget>,
    deal_type: u32,
    deal: &dyn NeighborDealInterface,
    format: u32,
    mode: i32,
) -> u32 {
    let l208 = combo_get_resource(&COMBO_DEAL_EXEMPLAR);
    let mut scale = 1.0f32;
    if let Some(l216) = combo_get_resource(&COMBO_SCALE_EXEMPLAR)
        && let Some(v) = combo_prop_f32(&*l216, PROP_COMBO_SCALE)
    {
        scale = v;
    }
    // The original does not release l216 (leak); here the Rc drops at the end of the block.
    let combo = combo.expect("set_comboBox: combo null (the original falls before GetCity, r7_o0_30a c10)");
    let city = deal.get_city_on_other_side_of_connection();
    let mut max = cvttsd2si32(combo_deal_max_amount(deal_type, city.as_ref()));
    if max <= 0 {
        max = deal.get_amount();
    }
    let mut min_step = 0i32;
    let l208 = l208.expect("set_comboBox: l208 null");
    let k = deal_type.wrapping_sub(DEAL_TYPE_BASE);
    if k <= 5
        && let Some(v) = combo_prop_i32(&*l208, PROP_DEAL_STEP[(k / 2) as usize])
    {
        min_step = v;
    }
    let tenth = max / 10;
    let mut step = tenth.max(min_step);
    combo.set_enabled(true);
    combo.remove_all_strings();
    deal.set_inc_amount2(0);
    let sel: i32;
    match mode {
        0 => {
            combo.insert_string(&combo_sl_string(COMBO_TEXT_GROUP, COMBO_TEXT_MODE0), -2);
            deal.set_inc_amount(step);
            sel = 0;
        }
        2 => {
            combo.insert_string(&combo_sl_string(COMBO_TEXT_GROUP, COMBO_TEXT_NA), -2);
            combo.set_selection(0, false);
            combo.set_enabled(false);
            return 0;
        }
        _ => {
            let fixed = deal.check_flags_or(DEAL_FLAGS_FIXED);
            combo.insert_string(&combo_sl_string(COMBO_TEXT_GROUP, COMBO_TEXT_OTHER), -2);
            if fixed {
                step = deal.get_amount();
                max = deal.get_amount();
                deal.set_inc_amount(step);
                deal.set_inc_amount2(step);
                sel = 1;
            } else {
                let inc = deal.get_inc_amount();
                let amount = deal.get_amount();
                let mut s = if inc <= min_step { inc } else { 0 };
                if inc != amount {
                    s = inc;
                }
                if s == 0 {
                    deal.set_inc_amount(tenth);
                    if (max.cast_unsigned()).wrapping_add(9) <= 18 {
                        combo.insert_string(&combo_sl_string(COMBO_TEXT_GROUP, COMBO_TEXT_NA), -2);
                        combo.set_selection(0, false);
                        combo.set_enabled(false);
                        return 0;
                    }
                    s = tenth;
                }
                step = s;
                sel = deal.get_amount().wrapping_div(step);
            }
        }
    }
    // Picks the result with an unsigned conditional move, or a signed one for signed values.
    let prod = sel.wrapping_mul(step);
    let mut m = if (max.cast_unsigned()) >= (prod.cast_unsigned()) { max } else { prod };
    if m < step {
        m = step;
    }
    max = m;
    let add = |v: i32| {
        let s = combo_item_text(format, v, scale);
        if v >= 0 {
            combo.insert_string(&s, -2);
        }
    };
    let coarse = deal.get_amount() != 0 && {
        let inc = deal.get_inc_amount();
        (max.wrapping_div(inc).cast_unsigned()) >= 16
    };
    if coarse {
        let big = max / 10;
        deal.set_inc_amount2(big);
        let mut v = step;
        while v <= deal.get_amount() {
            add(v);
            v = v.wrapping_add(step);
        }
        let mut v = big;
        while v <= max {
            if v > deal.get_amount() {
                add(v);
            }
            v = v.wrapping_add(big);
        }
    } else {
        let mut v = step;
        loop {
            add(v);
            v = v.wrapping_add(step);
            if v > max {
                break;
            }
        }
    }
    combo.set_selection(sel, false);
    0
}

// ---------------------------------------------------------------------------------------------
// R8-O0-34a: building and updating the windows (DestroySubBudgetWindow, SetupWindow*,
// SetEmptyWindow, RestoreStartSettings, UpdateValues).
// ---------------------------------------------------------------------------------------------

/// Background segments of the setup window, in order: top, header/row/footer of the first list, header/row/footer of the second list, and the end.
const SEGMENTS_SETUP: [u32; 8] =
    [0x1401_55f0, 0x1401_55f1, 0x1401_55f2, 0x1401_55f3, 0x1401_55f4, 0x1401_55f5, 0x1401_55f6, 0x1401_55f7];
/// Same segments as the big setup window.
const SEGMENTS_SETUP_BIG: [u32; 8] =
    [0x1401_55d0, 0x1401_55d1, 0x1401_55d2, 0x1401_55d3, 0x1401_55d4, 0x1401_55d5, 0x1401_55d6, 0x1401_55d7];
/// Background segments of the individual setup window: top, header, line, footer and end.
const SEGMENTS_INDIV: [u32; 5] = [0x2bfe_b0cf, 0x2bfe_b0cb, 0x2bfe_b0cc, 0x2bfe_b0cd, 0x2bfe_b0ce];

/// `end_dialog` code used when destroying the sub budget window.
const DESTROY_END_DIALOG_CODE: u32 = 0x42b7_c353;

/// IDs of the empty-window frames: the background and the text area inside it.
const EMPTY_FRAME_ID: u32 = 0x0423_278d;
const EMPTY_TEXT_AREA_ID: u32 = 0x0423_278f;
/// Background of the text area: cSLBuffer(0x856ddbac, 0x46a006b0, 0x144161e4, 1, false).
const EMPTY_BACKGROUND: (u32, u32, u32) = (0x856d_dbac, 0x46a0_06b0, 0x1441_61e4);
/// Labels and buttons of `SetEmptyWindow`: title 0xabce000 (font 0xea85d307), text 0xabce001
/// (font 0xea85d308), color (68, 85, 102); background button 901 (image 0x14416242) and close 204
/// (image 0x140155b4), 1157 = 901 + 256 (the WinFlatRect of `add_image_button2`).
const EMPTY_TITLE_ID: u32 = 0x0abc_e000;
const EMPTY_TEXT_ID: u32 = 0x0abc_e001;
const EMPTY_TITLE_FONT: u32 = 0xea85_d307;
const EMPTY_TEXT_FONT: u32 = 0xea85_d308;
const EMPTY_BG_BUTTON: u32 = 901;
const EMPTY_BG_BUTTON_IMAGE: u32 = 0x1441_6242;
const EMPTY_CLOSE_BUTTON: u32 = 204;
const EMPTY_CLOSE_BUTTON_IMAGE: u32 = 0x1401_55b4;

/// Interface ID of the text window, requested by `get_child_as` in `UpdateValues`.
const IID_WIN_TEXT: u32 = 0x212c_dc1f;
/// The fonts of the `UpdateValues` rows: department 0xea85d306, item 0xea85d305.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const FONT_DEPARTMENT_ROW: i32 = 0xea85_d306u32 as i32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const FONT_ITEM_ROW: i32 = 0xea85_d305u32 as i32;
/// First ID of the texts of the income list (`UpdateValues`: 0xabcde03; without the list, the total
/// goes to 0xabcde01 + 1).
const INCOME_FIRST_TEXT_ID: u32 = 0x0abc_de03;
const INCOME_NO_LIST_ID: u32 = 0x0abc_de01;
/// First IDs of the expense list, in the parameter window: slider 0xabcdf00, the "maximum" text
/// 0xabce200, local funding button 0xabce600.
const EXPENSE_FIRST_SLIDER_ID: u32 = 0x0abc_df00;
const EXPENSE_FIRST_MAX_ID: u32 = 0x0abc_e200;
const EXPENSE_FIRST_LOCAL_ID: u32 = 0x0abc_e600;
/// Groups (f38) in which the department without a value gets no row (switch in `UpdateValues`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const GROUPS_SKIP_EMPTY_DEPARTMENT: [i32; 3] = [0xea59_7195u32 as i32, 0x6a35_7b96, 0x0a5a_72d1];
/// Visible rows per list: the counter goes up to 8 (`cmp $8` / `<= 8`).
const MAX_VISIBLE_ROW: u32 = 8;

/// Local-funding purpose per department (`UpdateValues`, the comparison tree on
/// `GetDepartmentID` before `HasLocallyFundedItemsByPurpose`). 0 = no button on.
fn local_funding_purpose(dept_id: i32) -> Option<u32> {
    let id = dept_id;
    if id <= 0x0918_8f41 {
        if (id.cast_unsigned()).wrapping_add(1_567_213_181) < 2 {
            // 0xa2963983 e 0xa2963984
            Some(0x0a56_7baa)
        } else if id == 0x8910_bc8au32.cast_signed() {
            Some(0xca58_e540)
        } else if id == 0xaa53_8cb3u32.cast_signed() {
            Some(0xca56_5486)
        } else {
            None
        }
    } else if id <= 0x28f5_5a9e {
        if id == 0x0918_8f42 {
            Some(0xca56_5486)
        } else if id == 0x0918_8f4c {
            Some(0xea56_54b6)
        } else {
            None
        }
    } else if id == 0x4a53_8cc6 {
        Some(0xea56_54b6)
    } else if id == 0x28f5_5a9f {
        Some(0xea56_7bc3)
    } else {
        None
    }
}

/// The throwaway `WinGen` at the end of `SetupWindow`*/`SetEmptyWindow`: COM `CreateInstance`
/// (0x4386d516, WinGenInterface 0x5386d516).
fn create_win_gen() -> Option<WinRef> {
    let w = av_win::com::create_window(av_win::controls::r#gen::CLSID_GZWINGEN)?;
    av_win::controls::r#gen::as_win_gen(&*w)?;
    Some(w)
}

fn win_gen(w: &WinRef) -> Rc<dyn av_win::controls::r#gen::WinGenInterface> {
    av_win::controls::r#gen::as_win_gen(&**w).expect("cIGZWinGen")
}

/// Sets the caption of the child with `id` to `s`, found with
/// `get_child_window_from_id_recursive`; the original does not test the child.
fn set_child_caption(win: &dyn WinInterface, id: u32, s: &str) {
    win.get_child_window_from_id_recursive(id).expect("GetChildWindowFromIDRecursive").set_caption(s);
}

/// Sets the visible flag of the child with `id` to `on`, found with
/// `get_child_window_from_id_recursive`.
fn set_child_visible(win: &dyn WinInterface, id: u32, on: bool) {
    win.get_child_window_from_id_recursive(id)
        .expect("GetChildWindowFromIDRecursive")
        .set_flag(av_win::flags::VISIBLE, on);
}

/// If the child with `id` is a text window, sets its font to the system font `font`,
/// found with `get_child_as`.
fn set_child_text_font(win: &dyn WinInterface, id: u32, font: i32) {
    if let Some(c) = win.get_child_as(id, IID_WIN_TEXT)
        && let Some(t) = as_text(&*c)
    {
        t.set_font(wcm().system_font(font));
    }
}

/// Centers the window in its parent using signed integer division: ((parent W - W) / 2, (parent H - H) / 2). The parent is not checked.
fn center_in_parent(win: &dyn WinInterface) {
    let parent = win.get_parent_win().expect("GetParentWin");
    let x = (parent.get_w().wrapping_sub(win.get_w())) / 2;
    let parent = win.get_parent_win().expect("GetParentWin");
    let y = (parent.get_h().wrapping_sub(win.get_h())) / 2;
    win.win_move_to(x, y);
}

impl SubBudgetWindow {
    /// The content window (`content_win_ref`). The original does not test it.
    fn content_win(&self) -> WinRef {
        self.content_win_ref.borrow().clone().expect("cSC4SubBudgetWindow +0x18")
    }

    /// Tears down the sub budget window. In the neighbors' window (field f38 == 2), cancels the deals flagged with bit 1, clears the UI-disable flag and marks the deals dirty on the neighbors' simulator.
    /// Then resumes the hidden simulator and, if a window is present, ends the dialog with the destroy end-dialog code.
    pub fn destroy_sub_budget_window(&self) -> bool {
        if self.group_id() == 2 {
            let city = ctx().city();
            let nsim = city.get_neighbors_simulator().expect("GetNeighborsSimulator");
            let n = self.nd_lists.borrow().len();
            for i in 0..n {
                let deal = self.nd_lists.borrow()[i].deal.clone();
                // The original dereferences the null deal after the AddRef test.
                let deal = deal.expect("NDList::deal null");
                if deal.get_flags() & 1 != 0 {
                    deal.cancel();
                }
            }
            nsim.set_ui_disable_flag(false);
            nsim.mark_deals_dirty();
        }
        ctx().simulator().hidden_resume();
        let win = self.window.borrow().clone();
        match win {
            None => true,
            Some(w) => self.end_dialog(Some(&*w), DESTROY_END_DIALOG_CODE),
        }
    }

    /// Common body of the two window setup functions (normal and big): the segments stacked by
    /// height, the tops of the lists, the size on the window and the content, the center in the
    /// parent and a temporary window generator.
    fn setup_window_segments(
        &self,
        win: &dyn WinInterface,
        income_rows: u32,
        expense_rows: u32,
        seg: &[u32; 8],
    ) -> bool {
        let content = self.content_win();
        let add = |id: u32| {
            let h = self.get_budget_segment(id, 0, self.total_height(), &*content);
            self.put_total_height(h.wrapping_add(self.total_height()));
        };
        add(seg[0]);
        if income_rows != 0 {
            add(seg[1]);
            self.put_income_list_top(self.total_height());
            for _ in 0..(income_rows >> 1) {
                add(seg[2]);
            }
            add(seg[3]);
        }
        if expense_rows != 0 {
            add(seg[4]);
            self.put_expense_list_top(self.total_height());
            for _ in 0..(expense_rows >> 1) {
                add(seg[5]);
            }
            add(seg[6]);
        }
        add(seg[7]);
        self.finish_setup(win, &content)
    }

    /// The common end of the window setup functions: sets the size of the window, centers it in
    /// the parent, sets the size of the content, and sets the gutters to half the width and half
    /// the height on a new temporary window generator that is released right after (no effect;
    /// it is in the original). Returns 0 with or without the temporary window generator.
    fn finish_setup(&self, win: &dyn WinInterface, content: &WinRef) -> bool {
        win.set_size(self.total_width().cast_signed(), self.total_height().cast_signed());
        center_in_parent(win);
        content.set_size(self.total_width().cast_signed(), self.total_height().cast_signed());
        if let Some(g) = create_win_gen() {
            let w = ((self.total_width() >> 1).trunc::<u8>()).cast_signed();
            let h = ((self.total_height() >> 1).trunc::<u8>()).cast_signed();
            win_gen(&g).set_gutters4(w, h, w, h);
        }
        false
    }

    /// Sets up the window with the standard segments; a3 and a4 are the row counts of the two lists, applied in pairs.
    pub fn setup_window(&self, win: &dyn WinInterface, income_rows: u32, expense_rows: u32) -> bool {
        self.setup_window_segments(win, income_rows, expense_rows, &SEGMENTS_SETUP)
    }

    /// Same as `setup_window`, but with the big segment set.
    pub fn setup_window_big(&self, win: &dyn WinInterface, income_rows: u32, expense_rows: u32) -> bool {
        self.setup_window_segments(win, income_rows, expense_rows, &SEGMENTS_SETUP_BIG)
    }

    /// Sets up the individual window: a header at the top of the list, a3 >> 1 rows and a footer, then the common end of `setup_window`.
    pub fn setup_window_indiv(&self, win: &dyn WinInterface, rows: u32) -> bool {
        let content = self.content_win();
        let add = |id: u32| {
            let h = self.get_budget_segment(id, 0, self.total_height(), &*content);
            self.put_total_height(h.wrapping_add(self.total_height()));
        };
        add(SEGMENTS_INDIV[0]);
        if rows != 0 {
            add(SEGMENTS_INDIV[1]);
            self.put_expense_list_top(self.total_height());
            for _ in 0..(rows >> 1) {
                add(SEGMENTS_INDIV[2]);
            }
            add(SEGMENTS_INDIV[3]);
        }
        add(SEGMENTS_INDIV[4]);
        self.finish_setup(win, &content)
    }

    /// Builds the 300x100 empty-state window: a background with a nested inner area that carries its own background buffer, plus title and text.
    /// Buttons 901 (over the whole background) and 204 (close) notify `win`, and `win` is centered in the parent.
    /// Returns 0 whether or not the background window is created.
    pub fn set_empty_window(&self, win: &WinRef, title: &EngineString, text: &EngineString) -> bool {
        let Some(g1) = create_win_gen() else { return false };
        *self.empty_background_win.borrow_mut() = Some(g1.clone());
        let gen1 = win_gen(&g1);
        for (flag, on) in [
            (1, false),
            (2, false),
            (0x1_0000, false),
            (32, false),
            (64, false),
            (4096, true),
            (8192, true),
            (16384, true),
        ] {
            gen1.set_win_gen_flag(flag, on);
        }
        let frame = g1.clone();
        frame.set_flag(av_win::flags::PRIVATE_BUFFER, false);
        frame.set_flag(av_win::flags::IGNORE_MOUSE, false);
        frame.set_flag(av_win::flags::SORTABLE, true);
        frame.pull_to_front();
        frame.set_flag(av_win::flags::SORTABLE, false);
        frame.set_id(EMPTY_FRAME_ID);
        win.child_add(&frame);

        let g2 = create_win_gen();
        if let Some(g2) = &g2 {
            *self.empty_text_win.borrow_mut() = Some(g2.clone());
            let gen2 = win_gen(g2);
            for (flag, on) in [
                (1, false),
                (2, false),
                (0x1_0000, false),
                (32, false),
                (64, false),
                (4096, true),
                (8192, false),
                (16384, true),
            ] {
                gen2.set_win_gen_flag(flag, on);
            }
            g2.set_flag(av_win::flags::MOVEABLE, true);
            g2.set_flag(av_win::flags::PRIVATE_BUFFER, true);
            g2.set_flag(av_win::flags::PRIVATE_BUFFER_TRANSPARENT, true);
            g2.set_flag(av_win::flags::IGNORE_MOUSE, true);
            g2.set_flag(av_win::flags::SORTABLE, false);
            g2.set_flag(av_win::flags::ALPHA_BLEND, true);
            g2.set_id(EMPTY_TEXT_AREA_ID);
            frame.child_add(g2);
        }
        let (t, g, i) = EMPTY_BACKGROUND;
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, 1, false);
        // The original calls SetBackgroundBitmap on the second WinGen without testing the creation.
        let g2 = g2.expect("cGZWinGen of the text area");
        win_gen(&g2).set_background_bitmap_typed(2, sl.buffer.as_ref().map(graphic_buffer));
        let text_area = self.empty_text_win.borrow().clone().expect("+0x28");
        frame.set_size(300, 100);
        text_area.set_size(300, 100);
        frame.win_move_to(0, 0);
        text_area.win_move_to(0, 0);
        win.set_size(300, 100);
        center_in_parent(&**win);
        self.add_text(&*text_area, EMPTY_TITLE_ID, 10, 5, title.as_str(), 0, EMPTY_TITLE_FONT, 68, 85, 102);
        self.add_text(&*text_area, EMPTY_TEXT_ID, 15, 25, text.as_str(), 99, EMPTY_TEXT_FONT, 68, 85, 102);
        self.add_image_button2(&*frame, EMPTY_BG_BUTTON, 0, 0, EMPTY_BG_BUTTON_IMAGE, 0, false);
        self.add_image_button2(&*frame, EMPTY_CLOSE_BUTTON, 269, 11, EMPTY_CLOSE_BUTTON_IMAGE, 0, false);
        let child = |id: u32| frame.get_child_window_from_id_recursive(id).expect("GetChildWindowFromIDRecursive");
        child(EMPTY_BG_BUTTON).set_size(300, 100);
        child(EMPTY_BG_BUTTON + 256).set_size(300, 100);
        child(EMPTY_BG_BUTTON).set_notification_target(Some(win));
        child(EMPTY_CLOSE_BUTTON).set_notification_target(Some(win));
        false
    }

    /// Without the individual window, gives each department back its stored funding percentage; with it, each item goes back to its two occupant funding levels.
    /// The parameter is not read.
    pub fn restore_start_settings(&self, _win: Option<&dyn WinInterface>) {
        if self.department_id() == 0 {
            let n = self.budget_restore.borrow().len();
            for i in 0..n {
                let (pct, dept) = {
                    let v = self.budget_restore.borrow();
                    (v[i].funding, v[i].dept.clone())
                };
                dept.expect("BudgetRestoreInfo::dept null").set_funding_percentage(&pct, 0);
            }
            return;
        }
        let items: Vec<_> = self.individual_restore.borrow().clone();
        for it in &items {
            self.set_occupant_funding_level(it.item.as_ref(), false, it.level0);
            self.set_occupant_funding_level(it.item.as_ref(), true, it.level1);
        }
    }

    /// Rewrites the two lists (name, value and third column of each department and item, up to 9 rows from the scroll positions), the totals, the funding sliders in `win` (rebuilt), and the even/odd background (advanced by the step).
    /// Re-entry is blocked by a guard flag. Returns whether it updated.
    pub fn update_values(&self, win: &WinRef) -> bool {
        if self.updating() != 0 {
            return false;
        }
        self.put_updating(1);
        let city = ctx().city();
        let bsim = city.get_budget_simulator().expect("GetBudgetSimulator");
        let mut groups = Vec::new();
        bsim.get_all_groups(&mut groups);
        let group = self.group_id();
        let gi = groups.iter().position(|g| g.id.cast_signed() == group).unwrap_or(0);
        let f200 = self.income_row_count();
        let shown_income = f200.min(9);
        let mut depts: Vec<Rc<dyn DepartmentBudgetInterface>> = Vec::new();
        // Unlike the original game, which reads the first entry of an empty groups list outside the
        // vector, this panics when the groups list is empty.
        let gid = groups.get(gi).expect("GetAllGroups empty (the original reads outside the vector)").id;
        let bsim = city.get_budget_simulator().expect("GetBudgetSimulator");
        bsim.get_department_budgets_in_group(gid, &mut depts);
        // Empties `sliders` from the end to the start (release of each department).
        {
            let mut s = self.sliders.borrow_mut();
            while s.pop().is_some() {}
        }
        let content = self.content_win();
        let mult = self.value_multiplier().cast_signed();
        let skip_empty = GROUPS_SKIP_EMPTY_DEPARTMENT.contains(&group);
        let mut items: Vec<Rc<dyn LineItemInterface>> = Vec::new();

        // Recipe list (type 1) in the content.
        let mut next_id: u32;
        if f200 == 0 {
            next_id = INCOME_NO_LIST_ID;
        } else {
            self.put_total(0);
            let mut text_id = INCOME_FIRST_TEXT_ID;
            let mut shown: u32 = 0;
            let mut row: u32 = 0;
            for dept in &depts {
                dept.get_all_line_items(&mut items);
                let mut dept_done = false;
                for item in &items {
                    if item.get_type().0 == 1 {
                        if !dept_done {
                            if skip_empty && dept.get_total_income() == 0 {
                                dept_done = false;
                            } else {
                                if shown <= MAX_VISIBLE_ROW && row >= self.income_scroll() {
                                    let mut name = EngineString::new();
                                    dept.get_department_name(&mut name);
                                    set_child_caption(&*content, text_id, name.as_str());
                                    set_child_text_font(&*content, text_id, FONT_DEPARTMENT_ROW);
                                    let money = crate::budget_ui_win_proc::make_money_string(
                                        dept.get_total_income().wrapping_mul(mult),
                                    );
                                    let v = dept.get_total_income().wrapping_mul(mult);
                                    self.put_total((self.total().cast_signed()).wrapping_add(v).cast_unsigned());
                                    set_child_caption(&*content, text_id + 1, money.as_str());
                                    set_child_text_font(&*content, text_id + 1, FONT_DEPARTMENT_ROW);
                                    set_child_visible(&*content, text_id + 2, false);
                                    text_id += 3;
                                    shown += 1;
                                } else {
                                    let v = dept.get_total_income().wrapping_mul(mult);
                                    self.put_total((self.total().cast_signed()).wrapping_add(v).cast_unsigned());
                                }
                                row += 1;
                                dept_done = true;
                            }
                        }
                        let flags = if (item.get_id().cast_unsigned()) >= 101 {
                            if item.get_income() == 0 {
                                continue;
                            }
                            item.get_display_flags()
                        } else {
                            item.get_display_flags()
                        };
                        if flags & 1 != 0 {
                            if shown <= MAX_VISIBLE_ROW && row >= self.income_scroll() {
                                let mut name = EngineString::new();
                                item.get_name(&mut name);
                                set_child_caption(&*content, text_id, name.as_str());
                                set_child_text_font(&*content, text_id, FONT_ITEM_ROW);
                                let money =
                                    crate::budget_ui_win_proc::make_money_string(item.get_income().wrapping_mul(mult));
                                set_child_caption(&*content, text_id + 1, money.as_str());
                                set_child_text_font(&*content, text_id + 1, FONT_ITEM_ROW);
                                // Formats the value like a 32-bit `%d`: only the low 32 bits are kept.
                                let third = format!("{}", item.get_secondary_info_field().trunc::<i32>());
                                set_child_caption(&*content, text_id + 2, &third);
                                let on = item.get_display_flags() & 2 != 0;
                                set_child_visible(&*content, text_id + 2, on);
                                text_id += 3;
                            }
                            shown += 1;
                        }
                        row += 1;
                    }
                }
                items.clear();
            }
            if shown_income & 1 == 0 {
                self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
            }
            let mut last = text_id;
            if shown <= MAX_VISIBLE_ROW && f200 >= 9 {
                for k in 0..3 {
                    set_child_caption(&*content, last + k, "");
                }
                last += 3;
            }
            let total = crate::budget_ui_win_proc::make_money_string(self.total().cast_signed());
            set_child_caption(&*content, last + 1, total.as_str());
            next_id = last + 2;
        }

        // Expense list (type 0): texts in the content, sliders and buttons in `win`.
        let f204 = self.expense_row_count();
        if f204 != 0 {
            next_id += 2;
            self.put_total(0);
            let mut slider_id = EXPENSE_FIRST_SLIDER_ID;
            let mut max_id = EXPENSE_FIRST_MAX_ID;
            let mut local_id = EXPENSE_FIRST_LOCAL_ID;
            let mut shown: u32 = 0;
            let mut row: u32 = 0;
            for dept in &depts {
                dept.get_all_line_items(&mut items);
                let mut dept_done = false;
                for item in &items {
                    if item.get_type().0 == 0 {
                        if !dept_done {
                            if skip_empty && dept.get_ideal_monthly_funding() == 0 {
                                dept_done = false;
                            } else {
                                if shown <= MAX_VISIBLE_ROW && row >= self.expense_scroll() {
                                    let base = next_id;
                                    let mut name = EngineString::new();
                                    dept.get_department_name(&mut name);
                                    set_child_caption(&*content, next_id, name.as_str());
                                    set_child_text_font(&*content, next_id, FONT_DEPARTMENT_ROW);
                                    let money = crate::budget_ui_win_proc::make_money_string(
                                        dept.get_total_expenses().wrapping_mul(mult),
                                    );
                                    let v = dept.get_total_expenses().wrapping_mul(mult);
                                    self.put_total((self.total().cast_signed()).wrapping_add(v).cast_unsigned());
                                    set_child_caption(&*content, base + 1, money.as_str());
                                    set_child_text_font(&*content, base + 1, FONT_DEPARTMENT_ROW);
                                    set_child_visible(&*content, base + 2, false);
                                    self.sliders
                                        .borrow_mut()
                                        .push(SliderInfo { id: slider_id, dept: Some(dept.clone()) });
                                    let sw = win.get_child_window_from_id_recursive(slider_id).expect("slider");
                                    if let Some(s) = av_win::controls::slider::as_slider(&*sw) {
                                        s.set_minimum_value(0);
                                        let max = dept.get_max_allowed_funding_percentage().0 * 100.0f32;
                                        s.set_maximum_value(crate::budget_ui_win_proc::cvttss2si32(max));
                                        let cur = dept.get_funding_percentage().0 * 100.0f32;
                                        s.set_value(crate::budget_ui_win_proc::cvttss2si32(cur));
                                    }
                                    if dept.get_is_fixed_funding() {
                                        set_child_visible(&**win, max_id, false);
                                        set_child_visible(&**win, slider_id, false);
                                    } else {
                                        let mw = win.get_child_window_from_id_recursive(max_id).expect("max");
                                        mw.set_flag(av_win::flags::VISIBLE, true);
                                        let top = mw.get_area().top;
                                        let pct = dept.get_max_allowed_funding_percentage().0 * 100.0f32;
                                        let x = 11000.0f32 / pct + 260.0f32 + -12.0f32;
                                        mw.win_move_to(crate::budget_ui_win_proc::cvttss2si32(x), top);
                                        set_child_visible(&**win, slider_id, true);
                                    }
                                    let on = match local_funding_purpose(dept.get_department_id()) {
                                        Some(p) => dept.has_locally_funded_items_by_purpose(p),
                                        None => false,
                                    };
                                    set_child_visible(&**win, local_id, on);
                                    self.set_window_department(&**win, local_id, Some(dept));
                                    next_id = base + 3;
                                    max_id += 1;
                                    slider_id += 1;
                                    local_id += 1;
                                    shown += 1;
                                } else {
                                    let v = dept.get_total_expenses().wrapping_mul(mult);
                                    self.put_total((self.total().cast_signed()).wrapping_add(v).cast_unsigned());
                                }
                                row += 1;
                                dept_done = true;
                            }
                        }
                        let flags = if (item.get_id().cast_unsigned()) >= 101 {
                            if item.get_full_expenses() == 0 {
                                continue;
                            }
                            item.get_display_flags()
                        } else {
                            item.get_display_flags()
                        };
                        if flags & 1 != 0 {
                            if shown <= MAX_VISIBLE_ROW && row >= self.expense_scroll() {
                                let base = next_id;
                                let mut name = EngineString::new();
                                item.get_name(&mut name);
                                set_child_caption(&*content, base, name.as_str());
                                set_child_text_font(&*content, base, FONT_ITEM_ROW);
                                let money = crate::budget_ui_win_proc::make_money_string(
                                    item.get_current_expenses().wrapping_mul(mult),
                                );
                                set_child_caption(&*content, base + 1, money.as_str());
                                set_child_text_font(&*content, base + 1, FONT_ITEM_ROW);
                                let third = format!("{}", item.get_secondary_info_field().trunc::<i32>());
                                set_child_caption(&*content, base + 2, &third);
                                let on = item.get_display_flags() & 2 != 0;
                                set_child_visible(&*content, base + 2, on);
                                self.sliders.borrow_mut().push(SliderInfo { id: slider_id, dept: Some(dept.clone()) });
                                set_child_visible(&**win, max_id, false);
                                set_child_visible(&**win, slider_id, false);
                                set_child_visible(&**win, local_id, false);
                                self.set_window_department(&**win, local_id, Some(dept));
                                next_id = base + 3;
                                max_id += 1;
                                slider_id += 1;
                                local_id += 1;
                                shown += 1;
                            }
                            row += 1;
                        }
                    }
                }
                items.clear();
            }
            if f204 & 1 == 0 {
                self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
            }
            if shown <= MAX_VISIBLE_ROW && f204 >= 9 {
                for k in 0..3 {
                    set_child_caption(&*content, next_id + k, "");
                }
                set_child_visible(&**win, max_id, false);
                set_child_visible(&**win, slider_id, false);
                next_id += 3;
            }
            let total = crate::budget_ui_win_proc::make_money_string(self.total().cast_signed());
            set_child_caption(&*content, next_id + 1, total.as_str());
        }
        self.put_updating(0);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R7-O0-30b: COM, destructor, CreateSubBudgetWindow, end_dialog, add_Bitmap, GetBudgetSegment,
// RestoreDeals, on_shutdown (SetOccupantFundingLevel and updateOrdinanceBudget pending).
// ---------------------------------------------------------------------------------------------

/// ID of the sub budget window created by `create_sub_budget_window`.
pub const ID_SUB_BUDGET_WINDOW: u32 = 0x0423_278f;
/// PNG type and group of the budget images, used by `add_bitmap` and `get_budget_segment`.
pub const BITMAP_TYPE: u32 = 0x856d_dbac;
pub const BITMAP_GROUP: u32 = 0x46a0_06b0;
/// IID of `WinProcInterface`, used by `query_interface`.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// Budget type ID of the fire department, matched by `set_occupant_funding_level`.
pub const BUDGET_FIRE: u32 = 0xea56_7bc3;
pub const BUDGET_POWER: u32 = 0xca58_e540;
pub const BUDGET_POLICE: u32 = 0x0a56_7baa;
pub const BUDGET_SCHOOL: u32 = 0xea56_54b6;
pub const BUDGET_HOSPITAL: u32 = 0xca56_5486;

impl SubBudgetWindow {
    /// Supports the `WinProcInterface` interface (IID above) and Object (ID 1), both returning the object itself and adding a reference.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid == IID_IGZWINPROC || iid == 1 {
            self.add_ref();
            return true;
        }
        false
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count().wrapping_add(1);
        self.put_ref_count(n);
        n.cast_unsigned()
    }

    /// Decrements the reference count. Freeing the object is left to `Rc`: it goes away when the last Rust reference drops.
    pub fn release(&self) -> u32 {
        let n = self.ref_count().wrapping_sub(1);
        self.put_ref_count(n);
        n.cast_unsigned()
    }

    /// Creates the window through the COM factory; without it, `out` is null and the function returns false.
    /// Otherwise `out` and the window's link point to the window. Window-gen flags are set: 1 on, 2 off, `0x1_0000` off, 0x20 off, 0x40 off, 0x1000 on, 0x2000 off, 0x4000 off. This object is installed as the window proc.
    /// Window flags are set: 0x100 on, `0x1_0000` off, 4 on, 0x800 off. The window ID is set to `ID_SUB_BUDGET_WINDOW`, the arguments a, c and b are stored in the object's fields, and the function returns true.
    /// `this_proc` is the same object used as the window proc; its message handling is implemented elsewhere.
    pub fn create_sub_budget_window(
        &self,
        out: &mut Option<WinRef>,
        a: u32,
        b: u32,
        c: u32,
        this_proc: Option<Rc<dyn av_win::win::WinProcInterface>>,
    ) -> bool {
        use av_win::controls::r#gen::{WinGenInterface, as_gen};
        *out = None;
        let Some(w) = av_win::com::create_window(av_win::ids::CLSID_GZWIN_GEN) else { return false };
        let g = as_gen(&*w).expect("cIGZWinGen");
        *out = Some(w.clone());
        *self.window.borrow_mut() = Some(w.clone());
        g.set_win_gen_flag(1, true);
        g.set_win_gen_flag(2, false);
        g.set_win_gen_flag(0x1_0000, false);
        g.set_win_gen_flag(0x20, false);
        g.set_win_gen_flag(0x40, false);
        g.set_win_gen_flag(0x1000, true);
        g.set_win_gen_flag(0x2000, false);
        g.set_win_gen_flag(0x4000, false);
        g.set_win_proc(this_proc);
        w.set_flag(av_win::flags::MOVEABLE, true);
        w.set_flag(av_win::flags::PRIVATE_BUFFER, false);
        w.set_flag(av_win::flags::ALPHA_BLEND, true);
        w.set_flag(av_win::flags::SORTABLE, false);
        w.set_id(ID_SUB_BUDGET_WINDOW);
        self.put_group_id(a.cast_signed());
        self.put_department_id(c.cast_signed());
        self.put_yearly_mode(b.cast_signed());
        true
    }

    /// Null window -> false. If the window is modal, posts message 15 carrying the window and code; otherwise posts message 1 to the parent, carrying the window. Returns true.
    pub fn end_dialog(&self, win: Option<&dyn WinInterface>, code: u32) -> bool {
        let Some(win) = win else { return false };
        let wm = win.get_window_manager().expect("GetWindowManager");
        if win.get_flag(av_win::flags::MODAL) {
            wm.win_msg_post(15, win.win().handle(), u64::from(code));
        } else {
            let parent = win.get_parent_win();
            wm.post_message_to_target5(parent.as_ref(), 1, win.win().handle(), 0, 0);
        }
        true
    }

    /// The common body of the bitmap-adding function and the budget segment function: a new bitmap
    /// window at (x, y, x+L, y+A) (the buffer's area), sets the bitmap, sets the window bitmap flag to
    /// `bmp_flag` with true, sets the flags and adds it as a child of `parent`. Returns the height
    /// (the height of the area). A null buffer falls into the original (it reads the area of null).
    fn add_bmp(
        parent: &dyn WinInterface,
        sl: &::av_lib::sl_buffer::SLBuffer,
        x: i32,
        y: i32,
        bmp_flag: u32,
        full: Option<u32>,
    ) -> i32 {
        let buf = sl.buffer.as_ref().expect("cSLBuffer without a buffer (the original reads +0x68 of null)");
        let area = buf.get_buffer_area();
        let (w, h) = (area.right, area.bottom);
        let bmp = av_win::controls::bmp::WinBMP::new();
        let win: WinRef = bmp.clone();
        win.set_area(x, y, w.wrapping_add(x), h.wrapping_add(y));
        let b = av_win::controls::bmp::as_bmp(&*win).expect("cIGZWinBMP");
        b.set_bmp(Some(graphic_buffer(buf)));
        b.set_win_bmp_flag(bmp_flag, true);
        match full {
            Some(id) => {
                win.set_flag(av_win::flags::PRIVATE_BUFFER_TRANSPARENT, true);
                win.set_flag(av_win::flags::PRIVATE_BUFFER, true);
                win.set_flag(av_win::flags::SORTABLE, false);
                win.set_flag(av_win::flags::ALPHA_BLEND, true);
                win.set_id(id);
            }
            None => {
                win.set_flag(av_win::flags::SORTABLE, false);
            }
        }
        parent.child_add(&win);
        h
    }

    /// Creates a bitmap window at (x, y), sized to the image and loaded from the PNG type/group with key `image`. Sets bitmap flag 4 on, window flags 0x20000 on, `0x1_0000` on, 0x800 off and 4 on, sets the ID, and adds it as a child of `parent`.
    pub fn add_bitmap(&self, image: u32, x: u32, y: u32, parent: &dyn WinInterface, id: u32) {
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(BITMAP_TYPE, BITMAP_GROUP, image, 1, false);
        Self::add_bmp(parent, &sl, x.cast_signed(), y.cast_signed(), 4, Some(id));
    }

    /// Loads the image with key (type, group, id) into a bitmap at (x, y), sized to the image. Sets bitmap flag 6 on and window flag 0x800 off, sets no ID, and adds it to `win`. Returns the image's height.
    pub fn get_budget_segment(&self, id: u32, x: u32, y: u32, win: &dyn WinInterface) -> u32 {
        let key = PersistResourceKey { type_id: BITMAP_TYPE, group_id: BITMAP_GROUP, instance_id: id };
        let sl = ::av_lib::sl_buffer::SLBuffer::from_key(&key, 1, false);
        Self::add_bmp(win, &sl, x.cast_signed(), y.cast_signed(), 6, None).cast_unsigned()
    }

    /// Applies a funding level (a percentage, level * 0.01) to the item, which must be an occupant; otherwise returns false. A null item is not checked here.
    /// Fire (0xea567bc3), power (0xca58e540) and police (0x0a567baa): with `second`, returns false; otherwise sets the station or power plant funding percentage and returns true.
    /// School (0xea5654b6) and hospital (0xca565486): gets their query data (false if missing), sets the level in the second percentage (with `second`) or the first, the other at 0, and calls `set_occupant_funding_percentages`; returns true.
    /// Any other type returns false.
    pub fn set_occupant_funding_level(
        &self,
        item: Option<&Rc<dyn PropertyHolderInterface>>,
        second: bool,
        level: f32,
    ) -> bool {
        let item = item.expect("SetOccupantFundingLevel: item null (InterfaceLookup on null)");
        let Some(occ) = item.as_occupant() else { return false };
        let pct = Percentage(level * 0.01f32);
        match self.budget_purpose() {
            BUDGET_FIRE | BUDGET_POWER | BUDGET_POLICE if second => false,
            BUDGET_FIRE => {
                ctx().fire_protection_sim().set_station_funding(Some(&occ), &pct);
                true
            }
            BUDGET_POWER => {
                ctx().power_sim().set_power_plant_funding_percentage(Some(&occ), &pct);
                true
            }
            BUDGET_POLICE => {
                ctx().police_sim().set_station_funding(Some(&occ), &pct);
                true
            }
            t @ (BUDGET_SCHOOL | BUDGET_HOSPITAL) => {
                let res = ctx().residential_sim();
                let mut q = ResidentialSimulatorQueryData {
                    name: EngineString::new(),
                    f20: 0,
                    property_a_28: 0,
                    property_b_2c: 0,
                    tract_quotient_30: 0,
                    tract_ceil_quotient_34: 0,
                    property_c_38: 0,
                    float_property_3c: 0.0,
                    budget_factor_40: 0.0,
                    budget_value_44: 0,
                    budget_factor_48: 0.0,
                    budget_value_4c: 0,
                };
                let school = t == BUDGET_SCHOOL;
                let ok = if school {
                    res.get_school_query_data(Some(&occ), &mut q)
                } else {
                    res.get_hospital_query_data(Some(&occ), &mut q)
                };
                if !ok {
                    return false;
                }
                let (mut p1, mut p2) = (Percentage(0.0), Percentage(0.0));
                if second {
                    p2 = pct;
                } else {
                    p1 = pct;
                }
                res.set_occupant_funding_percentages(Some(&occ), &p1, &p2, school);
                true
            }
            _ => false,
        }
    }

    /// For each deal in the list (missing entries are skipped): if flagged 2 and the last amount is 0, cancels it and resets the last amount and last inc amount to 0; otherwise restores the amount and inc amount from the last values.
    /// If flagged 4 and the last amount is nonzero, activates the deal and restores its amount and inc amount.
    pub fn restore_deals(&self) {
        let n = self.nd_lists.borrow().len();
        let mut i = 0;
        while i < n {
            let deal = self.nd_lists.borrow()[i].deal.clone().expect("NDList without deal");
            if deal.get_flags() & 2 != 0 {
                if deal.get_last_amount() == 0 {
                    deal.cancel();
                    deal.set_last_amount(0);
                    deal.set_last_inc_amount(0);
                } else {
                    deal.set_amount(deal.get_last_amount());
                    deal.set_inc_amount(deal.get_last_inc_amount());
                }
            }
            if deal.get_flags() & 4 != 0 && deal.get_last_amount() != 0 {
                deal.activate();
                deal.set_amount(deal.get_last_amount());
                deal.set_inc_amount(deal.get_last_inc_amount());
            }
            i += 1;
        }
    }

    /// Acts only when the enable flag is set, and clears it: empties the lists (releasing items from end to start), frees the two buffers (only the first is reset to null), and releases the two window references.
    /// Keeps the object alive while the windows are released. Returns true. The window parameter is not read.
    pub fn on_shutdown(&self, _win: Option<&dyn WinInterface>) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.put_initialized(0);
        fn clear_back<T>(v: &RefCell<Vec<T>>) {
            loop {
                let x = v.borrow_mut().pop();
                if x.is_none() {
                    break;
                }
            }
        }
        clear_back(&self.sliders);
        clear_back(&self.budget_restore);
        clear_back(&self.individual_restore);
        clear_back(&self.combos);
        self.nd_city_lists.borrow_mut().clear();
        clear_back(&self.nd_lists);
        self.vector_d8.borrow_mut().clear();
        // Clears both lists. Unlike the original game, which only zeroes `ordinance_ids` and leaves
        // the second list freed, here both end up empty, so no dangling pointer is left.
        *self.ordinance_ids.borrow_mut() = Vec::new();
        *self.ordinance_on.borrow_mut() = Vec::new();
        self.add_ref();
        let a = self.window.borrow_mut().take();
        drop(a);
        let b = self.content_win_ref.borrow_mut().take();
        drop(b);
        self.release();
        true
    }
}

/// The lists, strings, vectors and pointers are released by the Rust fields' drop; the window references are released via `WinRef`.
impl Drop for SubBudgetWindow {
    fn drop(&mut self) {
        self.neighbor_deals.get_mut().clear();
    }
}

// ---------------------------------------------------------------------------------------------
// R9-O0-32a: initOrdinanceBudget.

/// Title of the ordinances window.
const ORD_TITLE: (u32, u32) = (0x6a3f_f01c, 0x8a57_9f31);
/// Text shown in the ordinances' empty window.
const ORD_EMPTY_TEXT: (u32, u32) = (0x6a3f_f01c, 0x0a5c_b1a1);
/// Title font.
const ORD_TITLE_FONT: u32 = 0x4a80_9916;
/// Font of the headers and totals.
const ORD_HEADER_FONT: u32 = 0xea85_d304;
/// Row font.
const ORD_ROW_FONT: u32 = 0xea85_d305;
/// Font of the expense list's headers.
const ORD_EXPENSE_HEADER_FONT: u32 = 0xaa0f_4a9e;
/// Image of the ordinance's switch-on button.
const ORD_TOGGLE_IMAGE: u32 = 0x1441_61ea;
/// Image of the ordinance's information button.
const ORD_INFO_IMAGE: u32 = 0x1401_55b7;
/// Tooltip of the information button, given as a string-table key pair.
const ORD_INFO_TIP: (u32, u32) = (0x6a23_1eaa, 0xaa87_13ea);
/// Sound ID set on the information button.
const ORD_INFO_SOUND: u32 = 0x2a5c_322b;
/// Image shared by buttons 205 and 109.
const ORD_WIDE_BUTTON_IMAGE: u32 = 0x1441_61eb;
/// Caption of button 205, given as a string-table key pair.
const ORD_BUTTON_205_CAPTION: (u32, u32) = (0x0a55_4ae8, 0x2a6c_d8fd);
/// Caption of button 109, given as a string-table key pair.
const ORD_BUTTON_109_CAPTION: (u32, u32) = (0x6a23_1eaa, 0x6a56_b0bb);
/// Scroll arrow images.
const ORD_SCROLL_UP_IMAGE: u32 = 0x1401_55cb;
const ORD_SCROLL_DOWN_IMAGE: u32 = 0x1401_55cc;

/// The callees and window calls of init*Budget, injectable for the test against the original.
/// [`WinBudgetEnv`] is the game's path; the names follow the original.
#[allow(clippy::too_many_arguments)]
pub trait InitBudgetEnv {
    /// cSLString(group, instance, true)
    fn sl_string(&self, group: u32, instance: u32) -> EngineString;
    /// Formats a monetary value as a money string.
    fn make_money_string(&self, value: i64) -> EngineString;
    /// Adds a text control to the content area, which is always the parent.
    fn add_text(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: i32,
        y: i32,
        text: &str,
        align: u32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    );
    /// Adds an image button (first variant).
    fn add_image_button1(&self, w: &SubBudgetWindow, id: u32, x: i32, y: i32, image: u32, c: i8, checked: bool);
    /// Adds an image button (second variant), with a caption shown when `caption_on` is set.
    fn add_image_button2(&self, w: &SubBudgetWindow, id: u32, x: i32, y: i32, image: u32, c: i8, caption_on: bool);
    /// Sets up the window with the standard layout and the two extra parameters.
    fn setup_window(&self, w: &SubBudgetWindow, income_rows: u32, expense_rows: u32) -> bool;
    /// Switches the window to its empty-state view with a title and text; returns success.
    fn set_empty_window(&self, w: &SubBudgetWindow, title: &EngineString, text: &EngineString) -> bool;
    /// Finds the child with `id` through `get_child_window_from_id_recursive` and sets its
    /// notification target to the window.
    fn child_set_notification_target(&self, id: u32);
    /// Sets the size of the child to `w` by `h`.
    fn child_set_size(&self, id: u32, w: i32, h: i32);
    /// Sets the caption of the child to `text`.
    fn child_set_caption(&self, id: u32, text: &str);
    /// Sets `flag` on the child to `on`.
    fn child_set_flag(&self, id: u32, flag_bit: u32, on: bool);
    /// Looks up the child as a button; if the lookup fails, nothing else is done. If it succeeds,
    /// sets the tip text from `tip`, sets the sound ID to `sound` for state 0, and releases the button.
    fn child_button_tip_and_sound(&self, id: u32, tip: (u32, u32), sound: u32);
}

/// The game's [`InitBudgetEnv`]: the init*Budget `win` window and the real methods.
pub struct WinBudgetEnv<'a> {
    pub win: &'a WinRef,
}

impl WinBudgetEnv<'_> {
    fn child(&self, id: u32) -> WinRef {
        // The original does not test the return of GetChildWindowFromIDRecursive.
        self.win
            .get_child_window_from_id_recursive(id)
            .expect("GetChildWindowFromIDRecursive null (the original does not test)")
    }
}

impl InitBudgetEnv for WinBudgetEnv<'_> {
    fn sl_string(&self, group: u32, instance: u32) -> EngineString {
        let sl = ::av_lib::sl_string::SLString::from_ids(group, instance, true);
        EngineString::from_str(sl.string.as_str())
    }
    fn make_money_string(&self, value: i64) -> EngineString {
        crate::budget_ui_win_proc::make_money_string(value)
    }
    fn add_text(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: i32,
        y: i32,
        text: &str,
        align: u32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    ) {
        w.add_text(&*w.content_win(), id, x, y, text, align, font, r, g, b);
    }
    fn add_image_button1(&self, w: &SubBudgetWindow, id: u32, x: i32, y: i32, image: u32, c: i8, checked: bool) {
        w.add_image_button1(&**self.win, id, x, y, image, c, checked);
    }
    fn add_image_button2(&self, w: &SubBudgetWindow, id: u32, x: i32, y: i32, image: u32, c: i8, caption_on: bool) {
        w.add_image_button2(&**self.win, id, x, y, image, c, caption_on);
    }
    fn setup_window(&self, w: &SubBudgetWindow, income_rows: u32, expense_rows: u32) -> bool {
        w.setup_window(&**self.win, income_rows, expense_rows)
    }
    fn set_empty_window(&self, w: &SubBudgetWindow, title: &EngineString, text: &EngineString) -> bool {
        w.set_empty_window(self.win, title, text)
    }
    fn child_set_notification_target(&self, id: u32) {
        self.child(id).set_notification_target(Some(self.win));
    }
    fn child_set_size(&self, id: u32, w: i32, h: i32) {
        self.child(id).set_size(w, h);
    }
    fn child_set_caption(&self, id: u32, text: &str) {
        self.child(id).set_caption(text);
    }
    fn child_set_flag(&self, id: u32, flag_bit: u32, on: bool) {
        self.child(id).set_flag(flag_bit, on);
    }
    fn child_button_tip_and_sound(&self, id: u32, tip: (u32, u32), sound: u32) {
        let child = self.child(id);
        if let Some(btn) = as_btn(&*child) {
            let tip = self.sl_string(tip.0, tip.1);
            btn.set_tip_text(tip.as_str());
            btn.set_sound_id(0, sound);
        }
    }
}

/// The counters that the two lists of initOrdinanceBudget share: the ID of the next text and the
/// IDs of buttons 1 (switch-on, from 300) and 2 (information, from 500).
struct OrdinanceRowIds {
    text: u32,
    toggle: u32,
    info: u32,
}

impl SubBudgetWindow {
    /// Fills the window for the ordinance budget, using the ordinance simulator.
    pub fn init_ordinance_budget(&self, win: &WinRef) {
        let sim = ctx().ordinance_sim();
        self.init_ordinance_budget_with(&*sim, &WinBudgetEnv { win });
    }

    /// Builds the ordinance budget window. Counts the available ordinances, keeping their IDs and whether each is switched on, and counts the income and expense ones.
    /// With none, shows the empty-state view. Otherwise sizes the window for min(income, 9) and min(expense, 9) rows, clears the row index list, and builds the title, the two lists (up to 9 rows each: switch-on button, information button, name and monthly value times the multiplier, with the ordinance's index kept), the totals, buttons 205 and 109, and the scroll arrows 1105..1108 (hidden; the bottom ones only appear with more than 8 rows).
    pub fn init_ordinance_budget_with(&self, sim: &dyn OrdinanceSimulatorInterface, env: &dyn InitBudgetEnv) {
        let n = sim.get_ordinance_available_count().cast_unsigned();
        self.put_ordinance_count(n);
        let mut ids = vec![0u32; n as usize];
        *self.ordinance_on.borrow_mut() = vec![[0u8; 2]; n as usize];
        let mut count = n;
        sim.get_ordinance_available_array(&mut ids, &mut count);
        self.put_ordinance_count(count);
        *self.ordinance_ids.borrow_mut() = ids.clone();
        let ord =
            |i: usize| sim.get_ordinance_by_id(ids[i]).expect("GetOrdinanceByID null (the original does not test)");

        let mut i = 0usize;
        while (i.trunc::<u32>()) < self.ordinance_count() {
            ord(i).get_current_monthly_income();
            if ord(i).is_income_ordinance() {
                self.put_income_row_count(self.income_row_count().wrapping_add(1));
            } else {
                self.put_expense_row_count(self.expense_row_count().wrapping_add(1));
            }
            let a = u8::from(sim.is_ordinance_on(ids[i]));
            self.ordinance_on.borrow_mut()[i][0] = a;
            let b = u8::from(sim.is_ordinance_on(ids[i]));
            self.ordinance_on.borrow_mut()[i][1] = b;
            i += 1;
        }

        let (n_income, n_expense) = (self.income_row_count(), self.expense_row_count());
        if n_income | n_expense == 0 {
            let title = env.sl_string(ORD_TITLE.0, ORD_TITLE.1);
            let text = env.sl_string(ORD_EMPTY_TEXT.0, ORD_EMPTY_TEXT.1);
            env.set_empty_window(self, &title, &text);
            return;
        }
        let shown_income = n_income.min(9);
        let shown_expense = n_expense.min(9);
        env.setup_window(self, shown_income, shown_expense);
        self.vector_d8.borrow_mut().clear();
        let title = env.sl_string(ORD_TITLE.0, ORD_TITLE.1);
        env.add_text(self, 0xabc_de00, 20, 8, title.as_str(), 0, ORD_TITLE_FONT, 68, 85, 102);
        let income_top = self.income_list_top().cast_signed();
        let expense_top = self.expense_list_top().cast_signed();
        let value_x = self.total_width().wrapping_sub(38).cast_signed();
        let row_h = self.row_height().cast_signed();

        let mut ids_next = OrdinanceRowIds { text: 0xabc_de01, toggle: 300, info: 500 };
        if self.income_row_count() != 0 {
            self.put_total(0);
            let y = (self.income_list_top().cast_signed()).wrapping_sub(2).wrapping_sub(row_h);
            env.add_text(self, 0xabc_de01, 18, y, self.str_130.borrow().as_str(), 0, ORD_HEADER_FONT, 68, 85, 102);
            let y = (self.income_list_top().cast_signed()).wrapping_sub(2).wrapping_sub(row_h);
            env.add_text(self, 0xabc_de02, value_x, y, self.str_158.borrow().as_str(), 6, ORD_HEADER_FONT, 68, 85, 102);
            ids_next.text = 0xabc_de03;
            self.ordinance_rows(sim, &ids, env, true, &mut ids_next);
            if shown_income & 1 == 0 {
                self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
            }
            let y = self.income_list_top().cast_signed();
            env.add_text(self, ids_next.text, 150, y, self.str_1d0.borrow().as_str(), 0, ORD_HEADER_FONT, 68, 85, 102);
            let total = env.make_money_string(self.total().cast_signed());
            env.add_text(self, ids_next.text + 1, value_x, y, total.as_str(), 6, ORD_HEADER_FONT, 0, 102, 0);
            ids_next.text += 2;
        }
        if self.expense_row_count() != 0 {
            self.put_total(0);
            let y = (self.expense_list_top().cast_signed()).wrapping_sub(2).wrapping_sub(row_h);
            env.add_text(
                self,
                ids_next.text,
                18,
                y,
                self.str_180.borrow().as_str(),
                0,
                ORD_EXPENSE_HEADER_FONT,
                68,
                85,
                102,
            );
            env.add_text(
                self,
                ids_next.text + 1,
                value_x,
                y,
                self.str_1a8.borrow().as_str(),
                6,
                ORD_EXPENSE_HEADER_FONT,
                68,
                85,
                102,
            );
            ids_next.text += 2;
            self.ordinance_rows(sim, &ids, env, false, &mut ids_next);
            if shown_expense & 1 == 0 {
                self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
            }
            let y = self.expense_list_top().cast_signed();
            env.add_text(self, ids_next.text, 150, y, self.str_1d0.borrow().as_str(), 0, ORD_HEADER_FONT, 68, 85, 102);
            let total = env.make_money_string(self.total().cast_signed());
            env.add_text(self, ids_next.text + 1, value_x, y, total.as_str(), 6, ORD_HEADER_FONT, 119, 0, 0);
        }

        let bottom = self.total_height().wrapping_sub(40).cast_signed();
        env.add_image_button2(self, 205, 14, bottom, ORD_WIDE_BUTTON_IMAGE, 0, true);
        env.child_set_size(205, 180, 30);
        env.child_set_size(205 + 256, 180, 30);
        let cap = env.sl_string(ORD_BUTTON_205_CAPTION.0, ORD_BUTTON_205_CAPTION.1);
        env.child_set_caption(205, cap.as_str());
        env.child_set_notification_target(205);
        env.add_image_button2(
            self,
            109,
            self.total_width().wrapping_sub(195).cast_signed(),
            bottom,
            ORD_WIDE_BUTTON_IMAGE,
            0,
            true,
        );
        env.child_set_size(109, 180, 30);
        env.child_set_size(109 + 256, 180, 30);
        let cap = env.sl_string(ORD_BUTTON_109_CAPTION.0, ORD_BUTTON_109_CAPTION.1);
        env.child_set_caption(109, cap.as_str());
        env.child_set_notification_target(109);
        let arrow_x = self.total_width().wrapping_sub(33).cast_signed();
        for (id, top, image) in [
            (1105, income_top.wrapping_add(4), ORD_SCROLL_UP_IMAGE),
            (1106, income_top.wrapping_add(4).wrapping_add(row_h.wrapping_mul(8)), ORD_SCROLL_DOWN_IMAGE),
            (1107, expense_top.wrapping_add(4), ORD_SCROLL_UP_IMAGE),
            (1108, expense_top.wrapping_add(4).wrapping_add(row_h.wrapping_mul(8)), ORD_SCROLL_DOWN_IMAGE),
        ] {
            env.add_image_button2(self, id, arrow_x, top, image, 0, false);
            env.child_set_notification_target(id);
        }
        env.child_set_flag(1105, av_win::flags::VISIBLE, false);
        if self.income_row_count() <= 8 {
            env.child_set_flag(1106, av_win::flags::VISIBLE, false);
        }
        env.child_set_flag(1107, av_win::flags::VISIBLE, false);
        if self.expense_row_count() <= 8 {
            env.child_set_flag(1108, av_win::flags::VISIBLE, false);
        }
    }

    /// Row loop for one side of the ordinance budget (income or expense). The first 9 ordinances on this side get a row, advancing the row offset.
    /// Switched-on ones add their current monthly income times the multiplier to the total, negated on the expense side, whether or not they get a row.
    fn ordinance_rows(
        &self,
        sim: &dyn OrdinanceSimulatorInterface,
        ids: &[u32],
        env: &dyn InitBudgetEnv,
        income: bool,
        next: &mut OrdinanceRowIds,
    ) {
        let ord =
            |i: usize| sim.get_ordinance_by_id(ids[i]).expect("GetOrdinanceByID null (the original does not test)");
        let y_get = || if income { self.income_list_top() } else { self.expense_list_top() };
        let y_put = |v: u32| if income { self.put_income_list_top(v) } else { self.put_expense_list_top(v) };
        let value_x = self.total_width().wrapping_sub(38).cast_signed();
        let mut shown: u32 = 0;
        let mut i = 0usize;
        while (i.trunc::<u32>()) < self.ordinance_count() {
            let value = ord(i).get_current_monthly_income();
            if ord(i).is_income_ordinance() == income {
                let on = self.ordinance_on.borrow()[i][1] != 0;
                let mult = self.value_multiplier().cast_signed();
                if shown <= 8 {
                    let y = y_get().cast_signed();
                    env.add_image_button1(self, next.toggle, 18, y, ORD_TOGGLE_IMAGE, 0, on);
                    self.vector_d8.borrow_mut().push(i.trunc::<u32>());
                    env.add_image_button2(self, next.info, 34, y, ORD_INFO_IMAGE, 0, false);
                    env.child_set_notification_target(next.info);
                    env.child_button_tip_and_sound(next.info, ORD_INFO_TIP, ORD_INFO_SOUND);
                    let name = ord(i).get_name();
                    env.add_text(self, next.text, 68, y, name.as_str(), 0, ORD_ROW_FONT, 68, 85, 102);
                    let money = if on {
                        let v = if income { value } else { value.wrapping_neg() };
                        let s = env.make_money_string(mult.wrapping_mul(v));
                        self.put_total((self.total().cast_signed()).wrapping_add(v.wrapping_mul(mult)).cast_unsigned());
                        s
                    } else {
                        EngineString::new()
                    };
                    let (r, g, b) = if income { (0, 102, 0) } else { (119, 0, 0) };
                    env.add_text(self, next.text + 1, value_x, y, money.as_str(), 6, ORD_ROW_FONT, r, g, b);
                    next.toggle += 1;
                    next.info += 1;
                    next.text += 2;
                    y_put(y_get().wrapping_add(self.row_height()));
                } else if on {
                    let d = mult.wrapping_mul(value);
                    let f = self.total().cast_signed();
                    self.put_total((if income { f.wrapping_add(d) } else { f.wrapping_sub(d) }).cast_unsigned());
                }
                shown += u32::from(shown < 9);
            }
            i += 1;
        }
    }
}

// Title of the neighbors window, given as a string-table key pair.

/// Title of the neighbors window: cSLString(0x6a3ff01c, 0x2a579ad2) (initNeighborBudget).
const ND_TITLE: (u32, u32) = (0x6a3f_f01c, 0x2a57_9ad2);
/// Text of the empty window: cSLString(0x6a3ff01c, 0xca5cb52d) (initNeighborBudget, `SetEmptyWindow`).
const ND_EMPTY_TEXT: (u32, u32) = (0x6a3f_f01c, 0xca5c_b52d);
/// Text of the x=218 column of each row (hidden): cSLString(0x6a3ff01c, 0xca579b63).
const ND_ROW_DASH: (u32, u32) = (0x6a3f_f01c, 0xca57_9b63);
/// Font of the title (0x4a809916), of the headers/totals (0xea85d304), of the rows (0xea85d305) and
/// of each type's header (0xea85d306).
const ND_TITLE_FONT: u32 = 0x4a80_9916;
const ND_HEADER_FONT: u32 = 0xea85_d304;
const ND_ROW_FONT: u32 = 0xea85_d305;
const ND_GROUP_FONT: u32 = 0xea85_d306;
/// IDs iniciais: textos 0xabcde00.., bitmaps 0xabce200.., combos 0xabce100...
const ND_TEXT_ID: u32 = 0x0abc_de00;
const ND_BITMAP_ID: u32 = 0x0abc_e200;
const ND_COMBO_ID: u32 = 0x0abc_e100;
/// Image of the revenue rows (0x140155b9) and of the expense rows (0x140155b8) (`add_Bitmap`).
const ND_INCOME_BITMAP: u32 = 0x1401_55b9;
const ND_EXPENSE_BITMAP: u32 = 0x1401_55b8;
/// Buttons 103 and 207: image 0x144161eb, captions cSLString(0x0a554ae8, 0x2a6cd8fd) and
/// (0x6a231eaa, 0x6a56b0bb).
const ND_WIDE_BUTTON_IMAGE: u32 = 0x1441_61eb;
const ND_BUTTON_103_CAPTION: (u32, u32) = (0x0a55_4ae8, 0x2a6c_d8fd);
const ND_BUTTON_207_CAPTION: (u32, u32) = (0x6a23_1eaa, 0x6a56_b0bb);

/// The six deal types, in the order they are searched for.
const ND_FIND_ORDER: [u32; 6] = [0x4773_ffe1, 0x4773_ffe0, 0x4773_ffe3, 0x4773_ffe2, 0x4773_ffe5, 0x4773_ffe4];

/// A deal type in the list: its opposite (the one of `NDCityList` that gives mode 2), the `format` of
/// `set_comboBox` and the two texts of the type's header.
struct NdGroup {
    deal_type: u32,
    opposite: u32,
    format: u32,
    label: (u32, u32),
    column: (u32, u32),
}

/// Revenue side: 0x4773ffe1, e3, e5.
const ND_INCOME_GROUPS: [NdGroup; 3] = [
    NdGroup {
        deal_type: 0x4773_ffe1,
        opposite: 0x4773_ffe0,
        format: 0,
        label: (0x6a3f_f01c, 0x4a57_9570),
        column: (0x6a3f_f01c, 0xca57_9b63),
    },
    NdGroup {
        deal_type: 0x4773_ffe3,
        opposite: 0x4773_ffe2,
        format: 1,
        label: (0x0a55_4ae8, 0x0a6c_d8f9),
        column: (0x6a3f_f01c, 0xca57_9b63),
    },
    NdGroup {
        deal_type: 0x4773_ffe5,
        opposite: 0x4773_ffe4,
        format: 2,
        label: (0x6a3f_f01c, 0x4a57_9c5b),
        column: (0x6a3f_f01c, 0x6a57_9ca4),
    },
];
/// Expense side: 0x4773ffe0, e2, e4.
const ND_EXPENSE_GROUPS: [NdGroup; 3] = [
    NdGroup {
        deal_type: 0x4773_ffe0,
        opposite: 0x4773_ffe1,
        format: 0,
        label: (0x6a3f_f01c, 0x4a57_9570),
        column: (0x6a3f_f01c, 0xea57_9e1a),
    },
    NdGroup {
        deal_type: 0x4773_ffe2,
        opposite: 0x4773_ffe3,
        format: 1,
        label: (0x0a55_4ae8, 0x0a6c_d8f9),
        column: (0x6a3f_f01c, 0xea57_9e1a),
    },
    NdGroup {
        deal_type: 0x4773_ffe4,
        opposite: 0x4773_ffe5,
        format: 2,
        label: (0x6a3f_f01c, 0x4a57_9c5b),
        column: (0x6a3f_f01c, 0x8a57_9e78),
    },
];

/// What initNeighborBudget asks for beyond [`InitBudgetEnv`]. [`WinBudgetEnv`] is the game's path.
#[allow(clippy::too_many_arguments)]
pub trait NeighborBudgetEnv: InitBudgetEnv {
    /// The city's neighbors simulator, called again on each use.
    fn city_neighbors_sim(&self) -> Rc<dyn NeighborsSimulatorInterface>;
    /// `SL::spNeighborsSim` (the totals).
    fn neighbors_sim(&self) -> Rc<dyn NeighborsSimulatorInterface>;
    /// Sets up the window with the big layout and the two extra parameters.
    fn setup_window_big(&self, w: &SubBudgetWindow, income_rows: u32, expense_rows: u32) -> bool;
    /// Adds a bitmap image at the given position, with an ID.
    fn add_bitmap(&self, w: &SubBudgetWindow, image: u32, x: u32, y: u32, id: u32);
    /// Adds a combo box at the given position.
    fn add_combo_box(&self, w: &SubBudgetWindow, id: u32, x: u32, y: u32);
    /// Configures a combo box for a deal: its type, agreement, format, mode and info.
    fn set_combo_box(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        deal_type: u32,
        deal: &Rc<dyn NeighborDealInterface>,
        format: u32,
        mode: i32,
        info: &mut ComboInfo,
    );
    /// Finds the child with `id` in the content window (`content_win_ref`) through
    /// `get_child_window_from_id_recursive`, and sets `flag` on it to `on`.
    fn content_child_set_flag(&self, w: &SubBudgetWindow, id: u32, flag_bit: u32, on: bool);
}

impl NeighborBudgetEnv for WinBudgetEnv<'_> {
    fn city_neighbors_sim(&self) -> Rc<dyn NeighborsSimulatorInterface> {
        let city = ctx().city();
        city.get_neighbors_simulator().expect("GetNeighborsSimulator null (the original does not test)")
    }
    fn neighbors_sim(&self) -> Rc<dyn NeighborsSimulatorInterface> {
        ctx().neighbors_sim()
    }
    fn setup_window_big(&self, w: &SubBudgetWindow, income_rows: u32, expense_rows: u32) -> bool {
        w.setup_window_big(&**self.win, income_rows, expense_rows)
    }
    fn add_bitmap(&self, w: &SubBudgetWindow, image: u32, x: u32, y: u32, id: u32) {
        w.add_bitmap(image, x, y, &**self.win, id);
    }
    fn add_combo_box(&self, w: &SubBudgetWindow, id: u32, x: u32, y: u32) {
        w.add_combo_box(&**self.win, id, x, y, 0);
    }
    fn set_combo_box(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        deal_type: u32,
        deal: &Rc<dyn NeighborDealInterface>,
        format: u32,
        mode: i32,
        info: &mut ComboInfo,
    ) {
        w.set_combo_box(&**self.win, id, deal_type, &**deal, format, mode, info);
    }
    fn content_child_set_flag(&self, w: &SubBudgetWindow, id: u32, flag_bit: u32, on: bool) {
        let child = w.content_win().get_child_window_from_id_recursive(id);
        child.expect("GetChildWindowFromIDRecursive null (the original does not test)").set_flag(flag_bit, on);
    }
}

/// The initNeighborBudget counters: the next text ID, bitmap ID and combo ID.
struct NdRowIds {
    text: u32,
    bitmap: u32,
    combo: u32,
}

impl SubBudgetWindow {
    /// Fills the window for the neighbours budget, using the city and neighbours simulator.
    pub fn init_neighbor_budget(&self, win: &WinRef) {
        self.init_neighbor_budget_with(&WinBudgetEnv { win });
    }

    /// Builds the neighbours budget window. Zeroes the income and expense deal counts and sets the UI-disable flag, then clears the combo info, city list and deal list.
    /// Proposes deals and reads each proposal's type (result unused). Then, for each deal type in the order of `ND_FIND_ORDER`, it searches for deals: each is added to the deal list and counted on its side (2 for the first deal of a type, which includes the type header, and 1 for the rest).
    /// Active deals (flag bit 2) add their cost to the type's total, record the last amount and last income amount, and store the serial number of the city on the other side. With no deals, shows the empty-state view.
    /// Otherwise sizes the window for min(income, 9) and min(expense, 9) rows and builds the title, the two lists (up to 9 rows per side, counting type headers), the income and expense totals, buttons 103 and 207, and the scroll arrows 1105..1108.
    pub fn init_neighbor_budget_with(&self, env: &dyn NeighborBudgetEnv) {
        self.put_income_row_count(0);
        self.put_expense_row_count(0);
        env.city_neighbors_sim().set_ui_disable_flag(true);
        // Clearing the combo list drops its shared handles.
        self.combos.borrow_mut().clear();
        self.nd_city_lists.borrow_mut().clear();
        self.nd_lists.borrow_mut().clear();
        self.neighbor_deals.borrow_mut().clear();
        let mut list = Vec::new();
        env.city_neighbors_sim().propose_deals(&mut list, true);
        for deal in &list {
            deal.get_type();
        }
        list.clear();

        let mut totals = [0i64; 6];
        for (k, &deal_type) in ND_FIND_ORDER.iter().enumerate() {
            env.city_neighbors_sim().find_deals_of_type(NeighborsSimulator_DealType(deal_type), &mut list);
            let bump = || {
                if k % 2 == 0 {
                    self.put_income_row_count(self.income_row_count().wrapping_add(1))
                } else {
                    self.put_expense_row_count(self.expense_row_count().wrapping_add(1))
                }
            };
            let mut first = true;
            for deal in &list {
                if first {
                    bump();
                    first = false;
                }
                bump();
                self.nd_lists.borrow_mut().push(NDList { deal_type, deal: Some(deal.clone()) });
                if deal.get_flags() & 2 != 0 {
                    let cost = deal.get_cost();
                    deal.set_last_amount(deal.get_amount());
                    deal.set_last_inc_amount(deal.get_inc_amount());
                    let city = deal
                        .get_city_on_other_side_of_connection()
                        .expect("GetCityOnOtherSideOfConnection null (the original does not test)");
                    let serial = city.get_city_serial_number().cast_unsigned();
                    self.nd_city_lists.borrow_mut().push(NDCityList { city_serial: serial, deal_type });
                    totals[k] = totals[k].wrapping_add(cost);
                }
            }
            list.clear();
        }
        *self.neighbor_deals.borrow_mut() = list;

        let (n_income, n_expense) = (self.income_row_count(), self.expense_row_count());
        let title = env.sl_string(ND_TITLE.0, ND_TITLE.1);
        if n_income == 0 && n_expense == 0 {
            let text = env.sl_string(ND_EMPTY_TEXT.0, ND_EMPTY_TEXT.1);
            env.set_empty_window(self, &title, &text);
            return;
        }
        let shown_income = n_income.min(9);
        let shown_expense = n_expense.min(9);
        env.setup_window_big(self, shown_income, shown_expense);
        env.add_text(self, ND_TEXT_ID, 20, 8, title.as_str(), 0, ND_TITLE_FONT, 68, 85, 102);
        let income_top = self.income_list_top();
        let expense_top = self.expense_list_top();
        let row_h = self.row_height();

        let mut ids = NdRowIds { text: ND_TEXT_ID + 1, bitmap: ND_BITMAP_ID, combo: ND_COMBO_ID };
        if self.income_row_count() != 0 {
            self.put_total(0);
            let y = income_top.wrapping_sub(2).wrapping_sub(row_h).cast_signed();
            env.add_text(self, ND_TEXT_ID + 1, 18, y, self.str_130.borrow().as_str(), 0, ND_HEADER_FONT, 68, 85, 102);
            let y = self.income_list_top().wrapping_sub(2).wrapping_sub(self.row_height()).cast_signed();
            let x = self.total_width().wrapping_sub(38).cast_signed();
            env.add_text(self, ND_TEXT_ID + 2, x, y, self.str_158.borrow().as_str(), 6, ND_HEADER_FONT, 68, 85, 102);
            ids.text = ND_TEXT_ID + 3;
            let mut shown = 0u32;
            for (g, group) in ND_INCOME_GROUPS.iter().enumerate() {
                self.neighbor_rows(env, group, totals[2 * g], true, &mut shown, &mut ids);
            }
            if shown_income & 1 == 0 {
                self.put_income_list_top(self.row_height().wrapping_add(self.income_list_top()));
            }
            let y = self.income_list_top().cast_signed();
            env.add_text(self, ids.text, 250, y, self.str_1d0.borrow().as_str(), 0, ND_HEADER_FONT, 68, 85, 102);
            let total = env.neighbors_sim().get_total_monthly_neighbor_deal_income();
            self.put_total(total.cast_unsigned());
            let money = env.make_money_string(total);
            let x = self.total_width().wrapping_sub(38).cast_signed();
            env.add_text(
                self,
                ids.text + 1,
                x,
                self.income_list_top().cast_signed(),
                money.as_str(),
                6,
                ND_HEADER_FONT,
                0,
                102,
                0,
            );
            ids.text += 2;
        }
        if self.expense_row_count() != 0 {
            self.put_total(0);
            let y = self.expense_list_top().wrapping_sub(2).wrapping_sub(self.row_height()).cast_signed();
            env.add_text(self, ids.text, 18, y, self.str_180.borrow().as_str(), 0, ND_HEADER_FONT, 68, 85, 102);
            let x = self.total_width().wrapping_sub(38).cast_signed();
            let y = self.expense_list_top().wrapping_sub(2).wrapping_sub(self.row_height()).cast_signed();
            env.add_text(self, ids.text + 1, x, y, self.str_1a8.borrow().as_str(), 6, ND_HEADER_FONT, 68, 85, 102);
            ids.text += 2;
            let mut shown = 0u32;
            for (g, group) in ND_EXPENSE_GROUPS.iter().enumerate() {
                self.neighbor_rows(env, group, totals[2 * g + 1], false, &mut shown, &mut ids);
            }
            if shown_expense & 1 == 0 {
                self.put_expense_list_top(self.row_height().wrapping_add(self.expense_list_top()));
            }
            let y = self.expense_list_top().cast_signed();
            env.add_text(self, ids.text, 250, y, self.str_1d0.borrow().as_str(), 0, ND_HEADER_FONT, 68, 85, 102);
            let total = env.neighbors_sim().get_total_monthly_neighbor_deal_expense();
            self.put_total(total.cast_unsigned());
            let money = env.make_money_string(total);
            let x = self.total_width().wrapping_sub(38).cast_signed();
            env.add_text(
                self,
                ids.text + 1,
                x,
                self.expense_list_top().cast_signed(),
                money.as_str(),
                6,
                ND_HEADER_FONT,
                119,
                0,
                0,
            );
        }

        let bottom = (self.total_height().cast_signed()).wrapping_sub(40);
        env.add_image_button2(self, 103, 14, bottom, ND_WIDE_BUTTON_IMAGE, 0, true);
        env.child_set_size(103, 180, 30);
        env.child_set_size(103 + 256, 180, 30);
        let cap = env.sl_string(ND_BUTTON_103_CAPTION.0, ND_BUTTON_103_CAPTION.1);
        env.child_set_caption(103, cap.as_str());
        env.child_set_notification_target(103);
        let bottom = (self.total_height().cast_signed()).wrapping_sub(40);
        env.add_image_button2(
            self,
            207,
            self.total_width().wrapping_sub(195).cast_signed(),
            bottom,
            ND_WIDE_BUTTON_IMAGE,
            0,
            true,
        );
        env.child_set_size(207, 180, 30);
        env.child_set_size(207 + 256, 180, 30);
        let cap = env.sl_string(ND_BUTTON_207_CAPTION.0, ND_BUTTON_207_CAPTION.1);
        env.child_set_caption(207, cap.as_str());
        env.child_set_notification_target(207);
        let income_arrow = income_top.wrapping_add(4);
        let expense_arrow = expense_top.wrapping_add(4);
        for (id, top) in [(1105, income_arrow), (1106, 0), (1107, expense_arrow), (1108, 0)] {
            // The ones below read `row_height` again, as in the original.
            let (top, image) = match id {
                1106 => (income_arrow.wrapping_add(self.row_height().wrapping_mul(8)), ORD_SCROLL_DOWN_IMAGE),
                1108 => (expense_arrow.wrapping_add(self.row_height().wrapping_mul(8)), ORD_SCROLL_DOWN_IMAGE),
                _ => (top, ORD_SCROLL_UP_IMAGE),
            };
            env.add_image_button2(
                self,
                id,
                self.total_width().wrapping_sub(33).cast_signed(),
                top.cast_signed(),
                image,
                0,
                false,
            );
            env.child_set_notification_target(id);
        }
        env.child_set_flag(1105, av_win::flags::VISIBLE, false);
        if self.income_row_count() <= 9 {
            env.child_set_flag(1106, av_win::flags::VISIBLE, false);
        }
        env.child_set_flag(1107, av_win::flags::VISIBLE, false);
        if self.expense_row_count() <= 9 {
            env.child_set_flag(1108, av_win::flags::VISIBLE, false);
        }
    }

    /// One of the six row loops of the neighbours builder. Walks the deal list for the deals of one type.
    /// The first deal gets the type's header row (label, column, the type's total, bitmap and combo hidden, combo info with the deal). Each deal gets its row (city name, text hidden in column 218, cost if active, bitmap, combo configured with `set_combo_box` and its info), while the shown count across the three types on this side is at most 8.
    fn neighbor_rows(
        &self,
        env: &dyn NeighborBudgetEnv,
        group: &NdGroup,
        total: i64,
        income: bool,
        shown: &mut u32,
        ids: &mut NdRowIds,
    ) {
        let y_get = || if income { self.income_list_top() } else { self.expense_list_top() };
        let y_put = |v: u32| if income { self.put_income_list_top(v) } else { self.put_expense_list_top(v) };
        let (bitmap, (r, g, b)) =
            if income { (ND_INCOME_BITMAP, (68, 85, 102)) } else { (ND_EXPENSE_BITMAP, (119, 0, 0)) };
        let mut seen = false;
        let mut i = 0usize;
        while i < self.nd_lists.borrow().len() {
            let entry = self.nd_lists.borrow()[i].clone();
            i += 1;
            if entry.deal_type != group.deal_type {
                continue;
            }
            let deal = entry.deal.expect("NDList without a deal (the original does not test)");
            if !seen {
                seen = true;
                if *shown <= 8 {
                    let y = y_get();
                    let label = env.sl_string(group.label.0, group.label.1);
                    env.add_text(self, ids.text, 18, y.cast_signed(), label.as_str(), 0, ND_GROUP_FONT, 68, 85, 102);
                    let column = env.sl_string(group.column.0, group.column.1);
                    env.add_text(
                        self,
                        ids.text + 1,
                        218,
                        y_get().cast_signed(),
                        column.as_str(),
                        0,
                        ND_GROUP_FONT,
                        68,
                        85,
                        102,
                    );
                    let money = env.make_money_string(total);
                    let x = self.total_width().wrapping_sub(38).cast_signed();
                    env.add_text(
                        self,
                        ids.text + 2,
                        x,
                        y_get().cast_signed(),
                        money.as_str(),
                        6,
                        ND_GROUP_FONT,
                        r,
                        g,
                        b,
                    );
                    env.add_bitmap(self, bitmap, 206, y_get(), ids.bitmap);
                    env.add_combo_box(self, ids.combo, 218, y_get().wrapping_add(1));
                    self.combos.borrow_mut().push(ComboInfo {
                        id: ids.combo,
                        stack_leftover_8: 0,
                        deal: Some(deal.clone()),
                    });
                    env.child_set_flag(ids.bitmap, av_win::flags::VISIBLE, false);
                    env.child_set_flag(ids.combo, av_win::flags::VISIBLE, false);
                    y_put(y_get().wrapping_add(self.row_height()));
                    ids.text += 3;
                    ids.bitmap += 1;
                    *shown += 1;
                    ids.combo += 1;
                }
            }
            if *shown > 8 {
                continue;
            }
            let city = deal
                .get_city_on_other_side_of_connection()
                .expect("GetCityOnOtherSideOfConnection null (the original does not test)");
            let mut name = EngineString::new();
            city.get_city_name(&mut name);
            env.add_text(self, ids.text, 18, y_get().cast_signed(), name.as_str(), 0, ND_ROW_FONT, 68, 85, 102);
            let dash = env.sl_string(ND_ROW_DASH.0, ND_ROW_DASH.1);
            env.add_text(self, ids.text + 1, 218, y_get().cast_signed(), dash.as_str(), 0, ND_ROW_FONT, 68, 85, 102);
            env.content_child_set_flag(self, ids.text + 1, av_win::flags::VISIBLE, false);
            let cost = deal.get_cost();
            let active = deal.get_flags() & 2 != 0;
            let money = env.make_money_string(if active { cost } else { 0 });
            let x = self.total_width().wrapping_sub(38).cast_signed();
            env.add_text(self, ids.text + 2, x, y_get().cast_signed(), money.as_str(), 6, ND_ROW_FONT, r, g, b);
            env.add_bitmap(self, bitmap, 206, y_get(), ids.bitmap);
            env.add_combo_box(self, ids.combo, 218, y_get().wrapping_add(1));
            let mut info = ComboInfo { id: ids.combo, stack_leftover_8: 0, deal: Some(deal.clone()) };
            let mut mode = if deal.get_flags() & 2 == 0 {
                0
            } else {
                (!((deal.get_flags().cast_unsigned()) >> 2) & 1).cast_signed()
            };
            let n = self.nd_city_lists.borrow().len();
            for j in 0..n {
                let e = self.nd_city_lists.borrow()[j];
                if e.deal_type == group.opposite {
                    let other = deal
                        .get_city_on_other_side_of_connection()
                        .expect("GetCityOnOtherSideOfConnection null (the original does not test)");
                    if other.get_city_serial_number().cast_unsigned() == e.city_serial {
                        mode = 2;
                    }
                }
            }
            env.set_combo_box(self, ids.combo, group.deal_type, &deal, group.format, mode, &mut info);
            self.combos.borrow_mut().push(info);
            y_put(y_get().wrapping_add(self.row_height()));
            ids.text += 3;
            ids.bitmap += 1;
            ids.combo += 1;
            *shown += 1;
        }
    }
}

// What the neighbours update needs beyond [`NeighborBudgetEnv`]. [`WinBudgetEnv`] is the

/// What updateNeighborBudget asks for beyond [`NeighborBudgetEnv`]. [`WinBudgetEnv`] is the
/// game path.
pub trait UpdateNeighborEnv: NeighborBudgetEnv {
    /// Finds the child with `id` in the content window (`content_win_ref`) and sets its caption to
    /// `text`.
    fn content_child_set_caption(&self, w: &SubBudgetWindow, id: u32, text: &str);
    /// Finds the child with `id` in the content window (`content_win_ref`) as a text window, and,
    /// if it is one, sets its font to the system font `font`.
    fn content_child_set_font(&self, w: &SubBudgetWindow, id: u32, font: u32);
}

impl UpdateNeighborEnv for WinBudgetEnv<'_> {
    fn content_child_set_caption(&self, w: &SubBudgetWindow, id: u32, text: &str) {
        set_child_caption(&*w.content_win(), id, text);
    }
    fn content_child_set_font(&self, w: &SubBudgetWindow, id: u32, font: u32) {
        set_child_text_font(&*w.content_win(), id, font.cast_signed());
    }
}

impl SubBudgetWindow {
    /// Updates the neighbours budget window in place, using the neighbours simulator.
    pub fn update_neighbor_budget(&self, win: &WinRef) {
        self.update_neighbor_budget_with(&WinBudgetEnv { win });
    }

    /// Rewrites the neighbours lists that the init pass built, from the scroll position of each side (income or expense). Empties the combo info, the city list and the row list; the deal list stays.
    /// Rebuilds the city list and the totals by type from the active deals, in `ND_FIND_ORDER` order (flags, cost and the city on the other side). Each side counts rows (type header plus deals) and shows up to 9 from the scroll: caption, font and visibility of the existing texts, and combos via `set_combo_box`.
    /// The title is read but not used. Deliberately kept quirk: rows on both sides advance the same first row offset, the expense side too; only the final parity uses the second offset.
    pub fn update_neighbor_budget_with(&self, env: &dyn UpdateNeighborEnv) {
        // Releases the combo entries, empties the city lists, and clears `neighbor_deals`.
        self.combos.borrow_mut().clear();
        self.nd_city_lists.borrow_mut().clear();
        self.neighbor_deals.borrow_mut().clear();
        let mut totals = [0i64; 6];
        for (k, &deal_type) in ND_FIND_ORDER.iter().enumerate() {
            let mut i = 0usize;
            while i < self.nd_lists.borrow().len() {
                let entry = self.nd_lists.borrow()[i].clone();
                i += 1;
                if entry.deal_type != deal_type {
                    continue;
                }
                let deal = entry.deal.expect("NDList without a deal (the original does not test)");
                if deal.get_flags() & 2 != 0 {
                    let cost = deal.get_cost();
                    let city = deal
                        .get_city_on_other_side_of_connection()
                        .expect("GetCityOnOtherSideOfConnection null (the original does not test)");
                    let serial = city.get_city_serial_number().cast_unsigned();
                    self.nd_city_lists.borrow_mut().push(NDCityList { city_serial: serial, deal_type });
                    totals[k] = totals[k].wrapping_add(cost);
                }
            }
        }

        let shown_income = self.income_row_count().min(9);
        let shown_expense = self.expense_row_count().min(9);
        // Copied into a std::string that nobody reads.
        let _title = env.sl_string(ND_TITLE.0, ND_TITLE.1);

        let mut ids = NdRowIds { text: ND_TEXT_ID + 1, bitmap: ND_BITMAP_ID, combo: ND_COMBO_ID };
        if self.income_row_count() != 0 {
            self.put_total(0);
            ids.text = ND_TEXT_ID + 3;
            let (mut shown, mut row) = (0u32, 0u32);
            for (g, group) in ND_INCOME_GROUPS.iter().enumerate() {
                self.update_neighbor_rows(env, group, totals[2 * g], true, &mut shown, &mut row, &mut ids);
            }
            if shown_income & 1 == 0 {
                self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
            }
            if shown <= 8 && self.income_row_count() >= 9 {
                self.blank_neighbor_row(env, &mut ids);
            }
            let total = env.neighbors_sim().get_total_monthly_neighbor_deal_income();
            self.put_total(total.cast_unsigned());
            let money = env.make_money_string(total);
            env.content_child_set_caption(self, ids.text + 1, money.as_str());
            ids.text += 2;
        }
        if self.expense_row_count() != 0 {
            self.put_total(0);
            ids.text += 2;
            let (mut shown, mut row) = (0u32, 0u32);
            for (g, group) in ND_EXPENSE_GROUPS.iter().enumerate() {
                self.update_neighbor_rows(env, group, totals[2 * g + 1], false, &mut shown, &mut row, &mut ids);
            }
            if shown <= 8 && self.expense_row_count() >= 9 {
                self.blank_neighbor_row(env, &mut ids);
            }
            if shown_expense & 1 == 0 {
                self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
            }
            let total = env.neighbors_sim().get_total_monthly_neighbor_deal_expense();
            self.put_total(total.cast_unsigned());
            let money = env.make_money_string(total);
            env.content_child_set_caption(self, ids.text + 1, money.as_str());
        }

        let bottom = (self.total_height().cast_signed()).wrapping_sub(40);
        env.add_image_button2(self, 103, 14, bottom, ND_WIDE_BUTTON_IMAGE, 0, true);
        env.child_set_size(103, 180, 30);
        env.child_set_size(103 + 256, 180, 30);
        let cap = env.sl_string(ND_BUTTON_103_CAPTION.0, ND_BUTTON_103_CAPTION.1);
        env.child_set_caption(103, cap.as_str());
        env.child_set_notification_target(103);
        let bottom = (self.total_height().cast_signed()).wrapping_sub(40);
        env.add_image_button2(
            self,
            207,
            self.total_width().wrapping_sub(195).cast_signed(),
            bottom,
            ND_WIDE_BUTTON_IMAGE,
            0,
            true,
        );
        env.child_set_size(207, 180, 30);
        env.child_set_size(207 + 256, 180, 30);
        let cap = env.sl_string(ND_BUTTON_207_CAPTION.0, ND_BUTTON_207_CAPTION.1);
        env.child_set_caption(207, cap.as_str());
        env.child_set_notification_target(207);
    }

    /// Adds the blank filler row at the end of each side when there is room (at most 8 shown, in a list of 9 or more rows). Its three captions are empty, and its bitmap and combo are hidden.
    fn blank_neighbor_row(&self, env: &dyn UpdateNeighborEnv, ids: &mut NdRowIds) {
        for k in 0..3 {
            env.content_child_set_caption(self, ids.text + k, "");
        }
        env.child_set_flag(ids.bitmap, av_win::flags::VISIBLE, false);
        env.child_set_flag(ids.combo, av_win::flags::VISIBLE, false);
        ids.text += 3;
        ids.combo += 1;
        ids.bitmap += 1;
    }

    /// One of the six row loops of the neighbours update. Walks the deal list for the deals of one type: the first counts the type's header row, and each deal its own row.
    /// Only rows from the scroll offset on (income or expense side), and while shown is at most 8, are rewritten: the header (label, visible column, total, combo info, bitmap and combo hidden) and the deal (city name, hidden column, cost if active, visible combo, visible bitmap). Each row shown advances the row offset on both sides.
    #[allow(clippy::too_many_arguments)]
    fn update_neighbor_rows(
        &self,
        env: &dyn UpdateNeighborEnv,
        group: &NdGroup,
        total: i64,
        income: bool,
        shown: &mut u32,
        row: &mut u32,
        ids: &mut NdRowIds,
    ) {
        let scroll = if income { self.income_scroll() } else { self.expense_scroll() };
        let mut seen = false;
        let mut i = 0usize;
        while i < self.nd_lists.borrow().len() {
            let entry = self.nd_lists.borrow()[i].clone();
            i += 1;
            if entry.deal_type != group.deal_type {
                continue;
            }
            let deal = entry.deal.expect("NDList without a deal (the original does not test)");
            let mut r = *row;
            if !seen {
                if *shown <= 8 && r >= scroll {
                    let label = env.sl_string(group.label.0, group.label.1);
                    env.content_child_set_caption(self, ids.text, label.as_str());
                    env.content_child_set_font(self, ids.text, ND_GROUP_FONT);
                    let column = env.sl_string(group.column.0, group.column.1);
                    env.content_child_set_caption(self, ids.text + 1, column.as_str());
                    env.content_child_set_flag(self, ids.text + 1, av_win::flags::VISIBLE, true);
                    env.content_child_set_font(self, ids.text + 1, ND_GROUP_FONT);
                    let money = env.make_money_string(total);
                    env.content_child_set_caption(self, ids.text + 2, money.as_str());
                    env.content_child_set_font(self, ids.text + 2, ND_GROUP_FONT);
                    self.combos.borrow_mut().push(ComboInfo {
                        id: ids.combo,
                        stack_leftover_8: 0,
                        deal: Some(deal.clone()),
                    });
                    env.child_set_flag(ids.bitmap, av_win::flags::VISIBLE, false);
                    env.child_set_flag(ids.combo, av_win::flags::VISIBLE, false);
                    self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
                    ids.text += 3;
                    ids.bitmap += 1;
                    ids.combo += 1;
                    *shown += 1;
                }
                r += 1;
                seen = true;
            }
            if *shown <= 8 && r >= scroll {
                let city = deal
                    .get_city_on_other_side_of_connection()
                    .expect("GetCityOnOtherSideOfConnection null (the original does not test)");
                let mut name = EngineString::new();
                city.get_city_name(&mut name);
                env.content_child_set_caption(self, ids.text, name.as_str());
                env.content_child_set_font(self, ids.text, ND_ROW_FONT);
                // The deal types 0x4773_ffe5 and 0x4773_ffe0 read the cost before hiding the column; the others read it after.
                let early = matches!(group.deal_type, 0x4773_ffe5 | 0x4773_ffe0);
                let mut cost = if early { deal.get_cost() } else { 0 };
                env.content_child_set_flag(self, ids.text + 1, av_win::flags::VISIBLE, false);
                env.content_child_set_font(self, ids.text + 1, ND_ROW_FONT);
                if !early {
                    cost = deal.get_cost();
                }
                let active = deal.get_flags() & 2 != 0;
                let money = env.make_money_string(if active { cost } else { 0 });
                env.content_child_set_caption(self, ids.text + 2, money.as_str());
                env.content_child_set_font(self, ids.text + 2, ND_ROW_FONT);
                let mut info = ComboInfo { id: ids.combo, stack_leftover_8: 0, deal: Some(deal.clone()) };
                env.child_set_flag(ids.combo, av_win::flags::VISIBLE, true);
                let mut mode = if deal.get_flags() & 2 == 0 {
                    0
                } else {
                    (!((deal.get_flags().cast_unsigned()) >> 2) & 1).cast_signed()
                };
                let n = self.nd_city_lists.borrow().len();
                for j in 0..n {
                    let e = self.nd_city_lists.borrow()[j];
                    if e.deal_type == group.opposite {
                        let other = deal
                            .get_city_on_other_side_of_connection()
                            .expect("GetCityOnOtherSideOfConnection null (the original does not test)");
                        if other.get_city_serial_number().cast_unsigned() == e.city_serial {
                            mode = 2;
                        }
                    }
                }
                env.set_combo_box(self, ids.combo, group.deal_type, &deal, group.format, mode, &mut info);
                self.combos.borrow_mut().push(info);
                env.child_set_flag(ids.bitmap, av_win::flags::VISIBLE, true);
                self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
                ids.text += 3;
                ids.bitmap += 1;
                ids.combo += 1;
                *shown += 1;
            }
            *row = r + 1;
        }
    }
}

#[cfg(test)]
mod tests_restore_deals_and_dialog;

#[cfg(test)]
mod tests_ctor_and_slider;

#[cfg(test)]
mod tests_update_values;

// Shared by the individual-budget init and update passes.

/// Name text when the item is not a building occupant or the name lookup fails.
const INDIV_NO_NAME: &str = "Error: No name";
/// First IDs used by the individual list: text (name, value, cost; three per row), slider 1 (slider 2 is 0x100 above it), and the pair of bitmaps.
const INDIV_FIRST_TEXT_ID: u32 = 0x0abc_de06;
const INDIV_FIRST_SLIDER_ID: u32 = 0x0abc_e400;
const INDIV_FIRST_BITMAP_ID: u32 = 0x0abc_e200;
/// Interface ID of the slider control, used to fetch it as a child window in the individual budget update.
const IID_WIN_SLIDER: u32 = 0x2132_5207;
/// Fonts used by the individual budget window: title, headers and total, text buttons, and row texts.
const INDIV_FONT_TITLE: u32 = 0x4a80_9916;
const INDIV_FONT_HEADER: u32 = 0xea85_d304;
const INDIV_FONT_BUTTON: u32 = 0xac0c_7170;
const INDIV_FONT_ROW: u32 = 0xea85_d305;
/// Image used for both bitmaps of each row.
const INDIV_ROW_BITMAP: u32 = 0x1401_55c8;
/// Buffer ID of the line segment drawn in each row.
const INDIV_ROW_SEGMENT: u32 = 0x2bfe_b0cc;
const INDIV_TEXT_GROUP: u32 = 0x6a3f_f01c;

/// What initIndividualBudget / updateIndividualBudget ask for beyond [`InitBudgetEnv`]. The
/// associated types let the test use light handles in place of the COM objects; [`WinBudgetEnv`]
/// is the game's path (the interfaces' Rcs).
#[allow(clippy::too_many_arguments)]
pub trait IndivBudgetEnv: InitBudgetEnv {
    /// cISCPropertyHolder* (the list items)
    type Holder: Clone;
    /// OccupantInterface* (the item's the interface lookup 0x26bb767e)
    type Occ;
    /// DepartmentBudgetInterface*
    type Dept;
    /// The city's budget simulator, then its department budget for `id`. The original does not test
    /// either of the two.
    fn department(&self, id: u32) -> Self::Dept;
    /// Gets the locally funded items of the department for `purpose`, as a list.
    fn locally_funded_items(&self, dept: &Self::Dept, purpose: u32) -> Vec<Self::Holder>;
    /// The department's maximum allowed funding percentage.
    fn max_allowed_funding(&self, dept: &Self::Dept) -> f32;
    /// The area of the segment buffer for `instance` (0x856ddbac, 0x46a006b0, 1, false), as width and
    /// height.
    fn segment_area(&self, instance: u32) -> (i32, i32);
    /// item->the interface lookup (OccupantInterface 0x26bb767e)
    fn occupant(&self, item: &Self::Holder) -> Option<Self::Occ>;
    /// Looks up the item as a building occupant (0x87dda3a9) and gets its name; without the
    /// interface, no name is returned.
    fn building_name(&self, item: &Self::Holder) -> Option<EngineString>;
    /// Gets from the budget simulator the budget item for `item` and `purpose`, as `BudgetItem`.
    fn budget_item_for_purpose(&self, item: &Self::Holder, purpose: u32) -> bool;
    /// The cISCPropertyHolder* that goes into the `IndividualRestoreInfo`.
    fn holder_rc(&self, item: &Self::Holder) -> Option<Rc<dyn PropertyHolderInterface>>;
    /// The police station efficiency of the occupant.
    fn police_efficiency(&self, occ: &Self::Occ) -> f32;
    /// Gets the police station's funding for the occupant, as a cost and a percentage.
    fn police_funding(&self, occ: &Self::Occ, cost: &mut i32, pct: &mut f32);
    /// The fire station efficiency of the occupant.
    fn fire_efficiency(&self, occ: &Self::Occ) -> f32;
    /// Gets the fire station's funding for the occupant, as a cost and a percentage.
    fn fire_funding(&self, occ: &Self::Occ, cost: &mut i32, pct: &mut f32);
    fn power_produced(&self, occ: &Self::Occ, a: &mut u32, b: &mut u32);
    fn power_funding(&self, occ: &Self::Occ, pct: &mut f32) -> bool;
    fn power_cost(&self, occ: &Self::Occ) -> Option<i64>;
    fn residential_query(&self, occ: &Self::Occ, hospital: bool) -> Option<ResidentialSimulatorQueryData>;
    fn estimate_capacity(&self, occ: &Self::Occ, a: &mut u32, b: &mut u32);
    /// Sets up the individual-budget window using the count n.
    fn setup_window_indiv(&self, w: &SubBudgetWindow, n: u32) -> bool;
    /// Adds a fixed text control to the content area, which is always the parent.
    fn add_fixed_text(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: i32,
        y: i32,
        width: i32,
        text: &str,
        align: u32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    );
    fn add_text_button(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: i32,
        y: i32,
        width: i32,
        text: &str,
        cap_style: i32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    );
    fn add_bitmap_win(&self, w: &SubBudgetWindow, image: u32, x: u32, y: u32, id: u32);
    fn add_slider(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: u32,
        y: u32,
        width: u32,
        dir: i32,
        min: i32,
        max: i32,
        value: i32,
    );
    fn set_window_visible(&self, id: u32, on: bool);
    fn set_window_caption(&self, id: u32, text: &str);
    fn set_window_indiv_item(&self, w: &SubBudgetWindow, id: u32, item: &Self::Holder);
    /// Looks up child `id` of the window as a slider, and if that succeeds, sets its value.
    fn slider_set_value(&self, id: u32, value: i32);
}

impl IndivBudgetEnv for WinBudgetEnv<'_> {
    type Holder = Rc<dyn PropertyHolderInterface>;
    type Occ = Rc<dyn OccupantInterface>;
    type Dept = Rc<dyn DepartmentBudgetInterface>;
    fn department(&self, id: u32) -> Self::Dept {
        let city = ctx().city();
        let bs = city.get_budget_simulator().expect("GetBudgetSimulator null (the original does not test)");
        bs.get_department_budget(id).expect("GetDepartmentBudget null (the original does not test)")
    }
    fn locally_funded_items(&self, dept: &Self::Dept, purpose: u32) -> Vec<Self::Holder> {
        let mut v = Vec::new();
        dept.get_locally_funded_items_by_purpose(purpose, &mut v);
        v
    }
    fn max_allowed_funding(&self, dept: &Self::Dept) -> f32 {
        dept.get_max_allowed_funding_percentage().0
    }
    fn segment_area(&self, instance: u32) -> (i32, i32) {
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0x856d_dbac, IMAGE_BUTTON_GROUP, instance, 1, false);
        let buf = sl.buffer.as_ref().expect("cSLBuffer without a buffer (the original reads +0x68 of null)");
        let area = buf.get_buffer_area();
        (area.right, area.bottom)
    }
    fn occupant(&self, item: &Self::Holder) -> Option<Self::Occ> {
        item.as_occupant()
    }
    fn building_name(&self, item: &Self::Holder) -> Option<EngineString> {
        let b = item.as_occupant()?.as_building_occupant()?;
        let mut name = EngineString::new();
        b.get_name(&mut name).then_some(name)
    }
    fn budget_item_for_purpose(&self, item: &Self::Holder, purpose: u32) -> bool {
        let city = ctx().city();
        let bs = city.get_budget_simulator().expect("GetBudgetSimulator null (the original does not test)");
        let mut bi = BudgetSimulator_BudgetItem::default();
        bs.get_budget_item_for_purpose(Some(item), purpose, &mut bi)
    }
    fn holder_rc(&self, item: &Self::Holder) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(item.clone())
    }
    fn police_efficiency(&self, occ: &Self::Occ) -> f32 {
        ctx().police_sim().get_station_efficiency(Some(occ))
    }
    fn police_funding(&self, occ: &Self::Occ, cost: &mut i32, pct: &mut f32) {
        let mut p = Percentage(*pct);
        ctx().police_sim().get_station_funding(Some(occ), Some(cost), Some(&mut p));
        *pct = p.0;
    }
    fn fire_efficiency(&self, occ: &Self::Occ) -> f32 {
        ctx().fire_protection_sim().get_station_efficiency(Some(occ))
    }
    fn fire_funding(&self, occ: &Self::Occ, cost: &mut i32, pct: &mut f32) {
        let mut p = Percentage(*pct);
        ctx().fire_protection_sim().get_station_funding(Some(occ), Some(cost), Some(&mut p));
        *pct = p.0;
    }
    fn power_produced(&self, occ: &Self::Occ, a: &mut u32, b: &mut u32) {
        ctx().power_sim().get_occupant_power_produced(Some(occ), a, b);
    }
    fn power_funding(&self, occ: &Self::Occ, pct: &mut f32) -> bool {
        let mut p = Percentage(*pct);
        let ok = ctx().power_sim().get_power_plant_funding_percentage(Some(occ), &mut p);
        *pct = p.0;
        ok
    }
    fn power_cost(&self, occ: &Self::Occ) -> Option<i64> {
        let mut cost = 0i64;
        ctx().power_sim().get_monthly_power_generation_cost(Some(occ), &mut cost).then_some(cost)
    }
    fn residential_query(&self, occ: &Self::Occ, hospital: bool) -> Option<ResidentialSimulatorQueryData> {
        let sim = ctx().residential_sim();
        // Only the first fields and a few later ones are zeroed explicitly; the rest default to zero.
        let mut q = ResidentialSimulatorQueryData {
            name: EngineString::new(),
            f20: 0,
            property_a_28: 0,
            property_b_2c: 0,
            tract_quotient_30: 0,
            tract_ceil_quotient_34: 0,
            property_c_38: 0,
            float_property_3c: 0.0,
            budget_factor_40: 0.0,
            budget_value_44: 0,
            budget_factor_48: 0.0,
            budget_value_4c: 0,
        };
        let ok = if hospital {
            sim.get_hospital_query_data(Some(occ), &mut q)
        } else {
            sim.get_school_query_data(Some(occ), &mut q)
        };
        ok.then_some(q)
    }
    fn estimate_capacity(&self, occ: &Self::Occ, a: &mut u32, b: &mut u32) {
        ctx().residential_sim().estimate_current_occupant_capacity(Some(occ), a, b);
    }
    fn setup_window_indiv(&self, w: &SubBudgetWindow, n: u32) -> bool {
        w.setup_window_indiv(&**self.win, n)
    }
    fn add_fixed_text(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: i32,
        y: i32,
        width: i32,
        text: &str,
        align: u32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    ) {
        w.add_fixed_text(&*w.content_win(), id, x, y, width, text, align, font, r, g, b);
    }
    fn add_text_button(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: i32,
        y: i32,
        width: i32,
        text: &str,
        cap_style: i32,
        font: u32,
        r: u8,
        g: u8,
        b: u8,
    ) {
        w.add_text_button(&**self.win, id, x, y, width, text, cap_style, font, r, g, b);
    }
    fn add_bitmap_win(&self, w: &SubBudgetWindow, image: u32, x: u32, y: u32, id: u32) {
        w.add_bitmap(image, x, y, &**self.win, id);
    }
    fn add_slider(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: u32,
        y: u32,
        width: u32,
        dir: i32,
        min: i32,
        max: i32,
        value: i32,
    ) {
        w.add_slider(&**self.win, id, x, y, width, dir, min, max, value);
    }
    fn set_window_visible(&self, id: u32, on: bool) {
        av_win::controls::utils::set_window_visible(&**self.win, id, on, false);
    }
    fn set_window_caption(&self, id: u32, text: &str) {
        av_win::controls::utils::set_window_caption(&**self.win, id, text);
    }
    fn set_window_indiv_item(&self, w: &SubBudgetWindow, id: u32, item: &Self::Holder) {
        w.set_window_indiv_item(&**self.win, id, Some(item));
    }
    fn slider_set_value(&self, id: u32, value: i32) {
        if let Some(c) = self.win.get_child_as(id, IID_WIN_SLIDER)
            && let Some(s) = av_win::controls::slider::as_slider(&*c)
        {
            s.set_value(value);
        }
    }
}

/// Formats a double through a printf-style format string, as C's `snprintf` does in the "C" locale.
fn sprintf_f64(fmt: &str, v: f64) -> String {
    let Ok(f) = std::ffi::CString::new(fmt) else { return String::new() };
    let mut buf = vec![0u8; 1024];
    // SAFETY: `buf` is a writable 1024-byte buffer whose length is passed, `f` is a NUL-terminated format string, and it consumes the one double given.
    let n = unsafe { framework::string::c_locale::snprintf_f64(buf.as_mut_ptr().cast(), buf.len(), f.as_ptr(), v) };
    buf.truncate((n.max(0).wrap::<usize>()).min(1023));
    String::from_utf8_lossy(&buf).into_owned()
}

use framework::cast::*;
use framework::x86::cvttss2si as cvttss2si32;

/// The `%d/%d` format used when updating the individual budget rows.
fn sprintf_pair(a: u32, b: u32) -> String {
    format!("{}/{}", a.cast_signed(), b.cast_signed())
}

impl SubBudgetWindow {
    /// Initialises the individual budget window, reading from the city simulator.
    pub fn init_individual_budget(&self, win: &WinRef) {
        self.init_individual_budget_with(&WinBudgetEnv { win });
    }

    /// Initialises the individual budget window for the current department. The department chooses the purpose, the purpose of the second funding, and the title and header of the third column. Counts the locally funded items and measures the row segment (width, and half the height). With no items, the window is set to its empty state. Otherwise it sets up the window for min(n, 9) rows, the title and headers, and up to 9 rows (a text button, two bitmaps, two sliders from 0 to the department's maximum, and two texts), then the total, buttons 103 and 109, arrows 1107 and 1108, and finally updates the individual budget with saving enabled.
    pub fn init_individual_budget_with<E: IndivBudgetEnv>(&self, env: &E) {
        let dept = env.department(self.department_id().cast_unsigned());
        self.put_budget_purpose(0);
        self.put_second_purpose(0);
        let mut title = EngineString::new();
        let mut col3 = EngineString::new();
        // Dispatches on the department id.
        let f3c = self.department_id().cast_unsigned();
        let mut set = |p: u32, p2: u32, t: u32, c: Option<u32>| {
            self.put_budget_purpose(p);
            self.put_second_purpose(p2);
            title = env.sl_string(INDIV_TEXT_GROUP, t);
            if let Some(c) = c {
                col3 = env.sl_string(INDIV_TEXT_GROUP, c);
            }
        };
        match f3c {
            0xa296_3983 | 0xa296_3984 => set(0x0a56_7baa, 0, 0x8c04_a34b, None),
            0x8910_bc8a => set(0xca58_e540, 0, 0x2c04_a366, None),
            0xaa53_8cb3 | 0x0918_8f42 => set(0xca56_5486, 0xea56_549e, 0x4c04_a355, Some(0x6c04_a36e)),
            0x0918_8f4c | 0x4a53_8cc6 => set(0xea56_54b6, 0x4a56_54ba, 0x6c04_a35e, Some(0x0c04_a37a)),
            0x28f5_5a9f => set(0xea56_7bc3, 0, 0x4c04_a33a, None),
            _ => {}
        }
        let items = env.locally_funded_items(&dept, self.budget_purpose());
        self.put_expense_row_count(items.len().trunc::<u32>());
        drop(items);
        let max_pct = env.max_allowed_funding(&dept);
        let (right, bottom) = env.segment_area(INDIV_ROW_SEGMENT);
        self.put_total_width(right.cast_unsigned());
        self.put_row_height((bottom / 2).cast_unsigned());
        let count = self.expense_row_count();
        if count == 0 {
            let text = env.sl_string(INDIV_TEXT_GROUP, 0x4a5c_b4b6);
            env.set_empty_window(self, &title, &text);
            self.put_initialized(1);
            return;
        }
        // Clamps the row count to 9, checked as both a signed and an unsigned value.
        let mut n = count.cast_signed();
        if n >= 10 {
            n = 9;
        }
        if n.cast_unsigned() >= 9 {
            n = 9;
        }
        env.setup_window_indiv(self, n.cast_unsigned());
        let arrows_y = self.expense_list_top();
        let (r, g, b) = (0x44, 0x55, 0x66);
        env.add_text(self, 0x0abc_de00, 20, 8, title.as_str(), 0, INDIV_FONT_TITLE, r, g, b);
        let h1 = env.sl_string(INDIV_TEXT_GROUP, 0xac04_a30f);
        let h2 = env.sl_string(INDIV_TEXT_GROUP, 0x4c04_a321);
        let h4 = env.sl_string(INDIV_TEXT_GROUP, 0xcc04_a330);
        let hy = self.expense_list_top().wrapping_sub(self.row_height()).cast_signed();
        env.add_text(self, 0x0abc_de01, 21, hy, h1.as_str(), 3, INDIV_FONT_HEADER, r, g, b);
        env.add_fixed_text(self, 0x0abc_de02, 150, hy, 190, h2.as_str(), 3, INDIV_FONT_HEADER, r, g, b);
        env.add_fixed_text(self, 0x0abc_de03, 255, hy, 190, col3.as_str(), 3, INDIV_FONT_HEADER, r, g, b);
        env.add_fixed_text(self, 0x0abc_de04, 350, hy, 220, h4.as_str(), 3, INDIV_FONT_HEADER, r, g, b);
        let s1a8 = EngineString::from_str(self.str_1a8.borrow().as_str());
        env.add_fixed_text(self, 0x0abc_de05, 470, hy, 135, s1a8.as_str(), 6, INDIV_FONT_HEADER, r, g, b);
        self.put_total(0);
        let mut text_id: u32;
        if n > 0 {
            // Scales the maximum to a percentage and truncates it to a 64-bit integer.
            let pct = max_pct * 100.0f32;
            let t = cvttss2si64(9000.0f32 / pct + -12.0f32);
            let x1 = (t.trunc::<i32>()).wrapping_add(200).cast_unsigned();
            let x2 = (t.trunc::<i32>()).wrapping_add(305).cast_unsigned();
            let slider_max = cvttss2si32(pct);
            let mut bitmap_id = INDIV_FIRST_BITMAP_ID;
            text_id = INDIV_FIRST_TEXT_ID + 2;
            let mut i = 0u32;
            loop {
                let y = self.expense_list_top();
                env.add_text_button(self, text_id - 2, 21, y.cast_signed(), 177, "", 1, INDIV_FONT_BUTTON, r, g, b);
                env.add_bitmap_win(self, INDIV_ROW_BITMAP, x1, self.expense_list_top(), bitmap_id);
                env.add_slider(self, INDIV_FIRST_SLIDER_ID + i, 200, self.expense_list_top(), 90, 1, 0, slider_max, 0);
                bitmap_id += 1;
                env.add_bitmap_win(self, INDIV_ROW_BITMAP, x2, self.expense_list_top(), bitmap_id);
                env.add_slider(
                    self,
                    INDIV_FIRST_SLIDER_ID + 0x100 + i,
                    305,
                    self.expense_list_top(),
                    90,
                    1,
                    0,
                    slider_max,
                    0,
                );
                env.add_fixed_text(
                    self,
                    text_id - 1,
                    400,
                    self.expense_list_top().cast_signed(),
                    120,
                    "",
                    3,
                    INDIV_FONT_ROW,
                    r,
                    g,
                    b,
                );
                env.add_fixed_text(
                    self,
                    text_id,
                    520,
                    self.expense_list_top().cast_signed(),
                    85,
                    "",
                    6,
                    INDIV_FONT_ROW,
                    r,
                    g,
                    b,
                );
                self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
                i += 1;
                text_id += 3;
                bitmap_id += 1;
                if i >= n.cast_unsigned() {
                    break;
                }
            }
            text_id -= 2;
            // Only even row counts get the extra half-row offset; odd counts skip it.
            if n & 1 == 0 {
                self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
            }
        } else {
            text_id = INDIV_FIRST_TEXT_ID;
            self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
        }
        let s1d0 = EngineString::from_str(self.str_1d0.borrow().as_str());
        env.add_text(
            self,
            text_id,
            345,
            self.expense_list_top().cast_signed(),
            s1d0.as_str(),
            0,
            INDIV_FONT_HEADER,
            r,
            g,
            b,
        );
        env.add_fixed_text(
            self,
            text_id + 1,
            520,
            self.expense_list_top().cast_signed(),
            85,
            "",
            6,
            INDIV_FONT_HEADER,
            0x77,
            0,
            0,
        );
        let bottom_y = self.total_height().wrapping_sub(40).cast_signed();
        env.add_image_button2(self, 103, 14, bottom_y, ORD_WIDE_BUTTON_IMAGE, 0, true);
        env.child_set_size(103, 180, 30);
        env.child_set_size(359, 180, 30);
        let c = env.sl_string(0x0a55_4ae8, 0x2a6c_d8fd);
        env.child_set_caption(103, c.as_str());
        env.child_set_notification_target(103);
        env.add_image_button2(
            self,
            109,
            self.total_width().wrapping_sub(195).cast_signed(),
            bottom_y,
            ORD_WIDE_BUTTON_IMAGE,
            0,
            true,
        );
        env.child_set_size(109, 180, 30);
        env.child_set_size(365, 180, 30);
        let c = env.sl_string(0x6a23_1eaa, 0x6a56_b0bb);
        env.child_set_caption(109, c.as_str());
        env.child_set_notification_target(109);
        let ax = self.total_width().wrapping_sub(33).cast_signed();
        let ay = arrows_y.wrapping_add(4);
        env.add_image_button2(self, 1107, ax, ay.cast_signed(), 0x1401_55cb, 0, false);
        env.child_set_notification_target(1107);
        let ay2 = ay.wrapping_add(self.row_height().wrapping_mul(8));
        env.add_image_button2(
            self,
            1108,
            self.total_width().wrapping_sub(33).cast_signed(),
            ay2.cast_signed(),
            0x1401_55cc,
            0,
            false,
        );
        env.child_set_notification_target(1108);
        env.child_set_flag(1107, av_win::flags::VISIBLE, false);
        if self.expense_row_count() <= 9 {
            env.child_set_flag(1108, av_win::flags::VISIBLE, false);
        }
        self.update_individual_budget_with(env, true);
        self.put_initialized(1);
    }

    /// Refreshes the individual budget window from the city and the simulators.
    pub fn update_individual_budget(&self, win: &WinRef, save: bool) {
        self.update_individual_budget_with(&WinBudgetEnv { win }, save);
    }

    /// Re-reads the items of the current purpose; the count comes from the item count. When `save` is set, rebuilds the restore info with the two levels of each item. Per item, by purpose: the efficiency as a percentage and the police/fire funding, the output as `current/max`, the power plant's funding and cost, or the school/hospital data (two levels and two costs). Cost is multiplied by 12 when the item's flag is 1, and added to the total. The visible rows (from the scroll position, up to 9) show name, text, cost and sliders; extra rows are hidden. Finally the total is shown.
    /// Known quirk kept: the text and name are only rewritten when the path writes them, so they carry over from one row to the next. The `a` value of the occupant capacity estimate does too.
    pub fn update_individual_budget_with<E: IndivBudgetEnv>(&self, env: &E, save: bool) {
        let dept = env.department(self.department_id().cast_unsigned());
        let purpose = self.budget_purpose();
        let items = env.locally_funded_items(&dept, purpose);
        self.put_expense_row_count(items.len().trunc::<u32>());
        let n = items.len().trunc::<i32>();
        let max_rows = if n < 10 { n } else { 9 };
        self.put_total(0);
        if save {
            self.individual_restore.borrow_mut().clear();
        }
        let mut text = String::new();
        let mut text_id = INDIV_FIRST_TEXT_ID;
        let mut slider_id = INDIV_FIRST_SLIDER_ID;
        let mut bitmap_id = INDIV_FIRST_BITMAP_ID;
        let mut shown = 0i32;
        let mut res_a = 0u32;
        for (idx, item) in items.iter().enumerate() {
            let occ = env.occupant(item);
            let mut cost = 0i32;
            let mut lvl2 = 0f32;
            let lvl1: f32 = match (purpose, occ.as_ref()) {
                (0x0a56_7baa | 0xea56_7bc3, Some(o)) => {
                    let police = purpose == 0x0a56_7baa;
                    let eff = if police { env.police_efficiency(o) } else { env.fire_efficiency(o) };
                    text = sprintf_f64("%2.0f%%", f64::from(eff * 100.0f32));
                    let mut pct = 0f32;
                    if police {
                        env.police_funding(o, &mut cost, &mut pct);
                    } else {
                        env.fire_funding(o, &mut cost, &mut pct);
                    }
                    let x = cost.to_f32_lossy() * pct;
                    cost = cvttsd2si32(f64::from(x) + 0.5);
                    pct * 100.0f32
                }
                (0xca58_e540, Some(o)) => {
                    let (mut a, mut b) = (0u32, 0u32);
                    env.power_produced(o, &mut a, &mut b);
                    text = sprintf_pair(b, a);
                    let mut pct = 0f32;
                    if env.power_funding(o, &mut pct) {
                        if let Some(c) = env.power_cost(o) {
                            cost = cvttsd2si32(f64::from(c.to_f32_lossy() * pct) + 0.5);
                        }
                        pct * 100.0f32
                    } else {
                        0.0
                    }
                }
                (0xea56_54b6 | 0xca56_5486, Some(o)) => {
                    if let Some(q) = env.residential_query(o, purpose == 0xca56_5486) {
                        let mut b = 0u32;
                        env.estimate_capacity(o, &mut res_a, &mut b);
                        text = sprintf_pair(q.property_c_38, res_a);
                        let x1 = q.budget_value_44.to_f32_lossy() * q.budget_factor_40;
                        let x2 = q.budget_value_4c.to_f32_lossy() * q.budget_factor_48;
                        lvl2 = q.budget_factor_48 * 100.0f32;
                        cost = cvttsd2si32(f64::from(x1) + 0.5).wrapping_add(cvttsd2si32(f64::from(x2) + 0.5));
                        q.budget_factor_40 * 100.0f32
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            if save {
                self.individual_restore.borrow_mut().push(IndividualRestoreInfo {
                    item: env.holder_rc(item),
                    level0: lvl1,
                    level1: lvl2,
                });
            }
            if self.yearly_mode() == 1 {
                cost = (cost << 2).wrapping_mul(3);
            }
            if shown < max_rows && idx.trunc::<u32>() >= self.expense_scroll() {
                let name = env.building_name(item).unwrap_or_else(|| EngineString::from_str(INDIV_NO_NAME));
                let second = self.second_purpose();
                let ok2 = second != 0 && env.budget_item_for_purpose(item, second);
                env.set_window_visible(text_id, true);
                env.set_window_visible(slider_id, true);
                env.set_window_visible(slider_id + 0x100, ok2);
                env.set_window_visible(bitmap_id, true);
                env.set_window_visible(bitmap_id + 1, ok2);
                env.set_window_indiv_item(self, text_id, item);
                env.set_window_indiv_item(self, slider_id, item);
                env.set_window_indiv_item(self, slider_id + 0x100, item);
                env.slider_set_value(slider_id, cvttss2si32(lvl1));
                if self.second_purpose() != 0 {
                    env.slider_set_value(slider_id + 0x100, cvttss2si32(lvl2));
                }
                env.set_window_caption(text_id, name.as_str());
                env.set_window_caption(text_id + 1, &text);
                let money = env.make_money_string(i64::from(cost));
                env.set_window_caption(text_id + 2, money.as_str());
                bitmap_id += 2;
                text_id += 3;
                shown += 1;
                slider_id += 1;
            }
            self.put_total((self.total().cast_signed()).wrapping_add(i64::from(cost)).cast_unsigned());
        }
        while shown < max_rows {
            env.set_window_visible(text_id, false);
            env.set_window_visible(text_id + 1, false);
            env.set_window_visible(text_id + 2, false);
            env.set_window_visible(slider_id, false);
            env.set_window_visible(slider_id + 0x100, false);
            env.set_window_visible(bitmap_id, false);
            env.set_window_visible(bitmap_id + 1, false);
            text_id += 3;
            slider_id += 1;
            bitmap_id += 2;
            shown += 1;
        }
        let money = env.make_money_string(self.total().cast_signed());
        env.set_window_caption(text_id + 1, money.as_str());
    }
}

// R-O0-02c: on_init.

/// Group ID of the texts that `on_init` displays.
const ON_INIT_TEXT_GROUP: u32 = 0x6a3f_f01c;
/// Headers for monthly values (the case where the flag is zero).
const ON_INIT_HEADERS_MONTHLY: [u32; 4] = [0xaa56_90b0, 0xca56_9b75, 0xca56_9897, 0xca56_9b75];
/// Headers for annual values, used when the flag is nonzero. `value_multiplier` is 12.
const ON_INIT_HEADERS_YEARLY: [u32; 4] = [0xaa56_9dcd, 0x0a56_9c81, 0xea56_9c2f, 0x0a56_9c81];
/// Text of the empty window: cSLString(0x6a3ff01c, 0x4a5cb4b6).
const ON_INIT_EMPTY_TEXT: u32 = 0x4a5c_b4b6;
/// The content window is created through the component manager as a window generator,
/// and stored in `content_win_ref`.
const ON_INIT_GEN_CLSID: u32 = 0x4386_d516;
const ON_INIT_GEN_IID: u32 = 0x5386_d516;
/// `SetID` of the content (0x423278e).
const ON_INIT_CONTENT_ID: u32 = 0x0423_278e;
/// Buffer instances whose area gives the two values: ordinances and the rest.
const ON_INIT_AREA_ORDINANCE: u32 = 0x1401_55f2;
const ON_INIT_AREA_DEFAULT: u32 = 0x1401_55d2;
/// IDs: title, income headers (0xabcde01/02), first row (0xabcde03).
const ON_INIT_TITLE_ID: u32 = 0x0abc_de00;
const ON_INIT_TITLE_FONT: u32 = 0x4a80_9916;
const ON_INIT_HEADER_FONT: u32 = 0xea85_d304;
/// Department button (local) and the maximum marker (`add_Bitmap`).
const ON_INIT_LOCAL_IMAGE: u32 = 0x1401_55b7;
const ON_INIT_MAX_IMAGE: u32 = 0x1401_55c8;
/// Buttons 103 / 109 and the arrows 1105..1108.
const ON_INIT_WIDE_BUTTON_IMAGE: u32 = 0x1441_61eb;
const ON_INIT_BUTTON_103_CAPTION: (u32, u32) = (0x0a55_4ae8, 0x2a6c_d8fd);
const ON_INIT_BUTTON_109_CAPTION: (u32, u32) = (0x6a23_1eaa, 0x6a56_b0bb);
const ON_INIT_SCROLL_UP_IMAGE: u32 = 0x1401_55cb;
const ON_INIT_SCROLL_DOWN_IMAGE: u32 = 0x1401_55cc;

/// The callees of `on_init` beyond those of initNeighborBudget, injectable for the test against the
/// original. [`WinBudgetEnv`] is the game's path.
#[allow(clippy::too_many_arguments)]
pub trait OnInitEnv: NeighborBudgetEnv {
    fn hidden_pause(&self);
    /// Creates the window generator for `clsid` and `iid` through the component manager.
    /// If that succeeds, stores the generator's window interface in `content_win_ref`, with `AddRef`.
    /// Returns whether it created.
    fn create_content(&self, w: &SubBudgetWindow, clsid: u32, iid: u32) -> bool;
    /// Sets `flag` to `on` on the newly created window generator.
    fn content_gen_set_flag(&self, w: &SubBudgetWindow, flag_bit: u32, on: bool);
    /// Sets `flag` to `on` on the content window (`content_win_ref`).
    fn content_set_flag(&self, w: &SubBudgetWindow, flag_bit: u32, on: bool);
    /// Sets the id of the content window (`content_win_ref`) to `id`.
    fn content_set_id(&self, w: &SubBudgetWindow, id: u32);
    /// Adds the content window (`content_win_ref`) as a child of the window.
    fn child_add_content(&self, w: &SubBudgetWindow);
    /// Reads the buffer area for `ty`, `group` and `instance`, and returns its two values.
    fn buffer_area(&self, ty: u32, group: u32, instance: u32) -> (i32, i32);
    /// Gets all budget groups from the city's budget simulator.
    fn budget_groups(&self) -> Vec<BudgetSimulator_BudgetGroupInfo>;
    /// Gets the department budgets in group `id` from the city's budget simulator.
    fn departments_in_group(&self, id: u32) -> Vec<Rc<dyn DepartmentBudgetInterface>>;
    /// Initialises the ordinance budget window.
    fn init_ordinance(&self, w: &SubBudgetWindow);
    /// Initialises the neighbour budget window.
    fn init_neighbor(&self, w: &SubBudgetWindow);
    /// Initialises the individual budget window.
    fn init_individual(&self, w: &SubBudgetWindow);
    /// Binds the department budget to the window control with the given id.
    fn set_window_department(&self, w: &SubBudgetWindow, id: u32, dept: &Rc<dyn DepartmentBudgetInterface>);
    fn add_slider_win(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: u32,
        y: u32,
        width: u32,
        dir: i32,
        min: i32,
        max: i32,
        value: i32,
    );
}

impl OnInitEnv for WinBudgetEnv<'_> {
    fn hidden_pause(&self) {
        ctx().simulator().hidden_pause();
    }
    fn create_content(&self, w: &SubBudgetWindow, clsid: u32, _iid: u32) -> bool {
        let Some(g) = av_win::com::create_window(clsid) else { return false };
        if av_win::controls::r#gen::as_win_gen(&*g).is_none() {
            return false;
        }
        *w.content_win_ref.borrow_mut() = Some(g);
        true
    }
    fn content_gen_set_flag(&self, w: &SubBudgetWindow, flag_bit: u32, on: bool) {
        win_gen(&w.content_win()).set_win_gen_flag(flag_bit, on);
    }
    fn content_set_flag(&self, w: &SubBudgetWindow, flag_bit: u32, on: bool) {
        w.content_win().set_flag(flag_bit, on);
    }
    fn content_set_id(&self, w: &SubBudgetWindow, id: u32) {
        w.content_win().set_id(id);
    }
    fn child_add_content(&self, w: &SubBudgetWindow) {
        self.win.child_add(&w.content_win());
    }
    fn buffer_area(&self, ty: u32, group: u32, instance: u32) -> (i32, i32) {
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(ty, group, instance, 1, false);
        let buf = sl.buffer.as_ref().expect("cSLBuffer without a buffer (the original reads +0x68 of null)");
        let area = buf.get_buffer_area();
        (area.right, area.bottom)
    }
    fn budget_groups(&self) -> Vec<BudgetSimulator_BudgetGroupInfo> {
        let city = ctx().city();
        let mut v = Vec::new();
        city.get_budget_simulator()
            .expect("GetBudgetSimulator null (the original does not test)")
            .get_all_groups(&mut v);
        v
    }
    fn departments_in_group(&self, id: u32) -> Vec<Rc<dyn DepartmentBudgetInterface>> {
        let city = ctx().city();
        let mut v = Vec::new();
        city.get_budget_simulator()
            .expect("GetBudgetSimulator null (the original does not test)")
            .get_department_budgets_in_group(id, &mut v);
        v
    }
    fn init_ordinance(&self, w: &SubBudgetWindow) {
        w.init_ordinance_budget(self.win);
    }
    fn init_neighbor(&self, w: &SubBudgetWindow) {
        w.init_neighbor_budget(self.win);
    }
    fn init_individual(&self, w: &SubBudgetWindow) {
        w.init_individual_budget(self.win);
    }
    fn set_window_department(&self, w: &SubBudgetWindow, id: u32, dept: &Rc<dyn DepartmentBudgetInterface>) {
        w.set_window_department(&**self.win, id, Some(dept));
    }
    fn add_slider_win(
        &self,
        w: &SubBudgetWindow,
        id: u32,
        x: u32,
        y: u32,
        width: u32,
        dir: i32,
        min: i32,
        max: i32,
        value: i32,
    ) {
        w.add_slider(&**self.win, id, x, y, width, dir, min, max, value);
    }
}

impl SubBudgetWindow {
    /// Handles initialisation with the actual window.
    pub fn on_init(&self, win: Option<&WinRef>) -> bool {
        let Some(win) = win else { return false };
        self.on_init_with(&WinBudgetEnv { win })
    }

    /// Runs only once. Pauses the simulator, sets up the headers (monthly or annual, depending on the period flag), and attaches the content window as a child of the window. Ordinance and neighbour budgets go to their own initialisers, and the individual budget window to its initialiser. Otherwise builds the department lists: counts income and expense rows, keeps each department's funding, and if there are no rows sets the window to its empty state. Otherwise sets up the big window for up to 9 income and 9 expense rows, the title, each row's text, value and third column, the sliders and maximum markers of expenses, the totals, buttons 103 and 109, and arrows 1105 to 1108. Returns true.
    pub fn on_init_with(&self, env: &dyn OnInitEnv) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        env.hidden_pause();
        // The window-metrics call is skipped, since its return value is never used.
        let (heads, mult) =
            if self.yearly_mode() == 0 { (ON_INIT_HEADERS_MONTHLY, 1) } else { (ON_INIT_HEADERS_YEARLY, 12) };
        for (dst, inst) in [&self.str_130, &self.str_158, &self.str_180, &self.str_1a8].into_iter().zip(heads) {
            *dst.borrow_mut() = env.sl_string(ON_INIT_TEXT_GROUP, inst);
        }
        self.put_value_multiplier(mult);
        if env.create_content(self, ON_INIT_GEN_CLSID, ON_INIT_GEN_IID) {
            for (flag, on) in [
                (1, false),
                (2, false),
                (0x1_0000, false),
                (32, false),
                (64, false),
                (4096, true),
                (8192, true),
                (16384, true),
            ] {
                env.content_gen_set_flag(self, flag, on);
            }
            for (flag, on) in [
                (av_win::flags::MOVEABLE, true),
                (av_win::flags::PRIVATE_BUFFER, true),
                (av_win::flags::IGNORE_MOUSE, false),
                (av_win::flags::SORTABLE, false),
                (av_win::flags::ACCEPT_FOCUS, false),
                (av_win::flags::ALPHA_BLEND, true),
            ] {
                env.content_set_flag(self, flag, on);
            }
            env.content_set_id(self, ON_INIT_CONTENT_ID);
            env.child_add_content(self);
        }
        match self.group_id() {
            1 => {
                self.on_init_area(env, ON_INIT_AREA_ORDINANCE);
                env.init_ordinance(self);
                self.put_initialized(1);
            }
            2 => {
                self.on_init_area(env, ON_INIT_AREA_DEFAULT);
                env.init_neighbor(self);
                self.put_initialized(1);
            }
            _ if self.department_id() == 0 => self.on_init_lists(env),
            _ => env.init_individual(self),
        }
        true
    }

    /// Stores the area's right edge as the width and half its bottom edge as the height, using signed division.
    fn on_init_area(&self, env: &dyn OnInitEnv, instance: u32) {
        let (right, bottom) = env.buffer_area(BITMAP_TYPE, BITMAP_GROUP, instance);
        self.put_total_width(right.cast_unsigned());
        self.put_row_height((bottom / 2).cast_unsigned());
    }

    /// The maximum marker and the slider of an expense row, and the `SliderInfo` entries in
    /// `sliders`.
    fn on_init_slider(
        &self,
        env: &dyn OnInitEnv,
        dept: &Rc<dyn DepartmentBudgetInterface>,
        max_id: u32,
        slider_id: u32,
    ) {
        let max = dept.get_max_allowed_funding_percentage().0;
        let x = 11000.0f32 / (max * 100.0f32) + 260.0f32 + -12.0f32;
        env.add_bitmap(self, ON_INIT_MAX_IMAGE, cvttss2si64(x).trunc::<u32>(), self.expense_list_top(), max_id);
        let y = self.expense_list_top();
        let max = dept.get_max_allowed_funding_percentage().0;
        let cur = dept.get_funding_percentage().0;
        env.add_slider_win(
            self,
            slider_id,
            260,
            y,
            110,
            1,
            0,
            cvttss2si32(max * 100.0f32),
            cvttss2si32(cur * 100.0f32),
        );
        self.sliders.borrow_mut().push(SliderInfo { id: slider_id, dept: Some(dept.clone()) });
    }

    fn add_f100(&self, v: i64) {
        self.put_total((self.total().cast_signed()).wrapping_add(v).cast_unsigned());
    }

    /// Body of `on_init` for the budget lists.
    fn on_init_lists(&self, env: &dyn OnInitEnv) {
        let groups = env.budget_groups();
        let group = self.group_id();
        let gi = groups.iter().position(|g| g.id.cast_signed() == group).unwrap_or(0);
        // Unlike the original game, this panics when the groups list is empty;
        // the original reads the first entry past the end of the list.
        let g = groups.get(gi).expect("GetAllGroups empty (the original reads outside the vector)");
        let title = EngineString::from_str(g.name.as_str());
        let depts = env.departments_in_group(g.id);
        {
            let mut v = self.budget_restore.borrow_mut();
            while v.pop().is_some() {}
        }
        let skip_empty = GROUPS_SKIP_EMPTY_DEPARTMENT.contains(&group);
        let mut items: Vec<Rc<dyn LineItemInterface>> = Vec::new();
        for dept in &depts {
            dept.get_all_line_items(&mut items);
            let funding = dept.get_funding_percentage();
            self.budget_restore.borrow_mut().push(BudgetRestoreInfo { funding, dept: Some(dept.clone()) });
            let (mut income_seen, mut expense_seen) = (false, false);
            for item in &items {
                if item.get_type().0 == 1 {
                    if !income_seen {
                        if !skip_empty || dept.get_total_income() != 0 {
                            self.put_income_row_count(self.income_row_count().wrapping_add(1));
                        }
                        income_seen = true;
                    }
                    if item.get_display_flags() & 1 != 0
                        && ((item.get_id().cast_unsigned()) < 101 || item.get_income() != 0)
                    {
                        self.put_income_row_count(self.income_row_count().wrapping_add(1));
                    }
                } else {
                    if !expense_seen {
                        if !skip_empty || dept.get_ideal_monthly_funding() != 0 {
                            self.put_expense_row_count(self.expense_row_count().wrapping_add(1));
                        }
                        expense_seen = true;
                    }
                    if item.get_display_flags() & 1 != 0
                        && ((item.get_id().cast_unsigned()) < 101 || item.get_full_expenses() != 0)
                    {
                        self.put_expense_row_count(self.expense_row_count().wrapping_add(1));
                    }
                }
            }
            items.clear();
        }
        self.on_init_area(env, ON_INIT_AREA_DEFAULT);
        let (f200, f204) = (self.income_row_count(), self.expense_row_count());
        if f200 | f204 == 0 {
            let text = env.sl_string(ON_INIT_TEXT_GROUP, ON_INIT_EMPTY_TEXT);
            env.set_empty_window(self, &title, &text);
            self.put_initialized(1);
            return;
        }
        let n_income = f200.min(9);
        let n_expense = f204.min(9);
        env.setup_window_big(self, n_income, n_expense);
        let top_income = self.income_list_top();
        let top_expense = self.expense_list_top();
        {
            let mut v = self.sliders.borrow_mut();
            while v.pop().is_some() {}
        }
        let mult = self.value_multiplier().cast_signed();
        let font_dept = FONT_DEPARTMENT_ROW.cast_unsigned();
        let font_item = FONT_ITEM_ROW.cast_unsigned();
        let value_x = self.total_width().wrapping_sub(38).cast_signed();
        env.add_text(self, ON_INIT_TITLE_ID, 20, 8, title.as_str(), 0, ON_INIT_TITLE_FONT, 68, 85, 102);
        // The local Strings (l448, l568, l528) persist across iterations, as in the original.
        let mut dept_name = EngineString::new();
        let mut income_name = EngineString::new();
        let mut expense_name = EngineString::new();

        let next_id = if f200 == 0 {
            INCOME_NO_LIST_ID
        } else {
            let y = self.income_list_top().wrapping_sub(self.row_height()).cast_signed();
            env.add_text(
                self,
                ON_INIT_TITLE_ID + 1,
                18,
                y,
                self.str_130.borrow().as_str(),
                0,
                ON_INIT_HEADER_FONT,
                68,
                85,
                102,
            );
            env.add_text(
                self,
                ON_INIT_TITLE_ID + 2,
                value_x,
                y,
                self.str_158.borrow().as_str(),
                6,
                ON_INIT_HEADER_FONT,
                68,
                85,
                102,
            );
            self.put_total(0);
            let mut id = INCOME_FIRST_TEXT_ID;
            let mut rows: u32 = 0;
            for dept in &depts {
                dept.get_all_line_items(&mut items);
                let mut done = false;
                for item in &items {
                    if item.get_type().0 != 1 {
                        continue;
                    }
                    if !done {
                        if rows > MAX_VISIBLE_ROW {
                            // Known bug kept: `done` never changes, so each following income item adds the total again.
                            self.add_f100(dept.get_total_income().wrapping_mul(mult));
                            continue;
                        }
                        if !skip_empty || dept.get_total_income() != 0 {
                            dept.get_department_name(&mut dept_name);
                            env.add_text(
                                self,
                                id,
                                48,
                                self.income_list_top().cast_signed(),
                                dept_name.as_str(),
                                0,
                                font_dept,
                                68,
                                85,
                                102,
                            );
                            let money = env.make_money_string(dept.get_total_income().wrapping_mul(mult));
                            self.add_f100(dept.get_total_income().wrapping_mul(mult));
                            env.add_text(
                                self,
                                id + 1,
                                value_x,
                                self.income_list_top().cast_signed(),
                                money.as_str(),
                                6,
                                font_dept,
                                0,
                                102,
                                0,
                            );
                            // Known bug kept: the third revenue column is placed at the expense row's y position.
                            env.add_text(
                                self,
                                id + 2,
                                258,
                                self.expense_list_top().cast_signed(),
                                "",
                                0,
                                font_item,
                                68,
                                85,
                                102,
                            );
                            env.content_child_set_flag(self, id + 2, av_win::flags::VISIBLE, false);
                            id += 3;
                            self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
                            rows += 1;
                            done = true;
                        }
                    }
                    if rows > MAX_VISIBLE_ROW {
                        continue;
                    }
                    let flags = if (item.get_id().cast_unsigned()) >= 101 {
                        if item.get_income() == 0 {
                            continue;
                        }
                        item.get_display_flags()
                    } else {
                        item.get_display_flags()
                    };
                    if flags & 1 != 0 {
                        item.get_name(&mut income_name);
                        env.add_text(
                            self,
                            id,
                            48,
                            self.income_list_top().cast_signed(),
                            income_name.as_str(),
                            0,
                            font_item,
                            68,
                            85,
                            102,
                        );
                        let money = env.make_money_string(item.get_income().wrapping_mul(mult));
                        env.add_text(
                            self,
                            id + 1,
                            value_x,
                            self.income_list_top().cast_signed(),
                            money.as_str(),
                            6,
                            font_item,
                            0,
                            102,
                            0,
                        );
                        // Formats the value as a 32-bit integer, keeping only the low 32 bits.
                        let third = format!("{}", item.get_secondary_info_field().trunc::<i32>());
                        env.add_text(
                            self,
                            id + 2,
                            258,
                            self.expense_list_top().cast_signed(),
                            &third,
                            0,
                            font_item,
                            68,
                            85,
                            102,
                        );
                        let on = item.get_display_flags() & 2 != 0;
                        env.content_child_set_flag(self, id + 2, av_win::flags::VISIBLE, on);
                        id += 3;
                        self.put_income_list_top(self.income_list_top().wrapping_add(self.row_height()));
                        rows += 1;
                    }
                }
                items.clear();
            }
            if n_income & 1 == 0 {
                self.put_income_list_top(self.row_height().wrapping_add(self.income_list_top()));
            }
            env.add_text(
                self,
                id,
                250,
                self.income_list_top().cast_signed(),
                self.str_1d0.borrow().as_str(),
                0,
                ON_INIT_HEADER_FONT,
                68,
                85,
                102,
            );
            let total = env.make_money_string(self.total().cast_signed());
            env.add_text(
                self,
                id + 1,
                value_x,
                self.income_list_top().cast_signed(),
                total.as_str(),
                6,
                ON_INIT_HEADER_FONT,
                0,
                102,
                0,
            );
            id + 2
        };

        if f204 != 0 {
            let y = self.expense_list_top().wrapping_sub(self.row_height()).cast_signed();
            env.add_text(self, next_id, 18, y, self.str_180.borrow().as_str(), 0, ON_INIT_HEADER_FONT, 68, 85, 102);
            env.add_text(
                self,
                next_id + 1,
                value_x,
                y,
                self.str_1a8.borrow().as_str(),
                6,
                ON_INIT_HEADER_FONT,
                68,
                85,
                102,
            );
            let mut id = next_id + 2;
            self.put_total(0);
            let mut slider_id = EXPENSE_FIRST_SLIDER_ID;
            let mut max_id = EXPENSE_FIRST_MAX_ID;
            let mut local_id = EXPENSE_FIRST_LOCAL_ID;
            let mut rows: u32 = 0;
            for dept in &depts {
                dept.get_all_line_items(&mut items);
                let mut done = false;
                for item in &items {
                    if item.get_type().0 != 0 {
                        continue;
                    }
                    if !done {
                        done = true;
                        if rows > MAX_VISIBLE_ROW {
                            self.add_f100(dept.get_total_expenses().wrapping_mul(mult));
                            continue;
                        }
                        if !skip_empty || dept.get_ideal_monthly_funding() != 0 {
                            let y = self.expense_list_top();
                            dept.get_department_name(&mut dept_name);
                            env.add_image_button2(self, local_id, 18, y.cast_signed(), ON_INIT_LOCAL_IMAGE, 0, false);
                            env.set_window_department(self, local_id, dept);
                            env.add_text(self, id, 48, y.cast_signed(), dept_name.as_str(), 0, font_dept, 68, 85, 102);
                            let money = env.make_money_string(dept.get_total_expenses().wrapping_mul(mult));
                            self.add_f100(dept.get_total_expenses().wrapping_mul(mult));
                            env.add_text(
                                self,
                                id + 1,
                                value_x,
                                y.cast_signed(),
                                money.as_str(),
                                6,
                                font_dept,
                                119,
                                0,
                                0,
                            );
                            env.add_text(
                                self,
                                id + 2,
                                258,
                                self.expense_list_top().cast_signed(),
                                "",
                                0,
                                font_item,
                                68,
                                85,
                                102,
                            );
                            env.content_child_set_flag(self, id + 2, av_win::flags::VISIBLE, false);
                            self.on_init_slider(env, dept, max_id, slider_id);
                            let on = !dept.get_is_fixed_funding();
                            env.child_set_flag(max_id, av_win::flags::VISIBLE, on);
                            env.child_set_flag(slider_id, av_win::flags::VISIBLE, on);
                            let local = match local_funding_purpose(dept.get_department_id()) {
                                Some(p) => dept.has_locally_funded_items_by_purpose(p),
                                None => false,
                            };
                            env.child_set_flag(local_id, av_win::flags::VISIBLE, local);
                            self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
                            id += 3;
                            rows += 1;
                            local_id += 1;
                            slider_id += 1;
                            max_id += 1;
                        }
                    }
                    if rows > MAX_VISIBLE_ROW {
                        continue;
                    }
                    let flags = if (item.get_id().cast_unsigned()) >= 101 {
                        if item.get_full_expenses() == 0 {
                            continue;
                        }
                        item.get_display_flags()
                    } else {
                        item.get_display_flags()
                    };
                    if flags & 1 != 0 {
                        let y = self.expense_list_top();
                        item.get_name(&mut expense_name);
                        env.add_image_button2(self, local_id, 18, y.cast_signed(), ON_INIT_LOCAL_IMAGE, 0, false);
                        env.set_window_department(self, local_id, dept);
                        env.add_text(self, id, 48, y.cast_signed(), expense_name.as_str(), 0, font_item, 68, 85, 102);
                        let money = env.make_money_string(item.get_current_expenses().wrapping_mul(mult));
                        env.add_text(self, id + 1, value_x, y.cast_signed(), money.as_str(), 6, font_item, 119, 0, 0);
                        let third = format!("{}", item.get_secondary_info_field().trunc::<i32>());
                        env.add_text(self, id + 2, 258, y.cast_signed(), &third, 0, font_item, 68, 85, 102);
                        let on = item.get_display_flags() & 2 != 0;
                        env.content_child_set_flag(self, id + 2, av_win::flags::VISIBLE, on);
                        self.on_init_slider(env, dept, max_id, slider_id);
                        env.child_set_flag(max_id, av_win::flags::VISIBLE, false);
                        env.child_set_flag(slider_id, av_win::flags::VISIBLE, false);
                        env.child_set_flag(local_id, av_win::flags::VISIBLE, false);
                        self.put_expense_list_top(self.expense_list_top().wrapping_add(self.row_height()));
                        id += 3;
                        rows += 1;
                        local_id += 1;
                        slider_id += 1;
                        max_id += 1;
                    }
                }
                items.clear();
            }
            if n_expense & 1 == 0 {
                self.put_expense_list_top(self.row_height().wrapping_add(self.expense_list_top()));
            }
            env.add_text(
                self,
                id,
                250,
                self.expense_list_top().cast_signed(),
                self.str_1d0.borrow().as_str(),
                0,
                ON_INIT_HEADER_FONT,
                68,
                85,
                102,
            );
            let total = env.make_money_string(self.total().cast_signed());
            env.add_text(
                self,
                id + 1,
                value_x,
                self.expense_list_top().cast_signed(),
                total.as_str(),
                6,
                ON_INIT_HEADER_FONT,
                119,
                0,
                0,
            );
        }

        let bottom = (self.total_height().cast_signed()).wrapping_sub(40);
        env.add_image_button2(self, 103, 14, bottom, ON_INIT_WIDE_BUTTON_IMAGE, 0, true);
        env.child_set_size(103, 180, 30);
        env.child_set_size(359, 180, 30);
        let cap = env.sl_string(ON_INIT_BUTTON_103_CAPTION.0, ON_INIT_BUTTON_103_CAPTION.1);
        env.child_set_caption(103, cap.as_str());
        env.child_set_notification_target(103);
        let bottom = (self.total_height().cast_signed()).wrapping_sub(40);
        env.add_image_button2(
            self,
            109,
            self.total_width().wrapping_sub(195).cast_signed(),
            bottom,
            ON_INIT_WIDE_BUTTON_IMAGE,
            0,
            true,
        );
        env.child_set_size(109, 180, 30);
        env.child_set_size(365, 180, 30);
        let cap = env.sl_string(ON_INIT_BUTTON_109_CAPTION.0, ON_INIT_BUTTON_109_CAPTION.1);
        env.child_set_caption(109, cap.as_str());
        env.child_set_notification_target(109);
        let arrow_x = self.total_width().wrapping_sub(33).cast_signed();
        for (up, down, top) in [(1105, 1106, top_income), (1107, 1108, top_expense)] {
            let y = top.wrapping_add(4);
            env.add_image_button2(self, up, arrow_x, y.cast_signed(), ON_INIT_SCROLL_UP_IMAGE, 0, false);
            env.child_set_notification_target(up);
            let arrow_x = self.total_width().wrapping_sub(33).cast_signed();
            let y = y.wrapping_add(self.row_height().wrapping_mul(8));
            env.add_image_button2(self, down, arrow_x, y.cast_signed(), ON_INIT_SCROLL_DOWN_IMAGE, 0, false);
            env.child_set_notification_target(down);
        }
        env.child_set_flag(1105, av_win::flags::VISIBLE, false);
        if self.income_row_count() <= 9 {
            env.child_set_flag(1106, av_win::flags::VISIBLE, false);
        }
        env.child_set_flag(1107, av_win::flags::VISIBLE, false);
        if self.expense_row_count() <= 9 {
            env.child_set_flag(1108, av_win::flags::VISIBLE, false);
        }
        self.put_initialized(1);
    }
}

// R-O0-02e: covers the ordinance budget update, the individual budget window, the window message dispatch and button activation.

/// IID of WinBtnInterface in the children's the interface lookup (updateOrdinanceBudget and
/// `on_button_activated`: `movl $0x8810, %esi`).
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_WIN_BTN_QI: u32 = 0x8810;
/// First ID of the texts for the income rows. Without income rows, the expense texts count from 0xabcde01 + 2.
const ORD_INCOME_FIRST_TEXT: u32 = 0x0abc_de03;
const ORD_NO_INCOME_TEXT: u32 = 0x0abc_de01;

/// What updateOrdinanceBudget asks for beyond [`InitBudgetEnv`]. [`WinBudgetEnv`] is the
/// game path.
pub trait UpdateOrdinanceEnv: InitBudgetEnv {
    /// Finds child `id` of the content window (`content_win_ref`) recursively and sets its caption
    /// to `text`. The original does not check that the child was found.
    fn ord_content_set_caption(&self, w: &SubBudgetWindow, id: u32, text: &str);
    /// Finds child `id` of the content window (`content_win_ref`) recursively and looks it up as a
    /// text window. If that succeeds, sets its caption to the result of `text()`, then releases it.
    /// `text` is only called if the lookup succeeds (the expense row's `GetName` comes after the
    /// lookup).
    fn ord_content_text_set_caption(&self, w: &SubBudgetWindow, id: u32, text: &dyn Fn() -> EngineString);
    /// Finds child `id` of the window recursively and looks it up as a button.
    /// If that succeeds, sets it checked to `on`, then releases it.
    /// Returns whether the lookup succeeded.
    fn ord_child_set_checked(&self, id: u32, on: bool) -> bool;
}

impl UpdateOrdinanceEnv for WinBudgetEnv<'_> {
    fn ord_content_set_caption(&self, w: &SubBudgetWindow, id: u32, text: &str) {
        set_child_caption(&*w.content_win(), id, text);
    }
    fn ord_content_text_set_caption(&self, w: &SubBudgetWindow, id: u32, text: &dyn Fn() -> EngineString) {
        let child = w.content_win().get_child_window_from_id_recursive(id);
        let child = child.expect("GetChildWindowFromIDRecursive null (the original does not test)");
        if let Some(t) = as_text(&*child) {
            t.set_caption(text().as_str());
        }
    }
    fn ord_child_set_checked(&self, id: u32, on: bool) -> bool {
        let child = self.child(id);
        match as_btn(&*child) {
            Some(b) => {
                b.set_checked(on);
                true
            }
            None => false,
        }
    }
}

/// The IDs that the two lists of updateOrdinanceBudget share: the next text (in the content
/// area) and the switch-on buttons (300..) and information buttons (500..).
struct OrdinanceUpdateIds {
    text: u32,
    toggle: u32,
    info: u32,
}

impl SubBudgetWindow {
    /// Refreshes the ordinance budget window from the ordinance simulator.
    pub fn update_ordinance_budget(&self, win: &WinRef) {
        let sim = ctx().ordinance_sim();
        self.update_ordinance_budget_with(&*sim, &WinBudgetEnv { win });
    }

    /// Re-reads the ordinance IDs, empties the list and rewrites the rows created at init, from the income and expense scroll positions: name, value (multiplied by the item's multiplier and its new state), and the checked state of the switch-on button. With more than 8 ordinances on a side, the leftover row is erased and its buttons hidden, or the last buttons reappear. Totals go to the totals text and the next text, and each row adds to the income or expense total.
    /// Known bug kept: expense rows only add to the total, and only swap the value's text, if the button's interface query succeeds.
    pub fn update_ordinance_budget_with(&self, sim: &dyn OrdinanceSimulatorInterface, env: &dyn UpdateOrdinanceEnv) {
        // l208: the EngineString reused between the rows (the previous row's value stays in it).
        let mut l208 = EngineString::new();
        {
            let mut ids = self.ordinance_ids.borrow_mut();
            let mut n = self.ordinance_count();
            sim.get_ordinance_available_array(&mut ids, &mut n);
            self.put_ordinance_count(n);
        }
        let ids = self.ordinance_ids.borrow().clone();
        self.vector_d8.borrow_mut().clear();
        let mut next = OrdinanceUpdateIds { text: ORD_NO_INCOME_TEXT, toggle: 300, info: 500 };
        if self.income_row_count() != 0 {
            self.put_total(0);
            next.text = ORD_INCOME_FIRST_TEXT;
            self.update_ordinance_side(sim, &ids, env, true, &mut next, &mut l208);
            l208 = env.make_money_string(self.total().cast_signed());
            env.ord_content_text_set_caption(self, next.text + 1, &|| EngineString::from_str(l208.as_str()));
            next.text += 2;
        }
        if self.expense_row_count() != 0 {
            self.put_total(0);
            next.text += 2;
            self.update_ordinance_side(sim, &ids, env, false, &mut next, &mut l208);
            l208 = env.make_money_string(self.total().cast_signed());
            env.ord_content_text_set_caption(self, next.text + 1, &|| EngineString::from_str(l208.as_str()));
        }
    }

    /// One of the two row loops (income or expense) of the ordinance update, plus the fix-up of the leftover row when `count > 8`.
    fn update_ordinance_side(
        &self,
        sim: &dyn OrdinanceSimulatorInterface,
        ids: &[u32],
        env: &dyn UpdateOrdinanceEnv,
        income: bool,
        next: &mut OrdinanceUpdateIds,
        l208: &mut EngineString,
    ) {
        let ord =
            |i: usize| sim.get_ordinance_by_id(ids[i]).expect("GetOrdinanceByID null (the original does not test)");
        let scroll = if income { self.income_scroll() } else { self.expense_scroll() };
        let y_get = || if income { self.income_list_top() } else { self.expense_list_top() };
        let y_put = |v: u32| if income { self.put_income_list_top(v) } else { self.put_expense_list_top(v) };
        let mut shown: u32 = 0;
        let mut seen: u32 = 0;
        let mut i = 0usize;
        while (i.trunc::<u32>()) < self.ordinance_count() {
            let value = ord(i).get_current_monthly_income();
            if ord(i).is_income_ordinance() == income {
                let on = self.ordinance_on.borrow()[i][1] != 0;
                let mult = self.value_multiplier().cast_signed();
                if shown <= MAX_VISIBLE_ROW && seen >= scroll {
                    if income {
                        let name = ord(i).get_name();
                        env.ord_content_set_caption(self, next.text, name.as_str());
                        if on {
                            *l208 = env.make_money_string(value.wrapping_mul(mult));
                            self.put_total(
                                (self.total().cast_signed()).wrapping_add(mult.wrapping_mul(value)).cast_unsigned(),
                            );
                            env.ord_child_set_checked(next.toggle, true);
                        } else {
                            *l208 = EngineString::new();
                            env.ord_child_set_checked(next.toggle, false);
                        }
                        env.ord_content_set_caption(self, next.text + 1, l208.as_str());
                    } else {
                        env.ord_content_text_set_caption(self, next.text, &|| ord(i).get_name());
                        // The original does the QI, then the value and the SetChecked: the
                        // MakeMoneyString has no effect outside l208.
                        if env.ord_child_set_checked(next.toggle, on) {
                            if on {
                                let neg = value.wrapping_neg();
                                *l208 = env.make_money_string(mult.wrapping_mul(neg));
                                self.put_total(
                                    (self.total().cast_signed()).wrapping_add(neg.wrapping_mul(mult)).cast_unsigned(),
                                );
                            } else {
                                *l208 = EngineString::new();
                            }
                        }
                        let text = EngineString::from_str(l208.as_str());
                        env.ord_content_text_set_caption(self, next.text + 1, &|| {
                            EngineString::from_str(text.as_str())
                        });
                    }
                    self.vector_d8.borrow_mut().push(i.trunc::<u32>());
                    next.text += 2;
                    next.toggle += 1;
                    next.info += 1;
                    y_put(y_get().wrapping_add(self.row_height()));
                } else if on {
                    let f = self.total().cast_signed();
                    let d = if income { mult.wrapping_mul(value) } else { value.wrapping_mul(mult) };
                    self.put_total((if income { f.wrapping_add(d) } else { f.wrapping_sub(d) }).cast_unsigned());
                }
                if shown <= MAX_VISIBLE_ROW {
                    shown += u32::from(seen >= scroll);
                }
                seen = seen.wrapping_add(1);
            }
            i += 1;
        }
        let count = if income { self.income_row_count() } else { self.expense_row_count() };
        if count > MAX_VISIBLE_ROW {
            if shown <= MAX_VISIBLE_ROW {
                env.ord_content_set_caption(self, next.text, "");
                env.ord_content_set_caption(self, next.text + 1, "");
                env.child_set_flag(next.toggle, av_win::flags::VISIBLE, false);
                env.child_set_flag(next.info, av_win::flags::VISIBLE, false);
                next.text += 2;
                next.toggle += 1;
                next.info += 1;
            } else {
                env.child_set_flag(next.toggle - 1, av_win::flags::VISIBLE, true);
                env.child_set_flag(next.info - 1, av_win::flags::VISIBLE, true);
            }
        }
    }
}

/// Exit code of `end_dialog` of the close buttons (`on_button_activated` / `DoWinMsg`:
/// `movl $0x42b7c353, %edx`).
const END_DIALOG_CODE: u32 = 0x42b7_c353;
/// Window messages handled here: the content window's Init and Shutdown, which must be the codes windows really send (an earlier wrong value meant `on_init` never built the window), plus key and notification messages.
const MSG_ON_INIT: u32 = av_win::controls::r#gen::msg_type::INIT;
const MSG_ON_SHUTDOWN: u32 = av_win::controls::r#gen::msg_type::SHUTDOWN;
const MSG_KEY: u32 = 5;
const MSG_NOTIFY: u32 = 3;
/// Notifications (parameter 1 of type 3): combo, button and slider.
const NOTIFY_COMBO: u64 = 0xe871_1255;
const NOTIFY_BUTTON: u64 = 0x2872_59f6;
const NOTIFY_SLIDER: u64 = 0x8871_13a4;
/// IIDs requested in `DoWinMsg`: WinComboInterface (the interface lookup) and WinSliderInterface (`GetChildAsRecursive`).
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_WIN_COMBO_QI: u32 = 0x412c_e496;
/// Captions of item 0 of the agreement combo (DoWinMsg): canceled / active.
const COMBO_CANCELLED_TEXT: (u32, u32) = (0x6a3f_f01c, 0xca57_8e40);
const COMBO_ACTIVE_TEXT: (u32, u32) = (0x6a3f_f01c, 0x2a57_94a0);
/// ID ranges of `on_button_activated`: department buttons (0xabce6xx) and individual item
/// buttons (0xabcdexx).
const DEPARTMENT_BUTTON_BASE: u32 = 0x0abc_e600;
const INDIV_ITEM_BUTTON_BASE: u32 = 0x0abc_de00;
/// Item of the individual funding slider above this is the second level (`DoWinMsg`:
/// `cmpl $0xabce5ff`).
const INDIV_SECOND_LEVEL_FIRST: u64 = 0x0abc_e600;

thread_local! {
    /// Re-entrancy guard for the window message handler.
    static SLIDER_REENTRANCY: Cell<bool> = const { Cell::new(false) };
}

impl SubBudgetWindow {
    /// If no window is already held in the slot, creates one for this department and, if creation succeeds, shows it, brings it to the front, sets the `0x100`, `0x1000`, `0x2000` and `0x4000` window flags, and runs it as a modal window. Afterwards the window is destroyed and the slot is released.
    pub fn do_individual_budget_window(&self, dept_id: u32) {
        if self.individual_window.borrow().is_some() {
            return;
        }
        let sub = SubBudgetWindow::new();
        *self.individual_window.borrow_mut() = Some(sub.clone());
        let mut win: Option<WinRef> = None;
        let proc_: Rc<dyn av_win::win::WinProcInterface> = sub.clone();
        if sub.create_sub_budget_window(&mut win, 0, self.yearly_mode().cast_unsigned(), dept_id, Some(proc_)) {
            let w = win.expect("CreateSubBudgetWindow without window");
            w.show_window();
            w.set_flag(0x800, true);
            w.pull_to_front();
            w.set_flag(0x800, false);
            w.set_flag(0x100, true);
            if let Some(g) = av_win::controls::r#gen::as_win_gen(&*w) {
                g.set_win_gen_flag(0x1000, true);
                g.set_win_gen_flag(0x2000, true);
                g.set_win_gen_flag(0x4000, true);
            }
            let wm = av_win::services::wm().expect("RZ::WM() null (the original does not test)");
            wm.do_modal_win(&w);
        }
        sub.destroy_sub_budget_window();
        self.individual_window.borrow_mut().take();
    }

    /// Takes the information window (`empty_background_win`) out of `win` and releases it.
    /// The original calls the remove even when the field is null (in the cases 104/900 of
    /// `on_button_activated`); this port skips the call, since removing a null child does nothing.
    fn remove_info_window(&self, win: &WinRef) {
        let f20 = self.empty_background_win.borrow_mut().take();
        if let Some(f20) = f20 {
            win.child_remove(&f20);
        }
    }

    /// Hides or shows child `id` of the window, found recursively.
    /// The original does not check that the child was found.
    fn win_child_visible(win: &WinRef, id: u32, on: bool) {
        let child = win.get_child_window_from_id_recursive(id);
        child
            .expect("GetChildWindowFromIDRecursive null (the original does not test)")
            .set_flag(av_win::flags::VISIBLE, on);
    }

    /// Returns `0` for unhandled buttons. On the close buttons it returns the button id with its low byte set to `1`.
    pub fn on_button_activated(&self, win: &WinRef, id: u32) -> u32 {
        let close = |this: &Self| {
            this.end_dialog(Some(&**win), END_DIALOG_CODE);
            (id & 0xffff_ff00) | 1
        };
        // Takes the information window (`empty_background_win`) out and closes.
        let remove_and_close = |this: &Self| {
            this.remove_info_window(win);
            this.end_dialog(Some(&**win), END_DIALOG_CODE);
            0
        };
        match id {
            205 => {
                let sim = ctx().ordinance_sim();
                let mut i = 0usize;
                while (i.trunc::<u32>()) < self.ordinance_count() {
                    let [start, now] = self.ordinance_on.borrow()[i];
                    if now != start {
                        let oid = self.ordinance_ids.borrow()[i];
                        sim.set_ordinance_on(oid, now != 0);
                    }
                    i += 1;
                }
                remove_and_close(self)
            }
            206 => remove_and_close(self),
            207 => {
                self.restore_deals();
                remove_and_close(self)
            }
            109 => {
                self.restore_start_settings(None);
                close(self)
            }
            204 | 103 | 901 | END_DIALOG_CODE => close(self),
            104 | 900 => {
                self.remove_info_window(win);
                0
            }
            1105 | 1106 => {
                if id == 1105 {
                    if self.income_scroll() == 0 {
                        Self::win_child_visible(win, 1105, false);
                    } else {
                        let v = self.income_scroll().wrapping_sub(2);
                        self.put_income_scroll(v);
                        if v == 0 {
                            Self::win_child_visible(win, 1105, false);
                        }
                    }
                    if self.income_scroll().wrapping_add(9) < self.income_row_count() {
                        Self::win_child_visible(win, 1106, true);
                    }
                } else {
                    let (s, n) = (self.income_scroll(), self.income_row_count());
                    if s.wrapping_add(9) < n {
                        self.put_income_scroll(s.wrapping_add(2));
                    }
                    if self.income_scroll().wrapping_add(9) >= n {
                        Self::win_child_visible(win, 1106, false);
                    }
                    Self::win_child_visible(win, 1105, true);
                }
                // L100347b0d
                match self.group_id() {
                    1 => self.update_ordinance_budget(win),
                    2 => self.update_neighbor_budget(win),
                    _ => {
                        self.update_values(win);
                    }
                }
                0
            }
            1107 | 1108 => {
                if id == 1107 {
                    if self.expense_scroll() == 0 {
                        Self::win_child_visible(win, 1107, false);
                    } else {
                        let v = self.expense_scroll().wrapping_sub(2);
                        self.put_expense_scroll(v);
                        if v == 0 {
                            Self::win_child_visible(win, 1107, false);
                        }
                    }
                    if self.expense_scroll().wrapping_add(9) < self.expense_row_count() {
                        Self::win_child_visible(win, 1108, true);
                    }
                } else {
                    let (s, n) = (self.expense_scroll(), self.expense_row_count());
                    if s.wrapping_add(9) < n {
                        self.put_expense_scroll(s.wrapping_add(2));
                    }
                    if self.expense_scroll().wrapping_add(9) >= n {
                        Self::win_child_visible(win, 1108, false);
                    }
                    Self::win_child_visible(win, 1107, true);
                }
                // L100347a67
                match self.group_id() {
                    2 => self.update_neighbor_budget(win),
                    1 => self.update_ordinance_budget(win),
                    _ if self.department_id() == 0 => {
                        self.update_values(win);
                    }
                    _ => self.update_individual_budget(win, false),
                }
                0
            }
            _ => self.on_other_button(win, id),
        }
    }

    /// Fallback for other button IDs: department IDs (0xabce6xx) open that department's individual budget window; individual item IDs (0xabcdexx) centre the camera on the item when one is set; IDs 300..499 read the ordinance's switch-on button, and IDs 500..699 open its information window.
    fn on_other_button(&self, win: &WinRef, id: u32) -> u32 {
        let base = id & 0xffff_ff00;
        if base == DEPARTMENT_BUTTON_BASE {
            if let Some(dept) = self.get_window_department(&**win, id) {
                self.do_individual_budget_window(dept.get_department_id().cast_unsigned());
            }
            return 0;
        }
        if base == INDIV_ITEM_BUTTON_BASE && self.department_id() != 0 {
            if let Some(item) = self.get_window_indiv_item(&**win, id) {
                // Queries the item as an occupant, gets its position and moves the camera's view target to that position. The renderer and camera are not null-checked.
                if let Some(occ) = item.as_occupant() {
                    let mut p = [0f32; 3];
                    occ.get_position(&mut p);
                    let r = ctx().renderer();
                    let cc = r.get_camera_control().expect("GetCameraControl null (the original does not test)");
                    cc.set_view_target_position(&Vector3 { x: p[0], y: p[1], z: p[2] });
                }
            }
            return 0;
        }
        let row = id.wrapping_sub(300);
        if row <= 199 {
            let idx = self.vector_d8.borrow()[row as usize] as usize;
            let child = win.get_child_window_from_id_recursive(id);
            let child = child.expect("GetChildWindowFromIDRecursive null (the original does not test)");
            if let Some(btn) = as_btn(&*child) {
                let checked = btn.is_checked();
                self.ordinance_on.borrow_mut()[idx][1] = u8::from(checked);
            }
            self.update_ordinance_budget(win);
            return 0;
        }
        let row = id.wrapping_sub(500);
        if row <= 199 {
            self.ordinance_info_window(win, id, row);
        }
        0
    }

    /// Builds the ordinance's information window for the given row: a background group containing an inner group with a buffer background, sized to the window width less 60 by 125 and placed at x 30, with y set to the child's top plus 256, clamped to the window height less 125. It shows the ordinance's name and description, with a background button (900) and a close button (104) that notify `win`.
    /// The child `id + 256` is only checked for existence; its top coordinate is read from the child itself.
    fn ordinance_info_window(&self, win: &WinRef, id: u32, row: u32) {
        self.remove_info_window(win);
        let idx = self.vector_d8.borrow()[row as usize] as usize;
        let Some(info_child) = win.get_child_window_from_id_recursive(id + 256) else { return };
        let top = info_child.get_t().cast_unsigned();
        let sim = ctx().ordinance_sim();
        let Some(g1) = create_win_gen() else { return };
        *self.empty_background_win.borrow_mut() = Some(g1.clone());
        let gen1 = win_gen(&g1);
        for (flag, on) in [
            (1, false),
            (2, false),
            (0x1_0000, false),
            (32, false),
            (64, false),
            (4096, true),
            (8192, true),
            (16384, true),
        ] {
            gen1.set_win_gen_flag(flag, on);
        }
        g1.set_flag(0x8000, false);
        g1.set_flag(0x1_0000, false);
        g1.set_flag(0x200000, false);
        g1.set_flag(0x800, true);
        g1.pull_to_front();
        g1.set_flag(0x800, false);
        g1.set_id(EMPTY_FRAME_ID);
        win.child_add(&g1);
        let g2 = create_win_gen();
        if let Some(g2) = &g2 {
            *self.empty_text_win.borrow_mut() = Some(g2.clone());
            let gen2 = win_gen(g2);
            for (flag, on) in [
                (1, false),
                (2, false),
                (0x1_0000, false),
                (32, false),
                (64, false),
                (4096, true),
                (8192, false),
                (16384, true),
            ] {
                gen2.set_win_gen_flag(flag, on);
            }
            g2.set_flag(4, true);
            g2.set_flag(0x8000, false);
            g2.set_flag(0x100, true);
            g2.set_flag(0x1_0000, true);
            g2.set_flag(0x200000, true);
            g2.set_flag(0x800, false);
            g2.set_id(EMPTY_TEXT_AREA_ID);
            g1.child_add(g2);
        }
        let (t, g, i) = EMPTY_BACKGROUND;
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, 1, false);
        // The original calls SetBackgroundBitmap on the second WinGen without testing the creation.
        let g2 = g2.expect("cGZWinGen of the text area");
        win_gen(&g2).set_background_bitmap_typed(2, sl.buffer.as_ref().map(graphic_buffer));
        let width = self.total_width().wrapping_sub(60);
        let text_area = self.empty_text_win.borrow().clone().expect("+0x28");
        g1.set_size(width.cast_signed(), 125);
        text_area.set_size(width.cast_signed(), 125);
        let y = top.min(self.total_height().wrapping_sub(125));
        g1.win_move_to(30, y.cast_signed());
        text_area.win_move_to(0, 0);
        let oid = self.ordinance_ids.borrow()[idx];
        let ord = || sim.get_ordinance_by_id(oid).expect("GetOrdinanceByID null (the original does not test)");
        let name = ord().get_name();
        self.add_text(&*text_area, EMPTY_TITLE_ID, 10, 5, name.as_str(), 0, EMPTY_TITLE_FONT, 68, 85, 102);
        let desc = ord().get_description();
        self.add_text(&*text_area, EMPTY_TEXT_ID, 15, 25, desc.as_str(), 99, EMPTY_TEXT_FONT, 68, 85, 102);
        self.add_image_button2(&*g1, 900, 0, 0, EMPTY_BG_BUTTON_IMAGE, 0, false);
        self.add_image_button2(
            &*g1,
            104,
            self.total_width().wrapping_sub(91).cast_signed(),
            11,
            EMPTY_CLOSE_BUTTON_IMAGE,
            0,
            false,
        );
        let child = |cid: u32| g1.get_child_window_from_id_recursive(cid).expect("GetChildWindowFromIDRecursive");
        child(900).set_size(width.cast_signed(), 125);
        child(900 + 256).set_size(width.cast_signed(), 125);
        child(900).set_notification_target(Some(win));
        child(104).set_notification_target(Some(win));
    }

    /// Window message handler: handles init and shutdown, closes on Esc (or on Enter/'s' when bit 4 of `p2` is set), and dispatches notifications (type 3) from the deal combo, the buttons and the funding slider.
    pub fn do_win_msg_impl(&self, win: &WinRef, msg_type: u32, p1: u64, p2: u64) -> bool {
        match msg_type {
            MSG_ON_SHUTDOWN => {
                self.on_shutdown(None);
                true
            }
            MSG_ON_INIT => self.on_init(Some(win)),
            MSG_KEY => {
                match p1 {
                    115 | 13 if p2 & 4 == 0 => return false,
                    115 | 13 | 27 => {}
                    _ => return false,
                }
                self.remove_info_window(win);
                self.end_dialog(Some(&**win), END_DIALOG_CODE);
                true
            }
            MSG_NOTIFY => match p1 {
                NOTIFY_COMBO => {
                    self.on_deal_combo(win, p2.trunc::<u32>());
                    self.update_neighbor_budget(win);
                    false
                }
                NOTIFY_BUTTON => self.on_button_activated(win, p2.trunc::<u32>()) != 0,
                NOTIFY_SLIDER => {
                    self.on_slider(win, p2);
                    false
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Looks up the slider by ID recursively. Unless this is a re-entrant call and no individual item is set, every matching slider info receives the slider value as a funding percentage (value × 0.01) and its values are refreshed. When an individual item is set, the item's funding level is set from the slider value, with the flag set when the ID is above 0xabce5ff, and the individual budget is updated.
    fn on_slider(&self, win: &WinRef, id: u64) {
        let Some(child) = win.get_child_as_recursive(id.trunc::<u32>(), IID_WIN_SLIDER) else { return };
        let Some(slider) = av_win::controls::slider::as_slider(&*child) else { return };
        if SLIDER_REENTRANCY.with(std::cell::Cell::get) {
            return;
        }
        SLIDER_REENTRANCY.with(|f| f.set(true));
        if self.department_id() == 0 {
            let mut k = 0usize;
            while k < self.sliders.borrow().len() {
                let info = self.sliders.borrow()[k].clone();
                if u64::from(info.id) == id {
                    let dept = info.dept.expect("SliderInfo without a department (the original does not test)");
                    // cvtsi2ss + mulss: float, as in the original.
                    let pct = Percentage(slider.get_value().to_f32_lossy() * 0.01f32);
                    dept.set_funding_percentage(&pct, 0);
                }
                k += 1;
            }
            self.update_values(win);
        } else if let Some(item) = self.get_window_indiv_item(&**win, id.trunc::<u32>()) {
            let v = slider.get_value().to_f32_lossy();
            self.set_occupant_funding_level(Some(&item), id >= INDIV_SECOND_LEVEL_FIRST, v);
            self.update_individual_budget(win, false);
        }
        SLIDER_REENTRANCY.with(|f| f.set(false));
    }

    /// For each deal info with this ID, takes the child as a combo box. Selecting entry 0 cancels the active deal (if its flag bit 2 is set) and replaces item 0 with the cancelled label. Any other selection, for a deal without the `0x100` flag, activates the deal if inactive and sets its amount to the increment times the selection, capped by the second increment when present. Item 0 then shows the active label.
    fn on_deal_combo(&self, win: &WinRef, id: u32) {
        let env_sl = |(g, i): (u32, u32)| {
            let sl = ::av_lib::sl_string::SLString::from_ids(g, i, true);
            EngineString::from_str(sl.string.as_str())
        };
        let mut k = 0usize;
        while k < self.combos.borrow().len() {
            let info = self.combos.borrow()[k].clone();
            k += 1;
            if info.id != id {
                continue;
            }
            let child = win.get_child_window_from_id_recursive(id);
            let child = child.expect("GetChildWindowFromIDRecursive null (the original does not test)");
            let Some(combo) = as_combo(&*child) else { continue };
            let sel = combo.get_selection();
            let deal = info.deal.clone().expect("ComboInfo without a deal (the original does not test)");
            if sel == 0 {
                if deal.get_flags() & 2 != 0 {
                    deal.cancel();
                    combo.remove_string_index(0);
                    combo.insert_string(env_sl(COMBO_CANCELLED_TEXT).as_str(), 0);
                    combo.set_selection(0, true);
                    deal.set_flags(1, true);
                }
                continue;
            }
            if deal.check_flags_or(0x100) {
                continue;
            }
            if deal.get_flags() & 2 == 0 {
                deal.activate();
            }
            let sel_u = sel.cast_unsigned();
            if deal.get_inc_amount2() == 0 {
                deal.set_amount((deal.get_inc_amount().cast_unsigned()).wrapping_mul(sel_u).cast_signed());
                combo.remove_string_index(0);
                combo.insert_string(env_sl(COMBO_ACTIVE_TEXT).as_str(), 0);
            } else if (deal.get_inc_amount().cast_unsigned()).wrapping_mul(sel_u) > deal.get_amount().cast_unsigned() {
                let a = deal.get_amount();
                let inc = deal.get_inc_amount();
                let a2 = deal.get_amount();
                let inc2 = deal.get_inc_amount2();
                let inc2b = deal.get_inc_amount2().cast_unsigned();
                let extra_steps = sel_u.wrapping_sub(a.wrapping_div(inc).cast_unsigned());
                let tier_steps = a2.wrapping_div(inc2).cast_unsigned();
                deal.set_amount(inc2b.wrapping_mul(extra_steps.wrapping_add(tier_steps)).cast_signed());
                combo.remove_string_index(0);
                combo.insert_string(env_sl(COMBO_ACTIVE_TEXT).as_str(), 0);
                deal.set_inc_amount(deal.get_inc_amount2());
            } else {
                deal.set_amount((deal.get_inc_amount().cast_unsigned()).wrapping_mul(sel_u).cast_signed());
                combo.remove_string_index(0);
                combo.insert_string(env_sl(COMBO_ACTIVE_TEXT).as_str(), 0);
            }
        }
    }
}

impl av_win::win::WinProcInterface for SubBudgetWindow {
    /// Reports support for the window-procedure and unknown interfaces.
    fn query_interface(&self, iid: u32) -> bool {
        SubBudgetWindow::query_interface(self, iid)
    }
    /// Forwards to [`SubBudgetWindow::do_win_msg_impl`].
    fn do_win_msg(
        &self,
        win: &dyn WinInterface,
        msg_type: u32,
        p1: u64,
        p2: u64,
        _p3: u64,
        _obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        let Some(win) = win.win().this() else { return false };
        self.do_win_msg_impl(&win, msg_type, p1, p2)
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<SubBudgetState>();
    }
}
