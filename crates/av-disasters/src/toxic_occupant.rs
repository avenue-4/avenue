//! Toxic occupant: an occupant type that wraps a base occupant and tracks an amount, a hosed count, a grid cell, an active flag, a visual effect and a world position.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::occupant::Occupant;
use av_api::prelude::ctx;
use av_iface::*;

use crate::disaster_toxic::ToxicOccupantView;

/// Class identifier for toxic occupants.
pub const CLSID_TOXIC_OCCUPANT: u32 = 0xabf9_8cb5;
/// Occupant type stored on construction.
pub const OCCUPANT_TYPE_TOXIC: u32 = 0xabf9_8cb4;
/// The version written first and required when reading.
pub const TOXIC_OCCUPANT_VERSION: u16 = 1;
/// The occupant group added on initialization.
pub const TOXIC_OCCUPANT_GROUP_ID: u32 = 0x5006;
/// Name of the visual effect created on initialization.
pub const TOXIC_EFFECT_NAME: &str = "toxic_disaster_fx";

/// ToxicOccupant.
pub struct ToxicOccupant {
    /// The base occupant data (`Occupant`).
    pub occ: Occupant,
    /// The amount of waste left.
    amount: Cell<u32>,
    hosed: Cell<u32>,
    cell: Cell<(i32, i32)>,
    active: Cell<bool>,
    /// The visual effect, which is held by a reference.
    effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The position.
    position: Cell<[f32; 3]>,
    /// Self handle: `as_occupant`, `self_occupant` (`sc4_occupant_impl`!) hand out `this` from `&self` methods no `Rc` reaches.
    me: Weak<ToxicOccupant>,
}

impl ToxicOccupant {
    /// Constructor: initializes the base occupant, sets the amount and hosed count to zero, marks the occupant inactive, zeroes the effect and position, and sets the occupant type.
    /// The cell starts at zero.
    pub fn new() -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_TOXIC);
        Rc::new_cyclic(|me| ToxicOccupant {
            occ,
            amount: Cell::new(0),
            hosed: Cell::new(0),
            cell: Cell::new((0, 0)),
            active: Cell::new(false),
            effect: RefCell::new(None),
            position: Cell::new([0.0; 3]),
            me: me.clone(),
        })
    }

    /// The position as the cell setter leaves it (a seam for the tests and for porting the cell
    /// setter).
    pub fn set_position_raw(&self, p: [f32; 3]) {
        self.position.set(p);
    }

    /// Updates the effect transform. Does nothing if there is no effect. Otherwise enables the effect's flags, uses identity rotation, the position as translation and unit scale, and applies the transform to the effect.
    pub fn update_visual_effect_transform(&self) {
        let Some(e) = self.effect.borrow().clone() else { return };
        let p = self.position.get();
        let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
        let t = Transform {
            generation: 1,
            flags: 1,
            rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
            trans_scale: [p[0], p[1], p[2], 1.0],
        };
        e.set_effect_transform(&t);
    }

    /// Adds the argument to the hosed count. If the result would drop below zero, it is clamped to 0.
    pub fn set_hosed_impl(&self, a: i32) {
        let h = self.hosed.get();
        let v = if a < 0 {
            if h > a.wrapping_neg().cast_unsigned() { h.wrapping_add(a.cast_unsigned()) } else { 0 }
        } else {
            h.wrapping_add(a.cast_unsigned())
        };
        self.hosed.set(v);
    }

    /// Stops and releases the visual effect, leaving it null. Used by init and shutdown.
    fn drop_effect(&self) {
        let e = self.effect.borrow().clone();
        if let Some(e) = e {
            e.stop(VisualEffectTransitionType(0));
            drop(self.effect.borrow_mut().take());
        }
    }

    /// Initializes the occupant unless it is already initialized, in which case it returns true. Otherwise runs base initialization, adds the toxic occupant group, stops and releases any previous effect, and creates the toxic effect from the effects manager without a null check.
    /// On success, updates the effect transform, starts the effect and marks the occupant active. Always returns true.
    fn occ_init(&self) -> bool {
        if OccupantInterface::is_initialized(self) {
            return true;
        }
        self.occ.init(self);
        OccupantInterface::add_occupant_group(self, TOXIC_OCCUPANT_GROUP_ID);
        self.drop_effect();
        let em = ctx().effects_manager();
        let mut out = None;
        let ok = em.create_visual_effect_by_name(TOXIC_EFFECT_NAME, &mut out);
        *self.effect.borrow_mut() = out;
        if !ok {
            return true;
        }
        self.update_visual_effect_transform();
        let e = self.effect.borrow().clone().expect("cSC4ToxicOccupant::Init: CreateVisualEffect gave no effect");
        e.start(VisualEffectTransitionType(0));
        self.active.set(true);
        true
    }

    /// Shuts down the occupant unless it is not initialized, in which case it returns true. Otherwise stops and releases the effect, clears the active flag, runs base shutdown and returns true.
    fn occ_shutdown(&self) -> bool {
        if !OccupantInterface::is_initialized(self) {
            return true;
        }
        self.drop_effect();
        self.active.set(false);
        self.occ.shutdown(self);
        true
    }

    /// Sets the grid cell. Converts the cell center to a world position using the city, takes the altitude from the terrain as the height, updates the effect transform, and stores the cell last. The globals are not null-checked.
    pub fn set_cell_impl(&self, x: i32, z: i32) {
        let city = ctx().city();
        let (mut px, mut pz) = (0f32, 0f32);
        city.cell_center_to_position(x, z, &mut px, &mut pz);
        let terrain = ctx().terrain();
        let y = terrain.get_altitude(px, pz);
        self.position.set([px, y, pz]);
        self.update_visual_effect_transform();
        self.cell.set((x, z));
    }

    /// Writes the position into the output.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        *p = self.position.get();
    }

    /// Position setting is inherited from the base occupant; this type does not override it.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.occ.set_position(p);
    }

    /// Bounding box: x and z extend 16 in each direction from the position, and y runs from the position up to 8 above it.
    fn occ_get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let p = self.position.get();
        lo[0] = p[0] + -16.0f32;
        lo[1] = p[1];
        lo[2] = -16.0f32 + p[2];
        hi[0] = p[0] + 16.0f32;
        hi[1] = p[1] + 8.0f32;
        hi[2] = 16.0f32 + p[2];
    }

    /// Writes version 1, the base occupant data, then the amount and hosed count. Returns true if the stream has no error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(TOXIC_OCCUPANT_VERSION);
        if self.occ.write(self, s) {
            s.set_uint32(self.amount.get());
            s.set_uint32(self.hosed.get());
        }
        !s.get_error()
    }

    /// Reads the data written by write. Rejects any version other than 1 by returning false, then reads the base occupant data, the amount and the hosed count. Returns true if the stream has no error.
    /// If reading the version fails, it is treated as 0.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != TOXIC_OCCUPANT_VERSION {
            return false;
        }
        if self.occ.read(s) {
            let mut v = self.amount.get();
            s.get_uint32(&mut v);
            self.amount.set(v);
            let mut h = self.hosed.get();
            s.get_uint32(&mut h);
            self.hosed.set(h);
        }
        !s.get_error()
    }
}

impl Drop for ToxicOccupant {
    /// Drop: releases the visual effect, then the base occupant is dropped.
    fn drop(&mut self) {
        drop(self.effect.get_mut().take());
    }
}

::av_lib::sc4_occupant_impl!(ToxicOccupant, occ, self_handle me, kind {
    fn as_toxic_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::ToxicOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::ToxicOccupantInterface>)
    }
});

impl Object for ToxicOccupant {
    // interface answers for this type first, then delegates to the base occupant and its property holder.
    framework::interfaces! { ToxicOccupant {
        dyn ToxicOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn ExemplarPropertyHolderInterface>,
        dyn PropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn PropertyHolderInterface>,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The reference count belongs to the base occupant, whose last release runs final release; this type forwards to it.
            // AddRef forwards to the base occupant.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Release forwards to the base occupant.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for ToxicOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        /// Class identifier for toxic occupants.
        return CLSID_TOXIC_OCCUPANT
    }
}

impl ToxicOccupantInterface for ToxicOccupant {
    /// Returns the base occupant as an occupant interface.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    /// Returns the hosed count.
    fn get_hosed(&self) -> i32 {
        self.hosed.get().cast_signed()
    }
    fn set_hosed(&self, a: i32) {
        self.set_hosed_impl(a);
    }
    /// Returns whether the occupant is active.
    fn is_active(&self) -> bool {
        self.active.get()
    }
}

impl ToxicOccupantView for ToxicOccupant {
    fn amount(&self) -> u32 {
        self.amount.get()
    }
    fn set_amount(&self, v: u32) {
        self.amount.set(v);
    }
    fn cell(&self) -> (i32, i32) {
        self.cell.get()
    }
    /// Sets the grid cell, delegating to the implementation.
    fn set_cell(&self, x: i32, z: i32) {
        self.set_cell_impl(x, z);
    }
    fn init(&self) -> bool {
        self.occ_init()
    }
    fn shutdown(&self) -> bool {
        self.occ_shutdown()
    }
}
