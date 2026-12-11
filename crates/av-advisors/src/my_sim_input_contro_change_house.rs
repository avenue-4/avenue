//! Input control for changing the house of a `MySim`.
//! Embeds the view input control base from av_lib, as in `my_street_sim_input_control.rs`. Virtual calls this type does not override (`SetCursor`, `EndInput`) go to the base.
//! The script window interface is kept as a WinInterface directly, so no extra indirection is needed.
//! init and `on_mouse_move` mirror the move-in control: same keys, IDs and constants. init takes the `MySimInterface` and the `Utility` services, and the 3D view window is converted to `WinInterface`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use av_win::win::WinRef;

use ::av_lib::sl_buffer::SLBuffer;
use ::av_lib::sl_string::load_string;
use ::av_lib::utility::{UtilityServices, create_window_from_script_key};
use av_win::graphic_bind::GBuf;

use crate::win_callout_box::WinCalloutBox;

/// Cursor set by `init()`.
pub const CURSOR_ID: u32 = 0x4340_1c71;
/// Virtual-key code for Escape, handled by `on_key_down`.
pub const KEY_ESCAPE: u32 = 27;
/// Resource key of the window script loaded by `init_with`: type 0, group 0x96a006b0, instance 0x6a9455c9.
pub const WINDOW_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x96a006b0, instance_id: 0x6a9455c9 };
/// ID given to the created window: 668927422.
pub const WINDOW_ID: u32 = 0x27df05be;
/// IID WinGenInterface requested from `CreateWindowFromScript` (1401345302).
pub const IID_IGZ_WIN_GEN: u32 = 0x5386d516;
/// ID of the window, looked up in the parent of `script_win` (668927423).
pub const NO_WINDOW_ID: u32 = 0x27df05bf;
/// WinBMPInterface of the two windows (`GetChildAsRecursive` 0xea9457ba / 0xea9457bb, iid 0xc12cea13).
pub const BMP_ID: u32 = 0xea9457ba;
pub const NO_BMP_ID: u32 = 0xea9457bb;
pub const IID_IGZ_WIN_BMP: u32 = 0xc12cea13;
/// IID WinInterface (582615329) of the children hidden by the wealth.
pub const IID_IGZ_WIN: u32 = 0x22ba0121;
/// Children of the script window hidden by wealth: wealth 1 hides both 0xcbf33d81 and 0xcbf33d8c; wealth 2 hides only 0xcbf33d8c.
pub const WEALTH_HIDE_1: u32 = 0xcbf33d81;
pub const WEALTH_HIDE_2: u32 = 0xcbf33d8c;
/// Flag 0x200000 of the Window (SetFlag(2097152, 1)), set on both windows.
const WIN_FLAG_IGNORE_MOUSE: u32 = 0x200000;
/// Group of the `MySim` images by ID (SetResKey(0, 1184892592, id)).
const MYSIM_BITMAP_GROUP: u32 = 0x46a006b0;
/// `GetType` of a building (662775968).
const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;
/// The lot must be in state 3 (checked via `GetState`) for a house to qualify.
const LOT_STATE_REQUIRED: u32 = 3;
/// Balloon fonts: the text font style (-1470162301) and the title font style (173209030).
const CALLOUT_TEXT_FONT: u32 = 0xa85f1a83;
const CALLOUT_TITLE_FONT: u32 = 0x0a52f5c6;
/// Balloon background (`0x46a006b0856ddbac`, instance 339829256), margins 12 and 10.
const CALLOUT_BG_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x856ddbac, group_id: 0x46a006b0, instance_id: 0x14416208 };
/// Meter image (instance 339829279), 3 copies.
const CALLOUT_METER_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x856ddbac, group_id: 0x46a006b0, instance_id: 0x1441621f };
/// Meter fill fraction per wealth level: 0.33 and 0.66; wealth 3 is full (1.0).
const METER_FRACTION: [f32; 2] = [0.33, 0.66];
/// Group of the EQ/HQ strings (`LoadString` -366797162).
const STRING_GROUP: u32 = 0xea231e96;
/// EQ string per cell: below 50 uses the first, below 100 the second, otherwise the third.
const EQ_STRINGS: [u32; 3] = [0xea5b8c93, 0xea5b8c94, 0xea5b8c95];
/// HQ: idem.
const HQ_STRINGS: [u32; 3] = [0xea5b8c90, 0xea5b8c91, 0xea5b8c92];

/// MySimInputControlChangeHouse (sizeof 0x80).
pub struct MySimInputControlChangeHouse {
    /// The view input control this type builds on, `ViewInputControl`.
    pub base: ViewInputControl,
    /// The object's own `Rc` once it is one: what the interface lookup hands out.
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
    /// The sim, held as a shared reference.
    pub my_sim: RefCell<Option<Rc<dyn MySimInterface>>>,
    /// The building occupant under the mouse, held as a shared reference.
    pub building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    /// The building's previous highlight, returned when the highlight is reset to 0.
    pub old_highlight: Cell<i32>,
    /// The agent simulator from the city object, held as a shared reference.
    pub agent_sim: RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    /// The callout box, `WinCalloutBox`, held as a shared reference.
    pub callout: RefCell<Option<Rc<WinCalloutBox>>>,
    /// The window created for the script, with ID 0x27df05be.
    pub script_win: RefCell<Option<WinRef>>,
    /// A child window of `script_win`, with ID 0x27df05bf, held as a shared reference.
    pub child_win: RefCell<Option<WinRef>>,
    /// The height of the window `script_win`.
    pub win_h: Cell<i32>,
    /// Half the width of the window `script_win`.
    pub win_half_w: Cell<i32>,
}

use ::av_lib::view_input_control::ViewInputControl;

impl MySimInputControlChangeHouse {
    /// Constructs the base, then zeroes the 20-byte and 40-byte field blocks that follow it.
    pub fn new() -> Self {
        Self {
            me: ::av_lib::occupant_filter::ComSelf::default(),
            base: ViewInputControl::new(),
            my_sim: RefCell::new(None),
            building: RefCell::new(None),
            old_highlight: Cell::new(0),
            agent_sim: RefCell::new(None),
            callout: RefCell::new(None),
            script_win: RefCell::new(None),
            child_win: RefCell::new(None),
            win_h: Cell::new(0),
            win_half_w: Cell::new(0),
        }
    }

    /// Releases the held fields in a fixed order, then runs the base destructor.
    pub fn drop_d2(&mut self) {
        drop(self.child_win.get_mut().take());
        drop(self.script_win.get_mut().take());
        drop(self.callout.get_mut().take());
        drop(self.agent_sim.get_mut().take());
        drop(self.building.get_mut().take());
        drop(self.my_sim.get_mut().take());
        self.base.drop_d2();
    }

    /// Sets the cursor to `CURSOR_ID` and runs the base `init`.
    pub fn init(&self) -> bool {
        ViewInputControlInterface::set_cursor_by_id(&self.base, CURSOR_ID);
        self.base.init()
    }

    /// Init with a `MySim`: runs `init_common`, then after the images are set, hides children of the script window by the `MySim`'s wealth (1 hides both IDs, 2 hides only the second).
    pub fn init_with(&self, sim: Option<&Rc<dyn MySimInterface>>, svc: &UtilityServices) -> bool {
        init_common(&self.parts(), sim, svc, true)
    }

    /// Runs the MySim-specific init after the virtual `init()` returns true. Doc-hidden: a test harness swaps the virtual `init()` slot, because the base `init()` is `todo!` in av_lib (it takes the cursor from the window cursor manager).
    #[doc(hidden)]
    pub fn init_with_after_base(&self, sim: Option<&Rc<dyn MySimInterface>>, svc: &UtilityServices) -> bool {
        init_after_base(&self.parts(), sim, svc, true)
    }

    fn parts(&self) -> Parts<'_> {
        Parts {
            base: &self.base,
            my_sim: &self.my_sim,
            building: &self.building,
            old_highlight: &self.old_highlight,
            agent_sim: &self.agent_sim,
            callout: &self.callout,
            script_win: &self.script_win,
            child_win: &self.child_win,
            win_h: &self.win_h,
            win_half_w: &self.win_half_w,
        }
    }

    /// Shutdown: releases the `MySim`. If an occupant is set, clears its highlight and releases it. Releases the agent simulator. If the view window is set, hides it and removes it as a child. Deletes the script window and its child, runs the base shutdown, and returns true.
    pub fn shutdown(&self) -> bool {
        shutdown_common(
            &self.base,
            &self.my_sim,
            &self.building,
            &self.old_highlight,
            &self.agent_sim,
            &self.callout,
            &self.script_win,
            &self.child_win,
        )
    }

    /// Always false: this control does not stack.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// Hover handling. Picks the occupant under the cursor. It qualifies only if it is a building with the expected sub-part, no `MySim` living in it, complete (at least 1.0), building profile 1, passing the residence test with both flags on, and its lot in state 3.
    /// If any check fails, the script window is hidden, the child window is shown at the cursor, the balloon is hidden and the highlight is turned off.
    /// Otherwise the child is hidden, the script window is shown, the highlight is turned on, and the balloon is created on first use and filled with the name, the wealth meter, and the cell's EQ/HQ text. Always returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let p = self.parts();
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        let mut name = EngineString::new();
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
        if !try_change_house(&p, &*view, x, y, &mut occ, &mut name) {
            show_no(&p, x, y);
            let c = self.callout.borrow().clone();
            if let Some(c) = c {
                c.as_igz_win().expect("AsIGZWin").hide_window();
            }
            unhighlight(&p);
        }
        drop(name);
        drop(occ);
        true
    }

    /// Left click: returns false if another input control is on top of this view. If a house is selected and both the residence test (flags 1, 0) and the residence change succeed, input ends. Returns true.
    pub fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>()) {
            return false;
        }
        let Some(b) = self.building.borrow().clone() else { return true };
        let sim = self.my_sim.borrow().clone().expect("+0x40 cSC4MySim (the original crashes)");
        if !sim.test_for_residence(Some(&b), true, false) {
            return true;
        }
        if !sim.change_residence(Some(&b)) {
            return true;
        }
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

    /// Mouse exit: hides the script window and the child window, whichever exist. Returns true.
    pub fn on_mouse_exit(&self) -> bool {
        mouse_exit_common(&self.script_win, &self.child_win)
    }
}

impl Default for MySimInputControlChangeHouse {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MySimInputControlChangeHouse {
    fn drop(&mut self) {
        self.drop_d2();
    }
}

my_sim_tool_view_input_control!(MySimInputControlChangeHouse);

/// Shared body of `on_mouse_exit`: hides whichever of the two windows exist and returns true.
pub(crate) fn mouse_exit_common(script_win: &RefCell<Option<WinRef>>, child_win: &RefCell<Option<WinRef>>) -> bool {
    let w = script_win.borrow().clone();
    if let Some(w) = w {
        w.hide_window();
    }
    let c = child_win.borrow().clone();
    if let Some(c) = c {
        c.hide_window();
    }
    true
}

/// Shared body of shutdown, used by both entry points.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shutdown_common(
    base: &ViewInputControl,
    my_sim: &RefCell<Option<Rc<dyn MySimInterface>>>,
    building: &RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    old_highlight: &Cell<i32>,
    agent_sim: &RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    callout: &RefCell<Option<Rc<WinCalloutBox>>>,
    script_win: &RefCell<Option<WinRef>>,
    child_win: &RefCell<Option<WinRef>>,
) -> bool {
    let old = my_sim.borrow_mut().take();
    drop(old);
    let b = building.borrow().clone();
    if let Some(b) = b {
        b.as_occupant().set_highlight(old_highlight.get(), false);
        let old = building.borrow_mut().take();
        drop(b);
        drop(old);
    }
    let old = agent_sim.borrow_mut().take();
    drop(old);
    let view = || base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
    let c = callout.borrow().clone();
    if let Some(c) = c {
        c.as_igz_win().expect("cSC4WinCalloutBox::AsIGZWin").hide_window();
        let vw = view().as_igz_win().expect("cISC4View3DWin::AsIGZWin");
        let cw = c.as_igz_win().expect("cSC4WinCalloutBox::AsIGZWin");
        vw.child_delete(&cw);
        let old = callout.borrow_mut().take();
        drop(c);
        drop(old);
    }
    let w = script_win.borrow().clone();
    if let Some(w) = w {
        let vw = view().as_igz_win().expect("cISC4View3DWin::AsIGZWin");
        vw.child_delete(&w);
        let old = script_win.borrow_mut().take();
        drop(w);
        drop(old);
    }
    let w = child_win.borrow().clone();
    if let Some(w) = w {
        let vw = view().as_igz_win().expect("cISC4View3DWin::AsIGZWin");
        vw.child_delete(&w);
        let old = child_win.borrow_mut().take();
        drop(w);
        drop(old);
    }
    base.shutdown();
    true
}

/// The common fields of `ChangeHouse` and `ChangeJob` (same 0x80-byte layout).
pub(crate) struct Parts<'a> {
    pub base: &'a ViewInputControl,
    pub my_sim: &'a RefCell<Option<Rc<dyn MySimInterface>>>,
    pub building: &'a RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    pub old_highlight: &'a Cell<i32>,
    pub agent_sim: &'a RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    pub callout: &'a RefCell<Option<Rc<WinCalloutBox>>>,
    pub script_win: &'a RefCell<Option<WinRef>>,
    pub child_win: &'a RefCell<Option<WinRef>>,
    pub win_h: &'a Cell<i32>,
    pub win_half_w: &'a Cell<i32>,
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

pub(crate) fn view_win(base: &ViewInputControl) -> WinRef {
    let v = base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
    v.as_igz_win().expect("cISC4View3DWin::AsIGZWin")
}

/// Shared body of the `MySim` init. The `ChangeJob` variant runs in full; the `ChangeHouse` variant also runs `hide_by_wealth`. If the base init fails, returns false.
/// Otherwise stores the `MySim`, takes the city's agent simulator, and gives focus to the 3D view window. If the script window already exists, returns true.
/// Otherwise creates the script window (on failure, returns true), keeps its height and half width, sets flag 0x200000, finds the child window in the parent by ID 0x27df05bf, sets flag 0x200000, and loads the `MySim`'s image (by bitmap ID, or from its bitmap file in the `MySims` directory with colour 8) into bitmap slots 0xea9457ba and 0xea9457bb. Returns true.
// `Parts` is a bundle of borrows built at the call.
pub(crate) fn init_common(
    p: &Parts<'_>,
    sim: Option<&Rc<dyn MySimInterface>>,
    svc: &UtilityServices,
    hide_by_wealth: bool,
) -> bool {
    // Init() through the vtable (slot 3, `callq *0x18(%rax)`): the class's Init(), SetCursor and the base.
    ViewInputControlInterface::set_cursor_by_id(p.base, CURSOR_ID);
    if !p.base.init() {
        return false;
    }
    init_after_base(p, sim, svc, hide_by_wealth)
}

/// The rest of the `MySim` init after the virtual `init()`: see [`init_common`].
pub(crate) fn init_after_base(
    p: &Parts<'_>,
    sim: Option<&Rc<dyn MySimInterface>>,
    svc: &UtilityServices,
    hide_by_wealth: bool,
) -> bool {
    assign(p.my_sim, sim.cloned());
    let city = ctx().city();
    assign(p.agent_sim, city.get_my_sim_agent_simulator());
    let wm = av_win::services::wm().expect("RZ::WM()");
    wm.set_focus(Some(&view_win(p.base)));
    if p.script_win.borrow().is_some() {
        return true;
    }
    let parent = view_win(p.base);
    let created = create_window_from_script_key(&WINDOW_KEY, Some(&parent), WINDOW_ID, svc)
        .filter(|w| w.query_interface(IID_IGZ_WIN_GEN));
    let Some(win) = created else { return true };
    *p.script_win.borrow_mut() = Some(win.clone());
    p.win_h.set(win.get_h());
    p.win_half_w.set(win.get_w() / 2);
    win.set_flag(WIN_FLAG_IGNORE_MOUSE, true);
    let no = win
        .get_parent_win()
        .expect("GetParentWin (the original crashes)")
        .get_child_window_from_id_recursive(NO_WINDOW_ID);
    assign(p.child_win, no);
    let no = p.child_win.borrow().clone().expect("+0x70 (the original crashes)");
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
    if hide_by_wealth {
        // Wealth is read from the stored MySim, not the argument. Panics if no MySim is stored.
        let wealth = p.my_sim.borrow().clone().expect("+0x40 (the original crashes)").get_wealth();
        if wealth == 1
            && let Some(c) = win.get_child_as_recursive(WEALTH_HIDE_1, IID_IGZ_WIN)
        {
            c.hide_window();
        }
        if (wealth == 1 || wealth == 2)
            && let Some(c) = win.get_child_as_recursive(WEALTH_HIDE_2, IID_IGZ_WIN)
        {
            c.hide_window();
        }
    }
    true
}

/// Un-highlights the building in `building` (set highlight from `old_highlight`, false) and
/// releases it.
pub(crate) fn unhighlight(p: &Parts<'_>) {
    let b = p.building.borrow().clone();
    if let Some(b) = b {
        b.as_occupant().set_highlight(p.old_highlight.get(), false);
        drop(p.building.borrow_mut().take());
    }
}

/// The failure path of `OnMouseMove`: hides `script_win`, moves `child_win` to
/// (x - `win_half_w`, y - `win_h`) and shows it.
pub(crate) fn show_no(p: &Parts<'_>, x: i32, y: i32) {
    p.script_win.borrow().clone().expect("+0x68 (the original crashes)").hide_window();
    let n = p.child_win.borrow().clone().expect("+0x70 (the original crashes)");
    n.win_move_to(x.wrapping_sub(p.win_half_w.get()), y.wrapping_sub(p.win_h.get()));
    n.show_window();
}

fn three(v: f32, ids: &[u32; 3]) -> u32 {
    // `!(v < 50) ? (v < 100 ? b : c) : a`: NaN falls into the last one.
    if v < 50.0f32 {
        ids[0]
    } else if v < 100.0f32 {
        ids[1]
    } else {
        ids[2]
    }
}

/// Checks the candidate house and its success path for `on_mouse_move`. False means the candidate fails.
fn try_change_house(
    p: &Parts<'_>,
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
    let agent = p.agent_sim.borrow().clone();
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
    let Some(sim) = p.my_sim.borrow().clone() else { return false };
    if !sim.test_for_residence(Some(&b), true, true) {
        return false;
    }
    let lm = ctx().lot_manager();
    // The first `get_occupant_lot` call does not test for null.
    // A bulldozed house has no lot any more: nothing to highlight.
    let Some(wealth_lot) = lm.get_occupant_lot(Some(&b.as_occupant())) else { return false };
    let wealth = wealth_lot.get_occupant_wealth();
    b.get_name(name);
    let Some(lot) = lm.get_occupant_lot(Some(&b.as_occupant())) else { return false };
    if lot.get_state().0 != LOT_STATE_REQUIRED {
        return false;
    }
    p.child_win.borrow().clone().expect("+0x70").hide_window();
    let yw = p.script_win.borrow().clone().expect("+0x68");
    yw.win_move_to(x.wrapping_sub(p.win_half_w.get()), y.wrapping_sub(p.win_h.get()));
    yw.show_window();
    unhighlight(p);
    assign(p.building, Some(b.clone()));
    p.old_highlight.set(b.as_occupant().get_highlight());
    b.as_occupant().set_highlight(1, false);
    if p.callout.borrow().is_none() {
        let c = WinCalloutBox::new();
        assign(p.callout, Some(c.clone()));
        c.set_text_font_style(CALLOUT_TEXT_FONT);
        c.set_title_font_style(CALLOUT_TITLE_FONT);
        c.set_icon(None);
        let bg = SLBuffer::from_key(&CALLOUT_BG_KEY, 1, false);
        c.set_background_image(bg.buffer.as_ref(), 12, 10);
        view_win(p.base).child_add(&c.as_igz_win().expect("AsIGZWin"));
        let ox = p.win_half_w.get();
        c.set_avoidance_rect(&IntRect { left: ox.wrapping_neg(), top: -1000, right: ox, bottom: 28 });
        drop(bg);
    }
    let c = p.callout.borrow().clone().expect("+0x60");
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
    // Builds the two-line balloon text: EQ, newline, then HQ.
    let text = EngineString::from_str(&format!("{}\n{}", s_eq.as_str(), s_hq.as_str()));
    c.set_text(&text);
    c.set_point_of_interest(&IntPoint { x: x.wrapping_add(1), y });
    c.as_igz_win().expect("AsIGZWin").show_window();
    drop(meter);
    true
}

/// The profile type is the first field (`f0`) of the building profile.
fn building_profile_type(p: &BuildingOccupant_BuildingProfile) -> i32 {
    p.purpose.cast_signed()
}

#[cfg(test)]
mod tests_bulldozed_house;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: a new control starts with no highlight and zero window metrics.
    #[test]
    fn new_control_has_constructor_defaults() {
        let c = MySimInputControlChangeHouse::new();
        assert_eq!((c.old_highlight.get(), c.win_h.get(), c.win_half_w.get()), (0, 0, 0));
    }

    /// Behaviour: the shared cells round-trip and one cell does not alias another.
    #[test]
    fn cells_round_trip_independently() {
        let c = MySimInputControlChangeHouse::new();
        c.win_h.set(30);
        c.win_half_w.set(c.win_h.get() / 2);
        assert_eq!((c.win_h.get(), c.win_half_w.get(), c.old_highlight.get()), (30, 15, 0));
    }
}
