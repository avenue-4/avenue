//! Plants a flora of one type and shows its cost on the 3D view's indicator.
//! The trait-style control slots are inherent methods rather than trait implementations.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;

/// Init writes the control ID (`FLORA_ID`) and the cursor ID.
pub const FLORA_ID: u32 = 0x26d7_881c;
pub const FLORA_CURSOR_ID: u32 = 0x66db_057f;

/// cSC4ViewInputControlFlora.
#[derive(Default)]
pub struct ViewInputControlFlora {
    pub base: ViewInputControl,
    /// The kind of flora, stored as an unsigned 32-bit value.
    pub flora_type: Cell<u32>,
    /// A reference-counted handle to the flora simulator, holding its own added reference.
    pub flora_sim: RefCell<Option<Rc<dyn FloraSimulatorInterface>>>,
    pub location_ok: Cell<u8>,
    /// Whether a drag is in progress.
    pub dragging: Cell<u8>,
    /// The cost of one unit.
    pub cost: Cell<u64>,
    /// The number of units planted during the drag.
    pub count: Cell<i64>,
    pub no_funds: Cell<u8>,
}

/// Reads the flora's cost as a 64-bit value.
fn static_flora_cost(d: &StaticFloraData) -> u64 {
    d.property_value.cast_unsigned()
}

impl ViewInputControlFlora {
    /// Creates the control for the given flora type.
    pub fn new(flora_type: u32) -> Self {
        let s = Self::default();
        s.flora_type.set(flora_type);
        s
    }

    // No extra teardown beyond the base type's.

    fn view3d(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original does not test)")
    }

    /// Init sets the control and cursor IDs, initializes the base, takes a reference to the flora simulator, and shows the type's cost on the indicator.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(FLORA_ID);
        self.base.cursor_id.set(FLORA_CURSOR_ID);
        self.base.init();
        let fs = ctx().try_flora_sim();
        *self.flora_sim.borrow_mut() = fs.clone();
        if let Some(fs) = fs {
            let data = fs
                .get_static_flora_data(self.flora_type.get())
                .expect("cSC4StaticFloraData (the original does not test)");
            let c = static_flora_cost(&data);
            self.cost.set(c);
            self.count.set(0);
            self.view3d().set_cost_indicator(c.trunc::<u32>());
        }
        self.dragging.set(0);
        true
    }

    /// Shutdown releases the simulator, clears the cost indicator, and shuts down the base.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        self.flora_sim.borrow_mut().take();
        self.view3d().clear_cost_indicator(true);
        self.base.shutdown();
        true
    }

    pub fn on_key_down(&self, a: u32, b: u32) -> bool {
        !self.base.is_key_to_be_passed(a, b)
    }

    /// On left mouse up: if something is planted, clears the indicator; otherwise it resets the indicator to the unit cost, passing the cost twice.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        self.dragging.set(0);
        let v = self.view3d();
        if self.count.get() > 0 {
            v.clear_cost_indicator(true);
        } else {
            let c = self.cost.get().trunc::<u32>();
            v.set_cost_indicator_with_cost(c, c);
        }
        self.no_funds.set(0);
        self.count.set(0);
        true
    }
}

/// The error sound (water) and the "no money" cursor, played as a result sound: 0xaa62c9d5.
pub const FLORA_RESULT_SOUND: u32 = 0xaa62_c9d5;
/// The two sound calls made when planting: (0xea451903, 0x49dc0c90, instance, 0, 0) and
/// (0xca45190f, instance, x, y, z).
pub const FLORA_PLANT_SOUND: (u32, u32, u32) = (0xea45_1903, 0x49dc_0c90, 0xca45_190f);

use framework::cast::*;
use framework::x86::cvttss2si64;

/// Plays the planting sound: acquires the sound system handle, gets the sound manager, generates a new instance ID, and issues the flora-plant sound twice, the second time with the position truncated to an integer (the callee reads only 32 bits).
/// The sound system reference is released after the transient effect is added, since the caller holds it.
fn play_plant_sound(ss: &Rc<dyn sl::SndSysInterface>, p: &[f32; 3]) {
    let s = ss;
    // The sound manager is a singleton, and instance ID generation is a static call.
    let inst = ::av_audio::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
    let (a, b, c) = FLORA_PLANT_SOUND;
    s.post_event_data(a, b, inst, 0, 0);
    let (x, y, z) = (cvttss2si64(p[0]), cvttss2si64(p[1]), cvttss2si64(p[2]));
    s.post_event_data(c, inst, x.trunc::<u32>(), y.trunc::<u32>(), z.trunc::<u32>());
}

impl ViewInputControlFlora {
    /// Plants at point `p`: adds a new flora occupant there. If none was added, plays the result sound when the tile at the point (scaled by 1/16, truncated) is water.
    /// If an occupant was added, plays the sound and withdraws funds. When `check` is set, the cost is added to the running total and the indicator is updated only if the withdrawal succeeds. Finally, adds a transient effect at the point.
    fn plant(&self, v: &dyn View3DWinInterface, p: &mut [f32; 3], check: bool, prs: &dyn Fn(i32)) {
        let fs = self.flora_sim.borrow().clone().expect("+0x40 spFloraSim (the original does not test)");
        let occ = fs.add_new_flora_occupant_at(self.flora_type.get(), p, false);
        if occ.is_none() {
            let fx = p[0] * 0.0625f32;
            let cx = cvttss2si(fx);
            let fz = 0.0625f32 * p[2];
            let cz = cvttss2si(fz);
            let t = ctx().terrain();
            if t.is_water_vertex(cx.cast_unsigned(), cz.cast_unsigned()) {
                prs(FLORA_RESULT_SOUND.cast_signed());
            }
            return;
        }
        let ss = ctx().try_ss();
        if let Some(ss) = &ss {
            play_plant_sound(ss, p);
        }
        let budget = ctx().budget_sim();
        let ok = budget.withdraw_funds(self.cost.get().cast_signed());
        if ok || !check {
            let c = self.cost.get();
            let n = (self.count.get().cast_unsigned()).wrapping_add(c);
            self.count.set(n.cast_signed());
            v.set_cost_indicator_with_cost(n.trunc::<u32>(), c.trunc::<u32>());
        }
        let aura = ctx().aura_sim();
        aura.add_transient_effect_kind(p[0], p[2], AuraSimulator_TransientAuraEffect(1));
        drop(ss);
    }

    /// The common tail: calls the result-sound callback with `FLORA_RESULT_SOUND` when
    /// `no_funds` is set, and with 0 otherwise.
    fn play_cursor_result(&self, prs: &dyn Fn(i32)) {
        let id = if self.no_funds.get() == 0 { 0 } else { FLORA_RESULT_SOUND.cast_signed() };
        prs(id);
    }

    /// On left mouse down: picks the terrain under the cursor. If the pick succeeds and funds are sufficient (signed comparison against total funds), plants there and marks a drag in progress.
    /// Always plays the result sound and returns true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, k: u32) -> bool {
        self.on_mouse_down_l_with(x, y, k, &|a| self.base.play_result_sound(a))
    }

    /// Mouse-down-left handling, with the result-sound call passed in as a parameter (the test logs the
    /// call).
    pub fn on_mouse_down_l_with(&self, x: i32, y: i32, _k: u32, prs: &dyn Fn(i32)) -> bool {
        let v = self.base.view3d.borrow().clone();
        if let Some(v) = v {
            let mut p = [0.0f32; 3];
            if v.pick_terrain(x, y, &mut p, false) {
                let budget = ctx().budget_sim();
                if budget.get_total_funds() >= self.cost.get().cast_signed() {
                    self.plant(&*v, &mut p, true, prs);
                }
                self.dragging.set(1);
            }
        }
        self.play_cursor_result(prs);
        true
    }

    /// On mouse move: picks the terrain under the cursor.
    /// Without a drag in progress, sets a flag from whether a new flora can be placed at the point. While dragging, insufficient funds set a failure flag; otherwise it plants (funds are not re-checked) and clears the placement flag.
    /// If the pick fails, the placement flag is cleared. Always plays the result sound and returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        let mut ok_here = 0u8;
        let v = self.base.view3d.borrow().clone();
        let mut p = [0.0f32; 3];
        if let Some(v) = v.filter(|v| v.pick_terrain(x, y, &mut p, false)) {
            if self.dragging.get() == 0 {
                let fs = self.flora_sim.borrow().clone().expect("+0x40 spFloraSim (the original does not test)");
                ok_here = u8::from(fs.location_is_ok_for_new_flora(self.flora_type.get(), p[0], p[2], None));
            } else {
                let budget = ctx().budget_sim();
                if budget.get_total_funds() < self.cost.get().cast_signed() {
                    self.no_funds.set(1);
                } else {
                    self.plant(&*v, &mut p, false, &|a| self.base.play_result_sound(a));
                }
            }
        }
        self.play_cursor_result(&|a| self.base.play_result_sound(a));
        if ok_here != self.location_ok.get() {
            self.location_ok.set(ok_here);
        }
        true
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlFlora {
    crate::com_macros::view_input_control_faces!(ViewInputControlFlora);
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
crate::com_macros::view_input_control_into_rc!(ViewInputControlFlora);

/// ViewInputControlInterface of `ViewInputControlFlora`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlFlora {
    fn init(&self) -> bool {
        ViewInputControlFlora::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlFlora::shutdown(self)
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
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlFlora::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlFlora::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlFlora::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlFlora::on_mouse_move(self, x, y, modifiers)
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
