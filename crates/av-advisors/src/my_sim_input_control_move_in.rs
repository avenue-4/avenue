//! The "move the `MySim` here" tool: the cursor drags two script windows (a 'can' window and a 'cannot' window) and, over a valid house, lights the building and shows a callout box with the name, the cell's EQ/HQ and the wealth meter. The left click calls `SetResidence` on the `MySim` and ends the tool.
//! The base input control is embedded; virtual calls this type does not override (`SetCursor`, `EndInput`) go to the base.
//! `init` takes the `MySimInterface` directly, so the caller does the upcast and null check. The bitmap ID and file come from the trait's methods. It also takes the `Utility` services (the UI script).
//! The window is created from its script key, parent and ID. It is a `WinRef`, and its `AsWin()` is the window itself, so no separate interface query is needed.
//! The 3D view's window, which the base stores on init, is used via its `AsWin()`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::sl_buffer::SLBuffer;
use ::av_lib::sl_string::load_string;
use ::av_lib::utility::{UtilityServices, create_window_from_script_key};
use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;
use av_win::WinRef;
use av_win::graphic_bind::GBuf;

use crate::win_callout_box::WinCalloutBox;

/// The tool's cursor, set in `init`.
pub const CURSOR_ID: u32 = 0x43401c71;
/// Virtual-key code for Escape, which ends the tool.
pub const KEY_ESCAPE: u32 = 27;
/// Script key for the tool's window (type 0, group `0x96a006b0`).
pub const WINDOW_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x96a006b0, instance_id: 0x6a9455c9 };
/// ID given to the created window (`yes_win`).
pub const WINDOW_ID: u32 = 0x27df05be;
/// IID WinGenInterface requested from `CreateWindowFromScript`.
pub const IID_IGZ_WIN_GEN: u32 = 0x5386d516;
/// ID of the "cannot" window (`no_win`), looked up in the parent of `yes_win`.
pub const NO_WINDOW_ID: u32 = 0x27df05bf;
/// WinBMPInterface of the two windows (`GetChildAsRecursive` 0xea9457ba / 0xea9457bb).
pub const BMP_ID: u32 = 0xea9457ba;
pub const NO_BMP_ID: u32 = 0xea9457bb;
pub const IID_IGZ_WIN_BMP: u32 = 0xc12cea13;
/// Flag 0x200000 of the Window (ignores the mouse), set on both windows.
const WIN_FLAG_IGNORE_MOUSE: u32 = 0x200000;
/// Group of the `MySim` images, looked up by ID.
const MYSIM_BITMAP_GROUP: u32 = 0x46a006b0;
/// Occupant type ID of a building, checked during mouse move.
const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;
/// A lot must be in state 3 for a move-in to be allowed.
const LOT_STATE_REQUIRED: u32 = 3;
/// Font styles for the balloon's text and title.
const CALLOUT_TEXT_FONT: u32 = 0xa85f1a83;
const CALLOUT_TITLE_FONT: u32 = 0x0a52f5c6;
/// Balloon background (PNG 0x856ddbac, group 0x46a006b0, instance 0x14416208), margins 12 and 10.
const CALLOUT_BG_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x856ddbac, group_id: 0x46a006b0, instance_id: 0x14416208 };
/// Meter image (instance 0x1441621f), 3 copies.
const CALLOUT_METER_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x856ddbac, group_id: 0x46a006b0, instance_id: 0x1441621f };
/// Meter fill per wealth level: 0.33 and 0.66 for levels 1 and 2; level 3 fills completely (1.0).
const METER_FRACTION: [f32; 2] = [0.33, 0.66];
/// Group of the EQ/HQ strings (`LoadString` 0xea231e96).
const STRING_GROUP: u32 = 0xea231e96;
/// EQ string IDs: below 50, below 100, otherwise.
const EQ_STRINGS: [u32; 3] = [0xea5b8c93, 0xea5b8c94, 0xea5b8c95];
/// HQ: same.
const HQ_STRINGS: [u32; 3] = [0xea5b8c90, 0xea5b8c91, 0xea5b8c92];

/// MySimInputControlMoveIn (sizeof 0x80).
pub struct MySimInputControlMoveIn {
    pub base: ViewInputControl,
    /// The object's own `Rc` once it is one: what the interface lookup hands out.
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
    /// The Sim, taken with an added reference.
    pub my_sim: RefCell<Option<Rc<dyn MySimInterface>>>,
    /// The lit building under the mouse, taken with an added reference.
    pub building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    /// The building's highlight value before lighting it.
    pub saved_highlight: Cell<i32>,
    /// The city's Sim agent simulator (`MySimAgentSimulatorInterface`).
    pub agent_sim: RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    /// The balloon.
    pub callout: RefCell<Option<Rc<WinCalloutBox>>>,
    /// The "can" window (a window generator).
    pub yes_win: RefCell<Option<WinRef>>,
    /// The "cannot" window.
    pub no_win: RefCell<Option<WinRef>>,
    /// Height of window `yes_win`.
    pub offset_y: Cell<i32>,
    /// Half the width of window `yes_win`.
    pub offset_x: Cell<i32>,
}

/// Swap as the original does: same pointer, nothing; otherwise `AddRef` of the new and Release of the old.
fn assign<T: ?Sized>(slot: &RefCell<Option<Rc<T>>>, v: Option<Rc<T>>) {
    let same = match (&*slot.borrow(), &v) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        _ => false,
    };
    if same {
        return;
    }
    let old = std::mem::replace(&mut *slot.borrow_mut(), v);
    drop(old);
}

fn view_win(base: &ViewInputControl) -> WinRef {
    let v = base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
    v.as_igz_win().expect("cISC4View3DWin::AsIGZWin")
}

fn three(v: f32, ids: &[u32; 3]) -> u32 {
    // The EQ thresholds are compared with 50 and 100; NaN falls into the last bucket.
    if v < 50.0f32 {
        ids[0]
    } else if v < 100.0f32 {
        ids[1]
    } else {
        ids[2]
    }
}

impl Default for MySimInputControlMoveIn {
    fn default() -> Self {
        Self::new()
    }
}

impl MySimInputControlMoveIn {
    /// Constructs the tool with the base control and all its fields zeroed or empty.
    pub fn new() -> Self {
        Self {
            me: ::av_lib::occupant_filter::ComSelf::default(),
            base: ViewInputControl::new(),
            my_sim: RefCell::new(None),
            building: RefCell::new(None),
            saved_highlight: Cell::new(0),
            agent_sim: RefCell::new(None),
            callout: RefCell::new(None),
            yes_win: RefCell::new(None),
            no_win: RefCell::new(None),
            offset_y: Cell::new(0),
            offset_x: Cell::new(0),
        }
    }

    /// Releases the held references in order (the 'cannot' window, the 'can' window, and the others), then runs the base cleanup.
    pub fn drop_d2(&mut self) {
        drop(self.no_win.get_mut().take());
        drop(self.yes_win.get_mut().take());
        drop(self.callout.get_mut().take());
        drop(self.agent_sim.get_mut().take());
        drop(self.building.get_mut().take());
        drop(self.my_sim.get_mut().take());
        self.base.drop_d2();
    }

    /// Sets the cursor and runs the base init.
    pub fn init(&self) -> bool {
        ViewInputControlInterface::set_cursor_by_id(&self.base, CURSOR_ID);
        self.base.init()
    }

    /// Fails if the base init fails. Otherwise stores the `MySim`, takes the city's `MySim` agent simulator, and gives keyboard focus to the 3D view's window.
    /// If the windows do not exist yet, creates the script window, keeps its height and half width, and sets its flags. It then finds the 'cannot' window in the parent (ID 0x27df05bf), sets its flags, and loads the `MySim`'s image into both windows: the 'can' window (ID 0xea9457ba) and the 'cannot' window (ID 0xea9457bb). The image is loaded by ID, or by file from the `MySims` directory with colour 8.
    /// Returns true.
    pub fn init_with(&self, sim: Option<&Rc<dyn MySimInterface>>, svc: &UtilityServices) -> bool {
        if !self.init() {
            return false;
        }
        assign(&self.my_sim, sim.cloned());
        let city = ctx().city();
        assign(&self.agent_sim, city.get_my_sim_agent_simulator());
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.set_focus(Some(&view_win(&self.base)));
        if self.yes_win.borrow().is_some() {
            return true;
        }
        let parent = view_win(&self.base);
        let created = create_window_from_script_key(&WINDOW_KEY, Some(&parent), WINDOW_ID, svc)
            .filter(|w| w.query_interface(IID_IGZ_WIN_GEN));
        let Some(win) = created else { return true };
        *self.yes_win.borrow_mut() = Some(win.clone());
        self.offset_y.set(win.get_h());
        self.offset_x.set(win.get_w() / 2);
        win.set_flag(WIN_FLAG_IGNORE_MOUSE, true);
        let no = win
            .get_parent_win()
            .expect("GetParentWin (the original crashes)")
            .get_child_window_from_id_recursive(NO_WINDOW_ID);
        assign(&self.no_win, no);
        let no = self.no_win.borrow().clone().expect("+0x70 (the original crashes)");
        no.set_flag(WIN_FLAG_IGNORE_MOUSE, true);
        let sim = sim.expect("cSC4MySim* (the original crashes)");
        let id = sim.get_bitmap_id();
        let mut buf = SLBuffer::new(false);
        if id == 0 {
            let file = sim.get_bitmap_file();
            let mut path = EngineString::new();
            ctx().sc4().get_my_sim_directory(&mut path);
            path.append(file.as_str());
            buf.set_path(&path);
            buf.set_color_type(8);
        } else {
            buf.set_res_key_ids(0, MYSIM_BITMAP_GROUP, id.cast_unsigned());
        }
        if buf.load() {
            let img = buf.buffer.clone().map(|b| Rc::new(GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>);
            if let Some(b) = win.get_child_as_recursive(BMP_ID, IID_IGZ_WIN_BMP)
                && let Some(bmp) = av_win::controls::bmp::as_bmp(&*b)
            {
                bmp.set_bmp(img.clone());
            }
            if let Some(b) = no.get_child_as_recursive(NO_BMP_ID, IID_IGZ_WIN_BMP)
                && let Some(bmp) = av_win::controls::bmp::as_bmp(&*b)
            {
                bmp.set_bmp(img.clone());
            }
        }
        true
    }

    /// Unlights the building `building` using `saved_highlight` and releases it.
    fn unhighlight(&self) {
        let b = self.building.borrow().clone();
        if let Some(b) = b {
            b.as_occupant().set_highlight(self.saved_highlight.get(), false);
            drop(self.building.borrow_mut().take());
        }
    }

    /// Releases the `MySim`; turns off and releases the highlight; releases the agent simulator; hides the balloon and removes it from the view; removes both windows from the view; then runs the base shutdown and returns true.
    pub fn shutdown(&self) -> bool {
        drop(self.my_sim.borrow_mut().take());
        self.unhighlight();
        drop(self.agent_sim.borrow_mut().take());
        let c = self.callout.borrow().clone();
        if let Some(c) = c {
            let cw = c.as_igz_win().expect("AsIGZWin");
            cw.hide_window();
            view_win(&self.base).child_delete(&cw);
            drop(self.callout.borrow_mut().take());
        }
        let y = self.yes_win.borrow().clone();
        if let Some(y) = y {
            view_win(&self.base).child_delete(&y);
            drop(self.yes_win.borrow_mut().take());
        }
        let n = self.no_win.borrow().clone();
        if let Some(n) = n {
            view_win(&self.base).child_delete(&n);
            drop(self.no_win.borrow_mut().take());
        }
        self.base.shutdown();
        true
    }

    /// Returns false: this tool does not stack.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// The 'cannot' path: hides the 'can' window and moves the 'cannot' window so the cursor sits at its half width and height, then shows it.
    fn show_no(&self, x: i32, y: i32) {
        self.yes_win.borrow().clone().expect("+0x68 (the original crashes)").hide_window();
        let n = self.no_win.borrow().clone().expect("+0x70 (the original crashes)");
        n.win_move_to(x.wrapping_sub(self.offset_x.get()), y.wrapping_sub(self.offset_y.get()));
        n.show_window();
    }

    /// Picks the occupant under the cursor. It must be a building that exposes the building-occupant interface with a required sub-object present, have no `MySim` living there, be complete (at least 1.0), have profile 1, and pass the residence test. Its lot must be in state 3.
    /// Any failure shows the 'cannot' window, hides the balloon and turns off the highlight.
    /// Otherwise it hides the 'cannot' window, shows the 'can' window at the cursor and turns the highlight on. The balloon is created the first time and filled with the name, the wealth meter and the cell's EQ/HQ, anchored at (x + 1, y).
    /// Always returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        let mut name = EngineString::new();
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
        if !self.try_move_in(&*view, x, y, &mut occ, &mut name) {
            self.show_no(x, y);
            let c = self.callout.borrow().clone();
            if let Some(c) = c {
                c.as_igz_win().expect("AsIGZWin").hide_window();
            }
            self.unhighlight();
        }
        drop(name);
        drop(occ);
        true
    }

    /// The validity checks and the 'can' path of the mouse-move handler; returning false selects the 'cannot' path.
    fn try_move_in(
        &self,
        view: &dyn View3DWinInterface,
        x: i32,
        y: i32,
        occ: &mut Option<Rc<dyn OccupantInterface>>,
        name: &mut EngineString,
    ) -> bool {
        *occ = view.pick_occupant(x, y);
        let Some(o) = occ.clone() else { return false };
        if o.get_type() != OCCUPANT_TYPE_BUILDING {
            return false;
        }
        let Some(b) = o.as_building_occupant() else { return false };
        let agent = self.agent_sim.borrow().clone();
        let Some(agent) = agent else { return false };
        if agent.my_sim_lives_here(Some(&b)).is_some() {
            return false;
        }
        if !(b.get_completion_percent().0 >= 1.0f32) {
            return false;
        }
        if building_profile_type(&b.get_building_profile()) != 1 {
            return false;
        }
        let sim = self.my_sim.borrow().clone().expect("+0x40 cISC4MySim (the original crashes)");
        if !sim.test_for_residence(Some(&b), true, false) {
            return false;
        }
        let lm = ctx().lot_manager();
        // The first lot lookup does not check for null.
        let wealth = lm
            .get_occupant_lot(Some(&b.as_occupant()))
            .expect("GetOccupantLot (the original crashes)")
            .get_occupant_wealth();
        b.get_name(name);
        let Some(lot) = lm.get_occupant_lot(Some(&b.as_occupant())) else { return false };
        if lot.get_state().0 != LOT_STATE_REQUIRED {
            return false;
        }
        // The 'can' path: hides the 'cannot' window.
        self.no_win.borrow().clone().expect("+0x70").hide_window();
        let yw = self.yes_win.borrow().clone().expect("+0x68");
        yw.win_move_to(x.wrapping_sub(self.offset_x.get()), y.wrapping_sub(self.offset_y.get()));
        yw.show_window();
        self.unhighlight();
        assign(&self.building, Some(b.clone()));
        self.saved_highlight.set(b.as_occupant().get_highlight());
        b.as_occupant().set_highlight(1, false);
        if self.callout.borrow().is_none() {
            let c = WinCalloutBox::new();
            assign(&self.callout, Some(c.clone()));
            c.set_text_font_style(CALLOUT_TEXT_FONT);
            c.set_title_font_style(CALLOUT_TITLE_FONT);
            c.set_icon(None);
            let bg = SLBuffer::from_key(&CALLOUT_BG_KEY, 1, false);
            c.set_background_image(bg.buffer.as_ref(), 12, 10);
            view_win(&self.base).child_add(&c.as_igz_win().expect("AsIGZWin"));
            let ox = self.offset_x.get();
            c.set_avoidance_rect(&IntRect { left: ox.wrapping_neg(), top: -1000, right: ox, bottom: 28 });
            drop(bg);
        }
        let c = self.callout.borrow().clone().expect("+0x60");
        let meter = SLBuffer::from_key(&CALLOUT_METER_KEY, 1, false);
        let frac = if wealth.0 == 3 { 1.0f32 } else { METER_FRACTION[usize::from(wealth.0 == 2)] };
        c.set_icon_meter(meter.buffer.as_ref(), 3, frac);
        c.set_title(name);
        let mut pos = [0f32; 3];
        b.as_occupant().get_position(&mut pos);
        let (mut cx, mut cz) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let rs = ctx().residential_sim();
        let eq = rs.get_cell_eq_by_wealth(cx.cast_unsigned(), cz.cast_unsigned(), wealth);
        let hq = rs.get_cell_hq_by_wealth(cx.cast_unsigned(), cz.cast_unsigned(), wealth);
        let mut s_eq = EngineString::new();
        let mut s_hq = EngineString::new();
        load_string(&mut s_eq, STRING_GROUP, three(eq, &EQ_STRINGS), None);
        load_string(&mut s_hq, STRING_GROUP, three(hq, &HQ_STRINGS), None);
        // Builds the callout text as the EQ line, a newline, then the HQ line.
        let text = EngineString::from_str(&format!("{}\n{}", s_eq.as_str(), s_hq.as_str()));
        c.set_text(&text);
        c.set_point_of_interest(&IntPoint { x: x.wrapping_add(1), y });
        c.as_igz_win().expect("AsIGZWin").show_window();
        drop(meter);
        true
    }

    /// Acts only when this is the view's current tool. If a building is under the cursor, sets it as the `MySim`'s residence and ends input.
    pub fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>()) {
            return false;
        }
        let b = self.building.borrow().clone();
        let Some(b) = b else { return true };
        let sim = self.my_sim.borrow().clone().expect("+0x40 cISC4MySim (the original crashes)");
        sim.set_residence(Some(&b));
        self.base.end_input();
        true
    }

    /// Only Escape is handled: it ends input and returns true.
    pub fn on_key_down(&self, vkey: u32, _modifiers: u32) -> bool {
        if vkey != KEY_ESCAPE {
            return false;
        }
        self.base.end_input();
        true
    }

    /// Hides the 'can' and 'cannot' windows if they exist; returns true.
    pub fn on_mouse_exit(&self) -> bool {
        let y = self.yes_win.borrow().clone();
        if let Some(y) = y {
            y.hide_window();
        }
        let n = self.no_win.borrow().clone();
        if let Some(n) = n {
            n.hide_window();
        }
        true
    }
}

/// Reads the profile type from the profile's first field.
fn building_profile_type(p: &BuildingOccupant_BuildingProfile) -> i32 {
    p.purpose.cast_signed()
}

impl Drop for MySimInputControlMoveIn {
    fn drop(&mut self) {
        self.drop_d2();
    }
}

my_sim_tool_view_input_control!(MySimInputControlMoveIn);
