//! A view input control that drives visual effects (trigger, button, single, control, active, inactive) from the picked terrain point.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_api::prelude::ctx;
use av_iface::*;
use framework::cast::*;

type Effect = RefCell<Option<Rc<dyn VisualEffectInterface>>>;
const T0: VisualEffectTransitionType = VisualEffectTransitionType(0);
const P_POS: VisualEffectParamType = VisualEffectParamType(10);
const P_STRENGTH: VisualEffectParamType = VisualEffectParamType(11);

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}
fn get(e: &Effect) -> Option<Rc<dyn VisualEffectInterface>> {
    e.borrow().clone()
}

/// The trait methods that this type's own code calls through dynamic dispatch and that a derived type can override. `set_terrain_controlled_effect_state` is called by `on_mouse_up_l` on the most derived object passed as `this`, since there is no stored back-pointer. The base implementation answers with its own method (below).
pub trait ViewInputControlEffectVirt {
    fn set_terrain_controlled_effect_state(&self, on: bool);
}

/// The base implementation of `set_terrain_controlled_effect_state`.
impl ViewInputControlEffectVirt for ViewInputControlEffect {
    fn set_terrain_controlled_effect_state(&self, on: bool) {
        ViewInputControlEffect::set_terrain_controlled_effect_state(self, on);
    }
}

/// ViewInputControlEffect (sizeof 0xe0).
pub struct ViewInputControlEffect {
    pub base: ViewInputControl,
    pub capturing: Cell<bool>,
    pub active: Cell<bool>,
    /// Set when the control effect was not running at the press.
    pub control_idle: Cell<bool>,
    /// The picked point.
    pub pick: Cell<[f32; 3]>,
    pub transform: RefCell<Transform>,
    /// The effects manager, held through a shared reference.
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// The effect name, as a string.
    pub name: RefCell<String>,
    pub group_id: Cell<u32>,
    pub has_effects: Cell<bool>,
    pub has_button_trigger: Cell<bool>,
    pub has_trigger: Cell<bool>,
    /// The final flag passed when picking the terrain.
    pub pick_flag: Cell<bool>,
    /// The button, control, single, active and inactive effects.
    pub button: Effect,
    pub control: Effect,
    pub single: Effect,
    pub active_effect: Effect,
    pub inactive_effect: Effect,
}

impl Default for ViewInputControlEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlEffect {
    /// Creates the base with flags and point zeroed, an identity transform (scale 1), no manager, an empty name, group 0, and the trailing fields zeroed.
    pub fn new() -> Self {
        Self {
            base: ViewInputControl::new(),
            capturing: Cell::new(false),
            active: Cell::new(false),
            control_idle: Cell::new(false),
            pick: Cell::new([0.0; 3]),
            transform: RefCell::new(Transform {
                generation: 0,
                flags: 0,
                rot: Matrix3 { rows: [v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)] },
                trans_scale: [0.0, 0.0, 0.0, 1.0],
            }),
            effects_manager: RefCell::new(None),
            name: RefCell::new(String::new()),
            group_id: Cell::new(0),
            has_effects: Cell::new(false),
            has_button_trigger: Cell::new(false),
            has_trigger: Cell::new(false),
            pick_flag: Cell::new(false),
            button: RefCell::new(None),
            control: RefCell::new(None),
            single: RefCell::new(None),
            active_effect: RefCell::new(None),
            inactive_effect: RefCell::new(None),
        }
    }

    fn em(&self) -> Rc<dyn EffectsManagerInterface> {
        self.effects_manager.borrow().clone().expect("cSC4ViewInputControlEffect: null effects manager")
    }

    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.init();
        *self.effects_manager.borrow_mut() = ctx().try_effects_manager();
        self.active.set(false);
        true
    }

    /// Releases the capture and the manager, stops the effect with `Stop(0)`, and releases `_button`, `_active`, `_inactive`, `_single` and `_control`, in that order.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if self.capturing.get() {
            self.capturing.set(false);
            self.base.release_capture();
        }
        let m = self.effects_manager.borrow_mut().take();
        drop(m);
        for e in [&self.button, &self.active_effect, &self.inactive_effect, &self.single, &self.control] {
            if let Some(x) = get(e) {
                x.stop(T0);
                *e.borrow_mut() = None;
            }
        }
        self.base.shutdown();
        true
    }

    /// When initialized, runs shutdown first. Then releases `_inactive`, `_active`, `_single`, `_control`, `_button`, the name and the manager.
    pub fn drop_d2(&self) {
        if self.base.initialized.get() {
            self.shutdown();
        }
        for e in [&self.inactive_effect, &self.active_effect, &self.single, &self.control, &self.button] {
            let x = e.borrow_mut().take();
            drop(x);
        }
        self.name.borrow_mut().clear();
        let m = self.effects_manager.borrow_mut().take();
        drop(m);
    }

    /// Always returns false: this effect never stacks.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// Returns true when the key is not one that should be passed through, based on the key and modifiers.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        !self.base.is_key_to_be_passed(vkey, modifiers)
    }

    fn pick_terrain(&self, x: i32, y: i32) -> bool {
        let v = self.base.view3d.borrow().clone().expect("cSC4ViewInputControlEffect: null view");
        let mut p = self.pick.get();
        let ok = v.pick_terrain(x, y, &mut p, self.pick_flag.get());
        self.pick.set(p);
        ok
    }

    fn move_to_pick(&self) {
        let p = self.pick.get();
        let mut t = self.transform.borrow_mut();
        t.trans_scale[0] = p[0];
        t.trans_scale[1] = p[1];
        t.trans_scale[2] = p[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
    }

    fn pick_vec(&self) -> [Vector3; 1] {
        let p = self.pick.get();
        [v3(p[0], p[1], p[2])]
    }

    /// Plays a one-shot `<name>_trigger` effect, placed at the given transform and started. If the name is empty and the stored group id is set, it uses the group's trigger instead (type 3).
    pub fn play_trigger_effect(&self) {
        let mut trig = None;
        let name = self.name.borrow().clone();
        if name.is_empty() {
            if self.group_id.get() != 0 {
                self.em().create_visual_effect_by_ids(self.group_id.get(), 3, &mut trig);
            }
        } else {
            self.em().create_visual_effect_by_name(&format!("{name}_trigger"), &mut trig);
        }
        let Some(t) = trig else { return };
        t.set_source_transform(&self.transform.borrow());
        t.start(T0);
    }

    pub fn on_mouse_down_l(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        if self.base.view3d.borrow().is_none() {
            return false;
        }
        if !self.pick_terrain(x, y) {
            return true;
        }
        self.move_to_pick();
        if self.has_trigger.get() {
            self.play_trigger_effect();
        }
        self.active.set(true);
        if let Some(e) = get(&self.active_effect) {
            e.set_source_transform(&self.transform.borrow());
            e.start(T0);
        }
        if let Some(e) = get(&self.inactive_effect) {
            e.stop(T0);
        }
        if let Some(e) = get(&self.single) {
            e.set_source_transform(&self.transform.borrow());
            if e.is_started() {
                e.stop(T0);
            }
            e.start(T0);
        }
        let pv = self.pick_vec();
        let feed_button = match get(&self.control) {
            None => {
                self.control_idle.set(false);
                true
            }
            Some(c) => {
                let idle = !c.is_started();
                self.control_idle.set(idle);
                if !idle {
                    c.set_float_params(P_STRENGTH, &[1.0]);
                    c.set_vector_params(P_POS, &pv);
                }
                !idle
            }
        };
        if feed_button && let Some(b) = get(&self.button) {
            b.set_float_params(P_STRENGTH, &[1.0]);
            b.set_vector_params(P_POS, &pv);
        }
        self.capturing.set(true);
        self.base.set_capture();
        ViewInputControlInterface::set_cursor_by_id(&self.base, self.base.cursor_id.get());
        true
    }

    pub fn on_mouse_move(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        if !self.pick_terrain(x, y) {
            if let Some(e) = get(&self.inactive_effect) {
                e.stop(T0);
            }
            return true;
        }
        self.move_to_pick();
        let pv = self.pick_vec();
        if self.capturing.get() && !self.control_idle.get() {
            if let Some(c) = get(&self.control) {
                c.set_vector_params(P_POS, &pv);
            }
            if let Some(b) = get(&self.button) {
                b.set_vector_params(P_POS, &pv);
            }
        }
        if let Some(e) = get(&self.active_effect) {
            e.set_source_transform(&self.transform.borrow());
        }
        let Some(e) = get(&self.inactive_effect) else { return true };
        if !self.active.get() && !e.is_started() {
            e.start(T0);
        }
        e.set_source_transform(&self.transform.borrow());
        true
    }

    /// `set_terrain_controlled_effect_state` is dispatched virtually through `ViewInputControlEffectVirt`, so a derived type's override is used.
    pub fn on_mouse_up_l(&self, this: &dyn ViewInputControlEffectVirt, _x: i32, _y: i32, modifiers: u32) -> bool {
        if !self.capturing.get() {
            return false;
        }
        self.active.set(false);
        if let Some(e) = get(&self.active_effect) {
            e.stop(T0);
        }
        if let Some(e) = get(&self.inactive_effect) {
            e.set_source_transform(&self.transform.borrow());
            e.start(T0);
        }
        if let Some(c) = get(&self.control) {
            c.set_float_params(P_STRENGTH, &[0.0]);
        }
        if let Some(b) = get(&self.button) {
            b.set_float_params(P_STRENGTH, &[0.0]);
        }
        if get(&self.control).is_some() {
            if self.control_idle.get() {
                this.set_terrain_controlled_effect_state(true);
            } else if (modifiers.trunc::<u8>() & 2) != 0 {
                this.set_terrain_controlled_effect_state(false);
            }
        }
        self.base.release_capture();
        self.capturing.set(false);
        true
    }

    /// Stops `_inactive` with `Stop(0)`, then runs the base's mouse-exit handling.
    pub fn on_mouse_exit(&self) -> bool {
        if let Some(e) = get(&self.inactive_effect) {
            e.stop(T0);
        }
        ViewInputControlInterface::on_mouse_exit(&self.base)
    }

    /// Places and starts `_control` (without a null check), or stops it, depending on `on`.
    pub fn set_terrain_controlled_effect_state(&self, on: bool) {
        let c = get(&self.control).expect("SetTerrainControlledEffectState: null control effect");
        if on {
            c.set_source_transform(&self.transform.borrow());
            c.start(T0);
        } else {
            c.stop(T0);
        }
    }

    fn recreate_by_name(&self, slot: &Effect, name: &str) -> bool {
        *slot.borrow_mut() = None;
        let mut out = None;
        let ok = self.em().create_visual_effect_by_name(name, &mut out);
        *slot.borrow_mut() = out;
        ok
    }

    fn recreate_by_ids(&self, slot: &Effect, kind: u32) -> bool {
        *slot.borrow_mut() = None;
        let mut out = None;
        let ok = self.em().create_visual_effect_by_ids(self.group_id.get(), kind, &mut out);
        *slot.borrow_mut() = out;
        ok
    }

    fn probe_triggers(&self) -> bool {
        let name = self.name.borrow().clone();
        let em = self.em();
        self.has_button_trigger.set(em.has_visual_effect(&format!("{name}_button_trigger")));
        self.has_trigger.set(em.has_visual_effect(&format!("{name}_trigger")));
        self.has_button_trigger.get() || self.has_trigger.get()
    }

    /// Stores the name and probes for `_button_trigger` and `_trigger`. Then recreates `_button`, `_single`, `_control`, `_active` and `_inactive`, and sets the any-found flag if any were found. Finally starts `_button` with `Start(0)`.
    pub fn set_effect_name(&self, name: &str) {
        *self.name.borrow_mut() = name.to_string();
        let mut any = self.probe_triggers();
        let n = name.to_string();
        any |= self.recreate_by_name(&self.button, &format!("{n}_button"));
        any |= self.recreate_by_name(&self.single, &format!("{n}_single"));
        any |= self.recreate_by_name(&self.control, &format!("{n}_control"));
        any |= self.recreate_by_name(&self.active_effect, &format!("{n}_active"));
        any |= self.recreate_by_name(&self.inactive_effect, &format!("{n}_inactive"));
        self.has_effects.set(any);
        if let Some(b) = get(&self.button) {
            b.start(T0);
        }
    }

    /// Stores the group id and probes the name's triggers. Then recreates the effects by group and type: `_button` (type 5), `_single` (4), `_control` (7), `_active` (1) and `_inactive` (2). Sets the any-found flag if any were found, then starts `_button` with `Start(0)`.
    pub fn set_effect_group_id(&self, id: u32) {
        self.group_id.set(id);
        let mut any = self.probe_triggers();
        any |= self.recreate_by_ids(&self.button, 5);
        any |= self.recreate_by_ids(&self.single, 4);
        any |= self.recreate_by_ids(&self.control, 7);
        any |= self.recreate_by_ids(&self.active_effect, 1);
        any |= self.recreate_by_ids(&self.inactive_effect, 2);
        self.has_effects.set(any);
        if let Some(b) = get(&self.button) {
            b.start(T0);
        }
    }
}
