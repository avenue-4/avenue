//! This port carries over the constructor and the serializable and interface implementations, and includes `init`.
//! The destructor has nothing to do in this port, since there are no vtables to rewrite.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{CityInterface, Demand_RegionUse, DemandInterface, IStream, OStream, Object, Percentage, Serializable};
use framework::message2::MessageServer2Interface;

/// Message type posted by `simulation_begin` and `calculate_active_demand`: data1 = id, data2 = demand in thousandths.
pub const K_MSG_DEMAND_CHANGED: u32 = <msg::DemandChanged as MessageId>::ID;
/// Class ID for the demand class.
pub const CLSID_DEMAND: u32 = 0x8990_c12d;
/// Scale factor indexed by whether the value is negative: positive values use 1000, negative values use -1000.
const SCALE_BY_SIGN: [f32; 2] = [1000.0, -1000.0];

/// Bit pattern the constructor stores in `f34`.
pub const F34_INIT_BITS: u32 = 0x7e7f_ffff;
/// Bit pattern the constructor stores in `f38`.
pub const F38_INIT_BITS: u32 = 0xfe7f_ffff;

/// The demand record for one kind of demand. It implements the demand interface and the
/// serializable interface.
pub struct Demand {
    /// The constructor zeroes this field and the next one with a single 16-bit write.
    pub values_loaded: Cell<u8>,
    pub initialized: Cell<u8>,
    /// Reference counter, signed. Release compares it as a signed value.
    ref_count: Cell<i32>,
    pub id: Cell<u32>,
    pub supply_value: Cell<f32>,
    pub demand_value: Cell<f32>,
    pub new_supply: Cell<f32>,
    pub new_demand: Cell<f32>,
    pub accumulator_2c: Cell<f32>,
    pub accumulator_30: Cell<f32>,
    /// Maximum of the active demand (`QueryActiveDemandMax`).
    pub active_max: Cell<f32>,
    /// Minimum of the active demand (`QueryActiveDemandMin`).
    pub active_min: Cell<f32>,
    pub active_demand: Cell<f32>,
    pub flag_40: Cell<u8>,
    pub economy_modifier: Cell<f32>,
    pub tax_modifier: Cell<f32>,
    pub percentage: RefCell<Percentage>,
    pub region_use: Cell<u32>,
    /// Holds a reference to the city, acquired in `init`.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Holds a reference to the message server, acquired in `init`.
    pub message_server: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The object's own `Rc` once it is one: what the interface lookup hands out.
    pub me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for Demand {
    fn default() -> Self {
        Self::new()
    }
}

impl Demand {
    /// Zeroes all fields except `f34` = [`F34_INIT_BITS`], `f38` = [`F38_INIT_BITS`] and `f40` = 1, and clears the two pointers.
    pub fn new() -> Self {
        Self {
            values_loaded: Cell::new(0),
            initialized: Cell::new(0),
            ref_count: Cell::new(0),
            id: Cell::new(0),
            supply_value: Cell::new(0.0),
            demand_value: Cell::new(0.0),
            new_supply: Cell::new(0.0),
            new_demand: Cell::new(0.0),
            accumulator_2c: Cell::new(0.0),
            accumulator_30: Cell::new(0.0),
            active_max: Cell::new(f32::from_bits(F34_INIT_BITS)),
            active_min: Cell::new(f32::from_bits(F38_INIT_BITS)),
            active_demand: Cell::new(0.0),
            flag_40: Cell::new(1),
            economy_modifier: Cell::new(0.0),
            tax_modifier: Cell::new(0.0),
            percentage: RefCell::new(Percentage(0.0)),
            region_use: Cell::new(0),
            city: RefCell::new(None),
            message_server: RefCell::new(None),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }

    /// Allocates a new instance via [`Self::new`] and wraps it in an `Rc`, so it can be handed out by the interface lookup. The internal count starts at zero.
    pub fn gzcom_create() -> Rc<Self> {
        let rc = Rc::new(Self::new());
        rc.me.set(&rc);
        rc
    }

    /// `SL::spMS2` of av_iface (kept as `dyn Any`): the framework's concrete service or a wrapped
    /// `Rc<dyn MessageServer2Interface>`.
    fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
        ctx().try_ms2()
    }

    /// Creates a new standard message, takes a reference to it, and sets its type to `0x426840a0`.
    /// Sets the message's first data value to the demand id and its second to the value.
    /// Posts the message to the message server with `false` as the second argument, then releases
    /// it.
    /// The value is treated as signed.
    fn post_demand_message(&self, value: i32) {
        let ms2 = self.message_server.borrow().clone();
        ms2.expect("cSC4Demand message server null (the original does not test)")
            .post(&msg::DemandChanged { demand_id: self.id.get(), value: i64::from(value) }, false);
    }
}

use framework::x86::cvttss2si;

impl Serializable for Demand {
    /// Serialization write, forwarded through the serializable sub-object.
    fn write(&self, ostream: &dyn OStream) -> bool {
        DemandInterface::write(self, ostream)
    }
    /// Serialization read, forwarded through the serializable sub-object.
    fn read(&self, istream: &dyn IStream) -> bool {
        DemandInterface::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the class ID for the serializable sub-object.
        return CLSID_DEMAND
    }
}

impl DemandInterface for Demand {
    /// Initialises the demand on the first call only. If no read preceded it, resets the values to the constructor defaults. Acquires the city and message server; returns false if either is missing.
    fn init(&self) -> bool {
        if self.initialized.get() != 0 {
            return true;
        }
        self.initialized.set(1);
        // Sets the static-initialised flag; nothing reads it.
        if self.values_loaded.get() == 0 {
            // Zeroes the cycle accumulators from `f18` through `f30`.
            self.accumulator_30.set(0.0);
            self.new_demand.set(0.0);
            self.accumulator_2c.set(0.0);
            self.demand_value.set(0.0);
            self.new_supply.set(0.0);
            self.id.set(0);
            self.supply_value.set(0.0);
            self.active_max.set(f32::from_bits(F34_INIT_BITS));
            self.active_min.set(f32::from_bits(F38_INIT_BITS));
            self.active_demand.set(0.0);
            self.flag_40.set(1);
            self.economy_modifier.set(0.0);
            self.tax_modifier.set(0.0);
            *self.percentage.borrow_mut() = Percentage(0.0);
        }
        if self.city.borrow().is_none() {
            let city = ctx().try_city();
            let ok = city.is_some();
            *self.city.borrow_mut() = city;
            if !ok {
                return false;
            }
        }
        if self.message_server.borrow().is_some() {
            return true;
        }
        let ms2 = Self::sl_ms2();
        let ok = ms2.is_some();
        *self.message_server.borrow_mut() = ms2;
        ok
    }

    /// Releases the city and message server by dropping their `Rc` handles.
    fn shutdown(&self) -> bool {
        if self.initialized.get() == 0 {
            return true;
        }
        self.initialized.set(0);
        self.city.borrow_mut().take();
        self.message_server.borrow_mut().take();
        true
    }

    /// If no read preceded it, calculates the active demand first, via the trait method. Posts the demand in thousandths of the maximum (or of the minimum, if negative), truncated.
    fn simulation_begin(&self) -> bool {
        if self.values_loaded.get() == 0 {
            self.calculate_active_demand(false);
        }
        let active = self.active_demand.get();
        let demand_ratio = if active < 0.0 {
            active * -1000.0 / self.active_min.get()
        } else {
            active * 1000.0 / self.active_max.get()
        };
        self.post_demand_message(cvttss2si(demand_ratio));
        true
    }

    fn get_id(&self) -> i32 {
        self.id.get().cast_signed()
    }

    fn set_id(&self, new_id: u32) -> bool {
        self.id.set(new_id);
        true
    }

    fn query_supply_value(&self) -> f32 {
        self.supply_value.get()
    }

    fn query_demand_value(&self) -> f32 {
        self.demand_value.get()
    }

    fn query_new_supply(&self) -> f32 {
        self.new_supply.get()
    }

    fn query_new_demand(&self) -> f32 {
        self.new_demand.get()
    }

    fn query_active_demand_value(&self) -> f32 {
        self.active_demand.get()
    }

    fn query_economy_modifier(&self) -> f32 {
        self.economy_modifier.get()
    }

    fn query_active_demand_max(&self) -> f32 {
        self.active_max.get()
    }

    fn query_active_demand_min(&self) -> f32 {
        self.active_min.get()
    }

    /// Adds the given amount to the supply accumulator for the current cycle (`f24`).
    fn add_to_supply_value(&self, amount: f32) -> bool {
        self.new_supply.set(amount + self.new_supply.get());
        true
    }

    /// Adds the given amount to the demand accumulator for the current cycle (`f28`).
    fn add_to_demand_value(&self, amount: f32) -> bool {
        self.new_demand.set(amount + self.new_demand.get());
        true
    }

    fn set_supply_value(&self, supply_value: f32) -> bool {
        self.supply_value.set(supply_value);
        true
    }

    fn set_demand_value(&self, demand_value: f32) -> bool {
        self.demand_value.set(demand_value);
        true
    }

    /// Sets the active demand maximum; it never goes below the minimum.
    fn set_active_demand_max(&self, max_value: f32) {
        self.active_max.set(max_value);
        let min_floor = self.active_min.get();
        if min_floor > max_value {
            self.active_max.set(min_floor);
        }
    }

    /// Sets the active demand minimum; it never rises above the maximum.
    fn set_active_demand_min(&self, min_value: f32) {
        self.active_min.set(min_value);
        let max_ceiling = self.active_max.get();
        if min_value > max_ceiling {
            self.active_min.set(max_ceiling);
        }
    }

    fn get_economy_modifier(&self) -> f32 {
        self.economy_modifier.get()
    }

    fn set_economy_modifier(&self, modifier: f32) {
        self.economy_modifier.set(modifier);
    }

    fn get_tax_modifier(&self) -> f32 {
        self.tax_modifier.get()
    }

    fn set_tax_modifier(&self, modifier: f32) {
        self.tax_modifier.set(modifier);
    }

    /// Returns the stored demand cap.
    fn get_demand_cap(&self) -> Percentage {
        *self.percentage.borrow()
    }

    /// Copies the 4-byte demand cap value.
    fn set_demand_cap(&self, cap: &Percentage) {
        *self.percentage.borrow_mut() = *cap;
    }

    fn get_region_use(&self) -> Demand_RegionUse {
        Demand_RegionUse(self.region_use.get())
    }

    fn set_region_use(&self, use_kind: Demand_RegionUse) {
        self.region_use.set(use_kind.0);
    }

    /// Moves the cycle's accumulators into the supply and the demand, zeroes them and recalculates without smoothing. Returns whether any accumulator was non-zero (NaN counts as non-zero).
    fn end_of_cycle(&self) -> bool {
        let supply_acc = self.new_supply.get();
        let demand_acc = self.new_demand.get();
        let changed = supply_acc != 0.0 || demand_acc != 0.0;
        self.supply_value.set(supply_acc + self.supply_value.get());
        self.demand_value.set(demand_acc + self.demand_value.get());
        self.new_supply.set(0.0);
        self.new_demand.set(0.0);
        self.calculate_active_demand(false);
        changed
    }

    /// Does nothing.
    fn debug_lock_value(&self, _a0: f32) {}

    /// Does nothing.
    fn debug_unlock_value(&self) {}

    /// Always returns false.
    fn debug_is_value_locked(&self) -> bool {
        false
    }

    /// Writes version 2 as a u16. The minimum is written before the maximum.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(2);
        ostream.set_uint32(self.id.get());
        for f in [
            &self.supply_value,
            &self.demand_value,
            &self.new_supply,
            &self.new_demand,
            &self.accumulator_2c,
            &self.accumulator_30,
            &self.active_min,
            &self.active_max,
            &self.active_demand,
        ] {
            ostream.set_float32(f.get());
        }
        // Writes a bool as one byte.
        ostream.set_uint8(u8::from(self.flag_40.get() != 0));
        ostream.set_float32(self.economy_modifier.get());
        ostream.set_float32(self.tax_modifier.get());
        ostream.set_float32(self.percentage.borrow().0);
        !ostream.get_error()
    }

    /// Sets the values-loaded flag, so init no longer resets the values, even for versions greater than 2.
    /// Version 1: the ceiling is a percentage byte (`byte * 0.01`); versions 0 and 2: the ceiling is a float.
    /// The locals (version, byte, float) start at zero, so a failed read sees zeroed values.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.values_loaded.set(1);
        let mut version = 0u16;
        istream.get_uint16(&mut version);
        if version > 2 {
            return false;
        }
        let mut id = self.id.get();
        istream.get_uint32(&mut id);
        self.id.set(id);
        for f in [
            &self.supply_value,
            &self.demand_value,
            &self.new_supply,
            &self.new_demand,
            &self.accumulator_2c,
            &self.accumulator_30,
            &self.active_min,
            &self.active_max,
            &self.active_demand,
        ] {
            let mut v = f.get();
            istream.get_float32(&mut v);
            f.set(v);
        }
        // Reads a bool from one byte: nonzero means true.
        let mut b = 0u8;
        istream.get_uint8(&mut b);
        self.flag_40.set(u8::from(b != 0));
        for f in [&self.economy_modifier, &self.tax_modifier] {
            let mut v = f.get();
            istream.get_float32(&mut v);
            f.set(v);
        }
        if version == 1 {
            let mut pct = 0u8;
            istream.get_uint8(&mut pct);
            *self.percentage.borrow_mut() = Percentage(f32::from(pct) * 0.01);
        } else {
            let mut v = 0f32;
            istream.get_float32(&mut v);
            *self.percentage.borrow_mut() = Percentage(v);
        }
        !istream.get_error()
    }

    fn get_gzclsid(&self) -> i32 {
        CLSID_DEMAND.cast_signed()
    }

    /// Active demand = (demand - supply) + min(demand, maximum) * (economy + tax), clamped to [minimum, maximum] and to the ceiling (`maximum - ceiling * maximum`). With `smooth`, moves at most 7% of the range per call from the previous value. Posts the result in thousandths, rounded to the nearest integer with the 1.5 * 2^23 addition trick.
    fn calculate_active_demand(&self, smooth: bool) {
        let accumulated = self.demand_value.get();
        let max_value = self.active_max.get();
        let mut base_value = accumulated - self.supply_value.get();
        if base_value > max_value {
            base_value = max_value;
        } else {
            let min_bound = self.active_min.get();
            if min_bound > base_value {
                base_value = min_bound;
            }
        }
        let min_value = self.active_min.get();
        let modifier_sum = self.economy_modifier.get() + self.tax_modifier.get();
        let max_scaled = max_value * modifier_sum;
        let scaled_econ = accumulated * modifier_sum;
        let mut clamped_demand = (if scaled_econ < max_scaled { scaled_econ } else { max_scaled }) + base_value;
        if clamped_demand > max_value {
            clamped_demand = max_value;
        } else if min_value > clamped_demand {
            clamped_demand = min_value;
        }
        let ceiling_value = max_value - self.percentage.borrow().0 * max_value;
        let capped_demand = if ceiling_value < clamped_demand { ceiling_value } else { clamped_demand };
        let mut result = if min_value > capped_demand { min_value } else { capped_demand };
        if smooth {
            let max_step = (max_value - min_value) * 7.0 / 100.0;
            let prev_value = self.active_demand.get();
            let delta = result - prev_value;
            if !(max_step > delta) || !(delta > -max_step) {
                if delta > 0.0 {
                    let pos = result > 0.0;
                    result = max_step + prev_value;
                    if pos && prev_value < 0.0 && result < 0.0 {
                        result = 0.0;
                    }
                } else {
                    let neg = result < 0.0;
                    result = prev_value - max_step;
                    if neg && prev_value > 0.0 && result > 0.0 {
                        result = 0.0;
                    }
                }
            }
        }
        self.active_demand.set(result);
        let scaled_result = result * SCALE_BY_SIGN[usize::from(result < 0.0)];
        let div = if result < 0.0 { min_value } else { max_value };
        let rounded = scaled_result / div + 12_582_912.0f32;
        let bits = (rounded.to_bits().cast_signed()).wrapping_add(0xb4c0_0000u32.cast_signed());
        self.post_demand_message(bits);
    }
}
impl Object for Demand {
    // Answers the object's own `Rc` for Serializable, Object and DemandInterface; any other interface yields nothing. A demand not made by [`Demand::gzcom_create`] answers nothing.
    framework::interfaces! { Demand {
        dyn Serializable,
        dyn Object,
        dyn DemandInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count and returns the new value.
            framework::refcount::Op::AddRef => {
                let n = self.ref_count.get().wrapping_add(1);
                self.ref_count.set(n);
                n.cast_unsigned()
            }
            // Decrements the reference count while it is at least 2 and returns. Otherwise runs Shutdown and returns 0; the memory is owned by the owner's `Rc`, so nothing is freed here.
            framework::refcount::Op::Release => {
                let n = self.ref_count.get();
                if n >= 2 {
                    self.ref_count.set(n - 1);
                    return (n - 1).cast_unsigned();
                }
                DemandInterface::shutdown(self);
                0
            }
            framework::refcount::Op::Get => self.ref_count.get().cast_unsigned(),
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_active;
