//! The initializer also fills this file's copies of the header constants (see `lot_base_texture_occupant.rs`): kept once in the port.

use av_iface::prelude::ctx;
use std::sync::{LazyLock, Mutex};

use framework::random::Random;

use crate::lot_base_texture_occupant::{local_now, static_random_seed};

/// Salt `XORed` into the generator's seed.
pub const LOT_RETAINING_WALL_RANDOM_SALT: u32 = 0x0c09_c347;
/// Block size of the fixed-size allocator for wall occupants.
pub const LOT_RETAINING_WALL_OCCUPANT_ALLOCATOR_SIZE: u32 = 0xa8;

/// `sRandom`, the file's generator.
/// Seeded at first use or at [`global_init`], not while the image loads.
pub static RANDOM: LazyLock<Mutex<Random>> = LazyLock::new(|| {
    Mutex::new(Random::new(static_random_seed(local_now(), LOT_RETAINING_WALL_RANDOM_SALT)).game_static())
});

/// Initializes the file's statics; the seed is checked alongside the other initializer in `lot_base_texture_occupant.rs`.
pub fn global_init() {
    LazyLock::force(&RANDOM);
}

// Field layout: the occupant base sits at offset 0x8 (its count at 0x20), wall type at 0x68, lot at 0x70, edge flags at 0x78, edge hashes at 0x7c..0x8c, position at 0x8c, size at 0x98, total 0xa8 bytes.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{
    BoundingBox, GridRect, IStream, LotInterface, LotRetainingWallOccupantInterface, ModelInstanceInterface, OStream,
    Object, OccupantInterface, PersistResourceKey, PlaceableObject3DInterface, PropertyHolderInterface,
    Render3DInterface, ResExemplarInterface, Serializable, sl,
};

use crate::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use crate::lot_retaining_wall_model::LotRetainingWallModel;
use crate::occupant::Occupant;
use av_iface::Vector3;
use framework::cast::*;

impl Drop for LotRetainingWallOccupant {
    /// Destructor: releases the lot first, then the occupant base's fields are dropped.
    fn drop(&mut self) {
        drop(self.lot.get_mut().take());
    }
}

/// Returns the class ID of this occupant.
pub const CLSID_LOT_RETAINING_WALL_OCCUPANT: u32 = 0x49c0_5c9f;

/// Occupant type that the constructor stores in the occupant base.
pub const OCCUPANT_TYPE_LOT_RETAINING_WALL: u32 = 0x895d_1169;
/// IID requested for the lot when the occupant is read.
pub const IID_RETAINING_WALL_LOT: u32 = 0xe818_fced;

/// LotRetainingWallModel's texture ids property (0x295961f2) and texture size (0x295961f3).
pub const WALL_TEXTURES_PROPERTY: u32 = 0x2959_61f2;
pub const WALL_TEXTURE_SIZE_PROPERTY: u32 = 0x2959_61f3;
/// The exemplar `AddRetainingWallModel` falls back to (`movabsq $0x88cd66e96534284a`, instance 1).
pub const WALL_EXEMPLAR_KEY: (u32, u32, u32) = (0x6534_284a, 0x88cd_66e9, 1);
/// IID of the resource exemplar interface.
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// `SL::spRenderer` as Render3DInterface (`dyn Any` in `av_iface::sl`).
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// The direct (non-virtual) calls made by `add_retaining_wall_model`: the two property getters and the model's init. Tests replace them.
pub trait WallModelCalls {
    /// Reads a property as u32 values into the vector; false when there is no holder or no such property.
    fn prop_u32s(&mut self, h: Option<&dyn PropertyHolderInterface>, id: u32, out: &mut Vec<u32>) -> bool {
        let Some(p) = h.and_then(|h| h.get_property(id)) else { return false };
        let var = p.get_property_value();
        let n = var.get_count() as usize;
        out.clear();
        out.extend_from_slice(&var.uint32_values());
        out.resize(n, 0);
        true
    }
    /// Reads a property as an f32; false, with the output untouched, when the property is absent.
    fn prop_f32(&mut self, h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<f32> {
        match h.and_then(|h| h.get_property(id)) {
            Some(p) => {
                let mut out = 0.0f32;
                if p.get_property_value().get_val_float32(&mut out) & 0xff != 0 { Some(out) } else { None }
            }
            None => None,
        }
    }
    /// Initializes the model from the bounding box and edge, with `changed` as its output flag.
    fn init(&mut self, m: &LotRetainingWallModel, b: &BoundingBox, edge: i32, changed: &mut bool) -> bool {
        m.init(b, edge, changed)
    }
}

/// The real calls.
pub struct RealWallModelCalls;
impl WallModelCalls for RealWallModelCalls {}

fn vec3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

/// LotRetainingWallOccupant.
pub struct LotRetainingWallOccupant {
    pub occ: Occupant,
    retaining_wall_type: Cell<u32>,
    lot: RefCell<Option<Rc<dyn LotInterface>>>,
    edge_flags: Cell<i32>,
    edge_hashes: Cell<[i32; 4]>,
    position: Cell<[f32; 3]>,
    size: Cell<[f32; 3]>,
    me: Weak<LotRetainingWallOccupant>,
}

impl LotRetainingWallOccupant {
    /// Constructor: the occupant base with type 0x895d1169, and wall type, lot, edge flags, edge hashes, position and size (the zero vector) all zeroed.
    pub fn new() -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_LOT_RETAINING_WALL);
        Rc::new_cyclic(|me| LotRetainingWallOccupant {
            occ,
            retaining_wall_type: Cell::new(0),
            lot: RefCell::new(None),
            edge_flags: Cell::new(0),
            edge_hashes: Cell::new([0; 4]),
            position: Cell::new([0.0; 3]),
            size: Cell::new([0.0; 3]),
            me: me.clone(),
        })
    }

    /// Initializes the occupant base.
    fn occ_init(&self) -> bool {
        self.occ.init(self)
    }

    /// If not initialized, returns true. Otherwise releases and clears the lot, shuts down the occupant base, and returns true.
    fn occ_shutdown(&self) -> bool {
        if !OccupantInterface::is_initialized(self) {
            return true;
        }
        let old = self.lot.borrow_mut().take();
        drop(old);
        self.occ.shutdown(self);
        true
    }

    /// Copies out the stored position.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        *p = self.position.get();
    }

    /// Sets the stored position.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.position.set(*p);
    }

    /// Computes the bounding box from the stored position and size.
    fn occ_get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let p = self.position.get();
        let s = self.size.get();
        lo[0] = p[0] - s[0] * 0.5f32;
        hi[0] = s[0] * 0.5f32 + p[0];
        lo[1] = p[1] - s[1];
        hi[1] = p[1];
        lo[2] = p[2] - s[2] * 0.5f32;
        hi[2] = 0.5f32 * s[2] + p[2];
    }

    /// Releases a reference: when the count is above one it is decremented; otherwise the occupant is shut down and dropped (the last Rc).
    pub fn release_ref(&self) -> u32 {
        let c = self.occ.ref_count();
        if c >= 2 {
            return self.occ.release();
        }
        OccupantInterface::shutdown(self);
        self.occ.final_release();
        0
    }

    /// Searches up to 16 models. The first one that answers the wall-model interface and whose wall edge equals `edge` is returned.
    pub fn find_retaining_wall_model(
        p: &dyn PlaceableObject3DInterface,
        edge: i32,
    ) -> Option<Rc<LotRetainingWallModel>> {
        let mut models: Vec<Option<Rc<dyn av_iface::ModelInstanceInterface>>> = vec![None; 16];
        let mut n = 16u32;
        p.get_models(&mut models, &mut n);
        if n == 0 {
            return None;
        }
        for m in models.iter().take(n as usize) {
            let Some(m) = m else { continue };
            // Queries the wall-model interface, then gets the wall model, which is the model itself.
            let Some(model) = LotRetainingWallModel::concrete(m) else {
                continue;
            };
            if i32::from(model.wall_edge()) == edge {
                return Some(model);
            }
        }
        None
    }

    /// Adds or removes the retaining wall model for one edge of an occupant; static. Without a property holder, returns true.
    /// Remove (`add` false): with no placeable object, returns true. Otherwise finds the model for `edge`. If found: removes it from the renderer when it is inserted there, removes it from the placeable, clears its owner, and releases it.
    /// Add: gets or creates the placeable object (none: true) and creates a new wall model. Textures (property 0x295961f2, read into five zeros by default) and size (property 0x295961f3, default 0.0) come from the occupant's holder when it has property 0x295961f2; otherwise from the exemplar (0x6534284a, 0x88cd66e9, 1) found through the resource manager. The holder is released. The bounding box is taken into min (1, 1, 1) and max 0, the texture data is set, and the model is initialized with box, edge and changed.
    /// The edge flags are masked with rol(~1, edge) and stored back.
    /// Changed: the model's owner is set to the occupant and it is added to the placeable. When `to_renderer` is set, the renderer is non-null and the model is not already inserted, it is added to the renderer. The edge flags gain bit `1 << edge`. The model is released. Always returns true.
    /// The placeable object's `AddRef` and Release are handled by Rc.
    pub fn add_retaining_wall_model(
        occupant: &Rc<dyn OccupantInterface>,
        wall: &Rc<dyn LotRetainingWallOccupantInterface>,
        edge: i32,
        add: bool,
        to_renderer: bool,
    ) -> bool {
        Self::add_retaining_wall_model_with(occupant, wall, edge, add, to_renderer, &mut RealWallModelCalls)
    }

    /// Same as [`Self::add_retaining_wall_model`], with its direct calls going through `calls`.
    pub fn add_retaining_wall_model_with(
        occupant: &Rc<dyn OccupantInterface>,
        wall: &Rc<dyn LotRetainingWallOccupantInterface>,
        edge: i32,
        add: bool,
        to_renderer: bool,
        calls: &mut dyn WallModelCalls,
    ) -> bool {
        let Some(holder) = occupant.as_property_holder() else { return true };
        if !add {
            let Some(p) = occupant.get_placeable_object() else { return true };
            if let Some(m) = Self::find_retaining_wall_model(&*p, edge) {
                let mi: Rc<dyn ModelInstanceInterface> = m.clone();
                let r = renderer().expect("SL::spRenderer null (the original does not check)");
                if r.is_model_inserted(Some(&mi)) {
                    r.remove_model(Some(&mi));
                }
                p.remove_model(Some(&mi));
                m.basic.set_owner(None);
                framework::refcount::release(&*m); // Releases the wall model.
            }
            return true;
        }
        let Some(p) = occupant.get_or_create_placeable_object() else { return true };
        let m = LotRetainingWallModel::new();
        framework::refcount::add_ref(&*m); // Takes a reference to the model.
        let mut ids: Vec<u32> = vec![0; 5];
        let mut size = 0.0f32;
        if holder.get_property(WALL_TEXTURES_PROPERTY).is_some() {
            calls.prop_u32s(Some(&*holder), WALL_TEXTURES_PROPERTY, &mut ids);
            if let Some(v) = calls.prop_f32(Some(&*holder), WALL_TEXTURE_SIZE_PROPERTY) {
                size = v;
            }
        } else {
            let key = PersistResourceKey {
                type_id: WALL_EXEMPLAR_KEY.0,
                group_id: WALL_EXEMPLAR_KEY.1,
                instance_id: WALL_EXEMPLAR_KEY.2,
            };
            if let Some(ex) = sl::get_resource::<dyn ResExemplarInterface>(&key) {
                let h = ex.as_isc_property_holder();
                calls.prop_u32s(h.as_deref(), WALL_TEXTURES_PROPERTY, &mut ids);
                if let Some(v) = calls.prop_f32(h.as_deref(), WALL_TEXTURE_SIZE_PROPERTY) {
                    size = v;
                }
                framework::refcount::release(&*ex); // Releases the exemplar.
            }
        }
        let mut lo = [1.0f32, 1.0, 1.0];
        let mut hi = [0.0f32; 3];
        occupant.get_bounding_box(&mut lo, &mut hi);
        // SetTextureData reads 5 ids from the vector's buffer: past a shorter property the
        // buffer still holds the 5 zeros of the ctor.
        let tex: [u32; 5] = std::array::from_fn(|i| ids.get(i).copied().unwrap_or(0));
        m.set_texture_data(&tex, size);
        let b = BoundingBox { min: vec3(lo), max: vec3(hi) };
        let mut changed = false;
        calls.init(&m, &b, edge, &mut changed);
        if changed {
            let owner = av_iface::occupant_handle(occupant.clone());
            m.basic.set_owner(Some(&owner));
            let mi: Rc<dyn ModelInstanceInterface> = m.clone();
            p.add_model(Some(&mi));
            if to_renderer
                && let Some(r) = renderer()
                && !r.is_model_inserted(Some(&mi))
            {
                r.insert_model(Some(&mi));
            }
            let f = wall.get_edge_flags();
            wall.set_edge_flags(f | (1i32 << (edge & 31)));
        } else {
            let f = wall.get_edge_flags();
            wall.set_edge_flags(f & (0xffff_fffeu32.rotate_left(edge.cast_unsigned() & 31).cast_signed()));
        }
        framework::refcount::release(&*m); // Releases the model.
        true
    }

    /// Adds or removes the wall models of an occupant; static.
    /// Remove (`add` false): the placeable object loses every model. With no placeable object, nothing happens.
    /// Add (`add` true): if the occupant is a retaining wall occupant (otherwise nothing happens), a wall model is added for each bit d 0..3 of its edge flags, in order, with `to_renderer` passed through. Always returns true.
    pub fn add_retaining_wall_models(occupant: &Rc<dyn OccupantInterface>, add: bool, to_renderer: bool) -> bool {
        if !add {
            if let Some(p) = occupant.get_placeable_object() {
                p.remove_all();
            }
            return true;
        }
        let Some(wall) = occupant.as_lot_retaining_wall_occupant() else {
            return true;
        };
        let flags = wall.get_edge_flags().cast_unsigned();
        for d in 0..4 {
            if (flags >> d) & 1 != 0 {
                Self::add_retaining_wall_model(occupant, &wall, d, true, to_renderer);
            }
        }
        true
    }

    /// Computes the per-direction edge hashes and the maximum altitude for a lot; the lot itself is unused. `max_alt` = alt + 0.1.
    /// For each direction d (bit `1 << d`): hashes[d] starts at 0. The neighbouring cells at the lot's edge are checked: each neighbour without a lot, or with flags bit 0 clear, marks the edge. Each lot whose state is not 6 ORs in the walking bit (0x80000000 >> i, reset to 0x80000000 after bit 0). A marked edge gets that mask. Then for each vertex of the edge, its altitude is read: the maximum goes into `max_alt`, and hash += round(alt) * x * z + 1 (wrapping).
    /// Returns true when some vertex was read.
    pub fn get_lot_wall_edge_flags(
        _lot: Option<&Rc<dyn LotInterface>>,
        alt: f32,
        rect: &GridRect<i32>,
        hashes: &mut [i32; 4],
        max_alt: &mut f32,
    ) -> bool {
        *max_alt = alt + 0.1f32;
        let lm = ctx().lot_manager();
        let terrain = ctx().try_terrain();
        let mut result = false;
        // The bound is the direction count, not the slice length.
        for (d, hash) in hashes.iter_mut().enumerate() {
            let bit = 1i32 << d;
            *hash = 0;
            let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            if !lm.get_neighbor_cells_at_edge_of_lot(rect, bit, &mut cells) {
                continue;
            }
            let mut mask: u32 = 0;
            if cells.x1 <= cells.x2 {
                let mut walk: u32 = 0x8000_0000;
                let mut x = cells.x1;
                loop {
                    if cells.y1 <= cells.y2 {
                        let mut z = cells.y1;
                        loop {
                            match lm.get_lot(x, z, false) {
                                None => *hash = 1,
                                Some(l) => {
                                    if l.get_flags() & 1 == 0 {
                                        *hash = 1;
                                    }
                                    let st = l.get_state().0;
                                    mask |= if st == 6 { 0 } else { walk };
                                }
                            }
                            walk >>= 1;
                            if walk == 0 {
                                walk = 0x8000_0000;
                            }
                            let more = z < cells.y2;
                            z = z.wrapping_add(1);
                            if !more {
                                break;
                            }
                        }
                    }
                    let more = x < cells.x2;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            if *hash == 0 {
                continue;
            }
            *hash = mask.cast_signed();
            let mut verts = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lm.get_vertices_at_edge_of_lot(rect, bit, &mut verts);
            if verts.x1 > verts.x2 {
                continue;
            }
            let mut x = verts.x1;
            loop {
                if verts.y1 <= verts.y2 {
                    let t = terrain.clone().expect("SL::spTerrain null (the original crashes)");
                    let mut z = verts.y1;
                    let mut xz = z.wrapping_mul(x);
                    loop {
                        let h = t.get_altitude_at_vertex(x, z);
                        if h > *max_alt {
                            *max_alt = h;
                        }
                        let r =
                            ((h + 12_582_912.0f32).to_bits().cast_signed()).wrapping_add(0xb4c0_0000u32.cast_signed());
                        *hash = r.wrapping_mul(xz).wrapping_add(*hash).wrapping_add(1);
                        xz = xz.wrapping_add(x);
                        let more = z < verts.y2;
                        z = z.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                    result = true;
                }
                let more = x < verts.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        result
    }

    /// Picks the wall type for a lot: looks up the lot's configuration and its retaining-wall ID array, choosing one at random with the file's generator (one draw). Returns 0 when there is no configuration or no IDs.
    pub fn get_retaining_wall_type_for(lot: &dyn LotInterface) -> u32 {
        let Some(cfg) = lot.get_lot_configuration() else { return 0 };
        let ids = cfg.get_retaining_wall_id_array();
        let n = ids.len().trunc::<u32>();
        if n == 0 {
            return 0;
        }
        let i = RANDOM.lock().unwrap().random_uint32_uniform(n);
        ids[i as usize]
    }

    /// Adds or removes the retaining wall occupant for a lot; static.
    /// Remove (`add` false): finds the wall occupant at the lot's location. If found, it is removed, the result is 1, and the lot's flag bit 2 is cleared.
    /// Add: if the lot's flag bit 0 is clear, returns 0. The bounding rect, altitude and lot wall edge flags (max altitude from 0.0) are read; any failure returns 0. Otherwise a new wall occupant is created and its wall type is picked. A non-zero type that the building simulation refuses to load for properties leaves nothing more to do.
    /// Otherwise the edge flags are set (bit d = hash d is non-zero), along with the position (centre of the rect in metres, at the lot's altitude), size (rect plus one cell, max altitude minus altitude), lot, hashes, type. The occupant is initialized, inserted into the occupant manager, and the lot's flags gain bit 2. Returns 0.
    /// The wall's allocator, `AddRef` and Release (and the found occupant's Release) are handled by Rc.
    pub fn add_retaining_wall_occupant(lot: &Rc<dyn LotInterface>, add: bool) -> bool {
        if !add {
            let om = ctx().occupant_manager();
            let mut found: Option<Rc<dyn OccupantInterface>> = None;
            let (mut x, mut z) = (0i32, 0i32);
            lot.get_location(&mut x, &mut z);
            let mut r = false;
            if om.get_first_occupant_by_standard_city_cell(&mut found, x, z, OCCUPANT_TYPE_LOT_RETAINING_WALL)
                && let Some(o) = found.take()
            {
                om.remove_occupant(Some(&o), true, 0);
                r = true;
            }
            lot.set_flags(lot.get_flags() & !4);
            return r;
        }
        if lot.get_flags() & 1 == 0 {
            return false;
        }
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        let mut max_alt = 0.0f32;
        let alt = lot.get_altitude();
        let mut hashes = [0i32; 4];
        if !Self::get_lot_wall_edge_flags(None, alt, &rect, &mut hashes, &mut max_alt) {
            return false;
        }
        let om = ctx().try_occupant_manager();
        let w = Self::new();
        let ty = Self::get_retaining_wall_type_for(&**lot);
        if ty != 0 {
            let sim = ctx().building_development_sim();
            let wi: Rc<dyn LotRetainingWallOccupantInterface> = w.clone();
            if !sim.load_lot_retaining_wall_properties(Some(&wi), ty) {
                return false;
            }
        }
        let flags = i32::from(hashes[0] != 0)
            + i32::from(hashes[1] != 0) * 2
            + i32::from(hashes[2] != 0) * 4
            + i32::from(hashes[3] != 0) * 8;
        LotRetainingWallOccupantInterface::set_edge_flags(&*w, flags);
        let pos = [
            ((rect.x2.wrapping_add(rect.x1) << 4) + 16).to_f32_lossy() * 0.5f32,
            alt,
            ((rect.y2.wrapping_add(rect.y1) << 4) + 16).to_f32_lossy() * 0.5f32,
        ];
        let size = [
            ((rect.x2.wrapping_sub(rect.x1) << 4) + 16).to_f32_lossy(),
            max_alt - alt,
            ((rect.y2.wrapping_sub(rect.y1) << 4) + 16).to_f32_lossy(),
        ];
        w.occ_set_position(&pos);
        LotRetainingWallOccupantInterface::set_size(&*w, &size);
        LotRetainingWallOccupantInterface::set_lot(&*w, Some(lot));
        LotRetainingWallOccupantInterface::set_edge_hash_array(&*w, &hashes);
        LotRetainingWallOccupantInterface::set_retaining_wall_type(&*w, ty);
        w.occ_init();
        let om = om.expect("SL::spOccupantManager null (the original crashes)");
        let o = LotRetainingWallOccupantInterface::as_occupant(&*w);
        om.insert_occupant(o.as_ref(), 0);
        lot.set_flags(lot.get_flags() | 4);
        false
    }

    /// Updates the wall of a lot; only lots with flag bit 0 set are handled. The wall at the lot's location is found. If there is none, or it is not a retaining wall occupant, one is added. Otherwise the new hashes (bounding rect, altitude, edge flags from 0.0) are compared with the wall's stored hashes. For each differing edge, the old model is removed (if its old hash is non-zero) and a new one is added with the renderer (if its new hash is non-zero). If any edge differs, the new hashes are stored. Returns nothing.
    /// Reference releases of the wall and the occupant are handled by Rc.
    pub fn update_retaining_walls(lot: &Rc<dyn LotInterface>) {
        if lot.get_flags() & 1 == 0 {
            return;
        }
        let om = ctx().occupant_manager();
        let mut found: Option<Rc<dyn OccupantInterface>> = None;
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        if !om.get_first_occupant_by_standard_city_cell(&mut found, x, z, OCCUPANT_TYPE_LOT_RETAINING_WALL) {
            Self::add_retaining_wall_occupant(lot, true);
            return;
        }
        let occ = found.expect("GetFirstOccupantByStandardCityCell true without an occupant");
        match occ.as_lot_retaining_wall_occupant() {
            None => {
                Self::add_retaining_wall_occupant(lot, true);
            }
            Some(wall) => {
                let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                lot.get_bounding_rect(&mut rect);
                let mut max_alt = 0.0f32;
                let alt = lot.get_altitude();
                let mut old = [0i32; 4];
                wall.get_edge_hash_array(&mut old);
                let mut new = [0i32; 4];
                Self::get_lot_wall_edge_flags(None, alt, &rect, &mut new, &mut max_alt);
                let mut changed = false;
                for d in 0..4usize {
                    if old[d] == new[d] {
                        continue;
                    }
                    if old[d] != 0 {
                        Self::add_retaining_wall_model(&occ, &wall, d.trunc::<i32>(), false, false);
                    }
                    changed = true;
                    if new[d] != 0 {
                        Self::add_retaining_wall_model(&occ, &wall, d.trunc::<i32>(), true, true);
                    }
                }
                if changed {
                    wall.set_edge_hash_array(&new);
                }
            }
        }
    }

    /// Updates the walls of every lot surrounding `lot` (search parameter 15), in order.
    pub fn update_surrounding_retaining_walls(lot: &Rc<dyn LotInterface>) {
        let lm = ctx().lot_manager();
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        lm.get_lots_surrounding_lot(Some(lot), &mut lots, 15);
        for l in &lots {
            Self::update_retaining_walls(l);
        }
    }
}

crate::sc4_occupant_impl!(LotRetainingWallOccupant, occ, self_handle me, kind {
    fn as_lot_retaining_wall_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::LotRetainingWallOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::LotRetainingWallOccupantInterface>)
    }
});

impl Object for LotRetainingWallOccupant {
    // Answers the retaining-wall occupant interface with this object; otherwise defers to the occupant base.
    framework::interfaces! { LotRetainingWallOccupant {
        dyn LotRetainingWallOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the occupant's reference count.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            framework::refcount::Op::Release => self.release_ref(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for LotRetainingWallOccupant {
    /// Writes the occupant: version 2 (u16) and the occupant base. When that succeeds, writes the wall type (u32), edge flags and the four edge hashes (s32), position, size and the lot. Returns true when the stream reports no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        if self.occ.write(self, s) {
            s.set_uint32(self.retaining_wall_type.get());
            s.set_sint32(self.edge_flags.get());
            for h in self.edge_hashes.get() {
                s.set_sint32(h);
            }
            write_s3d_vector3(s, &vec3(self.position.get()));
            write_s3d_vector3(s, &vec3(self.size.get()));
            let lot = self.lot.borrow().clone();
            crate::load_save::write_serializable_rc(s, lot.as_ref());
        }
        !s.get_error()
    }
    /// Reads the occupant: only version 2 is accepted, otherwise false. Reads the occupant base, then the fields written by write (a non-zero hash also sets its bit in the edge flags). The previously held lot is released before the lot is read from the stream. Returns true when the stream reports no error.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 2 {
            return false;
        }
        if self.occ.read(s) {
            let mut t = self.retaining_wall_type.get();
            s.get_uint32(&mut t);
            self.retaining_wall_type.set(t);
            let mut f = self.edge_flags.get();
            s.get_sint32(&mut f);
            self.edge_flags.set(f);
            let mut hs = self.edge_hashes.get();
            for i in 0..4 {
                s.get_sint32(&mut hs[i]);
                self.edge_hashes.set(hs);
                if hs[i] != 0 {
                    self.edge_flags.set(self.edge_flags.get() | 1 << i);
                }
            }
            let mut v = vec3(self.position.get());
            read_s3d_vector3(s, &mut v);
            self.position.set([v.x, v.y, v.z]);
            let mut v = vec3(self.size.get());
            read_s3d_vector3(s, &mut v);
            self.size.set([v.x, v.y, v.z]);
            let old = self.lot.borrow_mut().take();
            drop(old);
            let lot: Option<Rc<dyn LotInterface>> = crate::load_save::read_serializable(s, false).ok().flatten();
            *self.lot.borrow_mut() = lot;
        }
        !s.get_error()
    }
    framework::gzclsid! {
        return CLSID_LOT_RETAINING_WALL_OCCUPANT
    }
}

impl LotRetainingWallOccupantInterface for LotRetainingWallOccupant {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    /// Always returns true.
    fn set_size(&self, a: &[f32; 3]) -> bool {
        self.size.set(*a);
        true
    }
    fn get_lot(&self) -> Option<Rc<dyn LotInterface>> {
        self.lot.borrow().clone()
    }
    /// Stores the given lot only if it differs from the current one: the new lot is reference-counted and the previous lot is released.
    fn set_lot(&self, a: Option<&Rc<dyn LotInterface>>) {
        let same = match (&*self.lot.borrow(), a) {
            (Some(x), Some(y)) => std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(y)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.lot.replace(a.cloned());
        drop(old);
    }
    fn get_edge_flags(&self) -> i32 {
        self.edge_flags.get()
    }
    fn set_edge_flags(&self, a: i32) {
        self.edge_flags.set(a);
    }
    fn get_edge_hash_array(&self, a: &mut [i32; 4]) {
        *a = self.edge_hashes.get();
    }
    fn set_edge_hash_array(&self, a: &[i32; 4]) {
        self.edge_hashes.set(*a);
    }
    fn get_retaining_wall_type(&self) -> i32 {
        self.retaining_wall_type.get().cast_signed()
    }
    fn set_retaining_wall_type(&self, a: u32) {
        self.retaining_wall_type.set(a);
    }
}

/// Moves the position in x and z; the height and size stay. The bounding box is derived from the position.
impl av_iface::world_translate::WorldTranslate for LotRetainingWallOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let p = self.position.get();
        self.position.set([p[0] + dx, p[1], p[2] + dz]);
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn position_and_derived_box_move() {
        let w = LotRetainingWallOccupant::new();
        w.occ_set_position(&[24.0, 12.0, 40.0]);
        w.size.set([16.0, 2.0, 48.0]);
        w.occ.set_occupant_manager_b_box(&[0, 0, 1, 1]);
        w.translate_world(128, 1);
        let mut p = [0.0; 3];
        w.occ_get_position(&mut p);
        assert_eq!(p, [24.0 + 2048.0, 12.0, 56.0]);
        assert_eq!(w.size.get(), [16.0, 2.0, 48.0]);
        let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
        w.occ_get_bounding_box(&mut lo, &mut hi);
        assert_eq!(lo, [16.0 + 2048.0, 10.0, 32.0]);
        assert_eq!(hi, [32.0 + 2048.0, 12.0, 80.0]);
        let mut b = [0u8; 4];
        assert!(!w.occ.get_occupant_manager_b_box(&mut b));
    }
}
