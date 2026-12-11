//! The scrubber component effect: as it moves over the city it burns, poisons, demolishes or extinguishes the cell under it, posts a message, pauses the simulation and leaves a height blob in the effect maps.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_api::prelude::ctx;
use av_iface::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

use crate::brush_effect::floor_magic;
use crate::scrubber_filter::ScrubberFilter;

/// Disaster manager id for the fire manager, requested when burning or extinguishing a cell.
pub const DISASTER_FIRE: u32 = 0x621c_da33;
/// Disaster manager id used to start a toxic disaster.
pub const DISASTER_TOXIC: u32 = 0xebfb_0404;
/// Cause code recorded when a burn ignites a cell.
pub const BURN_CAUSE: u32 = 4;

/// `SL::sp24HourClock` (`av_iface::sl`).
pub fn sp_24_hour_clock() -> Option<Rc<dyn TwentyFourHourClockInterface>> {
    ctx().try_clock_24_hour()
}

/// `SL::spMS2` (a `dyn Any` in av_iface): the framework's server or a wrapped trait object.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

// Reads a 2D vector from the stream using the shared load/save helper.
use ::av_lib::load_save_help::read_s3d_vector2;
use framework::cast::*;

/// Ceiling of `v` using the add-magic-constant trick: adds 12582912.0 to `0.5 + v` so the rounding happens in the float mantissa, then reads the integer bits and removes the bias. Subtracts one more when that result minus one equals `v` exactly.
fn ceil_magic(v: f32) -> i32 {
    let bits = ((0.5f32 + v) + 12_582_912.0f32).to_bits().cast_signed();
    let r = bits.wrapping_sub(1_262_485_504);
    let r1 = bits.wrapping_sub(1_262_485_505);
    if r1.to_f32_lossy() == v { r1 } else { r }
}

/// Plain-data scalar state of [`ScrubberDescription`], kept in one `Send + Sync` record so a single
/// borrow reads or updates it as a unit.
#[derive(Clone, Copy, Debug)]
struct ScrubberParams {
    /// The count of references held to this description.
    ref_count: u32,
    /// / hidden-pause the clock while started.
    flags: u32,
    /// Read and written, never used by the effect.
    zoom_level: u32,
    /// The demolition radius in cells (0: no demolition).
    demolish_radius: u32,
    /// The demolition's third argument (default 1).
    demolish_arg: u32,
    /// The filter's minimum and maximum occupant size.
    min_size: f32,
    max_size: f32,
    /// Ignite radius (0: no burn).
    burn: u32,
    /// Toxic (only read from version 1).
    toxic: u32,
    /// Extinguish strength (only read from version 1).
    extinguish: u32,
    /// Message type to post (0: none).
    message: u32,
    /// The message's first data, copied to the effect.
    message_data: u32,
    /// Effect map index (0: no blob).
    map_index: u32,
    /// Blob height (default 16.0, 0x41800000).
    blob_height: f32,
    /// Blob half extents in cells (x, z).
    blob_size: Vector2,
    /// Blob falloff radius.
    blob_radius: f32,
    /// Life in seconds; <= 0 forever.
    life: f32,
}

/// The description of the scrubber effect.
pub struct ScrubberDescription {
    /// Flags (Read stores it as a zero-extended quadword: the upper half is 0). Bit 2 is the
    /// demolition's fourth argument, bit 3 one-shot, bits 4/5/6 pause / hidden-pause the simulator
    /// Self handle: Instantiate (`&self`) hands the description to the new effect.
    me: Weak<ScrubberDescription>,
    /// Plain scalar state, see [`ScrubberParams`].
    st: RefCell<ScrubberParams>,
}

impl ScrubberDescription {
    /// Current `ref_count`.
    pub(crate) fn ref_count(&self) -> u32 {
        self.st.borrow().ref_count
    }
    /// Sets `ref_count`.
    pub(crate) fn set_ref_count(&self, v: u32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Current `flags`.
    pub(crate) fn flags(&self) -> u32 {
        self.st.borrow().flags
    }
    /// Sets `flags`.
    pub(crate) fn set_flags(&self, v: u32) {
        self.st.borrow_mut().flags = v;
    }
    /// Current `zoom_level`.
    pub(crate) fn zoom_level(&self) -> u32 {
        self.st.borrow().zoom_level
    }
    /// Current `demolish_radius`.
    pub(crate) fn demolish_radius(&self) -> u32 {
        self.st.borrow().demolish_radius
    }
    /// Sets `demolish_radius`.
    pub(crate) fn set_demolish_radius(&self, v: u32) {
        self.st.borrow_mut().demolish_radius = v;
    }
    /// Current `demolish_arg`.
    pub(crate) fn demolish_arg(&self) -> u32 {
        self.st.borrow().demolish_arg
    }
    /// Sets `demolish_arg`.
    pub(crate) fn set_demolish_arg(&self, v: u32) {
        self.st.borrow_mut().demolish_arg = v;
    }
    /// Current `min_size`.
    pub(crate) fn min_size(&self) -> f32 {
        self.st.borrow().min_size
    }
    /// Sets `min_size`.
    pub(crate) fn set_min_size(&self, v: f32) {
        self.st.borrow_mut().min_size = v;
    }
    /// Current `max_size`.
    pub(crate) fn max_size(&self) -> f32 {
        self.st.borrow().max_size
    }
    /// Sets `max_size`.
    pub(crate) fn set_max_size(&self, v: f32) {
        self.st.borrow_mut().max_size = v;
    }
    /// Current `burn`.
    pub(crate) fn burn(&self) -> u32 {
        self.st.borrow().burn
    }
    /// Sets `burn`.
    pub(crate) fn set_burn(&self, v: u32) {
        self.st.borrow_mut().burn = v;
    }
    /// Current `toxic`.
    pub(crate) fn toxic(&self) -> u32 {
        self.st.borrow().toxic
    }
    /// Sets `toxic`.
    pub(crate) fn set_toxic(&self, v: u32) {
        self.st.borrow_mut().toxic = v;
    }
    /// Current `extinguish`.
    pub(crate) fn extinguish(&self) -> u32 {
        self.st.borrow().extinguish
    }
    /// Sets `extinguish`.
    pub(crate) fn set_extinguish(&self, v: u32) {
        self.st.borrow_mut().extinguish = v;
    }
    /// Current `message`.
    pub(crate) fn message(&self) -> u32 {
        self.st.borrow().message
    }
    /// Sets `message`.
    pub(crate) fn set_message(&self, v: u32) {
        self.st.borrow_mut().message = v;
    }
    /// Current `message_data`.
    pub(crate) fn message_data(&self) -> u32 {
        self.st.borrow().message_data
    }
    /// Sets `message_data`.
    pub(crate) fn set_message_data(&self, v: u32) {
        self.st.borrow_mut().message_data = v;
    }
    /// Current `map_index`.
    pub(crate) fn map_index(&self) -> u32 {
        self.st.borrow().map_index
    }
    /// Sets `map_index`.
    pub(crate) fn set_map_index(&self, v: u32) {
        self.st.borrow_mut().map_index = v;
    }
    /// Current `blob_height`.
    pub(crate) fn blob_height(&self) -> f32 {
        self.st.borrow().blob_height
    }
    /// Sets `blob_height`.
    pub(crate) fn set_blob_height(&self, v: f32) {
        self.st.borrow_mut().blob_height = v;
    }
    /// Current `blob_size`.
    pub(crate) fn blob_size(&self) -> Vector2 {
        self.st.borrow().blob_size
    }
    /// Sets `blob_size`.
    pub(crate) fn set_blob_size(&self, v: Vector2) {
        self.st.borrow_mut().blob_size = v;
    }
    /// Current `blob_radius`.
    pub(crate) fn blob_radius(&self) -> f32 {
        self.st.borrow().blob_radius
    }
    /// Sets `blob_radius`.
    pub(crate) fn set_blob_radius(&self, v: f32) {
        self.st.borrow_mut().blob_radius = v;
    }
    /// Current `life`.
    pub(crate) fn life(&self) -> f32 {
        self.st.borrow().life
    }
    /// Sets `life`.
    pub(crate) fn set_life(&self, v: f32) {
        self.st.borrow_mut().life = v;
    }
}

impl ScrubberDescription {
    /// Creates a default description: everything zero except demolish argument 1 and blob height 16.0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| ScrubberDescription {
            st: RefCell::new(ScrubberParams {
                ref_count: 0,
                flags: 0,
                zoom_level: 0,
                demolish_radius: 0,
                demolish_arg: 1,
                min_size: 0.0,
                max_size: 0.0,
                burn: 0,
                toxic: 0,
                extinguish: 0,
                message: 0,
                message_data: 0,
                map_index: 0,
                blob_height: 16.0,
                blob_size: Vector2::default(),
                blob_radius: 0.0,
                life: 0.0,
            }),
            me: me.clone(),
        })
    }
}

impl Drop for ScrubberDescription {
    /// Nothing is owned, so there is nothing to release on drop.
    fn drop(&mut self) {}
}

fn get_u32(s: &dyn IStream, v: &mut u32) {
    s.get_uint32(v);
}

fn get_f32(s: &dyn IStream, v: &mut f32) {
    s.get_float32(v);
}

impl ComponentDescription for ScrubberDescription {
    /// Returns the effect type id, 5.
    fn type_(&self) -> i32 {
        5
    }

    /// Creates a new effect bound to this description.
    fn instantiate(&self) -> Option<Rc<dyn ComponentEffect>> {
        let desc = self.me.upgrade();
        Some(ScrubberEffect::new(desc) as Rc<dyn ComponentEffect>)
    }

    /// Reads the description: a u16 version, then flags, several numeric fields, min, max, burn, message, data, map index, height, blob size, radius and life. Toxic and extinguish are read only when the version is nonzero. Always returns 0.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        // Read into a local copy and commit once, so no borrow is held across the stream.
        let mut p = *self.st.borrow();
        get_u32(s, &mut p.flags);
        get_u32(s, &mut p.zoom_level);
        get_u32(s, &mut p.demolish_radius);
        get_u32(s, &mut p.demolish_arg);
        get_f32(s, &mut p.min_size);
        get_f32(s, &mut p.max_size);
        get_u32(s, &mut p.burn);
        get_u32(s, &mut p.message);
        get_u32(s, &mut p.message_data);
        get_u32(s, &mut p.map_index);
        get_f32(s, &mut p.blob_height);
        read_s3d_vector2(s, &mut p.blob_size);
        get_f32(s, &mut p.blob_radius);
        get_f32(s, &mut p.life);
        if version != 0 {
            get_u32(s, &mut p.toxic);
            get_u32(s, &mut p.extinguish);
        }
        *self.st.borrow_mut() = p;
        false
    }

    /// Writes the description: a u16 version of 1, then the fields in the same order as read, with toxic and extinguish last. Returns the result of the final write.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        s.set_uint32(self.flags());
        s.set_uint32(self.zoom_level());
        s.set_uint32(self.demolish_radius());
        s.set_uint32(self.demolish_arg());
        s.set_float32(self.min_size());
        s.set_float32(self.max_size());
        s.set_uint32(self.burn());
        s.set_uint32(self.message());
        s.set_uint32(self.message_data());
        s.set_uint32(self.map_index());
        s.set_float32(self.blob_height());
        ::av_lib::load_save_help::write_s3d_vector2(s, &self.blob_size());
        s.set_float32(self.blob_radius());
        s.set_float32(self.life());
        s.set_uint32(self.toxic());
        s.set_uint32(self.extinguish())
    }

    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count().wrapping_add(1);
        self.set_ref_count(n);
        n
    }

    /// Decrements the reference count. The memory is freed by the owner's `Rc`.
    fn release(&self) -> u32 {
        let n = self.ref_count().wrapping_sub(1);
        self.set_ref_count(n);
        n
    }
}

/// Plain-data scalar state of [`ScrubberEffect`], kept in one `Send + Sync` record so a single
/// borrow reads or updates it as a unit.
#[derive(Clone, Copy, Debug)]
struct ScrubberEffectState {
    /// The count of references held to this effect.
    ref_count: u32,
    /// The translation of the effect (x, y, z).
    pos: [f32; 3],
    /// The cell under the effect (-1, -1 at first).
    cell_x: i32,
    cell_z: i32,
    /// The cell changed since the last update of the effect.
    dirty: u8,
    is_started: u8,
    /// Seconds since the effect was started.
    elapsed: f32,
    /// The number of updates since the effect was started.
    count: u32,
    /// The blob rect for the next blob added to the map (cells).
    blob_rect: GridRect<i32>,
    /// A blob is in the map.
    has_blob: u8,
    /// The rect of the blob in the map.
    last_rect: GridRect<i32>,
    /// The height of the blob in the map.
    last_height: f32,
    /// The message's first data (`message_data` of the description, or void param 13).
    message_data: u32,
}

/// The scrubber effect.
pub struct ScrubberEffect {
    /// Holds a reference to the description, taken by the constructor.
    description: RefCell<Option<Rc<ScrubberDescription>>>,
    /// Plain scalar state, see [`ScrubberEffectState`].
    st: RefCell<ScrubberEffectState>,
}

impl ScrubberEffect {
    /// Current `ref_count`.
    pub(crate) fn ref_count(&self) -> u32 {
        self.st.borrow().ref_count
    }
    /// Sets `ref_count`.
    pub(crate) fn set_ref_count(&self, v: u32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Sets `pos`.
    pub(crate) fn set_pos(&self, v: [f32; 3]) {
        self.st.borrow_mut().pos = v;
    }
    /// Current `cell_x`.
    pub(crate) fn cell_x(&self) -> i32 {
        self.st.borrow().cell_x
    }
    /// Sets `cell_x`.
    pub(crate) fn set_cell_x(&self, v: i32) {
        self.st.borrow_mut().cell_x = v;
    }
    /// Current `cell_z`.
    pub(crate) fn cell_z(&self) -> i32 {
        self.st.borrow().cell_z
    }
    /// Sets `cell_z`.
    pub(crate) fn set_cell_z(&self, v: i32) {
        self.st.borrow_mut().cell_z = v;
    }
    /// Current `dirty`.
    pub(crate) fn dirty(&self) -> u8 {
        self.st.borrow().dirty
    }
    /// Sets `dirty`.
    pub(crate) fn set_dirty(&self, v: u8) {
        self.st.borrow_mut().dirty = v;
    }
    /// Current `is_started`.
    pub(crate) fn started(&self) -> u8 {
        self.st.borrow().is_started
    }
    /// Sets `is_started`.
    pub(crate) fn set_started(&self, v: u8) {
        self.st.borrow_mut().is_started = v;
    }
    /// Current `elapsed`.
    pub(crate) fn elapsed(&self) -> f32 {
        self.st.borrow().elapsed
    }
    /// Sets `elapsed`.
    pub(crate) fn set_elapsed(&self, v: f32) {
        self.st.borrow_mut().elapsed = v;
    }
    /// Current `count`.
    pub(crate) fn count(&self) -> u32 {
        self.st.borrow().count
    }
    /// Sets `count`.
    pub(crate) fn set_count(&self, v: u32) {
        self.st.borrow_mut().count = v;
    }
    /// Current `blob_rect`.
    pub(crate) fn blob_rect(&self) -> GridRect<i32> {
        self.st.borrow().blob_rect
    }
    /// Sets `blob_rect`.
    pub(crate) fn set_blob_rect(&self, v: GridRect<i32>) {
        self.st.borrow_mut().blob_rect = v;
    }
    /// Current `has_blob`.
    pub(crate) fn has_blob(&self) -> u8 {
        self.st.borrow().has_blob
    }
    /// Sets `has_blob`.
    pub(crate) fn set_has_blob(&self, v: u8) {
        self.st.borrow_mut().has_blob = v;
    }
    /// Current `last_rect`.
    pub(crate) fn last_rect(&self) -> GridRect<i32> {
        self.st.borrow().last_rect
    }
    /// Sets `last_rect`.
    pub(crate) fn set_last_rect(&self, v: GridRect<i32>) {
        self.st.borrow_mut().last_rect = v;
    }
    /// Current `last_height`.
    pub(crate) fn last_height(&self) -> f32 {
        self.st.borrow().last_height
    }
    /// Sets `last_height`.
    pub(crate) fn set_last_height(&self, v: f32) {
        self.st.borrow_mut().last_height = v;
    }
    /// Current `message_data`.
    pub(crate) fn message_data(&self) -> u32 {
        self.st.borrow().message_data
    }
    /// Sets `message_data`.
    pub(crate) fn set_message_data(&self, v: u32) {
        self.st.borrow_mut().message_data = v;
    }
}

impl ScrubberEffect {
    /// Creates an effect for an optional description: takes a reference to the description when present, starts at position zero with cell (-1, -1), marked dirty and not started, with its state cleared, and copies the message data from the description.
    pub fn new(desc: Option<Rc<ScrubberDescription>>) -> Rc<Self> {
        let data = desc.as_ref().expect("cSC4ScrubberEffect without description").message_data();
        Rc::new(ScrubberEffect {
            st: RefCell::new(ScrubberEffectState {
                ref_count: 0,
                pos: [0.0; 3],
                cell_x: -1,
                cell_z: -1,
                dirty: 1,
                is_started: 0,
                elapsed: 0.0,
                count: 0,
                blob_rect: GridRect::default(),
                has_blob: 0,
                last_rect: GridRect::default(),
                last_height: 0.0,
                message_data: data,
            }),
            description: RefCell::new(desc),
        })
    }

    fn desc(&self) -> Rc<ScrubberDescription> {
        self.description.borrow().clone().expect("cSC4ScrubberEffect without description")
    }

    /// Returns a new reference to the description.
    pub fn description(&self) -> Option<Rc<ScrubberDescription>> {
        self.description.borrow().clone()
    }

    /// Runs one scrubber step: burns, poisons, demolishes or extinguishes if each field is nonzero. Posts a standard message carrying the data and cell coordinates when the message service exists. When a map index is set, removes the previous blob if one is present and then adds the new blob to the map.
    pub fn do_scrubber_effect(&self) {
        let d = self.desc();
        if d.burn() != 0 {
            self.do_burn();
        }
        if d.toxic() != 0 {
            self.do_toxic();
        }
        if d.demolish_radius() != 0 {
            self.do_demolish();
        }
        if d.extinguish() != 0 {
            self.do_extinguish();
        }
        if d.message() != 0
            && let Some(ms2) = sl_ms2()
        {
            // the type is the script's (`-message id`), not one of the catalog's: a raw
            // StandardMessage as the original builds it
            let msg = StandardMessage::new();
            msg.set_type(d.message());
            msg.set_data(1, u64::from(self.message_data()));
            msg.set_data(2, u64::from(self.cell_x().cast_unsigned()));
            msg.set_data(3, u64::from(self.cell_z().cast_unsigned()));
            let msg: MessageRef = msg;
            ms2.message_post(&msg, false);
        }
        if d.map_index() == 0 {
            return;
        }
        if self.count() != 0 {
            self.remove_last_blob();
        }
        self.add_blob_to_map();
    }

    /// Ignites the cell with the burn radius through the city's fire disaster manager and records cause 4. Does nothing without a disaster layer or fire manager.
    pub fn do_burn(&self) {
        let city = ctx().try_city().expect("SL::spCity null (the original does not test)");
        let Some(layer) = city.get_disaster_layer() else { return };
        let Some(fire) = Self::fire_manager(&*layer) else { return };
        let d = self.desc();
        fire.ignite_cell_radius(self.cell_x().cast_unsigned(), self.cell_z().cast_unsigned(), 0, d.burn());
        fire.set_cause(BURN_CAUSE);
    }

    fn fire_manager(layer: &dyn DisasterLayerInterface) -> Option<Rc<dyn DisasterManagerFireInterface>> {
        let mgr = layer.get_disaster_manager(DISASTER_FIRE)?;
        mgr.as_fire_manager()
    }

    /// Starts a toxic disaster at this cell through the layer's toxic manager, which is assumed present once a layer exists. Does nothing without a layer.
    pub fn do_toxic(&self) {
        let city = ctx().try_city().expect("SL::spCity null (the original does not test)");
        let Some(layer) = city.get_disaster_layer() else { return };
        let mgr = layer
            .get_disaster_manager(DISASTER_TOXIC)
            .expect("toxic disaster manager null (the original does not test)");
        mgr.attempt_disaster_start_at(self.cell_x(), self.cell_z());
    }

    /// Demolishes the square of the demolish radius around the cell, clipped to the city's cell bounds. The square is intersected with the city rectangle and turned into a region with every bit set, each row holding ceil(height / 32) words. A filter built from the flags and min/max bounds is passed with the demolish argument and bit 2 of the flags to the demolition service's region demolish. The filter is released afterwards.
    pub fn do_demolish(&self) {
        let demolition = ctx().try_demolition().expect("SL::spDemolition null (the original does not test)");
        let d = self.desc();
        let (x, z) = (self.cell_x().cast_unsigned(), self.cell_z().cast_unsigned());
        let r = d.demolish_radius();
        let a = GridRect {
            x1: x.wrapping_sub(r).cast_signed(),
            y1: z.wrapping_sub(r).cast_signed(),
            x2: r.wrapping_add(x).cast_signed(),
            y2: r.wrapping_add(z).cast_signed(),
        };
        let city = ctx().try_city().expect("SL::spCity null (the original does not test)");
        let cx = city.cell_count_x().wrapping_sub(1);
        let cz = city.cell_count_z().wrapping_sub(1);
        let b = GridRect { x1: 0, y1: 0, x2: cx, y2: cz };
        let mut rect = a;
        rect.intersect_rect(&b, &a);
        let w = (rect.x2.wrapping_add(1).wrapping_sub(rect.x1)).cast_unsigned();
        let h = (rect.y2.wrapping_add(1).wrapping_sub(rect.y1)).cast_unsigned();
        let words = (h >> 5).wrapping_add(1).wrapping_sub(u32::from((h & 0x1f) < 1));
        let region = CellRegion::<i32> {
            bounds: rect,
            unused_10: 0,
            width: w,
            height: h,
            row_word_count: words,
            rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
        };
        let filter = ScrubberFilter::new(d.flags(), d.min_size(), d.max_size());
        let f: Rc<dyn OccupantFilterInterface> = filter.clone();
        demolition.demolish_region(
            true,
            &region,
            Demolition_PrivilegeType(0),
            d.demolish_arg(),
            (d.flags() & 4) != 0,
            Some(&f),
            None,
            None,
            None,
            0,
            0,
        );
    }

    /// Extinguishes the cell through the fire manager with the extinguish amount, using the same lookup as burning.
    pub fn do_extinguish(&self) {
        let city = ctx().try_city().expect("SL::spCity null (the original does not test)");
        let Some(layer) = city.get_disaster_layer() else { return };
        let Some(fire) = Self::fire_manager(&*layer) else { return };
        let d = self.desc();
        fire.extinguish_cell(
            self.cell_x().cast_unsigned(),
            self.cell_z().cast_unsigned(),
            d.extinguish().cast_signed(),
        );
    }

    /// Removes the last blob by adding its rectangle back to the city's effect maps at the map index, with negated height and the ceiling of the radius. Does nothing if no blob is in the map.
    pub fn remove_last_blob(&self) {
        let city = ctx().try_city().expect("SL::spCity null (the original does not test)");
        let mgr = city.get_effects_manager().expect("effects manager null (the original does not test)");
        let maps = mgr.get_effect_maps().expect("cISC4EffectMaps null (the original does not test)");
        let d = self.desc();
        let radius = ceil_magic(d.blob_radius()).cast_unsigned();
        maps.add_rect_to_map(d.map_index(), &self.last_rect(), -self.last_height(), radius);
        self.set_has_blob(0);
    }

    /// Adds the blob's rectangle to the effect maps at the map index with the blob height and the ceiling of the radius. The height and rectangle are kept so they can be removed later.
    pub fn add_blob_to_map(&self) {
        let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager null (the original does not test)");
        let maps = mgr.get_effect_maps().expect("cISC4EffectMaps null (the original does not test)");
        let d = self.desc();
        let radius = ceil_magic(d.blob_radius()).cast_unsigned();
        maps.add_rect_to_map(d.map_index(), &self.blob_rect(), d.blob_height(), radius);
        self.set_last_height(d.blob_height());
        self.set_last_rect(self.blob_rect());
        self.set_has_blob(1);
    }
}

impl Drop for ScrubberEffect {
    /// Releases the description when present.
    fn drop(&mut self) {
        drop(self.description.borrow_mut().take());
    }
}

impl ComponentEffect for ScrubberEffect {
    /// Starts the effect. Does nothing without a simulator or if already started. Otherwise marks it started, resets the count and blob, sets pause bit 4, hidden-pause bit 5, and bit 6 with the clock hidden-paused, and resets elapsed time to zero.
    fn start(&self, _transition: VisualEffectTransitionType) {
        let Some(sim) = ctx().try_simulator() else { return };
        if self.started() != 0 {
            return;
        }
        self.set_started(1);
        self.set_count(0);
        self.set_has_blob(0);
        let d = self.desc();
        if d.flags() & 0x10 != 0 {
            sim.pause();
        }
        if d.flags() & 0x20 != 0 {
            sim.hidden_pause();
        }
        if d.flags() & 0x40 != 0 {
            sp_24_hour_clock().expect("SL::sp24HourClock null (the original does not test)").hidden_pause(true);
        }
        self.set_elapsed(0.0);
    }

    /// Stops the effect. Does nothing without a simulator or if not started. Otherwise clears started, sets resume bit 4, hidden-resume bit 5, and un-pauses the clock hidden. Removes the blob if one is present.
    fn stop(&self, _transition: VisualEffectTransitionType) {
        let Some(sim) = ctx().try_simulator() else { return };
        if self.started() == 0 {
            return;
        }
        self.set_started(0);
        let d = self.desc();
        if d.flags() & 0x10 != 0 {
            sim.resume();
        }
        if d.flags() & 0x20 != 0 {
            sim.hidden_resume();
        }
        if d.flags() & 0x40 != 0 {
            sp_24_hour_clock().expect("SL::sp24HourClock null (the original does not test)").hidden_pause(false);
        }
        if self.has_blob() == 0 {
            return;
        }
        self.remove_last_blob();
    }

    /// Returns whether the effect has started.
    fn is_started(&self) -> bool {
        self.started() != 0
    }

    /// Sets the effect transforms. Uses a copy of the second transform with its first component zeroed and multiplied by the first; the position is its translation, and the cell is floor(x / 16), floor(z / 16). If the cell is unchanged nothing else happens. Otherwise marks the effect dirty and, when a map index is set, computes the blob rectangle: corners at ±16 in x and z, rotated using the x and z rows (y terms multiplied by 0), scaled and translated, with min/max taken over floored values.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        let mut t = effect.clone();
        t.generation = 0;
        t.mul_assign(source);
        let (x, z) = (t.trans_scale[0], t.trans_scale[2]);
        self.set_pos([t.trans_scale[0], t.trans_scale[1], t.trans_scale[2]]);
        let cx = floor_magic(x * 0.0625f32);
        let cz = floor_magic(0.0625f32 * z);
        if cx == self.cell_x() && cz == self.cell_z() {
            return;
        }
        self.set_cell_x(cx);
        self.set_cell_z(cz);
        self.set_dirty(1);
        let d = self.desc();
        if d.map_index() == 0 {
            return;
        }
        let m = &t.rot.rows;
        let (m0, m1, m2) = (m[0].x, m[0].y, m[0].z);
        let (m6, m7, m8) = (m[2].x, m[2].y, m[2].z);
        let s = d.blob_size();
        let neg_dx = s.x * -16.0f32;
        let neg_dy = -16.0f32 * s.y;
        let pos_dx = s.x * 16.0f32;
        let pos_dy = s.y * 16.0f32;
        let y_x = m1 * 0.0f32;
        let y_z = 0.0f32 * m7;
        let sx_a = y_x + m0 * pos_dx;
        let sx_b = y_x + m0 * neg_dx;
        let sz_a = y_z + m6 * pos_dx;
        let sz_b = y_z + m6 * neg_dx;
        let corner_a = m2 * pos_dy + sx_a;
        let corner_b = m2 * neg_dy + sx_b;
        let corner_c = m8 * pos_dy + sz_a;
        let corner_d = m8 * neg_dy + sz_b;
        let sc = t.trans_scale[3];
        let px_a = x + sc * corner_a;
        let px_b = x + sc * corner_b;
        let pz_a = z + sc * corner_c;
        let pz_b = z + sc * corner_d;
        let min_z = if pz_a < pz_b { pz_a } else { pz_b };
        let max_x = if px_b < px_a { px_a } else { px_b };
        let max_z = if pz_b < pz_a { pz_a } else { pz_b };
        let min_x = (if px_a < px_b { px_a } else { px_b }) * 0.0625f32;
        let rect = GridRect {
            x1: floor_magic(min_x),
            y1: floor_magic(min_z * 0.0625f32),
            x2: floor_magic(max_x * 0.0625f32),
            y2: floor_magic(max_z * 0.0625f32),
        };
        self.set_blob_rect(rect);
    }

    /// Advances the effect by `dt`. A one-shot (flag bit 3) runs once when not started. Otherwise adds `dt` to elapsed time; once past a positive life it stops. Otherwise, if dirty, it runs the step, increments the count and clears dirty.
    fn apply_effect(&self, dt: f32) {
        let d = self.desc();
        if d.flags() & 8 != 0 {
            self.do_scrubber_effect();
            self.set_started(0);
            return;
        }
        let e = dt + self.elapsed();
        self.set_elapsed(e);
        let life = d.life();
        if life > 0.0 && e > life {
            self.stop(VisualEffectTransitionType(0));
            return;
        }
        if self.dirty() == 0 {
            return;
        }
        self.do_scrubber_effect();
        self.set_count(self.count().wrapping_add(1));
        self.set_dirty(0);
    }

    /// Float parameters are not supported; always returns false.
    fn set_float_params(&self, _param: VisualEffectParamType, _values: &[f32]) -> bool {
        false
    }

    /// Parameter 13 stores the low 32 bits of the first pointer as the message data.
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        if param_type.0 != 13 {
            return false;
        }
        self.set_message_data((values[0] as usize).trunc::<u32>());
        true
    }

    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count().wrapping_add(1);
        self.set_ref_count(n);
        n
    }

    /// Decrements the reference count. The memory is freed by the owner's `Rc`.
    fn release(&self) -> u32 {
        let n = self.ref_count().wrapping_sub(1);
        self.set_ref_count(n);
        n
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_records_are_send_and_sync() {
        assert_send_sync::<ScrubberParams>();
        assert_send_sync::<ScrubberEffectState>();
    }

    #[test]
    fn description_defaults_match_constructor() {
        let d = ScrubberDescription::new();
        assert_eq!(d.flags(), 0);
        assert_eq!(d.demolish_arg(), 1);
        assert_eq!(d.blob_height(), 16.0);
        assert_eq!(d.ref_count(), 0);
    }

    #[test]
    fn description_accessors_round_trip() {
        let d = ScrubberDescription::new();
        d.set_flags(7);
        d.set_life(d.blob_height() + 1.0);
        assert_eq!(d.flags(), 7);
        assert_eq!(d.life(), 17.0);
    }

    #[test]
    fn effect_state_defaults_and_round_trip() {
        let e = ScrubberEffect::new(Some(ScrubberDescription::new()));
        assert_eq!(e.started(), 0);
        assert_eq!(e.count(), 0);
        e.set_count(e.count() + 3);
        e.set_cell_x(-4);
        e.set_started(1);
        assert_eq!((e.count(), e.cell_x(), e.started()), (3, -4, 1));
    }
}
