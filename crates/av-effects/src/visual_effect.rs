//! A visual effect: a list of component effects, each with its own local transform, plus four transforms (effect, source, the combined world transform, and the source copy the components are placed with). It also holds a parameter store that `apply_params` replays into new components, and the owning manager.
//! Memory is owned by `Rc`. The reference count is still kept, but the last `Rc` frees the value rather than a deleting destructor.
//! Components are `Rc<dyn ComponentEffect>`. The record keeps explicit `add_ref` and `release` calls on them (in `add_component_effect` and the record's drop). Reallocating the record vector moves the `Rc`s instead of copying records; the reference counts end the same.
//! Parameter index 19: `set_float_params` accepts `param <= 19`, but the vector holds 19 records, so index 19 lives in the spare capacity past the end. It starts uninitialized, is never replayed by `apply_params`, and is kept in `param_slack`, starting at zero.
//! The start-message fields are not set by the constructor, so they are zero until `set_description`.
//! `set_model_from_occupant` passes a pointer to the `Rc<dyn ModelInstanceInterface>` as void parameter 7, the convention other effects use for object params.

use av_api::prelude::ctx;
use av_iface::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use crate::effects_manager::{EffectsManager, ManagedVisualEffect};
use crate::misc_effect_definitions::FxEffectDescription;
use framework::cast::*;

/// Interface query answers only the `Object` and `ComponentEffect` IIDs. It does not answer the `VisualEffectInterface` IID.
pub const IID_IGZUNKNOWN: u32 = 0x00000001;

/// Rotation table used by `make_transform_from_rotation`: 1, 0, -1, 0. Read as ints by `set_transforms`.
pub const K_ROT_TABLE: [i32; 4] = [1, 0, -1, 0];

/// Identity transform as the constructor sets it: counter and flags 0, identity rotation, zero translation, and the trailing 1.0 set.
pub fn identity_transform() -> Transform {
    let mut t = Transform::default();
    set_identity(&mut t);
    t
}

/// Resets the rotation rows and the trailing 1.0 to identity, leaving the counter and flag bytes untouched.
fn set_identity(t: &mut Transform) {
    set_rot_identity(t);
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
}

/// Sets only the 3x3 rotation to identity, leaving translation unchanged. Used by `set_transforms` when effect flag bit 6 is set and the transform's flag byte has bit 2 set.
fn set_rot_identity(t: &mut Transform) {
    t.rot.rows =
        [Vector3 { x: 1.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }];
}

/// The reset that `set_description` and `set_transforms` apply to a transform whose flag byte is set: identity, flag 0, counter plus one.
fn reset_if_flagged(t: &mut Transform) {
    if t.flags != 0 {
        set_identity(t);
        t.flags = 0;
        t.generation = t.generation.wrapping_add(1);
    }
}

/// A component record: the component's local transform, the component (reference-counted), an int that `add_component_effect` sets to -1, and flags (bit 2: `check_if_stopped` skips the component).
pub struct ComponentRec {
    pub transform: Transform,
    pub component: Option<Rc<dyn ComponentEffect>>,
    pub effect_index: i32,
    pub counter: u32,
    pub flags: u64,
}

impl Default for ComponentRec {
    /// The record `add_component_effect` builds: identity transform with both flag bytes 0, no component, and the trailing fields zero.
    fn default() -> Self {
        ComponentRec { transform: identity_transform(), component: None, effect_index: 0, counter: 0, flags: 0 }
    }
}

impl Drop for ComponentRec {
    /// Releases the held component when the record is dropped.
    fn drop(&mut self) {
        if let Some(c) = self.component.take() {
            c.release();
        }
    }
}

/// Parameter record: offset of the param's floats in the float vector (u16) and their count (u16). A count of 0 means unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParamRec {
    pub offset: u16,
    pub count: u16,
}

pub struct VisualEffect {
    /// Self handle: the end-of-effect message (`&self`) carries the effect.
    pub me: Weak<VisualEffect>,
    /// Reference count.
    pub ref_count: Cell<u32>,
    /// The effect's name, a string set by the manager.
    pub name: RefCell<String>,
    /// Plain scalar state; never borrowed across component, manager or message calls.
    pub(crate) st: RefCell<VisualEffectState>,
    /// Transform of the effect as a whole.
    pub effect: RefCell<Transform>,
    /// Transform of the source.
    pub source: RefCell<Transform>,
    /// Combined transform handed to the components.
    pub world: RefCell<Transform>,
    /// The source transform the components' local transforms are composed with.
    pub xf8: RefCell<Transform>,
    /// A list of `ComponentRec`.
    pub components: RefCell<Vec<ComponentRec>>,
    /// A list of `ParamRec` (19 records once used).
    pub params: RefCell<Vec<ParamRec>>,
    /// A list of floats.
    pub floats: RefCell<Vec<f32>>,
    /// The owner, an `EffectsManager` whose reference count is raised when the effect is created.
    /// It is the concrete manager because Start/StopAncilliary are called on it directly.
    pub manager: RefCell<Option<Rc<EffectsManager>>>,
}

/// Plain scalar data of [`VisualEffect`] (no handles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VisualEffectState {
    /// Slot in the manager (-1: none).
    pub manager_slot: i32,
    /// Whether the effect has started. See `is_stopping` for the stopping flag.
    pub is_started: bool,
    pub is_stopping: bool,
    /// A nine-bit set of the effect description's flags.
    pub flags: u64,
    /// The finish notify message (type, data 1).
    pub finish_msg_type: u32,
    pub finish_msg_data: u32,
    /// The start message (type, data 1, data 2) from the description.
    pub start_msg_type: i32,
    pub start_msg_data1: i32,
    pub start_msg_data2: i32,
    /// Record 19, in the slack of the 19-record buffer (see the module doc).
    pub param_slack: ParamRec,
    pub screen_shake_id: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<VisualEffectState>();
};

impl VisualEffect {
    /// Creates an effect with count 0, an empty name, the manager slot set to -1 (no manager), not started, flags and message zero, four identity transforms with zero counter and flags, and empty vectors.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| VisualEffect {
            me: me.clone(),
            ref_count: Cell::new(0),
            name: RefCell::new(String::new()),
            st: RefCell::new(VisualEffectState {
                manager_slot: -1,
                is_started: false,
                is_stopping: false,
                flags: 0,
                finish_msg_type: 0,
                finish_msg_data: 0,
                start_msg_type: 0,
                start_msg_data1: 0,
                start_msg_data2: 0,
                param_slack: ParamRec::default(),
                screen_shake_id: 0,
            }),
            effect: RefCell::new(identity_transform()),
            source: RefCell::new(identity_transform()),
            world: RefCell::new(identity_transform()),
            xf8: RefCell::new(identity_transform()),
            components: RefCell::new(Vec::new()),
            params: RefCell::new(Vec::new()),
            floats: RefCell::new(Vec::new()),
            manager: RefCell::new(None),
        })
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count and returns the new value. Memory is owned by the `Rc`, so reaching zero frees nothing here.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }

    /// Starts the effect. Does nothing without a manager. Every component is started with `t`. When `t` is not 2 and a manager slot is set, the manager's `start_ancilliary` is called with this effect.
    /// If a start message type is set and the message server is available, a standard message is posted with that type, data 1, data 2, and this effect attached. Attaching holds an `Rc` to the effect rather than touching the reference count.
    /// Then the started flag is set and the stopping flag cleared.
    pub fn start(&self, t: VisualEffectTransitionType) {
        let Some(mgr) = self.manager.borrow().clone() else { return };
        let mut i = 0;
        while let Some(c) = self.component_at(i) {
            c.start(t);
            i += 1;
        }
        if t.0 != 2 && self.st.borrow().manager_slot >= 0 {
            mgr.start_ancilliary(self);
        }
        let (msg_type, msg_d1, msg_d2) = {
            let st = self.st.borrow();
            (st.start_msg_type, st.start_msg_data1, st.start_msg_data2)
        };
        if msg_type != 0
            && let Some(ms2) = crate::effects_manager::sl_ms2()
        {
            let msg = StandardMessage::new();
            msg.set_type(msg_type.cast_unsigned());
            msg.set_data(1, u64::from(msg_d1.cast_unsigned()));
            msg.set_data(2, u64::from(msg_d2.cast_unsigned()));
            if let Some(me) = self.me.upgrade() {
                msg.set_unknown(Some(
                    framework::concrete_slot::published::<dyn av_iface::VisualEffectInterface>(me) as Rc<dyn Object>
                ));
            }
            let msg: MessageRef = msg;
            ms2.message_post(&msg, false);
        }
        self.st.borrow_mut().is_started = true;
        self.st.borrow_mut().is_stopping = false;
    }

    /// Stops the effect. Does nothing without a manager. `t == 0` sets bit 2 of the flags, and every component is stopped with `t`.
    /// When `t` is not 2: if a manager slot is set, the manager's `stop_ancilliary` is called. `t == 0` keeps started as it is and sets stopping; otherwise both started and stopping are cleared.
    /// `t == 2` clears both.
    pub fn stop(&self, t: VisualEffectTransitionType) {
        let Some(mgr) = self.manager.borrow().clone() else { return };
        let mut t = t;
        if t.0 == 0 {
            t = VisualEffectTransitionType((self.st.borrow().flags & effect_flags::HARD_STOP != 0).into());
        }
        let mut i = 0;
        while let Some(c) = self.component_at(i) {
            c.stop(t);
            i += 1;
        }
        let stopping = if t.0 == 2 {
            self.st.borrow_mut().is_started = false;
            false
        } else {
            if self.st.borrow().manager_slot >= 0 {
                mgr.stop_ancilliary(self);
            }
            if t.0 == 0 {
                true
            } else {
                self.st.borrow_mut().is_started = false;
                false
            }
        };
        self.st.borrow_mut().is_stopping = stopping;
    }

    /// Returns the started flag.
    pub fn is_started(&self) -> bool {
        self.st.borrow().is_started
    }

    /// Returns the stopping flag.
    pub fn is_stopping(&self) -> bool {
        self.st.borrow().is_stopping
    }

    /// Stops the effect (type 1) if it is started, then clears and releases the manager.
    pub fn shutdown(&self) {
        if self.st.borrow().is_started {
            self.stop(VisualEffectTransitionType::HARD);
        }
        let m = self.manager.borrow_mut().take();
        drop(m);
    }

    /// Sets the effect transform, keeping the current source transform, via `set_transforms`.
    pub fn set_effect_transform(&self, t: &Transform) {
        let src = self.source.borrow().clone();
        self.set_transforms(&src, t);
    }

    /// Sets the source transform, keeping the current effect transform, via `set_transforms`.
    pub fn set_source_transform(&self, t: &Transform) {
        let eff = self.effect.borrow().clone();
        self.set_transforms(t, &eff);
    }

    /// Stores the source and effect transforms, bumping each counter and copying the flag byte.
    /// If effect flag bit 6 is set, a transform whose flag byte has bit 2 gets an identity rotation, that bit is cleared, and its counter is incremented.
    /// If effect flag bit 3 is clear, world = effect and the placement source = source. If it is set, world = effect multiplied by source (the copy's flag byte is zeroed), and the placement source is reset to identity if flagged.
    /// If effect flag bit 0 is set, the view's rotation is applied: a Y rotation taken from `K_ROT_TABLE`, about the placement source's translation as seen through world, is premultiplied into world.
    /// Each component gets `set_transforms` with its local transform multiplied into the placement source, and world.
    pub fn set_transforms(&self, source: &Transform, effect: &Transform) {
        let flags = self.st.borrow().flags;
        {
            let mut s = self.source.borrow_mut();
            let mut e = self.effect.borrow_mut();
            s.assign(source);
            e.assign(effect);
            if flags & 0x40 != 0 {
                if s.flags & 4 != 0 {
                    set_rot_identity(&mut s);
                    s.flags &= 0xfb;
                    s.generation = s.generation.wrapping_add(1);
                }
                if e.flags & 4 != 0 {
                    set_rot_identity(&mut e);
                    e.flags &= 0xfb;
                    e.generation = e.generation.wrapping_add(1);
                }
            }
            if flags & 8 == 0 {
                self.world.borrow_mut().assign(&e);
                self.xf8.borrow_mut().assign(&s);
            } else {
                let mut l = e.clone();
                l.generation = 0;
                l.mul_assign(&s);
                self.world.borrow_mut().assign(&l);
                reset_if_flagged(&mut self.xf8.borrow_mut());
            }
        }
        if flags & 1 != 0 {
            // Reads the rotation from the view utilities.
            let rot = ctx().view_utilities().rotation();
            let c0 = K_ROT_TABLE[(rot & 3).wrap::<usize>()].to_f32_lossy();
            let c1 = K_ROT_TABLE[(rot.wrapping_add(1) & 3).wrap::<usize>()].to_f32_lossy();
            let c3 = K_ROT_TABLE[(rot.wrapping_add(3) & 3).wrap::<usize>()].to_f32_lossy();
            let (px, py, pz) = {
                let x = self.xf8.borrow();
                (x.trans_scale[0], x.trans_scale[1], x.trans_scale[2])
            };
            let mut w = self.world.borrow_mut();
            let r = w.rot.rows;
            // Applies the world transform to the point, row by row.
            let x4 = r[0].x * px + r[0].y * py + r[0].z * pz;
            let y5 = r[1].x * px + r[1].y * py + r[1].z * pz;
            let z1 = px * r[2].x + py * r[2].y + pz * r[2].z;
            let s = w.trans_scale[3];
            let wx = x4 * s + w.trans_scale[0];
            let wy = y5 * s + w.trans_scale[1];
            let wz = z1 * s + w.trans_scale[2];
            // Applies the rotation to it. Zero products are deliberately kept so that infinities and NaNs propagate.
            let wy0 = wy * 0.0;
            let a = wx * c0 + wy0 + wz * c1;
            let b = wx * 0.0 + wy + wz * 0.0;
            let c = wx * c3 + wy0 + wz * c0;
            let mut l = Transform { generation: 0, flags: 5, ..Default::default() };
            l.rot.rows = [
                Vector3 { x: c0, y: 0.0, z: c1 },
                Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                Vector3 { x: c3, y: 0.0, z: c0 },
            ];
            l.trans_scale = [wx - a, wy - b, wz - c, 1.0];
            l.mul_assign(&w);
            w.assign(&l);
        }
        let mut i = 0;
        loop {
            let (comp, local) = {
                let comps = self.components.borrow();
                let Some(rec) = comps.get(i) else { break };
                (rec.component.clone(), rec.transform.clone())
            };
            let mut l = self.xf8.borrow().clone();
            l.generation = 0;
            l.mul_assign(&local);
            let world = self.world.borrow().clone();
            comp.expect("cComponentRec without component (the original calls through null)").set_transforms(&l, &world);
            i += 1;
        }
    }

    /// Calls `apply_effect` with `dt` on every component that is started.
    pub fn apply_effect(&self, dt: f32) {
        let mut i = 0;
        while let Some(c) = self.component_at(i) {
            if c.is_started() {
                c.apply_effect(dt);
            }
            i += 1;
        }
    }

    /// The component of record `i` (re-reading the vector's end each step, like the original).
    fn component_at(&self, i: usize) -> Option<Rc<dyn ComponentEffect>> {
        let comps = self.components.borrow();
        let rec = comps.get(i)?;
        Some(rec.component.clone().expect("cComponentRec without component (the original calls through null)"))
    }

    /// Takes the occupant's placeable object, held for the duration of the call. If it has models, the first model's transform (into an identity transform) becomes the source transform, and the model is passed as void parameter 7. Returns 1 if there was a model, else 0.
    pub fn set_model_from_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        let occ = occ.expect("SetModelFromOccupant(null): the original calls through null");
        let Some(po) = occ.get_placeable_object() else { return 0 };
        // PlaceableObject3D is a counted class: the AddRef/Release pair around the work
        framework::refcount::add_ref(&*po); // Takes a reference on the placeable object for the duration of the call.
        let mut n = po.get_model_count().cast_unsigned();
        let mut ret = 0;
        if n != 0 {
            // StackAllocator<ModelInstanceInterface*, 32, 1>::New(n): a buffer of n pointers.
            let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; n as usize];
            po.get_models(&mut models, &mut n);
            if let Some(m) = models.first().cloned().flatten() {
                self.st.borrow_mut().flags &= !effect_flags::VIEW_RELATIVE;
                let mut t = identity_transform();
                m.get_transform(&mut t);
                self.set_source_transform(&t);
                let p = &raw const m as *mut c_void;
                self.set_void_params(VisualEffectParamType::VOID_7, &[p]);
                ret = 1;
            }
        }
        framework::refcount::release(&*po); // Releases that reference afterwards.
        ret
    }

    /// Stores the finish-notify message type and data.
    pub fn set_finish_notify_message(&self, message_type: u32, msg_data: u32) {
        self.st.borrow_mut().finish_msg_type = message_type;
        self.st.borrow_mut().finish_msg_data = msg_data;
    }

    /// Sets a vector parameter by passing its `count * 3` floats to `set_float_params`.
    pub fn set_vector_params(&self, param_type: VisualEffectParamType, values: &[Vector3]) -> bool {
        let f: Vec<f32> = values.iter().flat_map(|v| [v.x, v.y, v.z]).collect();
        self.set_float_params(param_type, &f)
    }

    /// Sets float parameters. Returns false for an index above 19, an empty slice, or when effect flag bit 4 is set.
    /// The record vector is sized to 19 on first use. An unset record takes the end of the float vector as its offset and the slice length as its count, and the float vector grows to fit. A record already set with a different count returns false.
    /// The floats are copied in and every component's `set_float_params` is called; the result is the OR of their results.
    pub fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        let ty = param_type.0;
        let count = values.len().trunc::<i32>();
        if ty > 19 || count <= 0 || self.st.borrow().flags & effect_flags::NO_PROPAGATE != 0 {
            return false;
        }
        {
            let mut params = self.params.borrow_mut();
            if params.is_empty() {
                params.resize(19, ParamRec::default());
            }
            let mut rec = self.param_get(&params, ty as usize);
            let mut floats = self.floats.borrow_mut();
            if rec.count == 0 {
                // Offset is the float vector's byte length divided by four, computed in 32 bits and stored as u16.
                rec.offset = (((floats.len() * 4).trunc::<u32>()) >> 2).trunc::<u16>();
                rec.count = count.trunc::<u16>();
                self.param_set(&mut params, ty as usize, rec);
                floats.resize(rec.offset as usize + count.wrap::<usize>(), 0.0);
            } else if i32::from(rec.count) != count {
                return false;
            }
            let off = rec.offset as usize;
            floats[off..off + count.wrap::<usize>()].copy_from_slice(values);
        }
        let mut r = false;
        let mut i = 0;
        while let Some(c) = self.component_at(i) {
            r |= c.set_float_params(param_type, values);
            i += 1;
        }
        r
    }

    fn param_get(&self, params: &[ParamRec], i: usize) -> ParamRec {
        params.get(i).copied().unwrap_or_else(|| self.st.borrow().param_slack)
    }

    fn param_set(&self, params: &mut [ParamRec], i: usize, r: ParamRec) {
        match params.get_mut(i) {
            Some(p) => *p = r,
            None => self.st.borrow_mut().param_slack = r,
        }
    }

    /// Sets void parameters. Returns false with flag bit 4 set or with no components; otherwise the OR of every component's `set_void_params` result.
    pub fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        if self.st.borrow().flags & effect_flags::NO_PROPAGATE != 0 {
            return false;
        }
        let mut r = false;
        let mut i = 0;
        while let Some(c) = self.component_at(i) {
            r |= c.set_void_params(param_type, values);
            i += 1;
        }
        r
    }

    /// Copies the effect transform out. The returned bool is the copied flag byte.
    pub fn get_effect_transform(&self, t: &mut Transform) -> bool {
        t.assign(&self.effect.borrow());
        t.flags != 0
    }

    /// Copies the source transform out.
    pub fn get_source_transform(&self, t: &mut Transform) -> bool {
        t.assign(&self.source.borrow());
        t.flags != 0
    }

    /// Applies a description: the flags are taken from it, and the finish-notify message and one further field are zeroed. The four transforms are reset to identity when flagged.
    /// The start message is copied from the description's message fields. The parameter records are cleared, but the float vector is kept.
    pub fn set_description(&self, d: &FxEffectDescription) {
        self.st.borrow_mut().flags = d.id;
        self.st.borrow_mut().finish_msg_type = 0;
        self.st.borrow_mut().screen_shake_id = 0;
        reset_if_flagged(&mut self.effect.borrow_mut());
        reset_if_flagged(&mut self.source.borrow_mut());
        reset_if_flagged(&mut self.world.borrow_mut());
        reset_if_flagged(&mut self.xf8.borrow_mut());
        self.st.borrow_mut().start_msg_type = d.int_40;
        self.st.borrow_mut().start_msg_data1 = d.unused_44[0].cast_signed();
        self.st.borrow_mut().start_msg_data2 = d.unused_44[1].cast_signed();
        self.params.borrow_mut().clear();
    }

    /// Tests an effect flag bit in a 9-bit set. A bit index of 9 or above panics.
    pub fn check_effect_flag(&self, bit: u32) -> bool {
        assert!(bit < 9, "bitset test argument out of range (std::out_of_range in the original)");
        self.st.borrow().flags >> bit & 1 != 0
    }

    /// Replays every set parameter record, in index order, into each component via `set_float_params`.
    pub fn apply_params(&self) {
        let mut i = 0;
        while let Some(c) = self.component_at(i) {
            let mut k = 0;
            loop {
                let (rec, vals) = {
                    let params = self.params.borrow();
                    let Some(&rec) = params.get(k) else { break };
                    let floats = self.floats.borrow();
                    let off = rec.offset as usize;
                    let vals = if rec.count != 0 { floats[off..off + rec.count as usize].to_vec() } else { Vec::new() };
                    (rec, vals)
                };
                if rec.count != 0 {
                    c.set_float_params(VisualEffectParamType(k.trunc::<u32>()), &vals);
                }
                k += 1;
            }
            i += 1;
        }
    }

    /// Reports whether the effect has finished. True when it is not started or has no manager slot set.
    /// False when flag bit 1 is set, while any component not marked (record flag bit 2) is still started, or when flag bit 7 is set and the effect is not stopping.
    /// Otherwise the effect is stopped (type 1). If a finish message type is set, a standard message with that type and data 1 is posted to the message server. Returns true.
    pub fn check_if_stopped(&self) -> bool {
        if !self.st.borrow().is_started || self.st.borrow().manager_slot < 0 {
            return true;
        }
        if self.st.borrow().flags & effect_flags::NO_AUTO_STOP != 0 {
            return false;
        }
        let mut i = 0;
        loop {
            let c = {
                let comps = self.components.borrow();
                let Some(rec) = comps.get(i) else { break };
                if rec.flags & 4 != 0 {
                    None
                } else {
                    Some(rec.component.clone().expect("cComponentRec without component"))
                }
            };
            if let Some(c) = c
                && c.is_started()
            {
                return false;
            }
            i += 1;
        }
        if self.st.borrow().flags & effect_flags::NO_LOD_STOP != 0 && !self.st.borrow().is_stopping {
            return false;
        }
        self.stop(VisualEffectTransitionType::HARD);
        let ty = self.st.borrow().finish_msg_type;
        if ty == 0 {
            return true;
        }
        let Some(ms2) = sl_ms2() else { return true };
        let msg = StandardMessage::new();
        msg.set_type(ty);
        msg.set_data(1, u64::from(self.st.borrow().finish_msg_data));
        ms2.message_post(&(msg as MessageRef), false);
        true
    }

    /// Pushes a default record with its marker set to -1 and its transform copied from `t`.
    /// Stores the component, taking a reference to the new one and releasing the previous one when they differ.
    /// Then sets the component's transforms to its current transform multiplied by the record's transform, in world space. Returns true.
    pub fn add_component_effect(&self, comp: Option<&Rc<dyn ComponentEffect>>, t: Option<&Transform>) -> bool {
        let t = t.expect("AddComponentEffect(.., null): the original reads through null");
        let local = {
            let mut comps = self.components.borrow_mut();
            comps.push(ComponentRec::default());
            let rec = comps.last_mut().unwrap();
            rec.effect_index = -1;
            rec.transform.assign(t);
            let same = match (&rec.component, comp) {
                (None, None) => true,
                (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                _ => false,
            };
            if !same {
                if let Some(c) = comp {
                    c.add_ref();
                }
                let old = std::mem::replace(&mut rec.component, comp.cloned());
                if let Some(o) = old {
                    o.release();
                }
            }
            rec.transform.clone()
        };
        let c = comp.expect("AddComponentEffect(null, ..): the original calls through null");
        let mut l = self.xf8.borrow().clone();
        l.generation = 0;
        l.mul_assign(&local);
        let world = self.world.borrow().clone();
        c.set_transforms(&l, &world);
        true
    }
}

/// `SL::spMS2` as stored in the av_iface (`dyn Any`), as in `av-sim/src/protection_simulator.rs`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

impl Drop for VisualEffect {
    /// Drop releases the manager, frees the float and param vectors, then destroys the component records from last to first, each releasing its component.
    fn drop(&mut self) {
        drop(self.manager.get_mut().take());
        let comps = self.components.get_mut();
        while let Some(r) = comps.pop() {
            drop(r);
        }
    }
}

impl Object for VisualEffect {
    // Answers the component-effect interface ID (0x2c279933) with the embedded component-effect subobject, and the effect's own ID (1) with the effect itself.
    // An extra ID, 0xffff_0c01, also returns the effect itself, for receivers that cast a message's unknown pointer to the visual effect interface. The game's own interfaces do not include this ID.
    framework::interfaces! { VisualEffect {
        dyn ComponentEffect,
        dyn Object,
        dyn VisualEffectInterface,
    } }

    // The count is behaviour: the manager's pools read it (an effect at count 1 is held by the pool only), and Release decrements and deletes at zero. It is written out rather than using a shared reference-count helper, because that helper does not do this.

    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => VisualEffect::add_ref(self),
            framework::refcount::Op::Release => VisualEffect::release(self),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl VisualEffectInterface for VisualEffect {
    fn as_component_effect(self: Rc<Self>) -> Option<Rc<dyn ComponentEffect>> {
        Some(self)
    }
    fn start(&self, transition: VisualEffectTransitionType) {
        VisualEffect::start(self, transition);
    }
    fn stop(&self, transition: VisualEffectTransitionType) {
        VisualEffect::stop(self, transition);
    }
    fn is_started(&self) -> bool {
        VisualEffect::is_started(self)
    }
    fn is_stopping(&self) -> bool {
        VisualEffect::is_stopping(self)
    }
    fn set_effect_transform(&self, transform: &Transform) {
        VisualEffect::set_effect_transform(self, transform);
    }
    fn set_source_transform(&self, transform: &Transform) {
        VisualEffect::set_source_transform(self, transform);
    }
    fn set_model_from_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        VisualEffect::set_model_from_occupant(self, occupant)
    }
    fn set_finish_notify_message(&self, message_type: u32, msg_data: u32) {
        VisualEffect::set_finish_notify_message(self, message_type, msg_data);
    }
    fn set_vector_params(&self, param_type: VisualEffectParamType, values: &[Vector3]) -> bool {
        VisualEffect::set_vector_params(self, param_type, values)
    }
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        VisualEffect::set_float_params(self, param_type, values)
    }
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        VisualEffect::set_void_params(self, param_type, values)
    }
    fn get_effect_transform(&self, out: &mut Transform) -> bool {
        VisualEffect::get_effect_transform(self, out)
    }
    fn get_source_transform(&self, out: &mut Transform) -> bool {
        VisualEffect::get_source_transform(self, out)
    }
    fn add_component_effect(&self, component: Option<&Rc<dyn ComponentEffect>>, transform: Option<&Transform>) -> bool {
        VisualEffect::add_component_effect(self, component, transform)
    }
    fn check_effect_flag(&self, bit: u32) -> bool {
        VisualEffect::check_effect_flag(self, bit)
    }
}

/// The component-effect subobject implements the component interface through non-virtual forwarders to the effect: Start, Stop, `IsStarted`, `SetTransforms`, `ApplyEffect`, `SetFloatParams`, `SetVoidParams`, `AddRef` and Release.
impl ComponentEffect for VisualEffect {
    fn start(&self, transition: VisualEffectTransitionType) {
        VisualEffect::start(self, transition);
    }
    fn stop(&self, transition: VisualEffectTransitionType) {
        VisualEffect::stop(self, transition);
    }
    fn is_started(&self) -> bool {
        VisualEffect::is_started(self)
    }
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        VisualEffect::set_transforms(self, source, effect);
    }
    fn apply_effect(&self, seconds: f32) {
        VisualEffect::apply_effect(self, seconds);
    }
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        VisualEffect::set_float_params(self, param_type, values)
    }
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        VisualEffect::set_void_params(self, param_type, values)
    }
    fn add_ref(&self) -> u32 {
        VisualEffect::add_ref(self)
    }
    fn release(&self) -> u32 {
        VisualEffect::release(self)
    }
}

/// The manager's view of the concrete effect, held as a reference-counted `VisualEffect`.
impl ManagedVisualEffect for VisualEffect {
    /// The first word of the description flags.
    fn description_flags(&self) -> u32 {
        self.st.borrow().flags.trunc::<u32>()
    }
    fn source_transform(&self) -> Transform {
        self.source.borrow().clone()
    }
    /// Applies the effect; the argument is a float in seconds.
    fn apply_effect(&self, seconds: f32) {
        VisualEffect::apply_effect(self, seconds);
    }
}

/// The bits of the effect description's flags word: the switches of an `effect` block as parsed, and the methods that test them.
pub mod effect_flags {
    /// `-viewRelative`: the source transform follows the view. A rotation change sets it again, and attaching a model clears it.
    pub const VIEW_RELATIVE: u64 = 0x1;
    /// `-noAutoStop`: the periodic stop check never stops a started effect by itself.
    pub const NO_AUTO_STOP: u64 = 0x2;
    /// `-hardStop`: Stop(0) becomes a hard stop.
    pub const HARD_STOP: u64 = 0x4;
    /// `-rigid`.
    pub const RIGID: u64 = 0x8;
    /// `-noPropagate`: the float, vector and void parameter setters refuse every parameter.
    pub const NO_PROPAGATE: u64 = 0x10;
    /// `-applyCursor`: the animation tick passes the cursor ray as parameter 9.
    pub const APPLY_CURSOR: u64 = 0x20;
    /// `-ignoreOrientation`.
    pub const IGNORE_ORIENTATION: u64 = 0x40;
    /// `-noLODStop`: the stop check stops an effect whose components are all done only once it is stopping.
    pub const NO_LOD_STOP: u64 = 0x80;
    /// `-manualRestart`.
    pub const MANUAL_RESTART: u64 = 0x100;
}

/// Test fake for the view-utilities service: the drivers set its zoom and rotation fields, and this fake hands them out (zoom 0).
#[cfg(test)]
pub(crate) mod test_view_utilities {}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync_with_no_manager_slot() {
        fn ok<T: Send + Sync>() {}
        ok::<VisualEffectState>();
        let e = VisualEffect::new();
        let st = e.st.borrow();
        assert_eq!(st.manager_slot, -1);
        assert!(!st.is_started && !st.is_stopping);
        assert_eq!(st.flags, 0);
    }

    /// Behaviour: clearing the view-relative flag keeps the other flags. Why: the single-statement
    /// read-modify-write used to borrow the state mutably and immutably at once.
    #[test]
    fn clearing_view_relative_flag_does_not_double_borrow() {
        let e = VisualEffect::new();
        e.st.borrow_mut().flags = effect_flags::VIEW_RELATIVE | effect_flags::NO_PROPAGATE;
        e.st.borrow_mut().flags &= !effect_flags::VIEW_RELATIVE;
        assert_eq!(e.st.borrow().flags, effect_flags::NO_PROPAGATE);
    }
}

#[cfg(test)]
mod tests;
