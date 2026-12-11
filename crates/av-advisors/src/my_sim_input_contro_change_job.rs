//! Mirrors the house-change job's layout: the constructor, destructor, `shutdown` and `on_mouse_exit` share the house job's behaviour.
//! The same difference in the 0x68 field that applies to the house job applies here too.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use av_win::win::WinRef;

use ::av_lib::view_input_control::ViewInputControl;

use crate::my_sim_input_contro_change_house::{
    Parts, init_common, mouse_exit_common, show_no, shutdown_common, unhighlight,
};
use crate::win_callout_box::WinCalloutBox;
use ::av_lib::utility::UtilityServices;

/// Cursor applied by `init`: 0x43401c71.
pub const CURSOR_ID: u32 = 0x4340_1c71;
/// Virtual-key code for the Escape key.
pub const KEY_ESCAPE: u32 = 27;

/// MySimInputControlChangeJob (sizeof 0x80).
pub struct MySimInputControlChangeJob {
    pub base: ViewInputControl,
    /// The object's own `Rc` once it is one: what the interface lookup hands out.
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
    /// The simulated person this job is about.
    pub my_sim: RefCell<Option<Rc<dyn MySimInterface>>>,
    /// The building under the mouse.
    pub building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    /// The building's previous highlight, returned in `SetHighlight`(.., 0)
    pub old_highlight: Cell<i32>,
    /// The agent simulator, looked up through the city.
    pub agent_sim: RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    /// The callout box shown next to the building.
    pub callout: RefCell<Option<Rc<WinCalloutBox>>>,
    /// The script window, shown by the divergence in `change_house`.
    pub script_win: RefCell<Option<WinRef>>,
    /// The child window of the script window.
    pub child_win: RefCell<Option<WinRef>>,
    /// The height of the script window.
    pub win_h: Cell<i32>,
    /// Half the width of the script window.
    pub win_half_w: Cell<i32>,
}

impl MySimInputControlChangeJob {
    /// Builds a new job: the base is initialised, then the trailing fields are zeroed.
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

    /// Sets the cursor and runs the base `init`.
    pub fn init(&self) -> bool {
        ViewInputControlInterface::set_cursor_by_id(&self.base, CURSOR_ID);
        self.base.init()
    }

    /// Same logic as the house job's init (see [`init_common`]) but without the wealth check.
    pub fn init_with(&self, sim: Option<&Rc<dyn MySimInterface>>, svc: &UtilityServices) -> bool {
        init_common(
            &Parts {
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
            },
            sim,
            svc,
            false,
        )
    }

    /// Same body as the house job's `shutdown`.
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

    /// Never stacks: always returns false.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// Picks the occupant under the cursor. It must be a building that exposes the occupant interface, has a building profile, is complete (at least 1.0), and has a profile type other than 1. The lot at the occupant's position (not null-checked) must have travel jobs > 0, condition <= 3 and state == 3. The building name is read before this test.
    /// On failure: hides the highlight, shows the cursor balloon, hides the balloon and turns off the highlight.
    /// On success: hides the balloon, shows the highlight, turns on highlight 1, and creates and fills the balloon on first use (background from the building's group, its name, and the sim's job title for the building).
    /// Always returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let p = self.parts();
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        let mut name = EngineString::new();
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
        if !self.try_change_job(&p, &*view, x, y, &mut occ, &mut name) {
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

    /// Runs the checks and the "can change job" path of `on_mouse_move`; false means the failure path.
    fn try_change_job(
        &self,
        p: &Parts<'_>,
        view: &dyn View3DWinInterface,
        x: i32,
        y: i32,
        occ: &mut Option<Rc<dyn OccupantInterface>>,
        name: &mut EngineString,
    ) -> bool {
        *occ = view.pick_occupant(x, y);
        let Some(o) = occ.clone() else { return false };
        if o.get_type() != crate::my_sim::OCCUPANT_TYPE_BUILDING {
            return false;
        }
        let Some(b) = o.as_building_occupant() else { return false };
        if p.agent_sim.borrow().is_none() {
            return false;
        }
        if !(b.get_completion_percent().0 >= 1.0f32) {
            return false;
        }
        if building_profile_type(&b.get_building_profile()) == 1 {
            return false;
        }
        let mut pos = [0f32; 3];
        o.get_position(&mut pos);
        let lm = ctx().lot_manager();
        let lot = lm
            .get_lot_by_position(&Vector3 { x: pos[0], y: pos[1], z: pos[2] })
            .expect("GetLot(cS3DVector3) null (the original crashes)");
        let sim = p.my_sim.borrow().clone().expect("+0x40 cSC4MySim (the original crashes)");
        let ok = lot.get_travel_jobs(BuildingOccupant_WealthType(sim.get_wealth().cast_unsigned())) > 0.0f32
            && lot.get_condition().0.cast_signed() <= 3
            && lot.get_state().0 == 3;
        b.get_name(name);
        if !ok {
            return false;
        }
        p.child_win.borrow().clone().expect("+0x70").hide_window();
        let yw = p.script_win.borrow().clone().expect("+0x68");
        yw.win_move_to(x.wrapping_sub(p.win_half_w.get()), y.wrapping_sub(p.win_h.get()));
        yw.show_window();
        unhighlight(p);
        *p.building.borrow_mut() = Some(b.clone());
        p.old_highlight.set(b.as_occupant().get_highlight());
        b.as_occupant().set_highlight(1, false);
        if p.callout.borrow().is_none() {
            let c = WinCalloutBox::new();
            *p.callout.borrow_mut() = Some(c.clone());
            c.set_text_font_style(CALLOUT_TEXT_FONT);
            c.set_title_font_style(CALLOUT_TITLE_FONT);
            c.set_icon(None);
            view_win(p.base).child_add(&c.as_igz_win().expect("AsIGZWin"));
            let ox = p.win_half_w.get();
            c.set_avoidance_rect(&IntRect { left: ox.wrapping_neg(), top: -1000, right: ox, bottom: 28 });
        }
        let c = p.callout.borrow().clone().expect("+0x60");
        let key = PersistResourceKey {
            type_id: CALLOUT_BG_TYPE,
            group_id: CALLOUT_BG_GROUP,
            instance_id: callout_background_bitmap_id(&*b.as_occupant()),
        };
        let bg = ::av_lib::sl_buffer::SLBuffer::from_key(&key, 1, false);
        c.set_background_image(bg.buffer.as_ref(), 12, 10);
        c.set_title(name);
        let mut title = EngineString::new();
        sim.get_job_title_for_building(Some(&b), &mut title);
        c.set_text(&title);
        c.set_point_of_interest(&IntPoint { x: x.wrapping_add(1), y });
        c.as_igz_win().expect("AsIGZWin").show_window();
        drop(bg);
        true
    }

    /// Returns false if another control is on top of the view. Otherwise changes the job for the highlighted building (result ignored), ends input, and returns true.
    pub fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !self.base.is_on_top(std::ptr::from_ref::<Self>(self).cast::<u8>()) {
            return false;
        }
        let Some(b) = self.building.borrow().clone() else { return true };
        let sim = self.my_sim.borrow().clone().expect("+0x40 cSC4MySim (the original crashes)");
        sim.change_job(Some(&b));
        self.base.end_input();
        true
    }

    /// Only Escape is handled: ends input and returns true.
    pub fn on_key_down(&self, vkey: u32, _modifiers: u32) -> bool {
        if vkey != KEY_ESCAPE {
            return false;
        }
        self.base.end_input();
        true
    }

    /// Hides the highlight and balloon windows if they exist; returns true.
    pub fn on_mouse_exit(&self) -> bool {
        mouse_exit_common(&self.script_win, &self.child_win)
    }
}

impl Default for MySimInputControlChangeJob {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MySimInputControlChangeJob {
    fn drop(&mut self) {
        self.drop_d2();
    }
}

my_sim_tool_view_input_control!(MySimInputControlChangeJob);

/// The balloon uses the same text and title sources as the house job (text font 0xa85f1a83, title 0x0a52f5c6). The background is the buffer {0x856ddbac, 0x46a006b0, id}.
const CALLOUT_TEXT_FONT: u32 = 0xa85f_1a83;
const CALLOUT_TITLE_FONT: u32 = 0x0a52_f5c6;
const CALLOUT_BG_TYPE: u32 = 0x856d_dbac;
const CALLOUT_BG_GROUP: u32 = 0x46a0_06b0;
/// The `OccupantGroups` property (`GetProperty` 0xaa1dd396) and the variant type uint32[] (0x8006).
const PROP_OCCUPANT_GROUPS: u32 = 0xaa1d_d396;
const VARIANT_UINT32_ARRAY: u32 = 0x8006;
/// sGetCallOutBoxBackgroundBitmapID(OccupantInterface*) inline in `OnMouseMove`: the base 0x14416100 and the
/// groups tested in this order (the first found decides; 4100 appears twice in the original), with the
/// offset of each.
const CALLOUT_BG_BASE: u32 = 0x1441_6100;
const CALLOUT_BG_GROUPS: [(u32, u32); 17] = [
    (4096, 8),
    (4097, 2),
    (4098, 6),
    (4099, 9),
    (4100, 10),
    (4100, 10),
    (5377, 7),
    (5376, 7),
    (5378, 3),
    (5379, 1),
    (5380, 1),
    (5381, 1),
    (5382, 1),
    (5383, 1),
    (5386, 12),
    (5387, 12),
    (4102, 4),
];

/// Reads the building's property as a variant of type 0x8006 holding a set of group IDs, which is cleared first. The first group in `CALLOUT_BG_GROUPS` that is present gives base + offset. If the property, variant, type or group is missing, returns the base.
/// The set is local, so nothing persists between calls.
fn callout_background_bitmap_id(occ: &dyn OccupantInterface) -> u32 {
    let Some(h) = occ.as_property_holder() else { return CALLOUT_BG_BASE };
    let Some(prop) = h.get_property(PROP_OCCUPANT_GROUPS) else { return CALLOUT_BG_BASE };
    let v = prop.get_property_value();
    if v.get_type() != VARIANT_UINT32_ARRAY {
        return CALLOUT_BG_BASE;
    }
    let mut groups = framework::collections::HashSet::default();
    for g in v.uint32_values() {
        groups.insert(g.cast_signed());
    }
    for (g, off) in CALLOUT_BG_GROUPS {
        if groups.contains(&(g.cast_signed())) {
            return CALLOUT_BG_BASE + off;
        }
    }
    CALLOUT_BG_BASE
}

/// Reads the profile type as the first `i32` field of the building profile, as in the house job.
fn building_profile_type(p: &BuildingOccupant_BuildingProfile) -> i32 {
    p.purpose.cast_signed()
}

/// The 3D view window the balloon is added to as a child, taken from the base's
/// `view3d`, as in `ChangeHouse`.
fn view_win(base: &ViewInputControl) -> WinRef {
    let v = base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
    v.as_igz_win().expect("cISC4View3DWin::AsIGZWin")
}
