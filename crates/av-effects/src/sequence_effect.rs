//! A sequence plays the visual effects of its items one after the other: each item waits a random time in `[range.x, range.y)`, then the next visual effect is created by name through the effects manager.
//! Bit 0 of the description flags loops, bit 1 is the stop transition and bit 2 the start transition the effect hands to its visual effects.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{LazyLock, Mutex};

use ::av_lib::load_save_help::write_s3d_vector2;
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_api::prelude::ctx;
use av_iface::types::{Transform, Vector2};
use av_iface::*;
use framework::random::Random;

/// The salt `XORed` into the seed of the sequence random generator.
pub const SEQUENCE_EFFECT_RANDOM_SALT: u32 = 0x2c09_c27b;

/// The random generator used by sequence effects. It is seeded lazily on first use, or at [`global_init`], rather than while the image loads. The seed is the wall clock either way.
pub static SEQUENCE_EFFECT_RANDOM: LazyLock<Mutex<Random>> = LazyLock::new(|| {
    Mutex::new(Random::new(static_random_seed(local_now(), SEQUENCE_EFFECT_RANDOM_SALT)).game_static())
});

/// Seeds the sequence random generator with the local time counted as a program-start generator's ([`static_random_seed`]), `XORed` with the salt. The static constants it also initialises are compile-time values here.
pub fn global_init() {
    LazyLock::force(&SEQUENCE_EFFECT_RANDOM);
}

// ---------------------------------------------------------------- SequenceDescription

/// One item of a sequence description, 0x20 bytes in size.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemRec {
    /// The wait before the next item, `[x, y)` seconds.
    pub range: Vector2,
    /// A string holding the name of the visual effect.
    pub name: Vec<u8>,
}

// Vector2 values are read with `::av_lib::load_save_help::read_s3d_vector2`.
use crate::effects_resource::read_records;
use crate::thread_state::THREAD_STATE;
use ::av_lib::load_save_help::read_s3d_vector2;
use framework::cast::*;

/// Reads an item: the range first, then a string via `GetStr` into the shared buffer, which is copied into the item.
pub fn read_item_rec(s: &dyn IStream, item: &mut ItemRec) {
    read_s3d_vector2(s, &mut item.range);
    THREAD_STATE.with(|tls| {
        let in_string = &tls.sequence_effect_in_string;
        let mut in_string = in_string.borrow_mut();
        s.get_gz_str(&mut in_string);
        item.name = in_string.as_str().as_bytes().to_vec();
    });
}

/// A sequence description: the component description base, plus a reference count.
pub struct SequenceDescription {
    /// Self handle: Instantiate (`&self`) hands the description to the new effect.
    me: Weak<SequenceDescription>,
    /// A counter; the memory belongs to the `Rc`.
    ref_count: Cell<u32>,
    pub items: RefCell<Vec<ItemRec>>,
    /// Bit 0 loop, bit 1 stop transition, bit 2 start transition.
    pub flags: Cell<u32>,
}

impl SequenceDescription {
    /// Starts with a reference count of 0 and all fields zeroed. Dropping it only frees the items.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            items: RefCell::new(Vec::new()),
            flags: Cell::new(0),
        })
    }
}

impl ComponentDescription for SequenceDescription {
    fn type_(&self) -> i32 {
        6
    }
    /// Creates a new sequence effect that refers back to this description.
    fn instantiate(&self) -> Option<Rc<dyn ComponentEffect>> {
        let me = self.me.upgrade().expect("cSC4SequenceDescription outlives its Rc");
        Some(SequenceEffect::new(me) as Rc<dyn ComponentEffect>)
    }
    /// Reads a version (`GetUint16`), an item count (`GetUint32`), that many items (see [`read_records`]), then the flags (`GetUint32`). The count and flags default to 0 if a read fails.
    /// A count above the vector limit or a record cut inside the items returns false and leaves the flags unchanged.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        let mut count: u32 = 0;
        s.get_uint32(&mut count);
        let items = read_records(s, &mut self.items.borrow_mut(), count, ItemRec::default, |item| {
            read_item_rec(s, item);
            true
        });
        if !items {
            return false;
        }
        let mut flags: u32 = 0;
        let ok = s.get_uint32(&mut flags);
        self.flags.set(flags);
        ok
    }
    /// Writes version 1 (`SetUint16`), the item count, then each item's vector and name (`SetCharStr`), then the flags (`SetUint32`).
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let items = self.items.borrow();
        s.set_uint32(items.len().trunc::<u32>());
        for item in items.iter() {
            write_s3d_vector2(s, &item.range);
            let mut z = item.name.clone();
            z.push(0);
            // Like a C string, the name stops at its first NUL.
            s.set_rz_char_str(std::ffi::CStr::from_bytes_until_nul(&z).expect("ends with NUL"));
        }
        s.set_uint32(self.flags.get())
    }
    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        let v = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(v);
        v
    }
    /// Decrements the reference count.
    fn release(&self) -> u32 {
        let v = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(v);
        v
    }
}

// ---------------------------------------------------------------- SequenceEffect

/// Initial transform: flags zeroed, rotation set to identity, the following fields zeroed and the final one set to 1.0.
fn ctor_transform() -> Transform {
    Transform { rot: identity3(), trans_scale: [0.0, 0.0, 0.0, 1.0], ..Default::default() }
}

fn identity3() -> av_iface::types::Matrix3 {
    let mut m = av_iface::types::Matrix3::default();
    m.rows[0].x = 1.0;
    m.rows[1].y = 1.0;
    m.rows[2].z = 1.0;
    m
}

/// A sequence effect: the component effect base, plus a reference count.
pub struct SequenceEffect {
    /// A counter; the memory belongs to the `Rc`.
    ref_count: Cell<u32>,
    /// The constructor takes a reference to it, and the destructor releases it: the `Rc`.
    pub description: Rc<SequenceDescription>,
    pub started: Cell<bool>,
    /// Set by the constructor; a soft Start resets the clock only while it is set.
    pub fresh: Cell<bool>,
    /// Time since the start.
    pub time: Cell<f32>,
    /// Current item.
    pub item: Cell<i32>,
    /// Time of the next item.
    pub next_time: Cell<f32>,
    /// The first of the two transforms, handed on as the source transform.
    pub source_transform: RefCell<Transform>,
    /// The second of the two transforms, handed on as the effect transform.
    pub effect_transform: RefCell<Transform>,
    /// `flags >> 2 & 1`, the transition of Start.
    pub start_transition: Cell<u32>,
    /// `flags >> 1 & 1`, the transition of Stop.
    pub stop_transition: Cell<u32>,
    /// The visual effect playing.
    pub current: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A list of effects stopped softly, kept until
    /// they finish.
    pub stopping: RefCell<Vec<Rc<dyn VisualEffectInterface>>>,
}

impl SequenceEffect {
    /// Retains the description and reads its flags without checking, so a description is required.
    pub fn new(description: Rc<SequenceDescription>) -> Rc<Self> {
        let flags = description.flags.get();
        Rc::new(Self {
            ref_count: Cell::new(0),
            description,
            started: Cell::new(false),
            fresh: Cell::new(true),
            time: Cell::new(0.0),
            item: Cell::new(0),
            next_time: Cell::new(0.0),
            source_transform: RefCell::new(ctor_transform()),
            effect_transform: RefCell::new(ctor_transform()),
            start_transition: Cell::new(flags >> 2 & 1),
            stop_transition: Cell::new(flags >> 1 & 1),
            current: RefCell::new(None),
            stopping: RefCell::new(Vec::new()),
        })
    }

    /// Keeps the still-started effects at the front, then erases the tail, releasing those effects from the back.
    pub fn cull_soft_stopped_effects(&self) {
        let mut kept = 0usize;
        let mut i = 0usize;
        while i < self.stopping.borrow().len() {
            let e = self.stopping.borrow()[i].clone();
            if e.is_started() {
                if i > kept {
                    let old = {
                        let mut v = self.stopping.borrow_mut();
                        if Rc::ptr_eq(&v[kept], &e) { None } else { Some(std::mem::replace(&mut v[kept], e.clone())) }
                    };
                    drop(old);
                }
                kept += 1;
            }
            drop(e);
            i += 1;
        }
        loop {
            let last = {
                let mut v = self.stopping.borrow_mut();
                if v.len() <= kept {
                    break;
                }
                v.pop()
            };
            drop(last);
        }
    }

    fn transition(v: u32) -> VisualEffectTransitionType {
        VisualEffectTransitionType(v)
    }
}

impl Drop for SequenceEffect {
    /// Stops the effect with transition 1, then releases the list of effects, the current effect and the description reference.
    fn drop(&mut self) {
        self.stop(VisualEffectTransitionType::HARD);
    }
}

impl ComponentEffect for SequenceEffect {
    /// Starts playback if there are items; a hard start, or the first start, resets the clock and the current item.
    fn start(&self, transition: VisualEffectTransitionType) {
        if self.description.items.borrow().is_empty() {
            self.started.set(false);
        } else {
            self.started.set(true);
            if transition.0 == 0 || self.fresh.get() {
                self.time.set(0.0);
                self.item.set(0);
                self.next_time.set(0.0);
            }
            self.fresh.set(false);
        }
    }

    /// Stops and releases the current effect. A non-soft stop also stops the started effects in the soft-stopped list and releases the whole list from the back.
    fn stop(&self, transition: VisualEffectTransitionType) {
        let cur = self.current.borrow().clone();
        if let Some(cur) = cur {
            cur.stop(transition);
            let old = self.current.borrow_mut().take();
            drop(cur);
            drop(old);
        }
        if transition.0 != 0 && !self.stopping.borrow().is_empty() {
            let mut i = 0usize;
            loop {
                let e = self.stopping.borrow()[i].clone();
                if e.is_started() {
                    e.stop(transition);
                }
                drop(e);
                i += 1;
                if self.stopping.borrow().len() <= i {
                    break;
                }
            }
            loop {
                let last = self.stopping.borrow_mut().pop();
                match last {
                    Some(e) => drop(e),
                    None => break,
                }
            }
        }
        self.started.set(false);
    }

    /// Returns true if the effect is started or any soft-stopped effects remain.
    fn is_started(&self) -> bool {
        if self.started.get() {
            return true;
        }
        !self.stopping.borrow().is_empty()
    }

    /// Copies the given source and effect transforms into the stored fields.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        self.source_transform.borrow_mut().assign(source);
        self.effect_transform.borrow_mut().assign(effect);
    }

    fn apply_effect(&self, seconds: f32) {
        if !self.started.get() {
            self.cull_soft_stopped_effects();
            return;
        }
        let t = seconds + self.time.get();
        self.time.set(t);
        let next = self.next_time.get();
        if !(t >= next) {
            return;
        }
        if next > 0.0 {
            let item = self.item.get().wrapping_add(1);
            self.item.set(item);
            let n = self.description.items.borrow().len() as u64;
            if n <= u64::from(item.cast_unsigned()) {
                if self.description.flags.get() & 1 == 0 {
                    self.stop(Self::transition(self.stop_transition.get()));
                    return;
                }
                self.item.set(0);
            }
            // L1005731f4: a current effect still started is stopped; a soft stop keeps it in the
            // list (AddRef) and culls the list before the current reference goes.
            let cur = self.current.borrow().clone();
            if let Some(cur) = cur
                && cur.is_started()
            {
                cur.stop(Self::transition(self.stop_transition.get()));
                if self.stop_transition.get() == 0 {
                    self.stopping.borrow_mut().push(cur.clone());
                    self.cull_soft_stopped_effects();
                }
                let old = self.current.borrow_mut().take();
                drop(old);
            }
        }
        let (min, max) = {
            let items = self.description.items.borrow();
            let r = &items[self.item.get().wrap::<usize>()];
            (r.range.x, r.range.y)
        };
        let r = SEQUENCE_EFFECT_RANDOM.lock().unwrap().random_double_range_uniform(f64::from(min), f64::from(max));
        self.next_time.set((f64::from(self.next_time.get()) + r).to_f32_lossy());
        let name = {
            let items = self.description.items.borrow();
            items[self.item.get().wrap::<usize>()].name.clone()
        };
        if name.is_empty() {
            return;
        }
        let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager");
        let old = self.current.borrow_mut().take();
        drop(old);
        // c_str(): the manager sees the name up to the first NUL.
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        let name = String::from_utf8_lossy(&name[..end]).into_owned();
        let mut out = None;
        let ok = mgr.create_visual_effect_by_name(&name, &mut out);
        *self.current.borrow_mut() = out;
        if !ok {
            return;
        }
        let cur = self.current.borrow().clone().expect("CreateVisualEffect returned true");
        cur.set_source_transform(&self.source_transform.borrow());
        cur.set_effect_transform(&self.effect_transform.borrow());
        cur.start(Self::transition(self.start_transition.get()));
    }

    fn set_float_params(&self, _param: VisualEffectParamType, _values: &[f32]) -> bool {
        false
    }
    fn set_void_params(&self, _param: VisualEffectParamType, _values: &[*mut std::ffi::c_void]) -> bool {
        false
    }
    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        let v = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(v);
        v
    }
    /// Decrements the reference count.
    fn release(&self) -> u32 {
        let v = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(v);
        v
    }
}
