//! Game-of-life simulator. Two byte grids are swapped at each generation; a living cell's age goes up to 191.
//! The grids are `Vec<u8>`, where an empty vector stands for a missing grid.
//! The birth/life and death callbacks receive `(x, y, context)` and nothing else.

use av_iface::prelude::ctx;
use framework::random::Random;

/// Cell callback: `(x, y, context)`.
pub type GameOfLifeCallback = fn(u32, u32, usize);

/// GameOfLifeSimulator.
#[derive(Default)]
pub struct GameOfLifeSimulator {
    /// When set, `DoNextIteration` does nothing.
    pub paused: bool,
    /// 0 draws, 1 erases.
    pub edit_mode: u32,
    /// Grid width.
    pub width: u32,
    /// Grid height.
    pub height: u32,
    /// Grid written in the generation.
    pub next_grid: Vec<u8>,
    /// Grid read in the generation.
    pub current_grid: Vec<u8>,
    /// Live-cell callback.
    pub on_live: Option<GameOfLifeCallback>,
    /// Dead-cell callback.
    pub on_dead: Option<GameOfLifeCallback>,
    /// Callback context.
    pub context: usize,
}

/// Index `(int)(a)` sign-extended, as the original indexes.
fn idx(a: u32) -> usize {
    (a.cast_signed() as isize).cast_unsigned()
}

impl GameOfLifeSimulator {
    /// Releases the two grids.
    pub fn shutdown(&mut self) {
        self.next_grid = Vec::new();
        self.current_grid = Vec::new();
    }

    /// Randomizes both grids using a new `Random` seeded from the clock (seed -1). Draws one uniform 0/1 value per cell, row by row, in both grids.
    pub fn randomize_cells(&mut self) {
        let mut rng = Random::new(u32::MAX);
        self.randomize_cells_with(&mut rng);
    }

    /// Same as `randomize_cells`, but uses the supplied, already-seeded generator.
    pub fn randomize_cells_with(&mut self, rng: &mut Random) {
        let mut y = 0u32;
        while y < self.height {
            let mut x = 0u32;
            while x < self.width {
                let v = rng.random_uint32_uniform(2).trunc::<u8>();
                let i = idx(self.width.wrapping_mul(y).wrapping_add(x));
                self.current_grid[i] = v;
                self.next_grid[i] = v;
                x += 1;
            }
            y += 1;
        }
    }

    /// A zero width or height becomes 16. Zeroes the `w * h` byte grids, or randomizes them when `randomize` is set.
    pub fn init(&mut self, w: u32, h: u32, randomize: bool) {
        self.shutdown();
        let w = if w == 0 { 16 } else { w };
        self.width = w;
        let h = if h == 0 { 16 } else { h };
        self.height = h;
        let n = h.wrapping_mul(w) as usize;
        self.current_grid = vec![0; n];
        self.next_grid = vec![0; n];
        if randomize {
            self.randomize_cells();
        }
    }

    /// Draws a cell (mode 0) or erases it (mode 1). Drawing sets the live grid to 1 and, if the second grid was empty, sets it to 2. Returns true if the second grid changed.
    pub fn do_edit(&mut self, x: u32, y: u32) -> bool {
        let i = idx(y.wrapping_mul(self.width).wrapping_add(x));
        match self.edit_mode {
            0 => {
                self.next_grid[i] = 1;
                if self.current_grid[i] != 0 {
                    return false;
                }
                self.current_grid[i] = 2;
                true
            }
            1 => {
                self.next_grid[i] = 0;
                if self.current_grid[i] == 0 {
                    return false;
                }
                self.current_grid[i] = 0;
                true
            }
            _ => false,
        }
    }

    /// Advances one generation: swaps the two grids, then computes the new grid from the previous one, wrapping at the edges (torus). A living cell with 2 or 3 neighbours survives and ages (up to 191), also in the second grid. A dead cell with exactly 3 neighbours is born. All other cells die. The callback runs for each cell in row order.
    pub fn do_next_iteration(&mut self) {
        if self.paused {
            return;
        }
        std::mem::swap(&mut self.next_grid, &mut self.current_grid);
        let nz = |v: u8| i32::from(v != 0);
        let mut y = 0u32;
        while y < self.height {
            if self.width == 0 {
                y += 1;
                continue;
            }
            let ym1 = y.wrapping_sub(1);
            let yp1 = y.wrapping_add(1);
            let mut x = 0u32;
            loop {
                let w = self.width;
                let h = self.height;
                let row = w.wrapping_mul(y);
                let i = idx(x.wrapping_add(row));
                let c = &self.current_grid;
                let n = if y != 0 && x != 0 && x != w.wrapping_sub(1) && y != h.wrapping_sub(1) {
                    let wu = w as usize;
                    let up = i - wu;
                    nz(c[up])
                        + nz(c[up - 1])
                        + nz(c[up + 1])
                        + nz(c[i - 1])
                        + nz(c[i + 1])
                        + nz(c[i + wu - 1])
                        + nz(c[i + wu])
                        + nz(c[i + wu + 1])
                } else {
                    let r_up = ym1.wrapping_add(h) % h;
                    let xl = w.wrapping_add(x).wrapping_sub(1) % w;
                    let xr = w.wrapping_add(x).wrapping_add(1) % w;
                    let r_dn = yp1.wrapping_add(h) % h;
                    let at = |a: u32| nz(c[a as usize]);
                    at(x.wrapping_add(r_up.wrapping_mul(w)))
                        + at(r_up.wrapping_mul(w).wrapping_add(xl))
                        + at(r_up.wrapping_mul(w).wrapping_add(xr))
                        + at(xl.wrapping_add(row))
                        + at(row.wrapping_add(xr))
                        + at(xl.wrapping_add(r_dn.wrapping_mul(w)))
                        + at(x.wrapping_add(r_dn.wrapping_mul(w)))
                        + at(r_dn.wrapping_mul(w).wrapping_add(xr))
                };
                let cb;
                if (n.cast_unsigned() & 0xffff_fffe) == 2 {
                    let cell = self.current_grid[i];
                    if n == 3 && cell == 0 {
                        self.next_grid[i] = 1;
                        cb = self.on_live;
                    } else if cell != 191 && cell != 0 {
                        let aged = cell.wrapping_add(1);
                        self.current_grid[i] = aged;
                        self.next_grid[i] = aged;
                        cb = self.on_live;
                    } else {
                        self.next_grid[i] = cell;
                        cb = if self.current_grid[i] == 0 { self.on_dead } else { self.on_live };
                    }
                } else {
                    self.next_grid[i] = 0;
                    cb = self.on_dead;
                }
                if let Some(f) = cb {
                    f(x, y, self.context);
                }
                x += 1;
                if x < self.width {
                    continue;
                }
                y = yp1;
                break;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// ViewInputControlGameOfLife (card R7-O0-08)
// ---------------------------------------------------------------------------------------------

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::{EngineString, GridPoint};
use framework::cast::*;

/// Control ID (`0x6970_1127`, i.e. 1768952103). The cursor stays 0.
pub const GAME_OF_LIFE_ID: u32 = 0x6970_1127;
/// Extra interface ID accepted besides the base's: `MessageTarget2Interface`. It is answered with the object's primary base, not the secondary subobject.
pub const IID_GAME_OF_LIFE_MESSAGE_TARGET: u32 = 0x4522_94aa;

/// `ViewInputControlGameOfLife`.
///
/// Unlike the original game, the input-control interface methods stay as inherent methods (as in
/// `ViewInputControlLevelTerrain`).
pub struct ViewInputControlGameOfLife {
    pub base: ViewInputControl,
    /// This as a message target (the owner sets it; Shutdown passes it to `SL::ATM()`).
    pub target: RefCell<Option<framework::message2::TargetRef>>,
    /// The terrain, held with an extra reference (Init writes it).
    pub terrain: RefCell<Option<Rc<dyn av_iface::TerrainInterface>>>,
    /// Both 1.0 in the constructor (bits 0x3f800000).
    pub cell_width_bits: Cell<u32>,
    pub inv_cell_width_bits: Cell<u32>,
    /// -1 no construtor.
    pub last_cell_x: Cell<u32>,
    pub last_cell_z: Cell<u32>,
    /// `GameOfLifeSimulator`.
    pub sim: RefCell<GameOfLifeSimulator>,
    /// `MarkedCellView` of the live cells (R8-O0-10: `RefreshMarkedCellView`).
    pub marked_view: RefCell<Option<Rc<::av_ui::marked_cell_view::MarkedCellView>>>,
    /// A list of `GridPoint<int>`.
    pub cells: RefCell<Vec<GridPoint<i32>>>,
    /// A string.
    pub name: RefCell<EngineString>,
}

impl Default for ViewInputControlGameOfLife {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlGameOfLife {
    /// Creates a new, not yet initialized control.
    pub fn new() -> Self {
        let s = Self {
            base: ViewInputControl::new(),
            target: RefCell::new(None),
            terrain: RefCell::new(None),
            cell_width_bits: Cell::new(0x3f80_0000),
            inv_cell_width_bits: Cell::new(0x3f80_0000),
            last_cell_x: Cell::new(u32::MAX),
            last_cell_z: Cell::new(u32::MAX),
            sim: RefCell::new(GameOfLifeSimulator::default()),
            marked_view: RefCell::new(None),
            cells: RefCell::new(Vec::new()),
            name: RefCell::new(EngineString::from_str("")),
        };
        s.base.id.set(GAME_OF_LIFE_ID);
        s.base.cursor_id.set(0);
        s
    }

    /// Accepts the `MessageTarget2Interface` ID (`0x4522_94aa`). Otherwise defers to the base interface query (IID 1, `ViewInputControlInterface`).
    pub fn accepts_iid(&self, iid: u32) -> bool {
        iid == IID_GAME_OF_LIFE_MESSAGE_TARGET || self.base.accepts_iid(iid)
    }

    /// Increments the reference count, delegated to the base control.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Decrements the reference count, delegated to the base control.
    pub fn release(&self) -> u32 {
        self.base.release_with(|| {})
    }

    pub fn on_key_up(&self, a: u32, b: u32) -> bool {
        !self.base.is_key_to_be_passed(a, b)
    }

    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        if self.base.am_capturing() {
            self.base.release_capture();
        }
        true
    }
}

impl Drop for ViewInputControlGameOfLife {
    /// Drop: releases the owned string and vector, shuts down the simulator, then runs the base's cleanup.
    fn drop(&mut self) {
        self.sim.get_mut().shutdown();
    }
}

impl ViewInputControlGameOfLife {
    /// Rebuilds the marked-cell list from the simulator's live grid. Collects every non-zero cell, row by row (y) then column by column (x). Clears the view's marked cells and adds the collected ones. There is no null check on the view.
    pub fn refresh_marked_cell_view(&self) {
        let sim = self.sim.borrow();
        let w = sim.width;
        let h = sim.height.cast_signed();
        // The `cells` list, emptied and refilled.
        let mut cells = self.cells.borrow_mut();
        cells.clear();
        let mut row = 0usize;
        for y in 0..h {
            if w != 0 {
                for x in 0..w {
                    if sim.next_grid[row + x as usize] != 0 {
                        cells.push(GridPoint { x: x.cast_signed(), y });
                    }
                }
                row += w as usize;
            }
        }
        drop(sim);
        let v = self.marked_view.borrow().clone().expect("+0x98 SC4MarkedCellView (the original does not test)");
        v.clear_marked_cells();
        v.add_marked_cells(&cells);
        drop(cells);
    }
}

impl ViewInputControlGameOfLife {
    /// Callback for each live cell: adds the cell at (x, y) to the marked-cell view. The context is the control itself. No null check on the view.
    pub fn static_cell_on_function(x: i32, y: i32, ctx: &ViewInputControlGameOfLife) {
        let v = ctx.marked_view.borrow().clone().expect("+0x98 SC4MarkedCellView (the original does not test)");
        v.add_marked_cell(x, y);
    }

    /// Removes the marked-cell view from the renderer. Pending: `MarkedCellView` does not yet implement `ViewObject3DInterface` (`marked_cell_view.rs`).
    fn renderer_remove_view_object(&self, v: &Rc<::av_ui::marked_cell_view::MarkedCellView>) {
        let r = ctx().renderer();
        let obj = marked_view_object(v);
        r.remove_view_object(Some(&obj));
    }

    /// Shuts the control down. Returns true at once if it was never initialized. Otherwise: clears the cursor text (`0xa9c87d93`); if the marked-cell view exists, removes it from the renderer, shuts it down, releases it and clears it; zeroes the callbacks and the simulator's 24-byte context, then shuts down the simulator; releases the held object; removes the control from the tickable list (priority 255); finally runs the base's shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let view = self.base.view3d.borrow().clone().expect("+0x28 spView3D (the original does not test)");
        view.clear_cursor_text(0xa9c8_7d93);
        let mv = self.marked_view.borrow().clone();
        if let Some(mv) = mv {
            self.renderer_remove_view_object(&mv);
            mv.shutdown();
            drop(mv);
            self.marked_view.borrow_mut().take();
        }
        {
            let mut sim = self.sim.borrow_mut();
            sim.on_live = None;
            sim.on_dead = None;
            sim.context = 0;
            sim.shutdown();
        }
        let f48 = self.terrain.borrow_mut().take();
        drop(f48);
        let atm = ::av_lib::sl_accessor::atm_typed().expect("SL::ATM");
        let atm = atm;
        let t = self.target.borrow().clone();
        atm.remove_tickable_object(t.as_ref(), 255);
        self.base.shutdown();
        true
    }

    /// On each message, clears the view's marked cells and advances the simulator one generation. The message itself is ignored.
    pub fn do_message(&self, _msg: Option<&Rc<dyn framework::message2::Message2>>) -> bool {
        let v = self.marked_view.borrow().clone().expect("+0x98 SC4MarkedCellView (the original does not test)");
        v.clear_marked_cells();
        self.sim.borrow_mut().do_next_iteration();
        true
    }
}

/// Colour of live cells (RGBA).
pub const GAME_OF_LIFE_CELL_COLOR: [f32; 4] = [0.0, 0.8, 0.2, 0.7];
/// String-table key (two IDs) for the control's name, loaded during `init`.
pub const GAME_OF_LIFE_NAME_STRING: (u32, u32) = (0x6a23_1eaa, 0x4a56_b5fb);

/// Presents the marked-cell view as the 3D view object the renderer receives. The same pointer is used for both add and remove. The implementation lives in `view_input_control_demolish.rs`.
fn marked_view_object(v: &Rc<::av_ui::marked_cell_view::MarkedCellView>) -> Rc<dyn av_iface::ViewObject3DInterface> {
    v.clone() as Rc<dyn av_iface::ViewObject3DInterface>
}
/// The simulator's live-cell callback that Init writes (`static_cell_on_function`, called with the
/// callback context).
fn static_cell_on_shim(x: u32, y: u32, ctx: usize) {
    // SAFETY: Init writes the address of the control itself into the callback `context`, as the
    // original writes `this`; the control lives in the owner's `Rc` while the simulator runs
    // (Shutdown zeroes the context).
    let ctx = unsafe { &*(ctx as *const ViewInputControlGameOfLife) };
    ViewInputControlGameOfLife::static_cell_on_function(x.cast_signed(), y.cast_signed(), ctx);
}

impl ViewInputControlGameOfLife {
    fn view3d(&self) -> Rc<dyn av_iface::View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original does not test)")
    }

    /// Adds the marked-cell view to the renderer as a view object (layer 5, priority 1000). No null check on the renderer, and the return value is ignored.
    fn renderer_add_view_object(&self, v: &Rc<::av_ui::marked_cell_view::MarkedCellView>, a: i32, b: u32) {
        let r = ctx().renderer();
        let r = r.clone();
        let obj = marked_view_object(v);
        r.add_view_object(Some(&obj), a, b);
    }

    /// Initializes the control: runs the base init and adds the control to the tickable list (priority 255). If not yet set, stores the terrain (with an added reference), the cell width and its reciprocal. If there is no marked-cell view yet, creates one: initialized, ignoring the z-buffer, sized cell width by cell width, at the water altitude, in the live colour. Adds it to the renderer and turns off automatic cell cursor updates on the terrain view. Resets the edit mode, initializes the simulator with the cell counts and randomizes it, sets the callbacks (cell callback to `static_cell_on_function`, context to this), refreshes the marked cells and loads the name string. The tickable-list return value is not checked.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.init();
        let atm = ::av_lib::sl_accessor::atm_typed().expect("SL::ATM");
        let atm = atm;
        let t = self.target.borrow().clone();
        atm.add_tickable_object(t.as_ref(), 255);
        if self.terrain.borrow().is_none() {
            let terrain = ctx().terrain();
            *self.terrain.borrow_mut() = Some(terrain.clone());
            let w = terrain.cell_width();
            self.cell_width_bits.set(w.to_bits());
            self.inv_cell_width_bits.set((1.0f32 / w).to_bits());
        }
        let terrain = self.terrain.borrow().clone().expect("+0x48");
        if self.marked_view.borrow().is_none() {
            let mv = Rc::new(::av_ui::marked_cell_view::MarkedCellView::new());
            *self.marked_view.borrow_mut() = Some(mv.clone());
            mv.init();
            mv.set_should_ignore_depth_buffer(true);
            let cw = f32::from_bits(self.cell_width_bits.get());
            mv.set_cell_size(cw, cw);
            mv.set_should_use_water_altitude(true);
            mv.set_cell_color(&GAME_OF_LIFE_CELL_COLOR);
            self.renderer_add_view_object(&mv, 5, 1000);
            terrain
                .get_view()
                .expect("GetView (the original does not test)")
                .set_automatic_cell_cursor_update_status(false);
        }
        {
            let mut sim = self.sim.borrow_mut();
            sim.edit_mode = 0;
        }
        let x = terrain.cell_count_x();
        let z = terrain.cell_count_z();
        {
            let mut sim = self.sim.borrow_mut();
            sim.init(x.cast_unsigned(), z.cast_unsigned(), true);
            sim.on_live = Some(static_cell_on_shim);
            sim.on_dead = None;
            sim.context = std::ptr::from_ref::<Self>(self) as usize;
        }
        self.refresh_marked_cell_view();
        if let Some(s) = crate::app_statics::load_string(GAME_OF_LIFE_NAME_STRING.0, GAME_OF_LIFE_NAME_STRING.1) {
            *self.name.borrow_mut() = EngineString::from_str(&s);
        }
        true
    }

    /// Backspace (8), Delete (46) and 'C' (67) clear both grids (`w * h` bytes; absent grids stay absent) and the view's marked cells. 'R' (82) randomizes the grids and redraws. Other keys return `!IsKeyToBePassed`.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        match vkey {
            8 | 46 | 67 => {
                {
                    let mut sim = self.sim.borrow_mut();
                    let n = sim.width.wrapping_mul(sim.height) as usize;
                    for b in sim.current_grid.iter_mut().take(n) {
                        *b = 0;
                    }
                    for b in sim.next_grid.iter_mut().take(n) {
                        *b = 0;
                    }
                }
                let v =
                    self.marked_view.borrow().clone().expect("+0x98 SC4MarkedCellView (the original does not test)");
                v.clear_marked_cells();
                true
            }
            82 => {
                self.sim.borrow_mut().randomize_cells();
                self.refresh_marked_cell_view();
                true
            }
            _ => !self.base.is_key_to_be_passed(vkey, modifiers),
        }
    }

    /// The cell of the terrain point: `cvttss2si(inv_cell_width_bits * x)`,
    /// `cvttss2si(inv_cell_width_bits * z)`.
    fn cell_of(&self, p: &[f32; 3]) -> (u32, u32) {
        let k = f32::from_bits(self.inv_cell_width_bits.get());
        (av_iface::cvttss2si(p[0] * k).cast_unsigned(), av_iface::cvttss2si(k * p[2]).cast_unsigned())
    }

    /// Picks the terrain cell under the mouse. If the pick fails, returns true. Otherwise captures the mouse, remembers the cell, and sets the edit mode from whether that cell is already alive (grid index `w * z + x`). Then applies the edit, and refreshes the marked cells. No null check on the view.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _k: u32) -> bool {
        let mut p = [0.0f32; 3];
        if !self.view3d().pick_terrain(x, y, &mut p, false) {
            return true;
        }
        self.base.set_capture();
        let (cx, cz) = self.cell_of(&p);
        self.last_cell_x.set(cx);
        self.last_cell_z.set(cz);
        {
            let mut sim = self.sim.borrow_mut();
            let i = idx(sim.width.wrapping_mul(cz).wrapping_add(cx));
            sim.edit_mode = u32::from(sim.next_grid[i] != 0);
            sim.do_edit(cx, cz);
        }
        self.refresh_marked_cell_view();
        true
    }

    /// While the mouse is captured, picks the terrain cell under the pointer, with the drag flag set. If it differs from the last remembered cell, that cell is written, edited and redrawn.
    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        if !self.base.am_capturing() {
            return true;
        }
        let mut p = [0.0f32; 3];
        if !self.view3d().pick_terrain(x, y, &mut p, true) {
            return true;
        }
        let (cx, cz) = self.cell_of(&p);
        if self.last_cell_x.get() == cx && self.last_cell_z.get() == cz {
            return true;
        }
        self.last_cell_x.set(cx);
        self.last_cell_z.set(cz);
        self.sim.borrow_mut().do_edit(cx, cz);
        self.refresh_marked_cell_view();
        true
    }
}

#[cfg(test)]
mod tests_cells_and_iteration;

// P-tools: the tool built as a COM object with its message target (`target`).
impl ViewInputControlGameOfLife {
    /// `new` in an Rc, with `target` (the message target subobject) pointing back at it weakly:
    /// what the view's constructor gives.
    pub fn new_rc() -> Rc<Self> {
        let rc = Self::new().into_rc();
        let t = crate::view_input_control_zone::weak_control_target(&rc, |t, m| t.do_message(Some(m)));
        *rc.target.borrow_mut() = Some(t);
        rc
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlGameOfLife {
    crate::com_macros::view_input_control_faces!(ViewInputControlGameOfLife);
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
crate::com_macros::view_input_control_into_rc!(ViewInputControlGameOfLife);

/// ViewInputControlInterface of `ViewInputControlGameOfLife`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlGameOfLife {
    fn init(&self) -> bool {
        ViewInputControlGameOfLife::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlGameOfLife::shutdown(self)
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
        ViewInputControlGameOfLife::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlGameOfLife::on_key_up(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlGameOfLife::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlGameOfLife::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlGameOfLife::on_mouse_move(self, x, y, modifiers)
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
