//! Drags a rectangle of cells and levels everything at the altitude of the start corner's vertex.
//! The control slot methods remain inherent methods; binding them to the trait comes when the module that assembles the control stack is written.
//! `PickTerrain` zeroes the first two floats up front and writes the third, which is only meaningful when the pick succeeds.
//! Float-to-int conversion (`cvttss2si`) out of range yields `0x80000000` ([`cvtt`]).

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;

/// Control ID and cursor, set together in the constructor.
pub const LEVEL_TERRAIN_ID: u32 = 0x88cea620;
pub const LEVEL_TERRAIN_CURSOR_ID: u32 = 0x071e5703;

pub use framework::x86::cvttss2si as cvtt;

/// ViewInputControlLevelTerrain.
#[derive(Default)]
pub struct ViewInputControlLevelTerrain {
    pub base: ViewInputControl,
    /// The previous state of the automatic cell cursor update status.
    pub auto_cursor: Cell<bool>,
    /// Holds a counted reference to the terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The terrain view, obtained from the terrain and held with a counted reference.
    pub view: RefCell<Option<Rc<dyn TerrainViewInterface>>>,
    /// Whether a drag is in progress.
    pub dragging: Cell<bool>,
    /// The cell the selection starts at, as (x, z).
    pub start: Cell<(i32, i32)>,
    /// The cell the selection ends at, as (x, z).
    pub end: Cell<(i32, i32)>,
    /// The marked rectangle (x1, y1, x2, y2).
    pub rect: Cell<(i32, i32, i32, i32)>,
    /// The width of one cell.
    pub cell_width: Cell<f32>,
}

impl ViewInputControlLevelTerrain {
    /// Builds the control on its base state, zeroes a fixed block of fields, and sets the control ID and cursor.
    pub fn new() -> Self {
        let s = Self::default();
        s.base.id.set(LEVEL_TERRAIN_ID);
        s.base.cursor_id.set(LEVEL_TERRAIN_CURSOR_ID);
        s
    }

    // Nothing to clean up.

    /// Sorts the two corners into a normalized rectangle, then marks that rectangle as selected in the view (kind 2, enabled).
    pub fn compute_and_mark_selected_area(&self) {
        let (sx, sy) = self.start.get();
        let (ex, ey) = self.end.get();
        let (x1, x2) = if sx < ex { (sx, ex) } else { (ex, sx) };
        let (y1, y2) = if sy < ey { (sy, ey) } else { (ey, sy) };
        self.rect.set((x1, y1, x2, y2));
        let Some(v) = self.view.borrow().clone() else { return };
        let mut r = GridRect { x1, y1, x2, y2 };
        v.mark_selected_rect(&mut r, TerrainHilightColorType(2), true);
        self.rect.set((r.x1, r.y1, r.x2, r.y2));
    }

    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.init();
        let t = ctx().try_terrain();
        *self.terrain.borrow_mut() = t.clone();
        let Some(t) = t else { return true };
        self.cell_width.set(t.cell_width());
        *self.view.borrow_mut() = t.get_view();
        true
    }

    /// Reads the altitude at the start corner's vertex (index `(nx+1)*z + x`) and applies it across the rectangle. The far edges `x2`/`y2` are extended by one and clamped to the cell count; the altitude is applied with `true, 1` as the trailing arguments.
    pub fn level_terrain(&self) {
        let t = self.terrain.borrow().clone().expect("+0x40 SL::spTerrain");
        let nx = t.cell_count_x();
        let nz = t.cell_count_z();
        let (sx, sy) = self.start.get();
        let alt = t.get_altitude_by_index(nx.wrapping_add(1).wrapping_mul(sy).wrapping_add(sx));
        let (x1, y1, x2, y2) = self.rect.get();
        let mut r = GridRect {
            x1,
            y1,
            x2: if x2 >= nx { nx } else { x2.wrapping_add(1) },
            y2: if y2 >= nz { nz } else { y2.wrapping_add(1) },
        };
        t.set_altitude_rect(&mut r, alt, true, 1);
    }

    pub fn on_key_down(&self, a: u32, b: u32) -> bool {
        !self.base.is_key_to_be_passed(a, b)
    }

    fn pick(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let v3d = self.base.view3d.borrow().clone().expect("+0x28 SL::spView3D");
        let mut pos = [0f32; 3];
        if !v3d.pick_terrain(x, y, &mut pos, false) {
            return None;
        }
        let cw = self.cell_width.get();
        Some((cvtt(pos[0] / cw), cvtt(pos[2] / cw)))
    }

    pub fn on_mouse_down_l(&self, x: i32, y: i32, _k: u32) -> bool {
        if self.base.view3d.borrow().is_none() {
            return false;
        }
        let Some(c) = self.pick(x, y) else { return true };
        self.dragging.set(true);
        self.base.set_capture();
        self.start.set(c);
        self.end.set(c);
        let v = self.view.borrow().clone().expect("+0x48");
        self.auto_cursor.set(v.set_automatic_cell_cursor_update_status(false));
        true
    }

    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        if !self.dragging.get() {
            return false;
        }
        let Some(c) = self.pick(x, y) else { return true };
        if self.end.get() == c {
            return true;
        }
        self.end.set(c);
        self.compute_and_mark_selected_area();
        true
    }

    pub fn on_mouse_up_l(&self, x: i32, y: i32, _k: u32) -> bool {
        if !self.dragging.get() {
            return false;
        }
        if let Some(c) = self.pick(x, y) {
            self.end.set(c);
        }
        self.compute_and_mark_selected_area();
        self.level_terrain();
        let v = self.view.borrow().clone().expect("+0x48");
        v.clear_current_selections();
        v.set_automatic_cell_cursor_update_status(self.auto_cursor.get());
        self.base.release_capture();
        self.dragging.set(false);
        true
    }

    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if self.dragging.get() {
            self.dragging.set(false);
            self.base.release_capture();
        }
        let v = self.view.borrow().clone();
        if let Some(v) = v {
            v.clear_current_selections();
            drop(v);
            self.view.borrow_mut().take();
        }
        self.terrain.borrow_mut().take();
        self.base.shutdown();
        true
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlLevelTerrain {
    crate::com_macros::view_input_control_faces!(ViewInputControlLevelTerrain);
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
crate::com_macros::view_input_control_into_rc!(ViewInputControlLevelTerrain);

/// ViewInputControlInterface of `ViewInputControlLevelTerrain`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlLevelTerrain {
    fn init(&self) -> bool {
        ViewInputControlLevelTerrain::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlLevelTerrain::shutdown(self)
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
    fn set_window(&self, window: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlLevelTerrain::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlLevelTerrain::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlLevelTerrain::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlLevelTerrain::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_exit(&self.base)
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
