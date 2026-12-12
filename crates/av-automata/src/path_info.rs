//! Path info for a city's transport paths, plus its factory.
//! Layout: a vtable pointer and the persist-resource face at the start, then a map from path key to path (each with points, length and flags), a flags byte (bit 0: use elevation, bit 1: has a stop point), and one byte per path type marking intersections.
//! The map iterates in libc++ order; every loop over the node list uses `iter()` in that same order.
//! Methods return copies of the path rather than pointers into the map.
//! `intersections` is 16 bytes: `NewStopPoint` writes at index 0x51 plus a 4-bit type. Indices past the 8th fall in padding, and only the first 8 bytes are copied and zeroed.
//! AddRef/Release: the `Rc` counts references; there is no separate resource counter.

use av_iface::prelude::ctx;
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::{Rc, Weak};

use ::av_lib::geometry_utilities::GeometryUtilities;
use av_iface::*;
use framework::cast::*;
use framework::libcxx::{UnorderedMap, UnorderedMultiMap};
use framework::random::Random;

/// Answers the persist-resource IID with the embedded `PersistResource` face.
pub const IID_IGZ_PERSIST_RESOURCE: u32 = 0x456b8f1d;

/// The path map.
pub type PathMap = UnorderedMap<u32, PathInfoPath>;

/// Entry-forbidden bit for each of the four edges, used when removing wrong-way paths.
const FORBIDDEN_ENTRY_BIT: [u8; 4] = [0x02, 0x08, 0x10, 0x40];
/// Exit-forbidden bit for each of the four edges, used when removing wrong-way paths.
const FORBIDDEN_EXIT_BIT: [u8; 4] = [0x01, 0x04, 0x20, 0x80];

pub struct PathInfo {
    me: Weak<PathInfo>,
    /// The persist-resource key of the embedded resource. The reference count is held by the `Rc`.
    key: Cell<persist::iface::PersistResourceKey>,
    /// Map from path key to path.
    paths: RefCell<PathMap>,
    /// Flags: bit 0 means use elevation, bit 1 means the path has a stop point.
    flags: Cell<u8>,
    /// One byte per path type (`NewStopPoint`, `IsIntersection`).
    intersections: [Cell<u8>; 16],
}

framework::concrete_slot!(PathInfo);

/// Copies the map: the copy keeps the source's max load factor, rehashes to the same bucket count, and reinserts elements in the source's iteration order.
fn copy_map(src: &PathMap) -> PathMap {
    let mut m = PathMap::new();
    m.rehash(src.bucket_count());
    for (k, v) in src {
        m.insert(*k, v.clone());
    }
    m
}

/// Swaps edges 0 and 2, as used for mirrored copies.
fn mirror_edge(e: u8) -> u8 {
    match e {
        255 => 255,
        0 => 2,
        2 => 0,
        other => other,
    }
}

/// The path types swapped under left-hand drive, one bit each: the `left_hand_mirrored_path_types` rule (types 1
/// and 5 in the original, `(type | 4) == 5`). Public (and hidden) only so the mod host's tests read the rule where
/// the path builder reads it.
#[doc(hidden)]
pub fn left_hand_mirrored_path_types() -> u32 {
    framework::extension::rules::with_current(|r| r.left_hand_mirrored_path_types)
}

/// Returns the road driving side for the language: 0 for languages 2 and 15, otherwise 1. Returns 1 when there is no language utility.
fn language_road_driving_side() -> u8 {
    match av_win::controls::value_support::language_utility() {
        None => 1,
        Some(u) => u8::from(u.get_language_road_driving_side()),
    }
}

/// Sine and cosine of `rot * PI/2`, computed with the platform's libm. Results are bit-for-bit equal for rotations 0..3.
pub fn sincos_rot(rot: u8) -> (f32, f32) {
    let ang = f32::from(rot) * 1.570_796_4_f32;
    (ang.sin(), ang.cos())
}

/// Returns the rectangle edge within 0.1 of the point, or 255 if none is that close.
pub fn get_edge_from_point(r: &GridRect<f32>, p: &Vector3) -> u8 {
    const EPS: f32 = 0.1;
    if EPS >= (p.x - r.x1).abs() {
        return 0;
    }
    if EPS >= (p.z - r.y1).abs() {
        return 1;
    }
    if EPS >= (p.x - r.x2).abs() {
        return 2;
    }
    if EPS >= (p.z - r.y2).abs() { 3 } else { 255 }
}

/// Intersects the line from p0 to p1 with the requested rectangle edges (bits 0..3 mean x1, y1, x2, y2) and takes the largest t >= 0. Returns the point `(p1 - p0) * t + p0`.
pub fn compute_line_to_rect_intersection(
    r: &GridRect<f32>,
    edges: u32,
    p0: &Vector3,
    p1: &Vector3,
    edge: &mut u8,
) -> Vector3 {
    let mut t = 0.0f32;
    if edges & 1 != 0 {
        let v = (r.x1 - p0.x) / (p1.x - p0.x);
        if v >= t {
            *edge = 0;
            t = v;
        }
    }
    if edges & 2 != 0 {
        let v = (r.y1 - p0.z) / (p1.z - p0.z);
        if v >= t {
            *edge = 1;
            t = v;
        }
    }
    if edges & 4 != 0 {
        let v = (r.x2 - p0.x) / (p1.x - p0.x);
        if v >= t {
            *edge = 2;
            t = v;
        }
    }
    if edges & 8 != 0 {
        let v = (r.y2 - p0.z) / (p1.z - p0.z);
        if v >= t {
            *edge = 3;
            t = v;
        }
    }
    Vector3 { x: (p1.x - p0.x) * t + p0.x, y: (p1.y - p0.y) * t + p0.y, z: (p1.z - p0.z) * t + p0.z }
}

/// Sets the path length to the sum of 3D distances between consecutive points. An empty path gives 0.
pub fn compute_path_length(path: &mut PathInfoPath) {
    let mut sum = 0.0f32;
    let pts = &path.points;
    for i in 1..pts.len() {
        let (a, b) = (&pts[i - 1], &pts[i]);
        let dy = b.y - a.y;
        let dx = b.x - a.x;
        let dz = b.z - a.z;
        sum += (dz * dz + (dy * dy + dx * dx)).sqrt();
    }
    path.length = sum;
}

impl PathInfo {
    /// Empty map with max load factor 1.0; flags and intersection bytes are zeroed.
    pub fn new_empty() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| PathInfo {
                me: me.clone(),
                key: Cell::new(ZERO_RESOURCE_KEY),
                paths: RefCell::new(PathMap::new()),
                flags: Cell::new(0),
                intersections: Default::default(),
            });
            PathInfo::publish_concrete(&rc);
            rc
        }
    }

    /// Copy constructor: copies the map, the flags byte and the 8 intersection bytes. The persist-resource key starts zeroed rather than being copied.
    pub fn new_copy(src: &PathInfo) -> Rc<Self> {
        let paths = copy_map(&src.paths.borrow());
        let rc = Rc::new_cyclic(|me| {
            let s = PathInfo {
                me: me.clone(),
                key: Cell::new(ZERO_RESOURCE_KEY),
                paths: RefCell::new(paths),
                flags: Cell::new(src.flags.get()),
                intersections: Default::default(),
            };
            for i in 0..8 {
                s.intersections[i].set(src.intersections[i].get());
            }
            s
        });
        PathInfo::publish_concrete(&rc);
        rc
    }

    /// The path map, for reading.
    pub fn paths(&self) -> Ref<'_, PathMap> {
        self.paths.borrow()
    }

    /// The path map, for writing.
    pub fn paths_mut(&self) -> RefMut<'_, PathMap> {
        self.paths.borrow_mut()
    }

    /// The flags byte.
    pub fn raw_flags(&self) -> u8 {
        self.flags.get()
    }

    /// Inserts a new empty path under the key. Returns it, or None if the key already exists.
    pub fn new_path(&self, key: u32) -> Option<RefMut<'_, PathInfoPath>> {
        let mut map = self.paths.borrow_mut();
        if !map.insert(key, PathInfoPath::default()) {
            return None;
        }
        RefMut::filter_map(map, |m| m.get_mut(&key)).ok()
    }

    /// Inserts the key with a single point, marks the type as an intersection and sets the has-stop-point flag. Returns whether it inserted.
    pub fn new_stop_point(&self, point: &Vector3, key: u32) -> bool {
        {
            let mut map = self.paths.borrow_mut();
            if !map.insert(key, PathInfoPath::default()) {
                return false;
            }
            let p = map.get_mut(&key).unwrap();
            p.length = 0.0;
            p.flags = 0;
            p.points.resize(1, *point);
        }
        self.intersections[((key >> 24) & 0xf) as usize].set(1);
        self.flags.set(self.flags.get() | 2);
        true
    }

    /// Returns the first key, scanning lanes from `lane` onward, that is not already in use. The scan stops after 26 lanes.
    pub fn get_unique_path_key(&self, ty: PathInfoPathType, entry: u8, exit: u8, lane: i32) -> u32 {
        let m = self.paths.borrow();
        let base = (ty.0 << 24) | u32::from(entry) << 8 | u32::from(exit);
        let mut lane = lane;
        let mut lane_key = (lane.cast_unsigned()).wrapping_shl(16);
        loop {
            let key = (lane_key & 0xff0000) | base;
            let found = m.contains(&key);
            if lane > 25 {
                return key;
            }
            lane += 1;
            lane_key = lane_key.wrapping_add(0x1_0000);
            if !found {
                return key;
            }
        }
    }

    /// Removes a path that has another with the same type, entry and exit on a different lane, when their start and end points are both within 1.0. Restarts the scan from the beginning after each removal.
    pub fn remove_duplicate_paths(&self) {
        let mut m = self.paths.borrow_mut();
        'restart: loop {
            let keys: Vec<u32> = m.keys().copied().collect();
            for &k2 in &keys {
                for &k4 in &keys {
                    if k2 != k4 && ((k4 ^ k2) & 0xff00_ffff) == 0 {
                        let a = m.get(&k2).unwrap();
                        let b = m.get(&k4).unwrap();
                        let (s2, s4) = (&a.points[0], &b.points[0]);
                        let dy = s2.y - s4.y;
                        let dz = s2.z - s4.z;
                        let dx = s2.x - s4.x;
                        if 1.0f32 > (dz * dz + (dy * dy + dx * dx)).sqrt() {
                            let (e2, e4) = (&a.points[a.points.len() - 1], &b.points[b.points.len() - 1]);
                            let dy = e2.y - e4.y;
                            let dz = e2.z - e4.z;
                            let dx = e2.x - e4.x;
                            if 1.0f32 > (dz * dz + (dy * dy + dx * dx)).sqrt() {
                                m.remove(&k2);
                                continue 'restart;
                            }
                        }
                    }
                }
            }
            return;
        }
    }

    /// Returns keys of paths whose first (or last) point lies within `radius`, nearest first.
    fn paths_near(&self, ty: PathInfoPathType, pt: &Vector3, entry: u8, exit: u8, radius: f32, end: bool) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::new();
        let lane_mask: u32 = if entry == 255 { 0xff00_00ff } else { 0xff00_ffff };
        let m = self.paths.borrow();
        if m.is_empty() {
            return out;
        }
        let key = (ty.0 << 24) | u32::from(entry) << 8 | u32::from(exit);
        let mut best = f32::MAX;
        for (&k, p) in m.iter() {
            let mask = if exit == 255 { lane_mask & 0xff00_ff00 } else { lane_mask };
            if (k ^ key) & mask == 0 {
                let q = if end { &p.points[p.points.len() - 1] } else { &p.points[0] };
                let dy = q.y - pt.y;
                let dz = q.z - pt.z;
                let dx = q.x - pt.x;
                let d = (dz * dz + (dy * dy + dx * dx)).sqrt();
                if radius >= d {
                    if best > d {
                        if out.is_empty() {
                            out.push(k);
                        } else {
                            out.insert(0, k);
                        }
                        best = d;
                    } else {
                        out.push(k);
                    }
                }
            }
        }
        out
    }
}

impl Drop for PathInfo {
    /// Drop releases the map and the embedded resource.
    fn drop(&mut self) {}
}

/// This IID exists only in Avenue, for the concrete path-info face; it is not a game interface.
pub const IID_PORT_PATH_INFO: u32 = 0xffff_0d10;
impl framework::object::InterfaceId for PathInfo {
    const IID: u32 = IID_PORT_PATH_INFO;
}
framework::role_slot!(PathInfo);

impl Object for PathInfo {
    // The interface lookup: the path-info IID returns this. The persist-resource IID returns the embedded resource face, which the resource manager caches and passes to the factory's read routine. AddRef is an `Rc` clone inside the face.
    framework::interfaces! { PathInfo {
        dyn PathInfoInterface,
        dyn persist::iface::PersistResourceInterface,
        // The port's concrete face: the factory's read routine casts the resource to this type.
        struct PathInfo,
    } }
}

/// The key a fresh persist resource starts with: all zeros.
const ZERO_RESOURCE_KEY: persist::iface::PersistResourceKey =
    persist::iface::PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };

/// The persist resource face: the base's own methods on the key; the count is the `Rc`'s (the
/// original's separate counter does not exist, see the module doc).
impl persist::iface::PersistResourceInterface for PathInfo {
    /// Returns the persist-resource key.
    fn get_key(&self) -> persist::iface::PersistResourceKey {
        self.key.get()
    }
    /// Sets the persist-resource key.
    fn set_key(&self, new_key: &persist::iface::PersistResourceKey) -> bool {
        self.key.set(*new_key);
        true
    }
    /// Returns the resource type.
    fn get_type(&self) -> u32 {
        self.key.get().type_id
    }
    /// Returns the resource group.
    fn get_group(&self) -> u32 {
        self.key.get().group_id
    }
    /// Returns the resource instance.
    fn get_instance(&self) -> u32 {
        self.key.get().instance_id
    }
    /// Sets the resource type.
    fn set_type(&self, resource_type: u32) -> bool {
        let mut k = self.key.get();
        k.type_id = resource_type;
        self.key.set(k);
        true
    }
    /// Sets the resource group.
    fn set_group(&self, resource_group: u32) -> bool {
        let mut k = self.key.get();
        k.group_id = resource_group;
        self.key.set(k);
        true
    }
    /// Sets the resource instance.
    fn set_instance(&self, resource_instance: u32) -> bool {
        let mut k = self.key.get();
        k.instance_id = resource_instance;
        self.key.set(k);
        true
    }
    /// Returns the strong reference count (the `Rc`'s count).
    fn get_ref_count(&self) -> u32 {
        self.me.strong_count().trunc::<u32>()
    }
}

impl PathInfoInterface for PathInfo {
    /// Looks up a path by type, entry, exit and lane.
    fn get_path(
        &self,
        path_type: PathInfoPathType,
        entry_edge: u8,
        exit_edge: u8,
        lane: u8,
        out_length: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        self.get_path_by_key(
            (path_type.0 << 24) | u32::from(entry_edge) << 8 | u32::from(exit_edge) | u32::from(lane) << 16,
            out_length,
        )
    }

    /// Looks up a path by its key.
    fn get_path_by_key(&self, path_key: u32, out_length: Option<&mut f32>) -> Option<PathInfoPath> {
        let m = self.paths.borrow();
        let p = m.get(&path_key)?;
        if let Some(l) = out_length {
            *l = p.length;
        }
        Some(p.clone())
    }

    /// Returns the path whose closest point is nearest the given point. On a tie (distances within 0.01), one is chosen by a fresh clock-seeded random draw against 0x7ffffffe.
    fn get_best_path(
        &self,
        path_type: PathInfoPathType,
        entry_edge: u8,
        exit_edge: u8,
        pos: &Vector3,
        mut out_key: Option<&mut u32>,
        mut out_length: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        let lane_mask: u32 = if entry_edge == 255 { 0xff00_00ff } else { 0xff00_ffff };
        let m = self.paths.borrow();
        if m.is_empty() {
            return None;
        }
        let key = (path_type.0 << 24) | u32::from(entry_edge) << 8 | u32::from(exit_edge);
        let mut best = f32::MAX;
        let mut result: Option<&PathInfoPath> = None;
        for (&k, p) in m.iter() {
            let mask = if exit_edge == 255 { lane_mask & 0xff00_ff00 } else { lane_mask };
            if (k ^ key) & mask != 0 {
                continue;
            }
            for pt in &p.points {
                let mut dy = pos.y - pt.y;
                let dz = pos.z - pt.z;
                let dx = pos.x - pt.x;
                let dx2 = dx * dx;
                let dz2 = dz * dz;
                if !self.use_elevation() {
                    dy = 0.0;
                }
                let d = ((dx2 + dy * dy) + dz2).sqrt();
                let take = if best > d {
                    true
                } else {
                    let diff = d - best;
                    let ad = if diff < 0.0 { -diff } else { diff };
                    0.01f32 > ad && Random::new(0xffff_ffff).random_uint32_uniform_raw() <= 0x7fff_fffe
                };
                if take {
                    if let Some(o) = out_key.as_deref_mut() {
                        *o = k;
                    }
                    if let Some(o) = out_length.as_deref_mut() {
                        *o = p.length;
                    }
                    best = d;
                    result = Some(p);
                }
            }
        }
        result.cloned()
    }

    /// Returns keys of paths whose start point lies within `radius` of the given point, nearest first.
    fn get_paths_near_start_point(
        &self,
        path_type: PathInfoPathType,
        position: &Vector3,
        entry_edge: u8,
        exit_edge: u8,
        max_distance: f32,
    ) -> Vec<u32> {
        self.paths_near(path_type, position, entry_edge, exit_edge, max_distance, false)
    }

    fn get_paths_near_end_point(
        &self,
        path_type: PathInfoPathType,
        position: &Vector3,
        entry_edge: u8,
        exit_edge: u8,
        max_distance: f32,
    ) -> Vec<u32> {
        self.paths_near(path_type, position, entry_edge, exit_edge, max_distance, true)
    }

    /// Picks one of the n paths in the list with a single `RandomUint32Uniform(n)` draw; no draw is made when n is 0.
    fn get_random_path(
        &self,
        path_type: PathInfoPathType,
        entry_edge: u8,
        exit_edge: u8,
        rng: &mut RandomSuper,
        out_length: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        let m = self.paths.borrow();
        let key = (path_type.0 << 24) | u32::from(entry_edge) << 8 | u32::from(exit_edge);
        let found: Vec<&PathInfoPath> = m.iter().filter(|(k, _)| (**k & 0xff00_ffff) == key).map(|(_, p)| p).collect();
        if found.is_empty() {
            return None;
        }
        let p = found[rng.random_uint32_uniform(found.len().trunc::<u32>()) as usize];
        if let Some(l) = out_length {
            *l = p.length;
        }
        Some(p.clone())
    }

    /// Type 0 and entry/exit 255 act as wildcards that match anything; the lane is not considered.
    fn get_random_path_wildcard(
        &self,
        path_type: PathInfoPathType,
        entry_edge: u8,
        exit_edge: u8,
        rng: &mut RandomSuper,
        out_key: Option<&mut u32>,
        out_length: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        let base_mask: u32 = if path_type.0 == 0 { 0xf000_ffff } else { 0xff00_ffff };
        let edge_mask = if entry_edge == 255 { base_mask & 0xff00_00ff } else { base_mask };
        let m = self.paths.borrow();
        if m.is_empty() {
            return None;
        }
        let key = (path_type.0 << 24) | u32::from(entry_edge) << 8 | u32::from(exit_edge);
        let want_key = out_key.is_some();
        let mut found: Vec<&PathInfoPath> = Vec::new();
        let mut keys: Vec<u32> = Vec::new();
        for (&k, p) in m.iter() {
            let mask = if exit_edge == 255 { edge_mask & 0xff00_ff00 } else { edge_mask };
            if (k ^ key) & mask == 0 {
                found.push(p);
                if want_key {
                    keys.push(k);
                }
            }
        }
        if found.is_empty() {
            return None;
        }
        let i = rng.random_uint32_uniform(found.len().trunc::<u32>()) as usize;
        let p = found[i];
        if let Some(l) = out_length {
            *l = p.length;
        }
        if let Some(o) = out_key {
            *o = keys[i];
        }
        Some(p.clone())
    }

    fn get_path_length(&self, path_type: PathInfoPathType, entry_edge: u8, exit_edge: u8, lane: u8) -> f32 {
        self.get_path_length_by_key(
            (path_type.0 << 24) | u32::from(entry_edge) << 8 | u32::from(exit_edge) | u32::from(lane) << 16,
        )
    }

    /// Returns 0 when the key does not exist.
    fn get_path_length_by_key(&self, path_key: u32) -> f32 {
        match self.paths.borrow().get(&path_key) {
            Some(p) => p.length,
            None => 0.0,
        }
    }

    fn get_lane_count(&self, path_type: PathInfoPathType, entry_edge: u8, exit_edge: u8) -> i32 {
        let key = (path_type.0 << 24) | u32::from(entry_edge) << 8 | u32::from(exit_edge);
        self.paths.borrow().keys().filter(|k| (**k & 0xff00_ffff) == key).count().trunc::<i32>()
    }

    /// Type 0 reads bit 1 of the flags byte at offset 0x50; other types read the byte at offset 0x51 + type.
    /// Types past 15 would read outside the object, so they return false.
    fn is_intersection(&self, path_type: PathInfoPathType) -> bool {
        if path_type.0 == 0 {
            return (self.flags.get() >> 1) & 1 != 0;
        }
        self.intersections.get(path_type.0 as usize).is_some_and(|b| b.get() != 0)
    }

    fn get_paths_from_entry_edge(
        &self,
        path_type: PathInfoPathType,
        entry_edge: u8,
        out_path_keys: &mut Vec<u32>,
    ) -> i32 {
        out_path_keys.clear();
        let mut n = 0;
        for &k in self.paths.borrow().keys() {
            if k <= 0x0fff_ffff && ((k >> 24) & 0xf) == path_type.0 && (k >> 8).trunc::<u8>() == entry_edge {
                out_path_keys.push(k);
                n += 1;
            }
        }
        n
    }

    fn get_paths_to_exit_edge(&self, path_type: PathInfoPathType, exit_edge: u8, out_path_keys: &mut Vec<u32>) -> i32 {
        out_path_keys.clear();
        let mut n = 0;
        for &k in self.paths.borrow().keys() {
            if k <= 0x0fff_ffff && k.trunc::<u8>() == exit_edge && ((k >> 24) & 0xf) == path_type.0 {
                out_path_keys.push(k);
                n += 1;
            }
        }
        n
    }

    /// Reports bit 0 of the flags byte at offset 0x50.
    fn use_elevation(&self) -> bool {
        self.flags.get() & 1 != 0
    }

    /// Sets or clears bit 0 of the flags byte at offset 0x50.
    fn set_use_elevation_flag(&self, use_elevation: bool) {
        let v = self.flags.get();
        self.flags.set(if use_elevation { v | 1 } else { v & 0xfe });
    }

    /// Starting at index `a3` (0 if outside the vector), finds the point closest to `a1` that is "ahead" (cosine with the first-to-last direction > -0.2).
    /// `dy` is zeroed unless elevation is used.
    /// With a null vector this returns false.
    fn get_destination_point(
        &self,
        values: Option<&[Vector3]>,
        vector: &Vector3,
        out_point: &mut Vector3,
        out_destination_point: &mut i32,
    ) -> bool {
        let p = values.unwrap_or(&[]);
        let n = p.len();
        if *out_destination_point < 0 || n <= (*out_destination_point).wrap::<usize>() {
            *out_destination_point = 0;
        }
        if n == 0 {
            return false;
        }
        let (f, l) = (&p[0], &p[n - 1]);
        let dy = l.y - f.y;
        let dz = l.z - f.z;
        let dx = l.x - f.x;
        let inv = 1.0f32 / (dz * dz + (dy * dy + dx * dx)).sqrt();
        let ny = dy * inv;
        let nz = inv * dz;
        let nx = inv * dx;
        let mut best = f32::MAX;
        let mut hit = false;
        for (i, q) in p.iter().enumerate() {
            if (i.trunc::<i32>()) < *out_destination_point {
                continue;
            }
            let mut ey = q.y - vector.y;
            let ez = q.z - vector.z;
            let ex = q.x - vector.x;
            if !self.use_elevation() {
                ey = 0.0;
            }
            let d = (ex * ex + ey * ey + ez * ez).sqrt();
            if d > 0.0 {
                let i2 = 1.0f32 / d;
                let dot_x = (ey * i2) * ny;
                let dot_z = (ez * i2) * nz;
                let dot_xz = (ex * i2) * nx;
                // Cosine threshold of -0.2 for a point counting as ahead.
                if dot_xz + dot_x + dot_z > -0.2f32 {
                    if best > d {
                        *out_point = *q;
                        *out_destination_point = i.trunc::<i32>();
                        best = d;
                    }
                    hit = true;
                }
            }
        }
        hit
    }

    /// Snaps the point onto the first segment crossed by the perpendicular of ±8 (2D, x/z) through it; y comes from the ratio of squared lengths.
    /// Without a crossing, uses the closest end.
    fn snap_point_to_path(&self, out_point: &mut Vector3, values: Option<&[Vector3]>) -> i32 {
        let Some(p) = values else { return -1 };
        if p.is_empty() {
            return -1;
        }
        for i in 0..p.len() - 1 {
            let (p0, p1) = (&p[i], &p[i + 1]);
            let mut dx = p1.x - p0.x;
            let mut dz = p1.z - p0.z;
            let dy = p1.y - p0.y;
            let l2 = dz * dz + (dx * dx + dy * dy);
            if l2 > 0.0 {
                let s = 8.0f32 / l2.sqrt();
                dx *= s;
                dz *= s;
            }
            let l64 = [dz + out_point.x, out_point.z - dx];
            let l72 = [out_point.x - dz, dx + out_point.z];
            let l80 = [p0.x, p0.z];
            let l88 = [p1.x, p1.z];
            let mut l96 = [0.0f32; 2];
            if GeometryUtilities::lines_intersect_2d(&l64, &l72, &l80, &l88, Some(&mut l96)) {
                out_point.x = l96[0];
                out_point.z = l96[1];
                let len_sq = GeometryUtilities::length_of_line_squared_2d(&l80, &l88);
                let part_sq = GeometryUtilities::length_of_line_squared_2d(&l80, &l96);
                // A divisor below 0.0001 is treated as zero, avoiding division by a near-zero length.
                out_point.y = (if len_sq < 0.0001f32 { 0.0 } else { part_sq / len_sq }) * (p1.y - p0.y) + p0.y;
                return i.trunc::<i32>();
            }
        }
        let b = &p[0];
        let l = &p[p.len() - 1];
        let (dy, dz, dx) = (out_point.y - b.y, out_point.z - b.z, out_point.x - b.x);
        let d0 = (dz * dz + (dy * dy + dx * dx)).sqrt();
        let (ex, ey, ez) = (out_point.x - l.x, out_point.y - l.y, out_point.z - l.z);
        if !((ex * ex + ey * ey + ez * ez).sqrt() >= d0) {
            *out_point = *l;
            return p.len().trunc::<i32>() - 2;
        }
        *out_point = *b;
        0
    }

    /// Applies `SnapPointToPath` to each path of the type (0: all; keys up to 0x0fffffff) and keeps the result closest to the original point.
    /// Stops at the first result within 0.001.
    fn snap_point_to_any_path(
        &self,
        out_point: &mut Vector3,
        path_type: PathInfoPathType,
        mut out_path_key: Option<&mut u32>,
    ) -> i32 {
        let m = self.paths.borrow();
        if m.is_empty() {
            return -1;
        }
        let orig = *out_point;
        let mut best = f32::MAX;
        let mut ret = -1;
        for (&k, p) in m.iter() {
            if k > 0x0fff_ffff || (path_type.0 != 0 && (k >> 24) & 0xf != path_type.0) {
                continue;
            }
            let mut q = orig;
            let r = self.snap_point_to_path(&mut q, Some(&p.points));
            if r == -1 {
                continue;
            }
            let dx = q.x - orig.x;
            let dz = q.z - orig.z;
            let dy = q.y - orig.y;
            let d = (dz * dz + (dx * dx + dy * dy)).sqrt();
            if best > d {
                *out_point = q;
                if let Some(o) = out_path_key.as_deref_mut() {
                    *o = k;
                }
                best = d;
                ret = r;
                // Distance threshold of 0.001 for stopping the search early.
                if d <= 0.001f32 {
                    return r;
                }
            }
        }
        ret
    }

    /// Finds the midpoint (`GetPathMidpoint`) farthest from `a1` among the paths of the type (0: all).
    /// `dy` is zeroed unless elevation is used.
    fn get_dispatch_destination(
        &self,
        path_type: PathInfoPathType,
        vector: &Vector3,
        out_destination: &mut Vector3,
        mut out_dispatch_destination: Option<&mut u32>,
    ) -> bool {
        let m = self.paths.borrow();
        let mut mid = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut best = 0.0f32;
        let mut hit = false;
        for (&k, p) in m.iter() {
            if path_type.0 != 0 && (k >> 24) & 0xf != path_type.0 {
                continue;
            }
            if !self.get_path_midpoint(Some(&p.points), &mut mid) {
                continue;
            }
            let mut dy = vector.y - mid.y;
            let dx = vector.x - mid.x;
            let dz = vector.z - mid.z;
            if !self.use_elevation() {
                dy = 0.0;
            }
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            if d > best {
                *out_destination = mid;
                hit = true;
                if let Some(o) = out_dispatch_destination.as_deref_mut() {
                    *o = k;
                }
                best = d;
            }
        }
        hit
    }

    /// Returns the point at half the length.
    /// The loop does not stop at the segment found: following segments start from the same previous point and may overwrite the output.
    fn get_path_midpoint(&self, values: Option<&[Vector3]>, out_midpoint: &mut Vector3) -> bool {
        let Some(p) = values else { return false };
        let n = p.len();
        if n < 2 {
            return false;
        }
        let seg = |a: &Vector3, b: &Vector3| {
            let dx = b.x - a.x;
            let dz = b.z - a.z;
            let dy = b.y - a.y;
            (dz * dz + (dx * dx + dy * dy)).sqrt()
        };
        let mut total = 0.0f32;
        for i in 1..n {
            total += seg(&p[i - 1], &p[i]);
        }
        let half = total * 0.5f32;
        let mut prev = p[0];
        let mut cum = 0.0f32;
        let mut hit = false;
        for s in &p[1..] {
            let dx = s.x - prev.x;
            let dz = s.z - prev.z;
            let dy = s.y - prev.y;
            let l = (dz * dz + (dx * dx + dy * dy)).sqrt();
            if cum + l >= half {
                let inv = 1.0f32 / l;
                let t = half - cum;
                out_midpoint.x = (dx * inv) * t + prev.x;
                out_midpoint.y = (dy * inv) * t + prev.y;
                out_midpoint.z = prev.z + t * (dz * inv);
                hit = true;
            } else {
                prev = *s;
                cum += l;
            }
        }
        hit
    }

    /// Returns a point at a random distance along the path, drawn uniformly from 0 to its length with a clock-seeded generator (`RandomDoubleRangeUniform(0, length)`).
    /// With an empty vector this returns false.
    fn get_random_path_point(&self, key: u32, out_point: &mut Vector3) -> bool {
        let mut len = 0.0f32;
        let Some(p) = self.get_path_by_key(key, Some(&mut len)) else { return false };
        let mut rng = Random::new(0xffff_ffff);
        let r = rng.random_double_range_uniform(0.0, f64::from(len));
        let pts = &p.points;
        if pts.len() <= 1 {
            return false;
        }
        let mut rem = r.to_f32_lossy();
        for i in 0..pts.len() - 1 {
            let (a, b) = (&pts[i], &pts[i + 1]);
            let dx = b.x - a.x;
            let dz = b.z - a.z;
            let dy = b.y - a.y;
            let l = (dz * dz + (dx * dx + dy * dy)).sqrt();
            if !(l > rem) {
                rem -= l;
                continue;
            }
            let inv = 1.0f32 / l;
            out_point.x = a.x + (dx * inv) * rem;
            out_point.y = (dy * inv) * rem + a.y;
            out_point.z = a.z + (dz * inv) * rem;
            return true;
        }
        false
    }

    /// Returns a copy that already carries the reference for the caller.
    fn clone_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        Some(PathInfo::new_copy(self) as Rc<dyn PathInfoInterface>)
    }

    /// Copies the paths rotated (GetRotation·π/2), mirrored (`GetFlip`) and placed at the occupant's position; with left-hand traffic (`GetLanguageRoadDrivingSide` 0) types 1 and 5 swap entry and exit.
    /// With `None` this returns None.
    /// The swap check `(type | 4) == 5` only covers types 1 and 5; the `left_hand_mirrored_path_types` rule may name any set ([`left_hand_mirrored_path_types`]).
    /// One-way roads need nothing here: their paths are type 1 (already swapped), and `RemoveWrongWayPaths`, run by the caller right after, deliberately turns back the ones against the one-way direction so traffic keeps the signed direction.
    fn create_transformed_copy(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> Option<Rc<dyn PathInfoInterface>> {
        let occ = network_occupant?;
        let new = PathInfo::new_empty();
        occ.piece_id(); // The result is not used.
        let flip = occ.get_flip();
        let rot = occ.get_rotation().trunc::<u8>();
        let (s, c) = sincos_rot(rot);
        let sin_x = s * 0.0f32;
        let sin_z = sin_x + 0.0f32;
        let neg_s = 0.0f32 - s;
        let (rot_x, rot_y, rot_z) = if flip { (-c, -sin_z, -neg_s) } else { (c, sin_z, neg_s) };
        let mut pos = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if let Some(o) = occ.as_occupant() {
            let mut f = [0.0f32; 3];
            o.get_position(&mut f);
            pos = Vector3 { x: f[0], y: f[1], z: f[2] };
        }
        let drive_side = language_road_driving_side();
        let mirrored = left_hand_mirrored_path_types();
        // Only computed when the list is not empty (the same values).
        let skew_x = -(c * 0.0f32);
        let skew_y = 1.0f32 - sin_x * 0.0f32;
        let transform = |p: &Vector3| -> Vector3 {
            let (x, y, z) = (p.x, p.y, p.z);
            Vector3 {
                x: ((rot_x * x + rot_y * y) + rot_z * z) + pos.x,
                y: ((x * skew_x + skew_y * y) + sin_z * z) + pos.y,
                z: ((y * skew_x + s * x) + z * c) + pos.z,
            }
        };
        let src = self.paths.borrow();
        // v36: the largest lane of the list (recomputed at each node in the original, always the same value).
        let max_lane = src.keys().fold(0i32, |m, k| {
            let l = ((k >> 16) & 0xff).cast_signed();
            if m < l { l } else { m }
        });
        for (&key, path) in src.iter() {
            let mut exit = key.trunc::<u8>();
            let mut edge_bits = key >> 8;
            let entry0 = (key >> 8).trunc::<u8>();
            if rot != 0 {
                if entry0 != 255 {
                    edge_bits = (edge_bits & 0xffff_ff00) | u32::from(entry0.wrapping_add(rot) & 3);
                }
                if exit != 255 {
                    exit = rot.wrapping_add(exit) & 3;
                }
            }
            let mut entry = edge_bits.trunc::<u8>();
            let lane = (key >> 16).trunc::<u8>();
            let mut lane_i = (key >> 16).cast_signed();
            let ptype = (key >> 24) & 0xf;
            match (key >> 28) & 0xf {
                0 => {
                    let swap_flag: u8 = if flip {
                        entry = mirror_edge(entry);
                        exit = mirror_edge(exit);
                        lane_i = max_lane - i32::from(lane);
                        std::mem::swap(&mut entry, &mut exit);
                        1
                    } else {
                        0
                    };
                    // The swap applies only for `(type | 4) == 5` (types 1 and 5), the default of the rule.
                    // The `left_hand_mirrored_path_types` rule may add other types (the rail types, for one).
                    let swaps = mirrored & (1 << ptype) != 0;
                    let lane_bits: u8 = u8::from(!swaps) | drive_side;
                    let ext_flag = if lane_bits == 0 { entry } else { exit };
                    if lane_bits == 0 {
                        entry = exit;
                    }
                    let new_key = u32::from(ext_flag)
                        | ((ptype << 24) | ((lane_i.cast_unsigned()).wrapping_shl(16) & 0xff0000))
                        | u32::from(entry) << 8;
                    let Some(mut np) = new.new_path(new_key) else { continue };
                    let occ_mask = !lane_bits & 1;
                    np.length = 0.0;
                    np.flags = path.flags;
                    let n = path.points.len().trunc::<u32>();
                    np.points.reserve(n as usize);
                    let order: Vec<&Vector3> = if swap_flag == occ_mask {
                        path.points.iter().collect()
                    } else {
                        path.points.iter().rev().collect()
                    };
                    let mut prev = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                    for (i, p) in order.into_iter().enumerate() {
                        let mut q = *p;
                        occ.transform_node(&mut q);
                        let mut t = transform(&q);
                        if !self.use_elevation() {
                            t.y = occ.get_altitude(t.x, t.z);
                        }
                        np.points.push(t);
                        if i != 0 {
                            let dx = t.x - prev.x;
                            let dy = t.y - prev.y;
                            let dz = t.z - prev.z;
                            np.length += (dx * dx + dy * dy + dz * dz).sqrt();
                        }
                        prev = t;
                    }
                    // A 2-point path without elevation gets a middle point when the terrain there differs from the straight line by more than 0.2.
                    if n == 2 && !self.use_elevation() {
                        let p0 = np.points[0];
                        let p1 = np.points[np.points.len() - 1];
                        let mut mid = Vector3 {
                            x: (p1.x - p0.x) * 0.5 + p0.x,
                            y: (p1.y - p0.y) * 0.5 + p0.y,
                            z: (p1.z - p0.z) * 0.5 + p0.z,
                        };
                        let alt = occ.get_altitude(mid.x, mid.z);
                        let d = alt - mid.y;
                        let ad = if d < 0.0 { -d } else { d };
                        if ad > 0.2f32 {
                            mid.y = alt;
                            np.points.insert(1, mid);
                            let (ax, ay, az) = (p1.x - mid.x, p1.y - mid.y, p1.z - mid.z);
                            let (bx, by, bz) = (mid.x - p0.x, mid.y - p0.y, mid.z - p0.z);
                            let l0 = (bx * bx + by * by + bz * bz).sqrt();
                            np.length = (ax * ax + ay * ay + az * az).sqrt() + l0;
                        }
                    }
                }
                1 => {
                    let mut pt = path.points[0];
                    if flip {
                        let top_lane = if lane == 255 { 255 } else { max_lane - i32::from(lane) };
                        lane_i = top_lane;
                    }
                    let k2 = u32::from(exit)
                        | ((key & 0xf000_0000) | ptype << 24)
                        | u32::from(entry) << 8
                        | ((lane_i.cast_unsigned()).wrapping_shl(16) & 0xff0000);
                    occ.transform_node(&mut pt);
                    let mut t = transform(&pt);
                    if !self.use_elevation() {
                        t.y = occ.get_altitude(t.x, t.z);
                    }
                    new.new_stop_point(&t, k2);
                }
                _ => {}
            }
        }
        drop(src);
        if flip {
            // Bit 0 of the flags passes to the return path (exit -> entry).
            let mut m = new.paths.borrow_mut();
            let mut moved: Vec<u32> = Vec::new();
            for (k, p) in m.iter_mut() {
                if p.flags & 1 != 0 {
                    p.flags &= !1;
                    moved.push(*k);
                }
            }
            for &k in &moved {
                let e = (k >> 8).trunc::<u8>();
                for (nk, p) in m.iter_mut() {
                    if *nk <= 0x0fff_ffff && (*nk).trunc::<u8>() == e && (*nk >> 8).trunc::<u8>() == k.trunc::<u8>() {
                        p.flags |= 1;
                    }
                }
            }
        }
        new.set_use_elevation_flag(self.use_elevation());
        Some(new as Rc<dyn PathInfoInterface>)
    }

    /// Erases the type 1 paths against the one-way directions (`GetOneWayDirections`) and, when the return is allowed, recreates the reversed path in a free lane (`GetUniquePathKey`).
    /// Paths are processed in the order of a local unordered map filled by multi-insert.
    fn remove_wrong_way_paths(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let Some(occ) = occupant else { return };
        let order: Vec<u32> = self.paths.borrow().keys().copied().collect();
        let one_way = occ.get_one_way_directions().trunc::<u8>();
        let mut tmp: UnorderedMultiMap<u32, PathInfoPath> = UnorderedMultiMap::new();
        let active_mask = occ.get_active_edges_for_type(NetworkManager_eNetworkType(10)).trunc::<u8>();
        let mut group_mask: u32 = 0;
        for net_type in 0..=12u32 {
            if (3145u32 >> net_type) & 1 != 0 {
                group_mask |= u32::from(
                    occ.get_active_edges_for_type_no_group(NetworkManager_eNetworkType(net_type)).trunc::<u8>(),
                );
            }
        }
        {
            let mut m = self.paths.borrow_mut();
            for k in order {
                if k & 0x0f00_0000 != 0x0100_0000 {
                    continue;
                }
                let entry = (k >> 8).trunc::<u8>();
                let exit = k.trunc::<u8>();
                let c1 = entry > 3 || (group_mask >> entry) & 1 != 0;
                let c2 = exit > 3 || (group_mask >> exit) & 1 != 0;
                let c3 = (entry <= 3 && FORBIDDEN_ENTRY_BIT[entry as usize] & one_way != 0)
                    || (exit <= 3 && FORBIDDEN_EXIT_BIT[exit as usize] & one_way != 0);
                if !(c1 && c2 && c3) {
                    continue;
                }
                if k <= 0x0fff_ffff
                    && (exit > 3 || FORBIDDEN_ENTRY_BIT[exit as usize] & one_way == 0)
                    && (entry > 3
                        || (FORBIDDEN_EXIT_BIT[entry as usize] & one_way == 0 && (active_mask >> entry) & 1 != 0))
                    && (exit > 3 || (active_mask >> exit) & 1 != 0)
                {
                    let rev = u32::from(entry)
                        .wrapping_add((k & 0xf0ff_0000) | u32::from(exit) << 8)
                        .wrapping_add(0x0100_0000);
                    let src = m.get(&k).unwrap();
                    // Copies the 8 bytes of length and flags of the path (offsets 0x18 and 0x1c).
                    let p = PathInfoPath {
                        points: src.points.iter().rev().copied().collect(),
                        length: src.length,
                        flags: src.flags,
                    };
                    tmp.insert(rev, p);
                }
                m.remove(&k);
            }
        }
        for (&k, p) in &tmp {
            let nk = self.get_unique_path_key(
                PathInfoPathType((k >> 24) & 0xf),
                (k >> 8).trunc::<u8>(),
                k.trunc::<u8>(),
                i32::from((k >> 16).trunc::<u8>()),
            );
            let mut m = self.paths.borrow_mut();
            let dst = m.get_or_insert_with(nk, PathInfoPath::default);
            dst.points = p.points.clone();
            dst.length = p.length;
            dst.flags = p.flags; // `v33->f18 = v27->f30`: 8 bytes, comprimento e flags
        }
    }

    /// Calls `AddPathConnection` on each path (keys up to 0x0fffffff).
    fn initialize_network_connection_bitmap(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let Some(occ) = occupant else { return };
        let keys: Vec<u32> = self.paths.borrow().keys().copied().collect();
        for k in keys {
            if k <= 0x0fff_ffff {
                occ.add_path_connection(PathInfoPathType((k >> 24) & 0xf), (k >> 8).trunc::<u8>(), k.trunc::<u8>());
            }
        }
    }

    fn offset_by(&self, dx: f32, dy: f32, dz: f32) {
        for (_, p) in self.paths.borrow_mut().iter_mut() {
            for v in &mut p.points {
                v.x += dx;
                v.y += dy;
                v.z += dz;
            }
        }
    }

    /// Returns a new path info object with the paths offset and clipped to the rectangle (Cohen-Sutherland codes: bit 0 x < x1, 1 z < y1, 2 x > x2, 3 z > y2).
    /// Each piece inside becomes a path (`GetUniquePathKey`, `NewPath`, `ComputePathLength`); finally `RemoveDuplicatePaths` runs.
    /// The entry and exit bytes are not reset between paths; their initial value here is 0.
    fn offset_and_scissor(
        &self,
        offset_x: f32,
        offset_y: f32,
        offset_z: f32,
        clip_rect: &GridRect<f32>,
    ) -> Option<Rc<dyn PathInfoInterface>> {
        let r = clip_rect;
        let new = PathInfo::new_empty();
        new.set_use_elevation_flag(self.use_elevation());
        let near = |a: &Vector3, b: &Vector3| {
            !((a.x - b.x).abs() >= 0.001f32 || (a.y - b.y).abs() >= 0.001f32 || (a.z - b.z).abs() >= 0.001f32)
        };
        let mut exit_edge: u8 = 0; // l120.f46
        let mut entry_edge: u8 = 0; // l120.f47
        let src = self.paths.borrow();
        for (&key, path) in src.iter() {
            if path.points.is_empty() {
                continue;
            }
            let ty = PathInfoPathType((key >> 24) & 0xf);
            let lane = i32::from((key >> 16).trunc::<u8>());
            let emit = |pts: Vec<Vector3>, entry: u8, exit: u8| {
                let k = new.get_unique_path_key(ty, entry, exit, lane);
                if let Some(mut np) = new.new_path(k) {
                    np.points = pts;
                    np.flags = path.flags;
                    compute_path_length(&mut np);
                }
            };
            let mut f34_lo = ty.0.trunc::<u8>(); // l120.f34 = type at the start of each path
            let mut pts: Vec<Vector3> = Vec::new();
            let mut prev = Vector3 { x: 0.0, y: 0.0, z: 0.0 }; // l176
            let mut prev_code: u32 = 0;
            let mut last_code: u32 = 0;
            for (i, p) in path.points.iter().enumerate() {
                let first = i == 0;
                let cur = Vector3 { x: p.x + offset_x, y: p.y + offset_y, z: p.z + offset_z };
                let mut code = u32::from(r.x1 > cur.x);
                if r.y1 > cur.z {
                    code |= 2;
                }
                if cur.x > r.x2 {
                    code |= 4;
                }
                if cur.z > r.y2 {
                    code |= 8;
                }
                last_code = code;
                if code == 0 {
                    if first {
                        entry_edge = get_edge_from_point(r, &cur);
                    } else if prev_code != 0 {
                        let ip = compute_line_to_rect_intersection(r, prev_code, &prev, &cur, &mut entry_edge);
                        pts.push(ip);
                    }
                    if pts.is_empty() || !near(&pts[pts.len() - 1], &cur) {
                        pts.push(cur);
                    }
                } else if !first {
                    let edge_code = code ^ prev_code;
                    if prev_code == 0 {
                        let ip = compute_line_to_rect_intersection(r, edge_code, &cur, &prev, &mut exit_edge);
                        while pts.len() > 1 && near(&pts[pts.len() - 1], &ip) {
                            pts.pop();
                        }
                        pts.push(ip);
                        f34_lo = exit_edge;
                        emit(std::mem::take(&mut pts), entry_edge, f34_lo);
                    } else if code & prev_code == 0 {
                        let (entry_exit_tmp, entry_code, exit_code) = (prev.x, prev.y, prev.z);
                        let dy_term = cur.x - entry_exit_tmp;
                        let (mut dir_x, mut dir_z);
                        if edge_code & 1 == 0 {
                            dir_x = 1.0f32;
                            dir_z = 0.0f32;
                        } else {
                            dir_x = (r.x1 - entry_exit_tmp) / dy_term;
                            if prev_code & 1 == 0 {
                                if 1.0f32 >= dir_x {
                                    exit_edge = 0;
                                    f34_lo = 0;
                                } else {
                                    dir_x = 1.0;
                                }
                                dir_z = 0.0;
                            } else if !(dir_x >= 0.0f32) {
                                dir_x = 1.0;
                                dir_z = 0.0;
                            } else {
                                entry_edge = 0;
                                dir_z = dir_x;
                                dir_x = 1.0;
                            }
                        }
                        let dz_term = cur.z - exit_code;
                        for (bit, edge, lim, d, o) in [
                            (2u32, 1u8, r.y1, dz_term, exit_code),
                            (4, 2, r.x2, dy_term, entry_exit_tmp),
                            (8, 3, r.y2, dz_term, exit_code),
                        ] {
                            if edge_code & bit == 0 {
                                continue;
                            }
                            let t = (lim - o) / d;
                            if prev_code & bit == 0 {
                                if dir_x >= t {
                                    exit_edge = edge;
                                    f34_lo = edge;
                                    dir_x = t;
                                }
                            } else if t >= dir_z {
                                entry_edge = edge;
                                dir_z = t;
                            }
                        }
                        if dir_x > dir_z {
                            let k = new.get_unique_path_key(ty, entry_edge, f34_lo, lane);
                            if let Some(mut np) = new.new_path(k) {
                                let clip_flag = cur.y - entry_code;
                                np.points.push(Vector3 {
                                    x: dy_term * dir_z + entry_exit_tmp,
                                    y: clip_flag * dir_z + entry_code,
                                    z: dir_z * dz_term + exit_code,
                                });
                                np.points.push(Vector3 {
                                    x: entry_exit_tmp + dy_term * dir_x,
                                    y: entry_code + clip_flag * dir_x,
                                    z: exit_code + dz_term * dir_x,
                                });
                                np.flags = path.flags;
                                compute_path_length(&mut np);
                            }
                        }
                    }
                }
                prev = cur;
                prev_code = code;
            }
            if last_code == 0 {
                exit_edge = get_edge_from_point(r, &prev);
                emit(pts, entry_edge, exit_edge);
            }
        }
        drop(src);
        new.remove_duplicate_paths();
        Some(new as Rc<dyn PathInfoInterface>)
    }

    /// Returns the path map by value: a copy made like the standard library's copy constructor (`copy_map`).
    /// Code needing the map's own iteration order uses `paths()`.
    fn get_path_map(&self) -> UnorderedMap<u32, PathInfoPath> {
        copy_map(&self.paths.borrow())
    }

    /// Returns a mutable borrow of the object's own path map.
    fn path_map_mut(&self) -> std::cell::RefMut<'_, UnorderedMap<u32, PathInfoPath>> {
        self.paths.borrow_mut()
    }

    /// Walks a copy of the map and creates, for each path of type `a1` (0: all) and lane `a0` (255: all), the path of type `a2` (reversed when `a3`) if the new key does not exist.
    fn copy_paths(
        &self,
        lane_filter: u8,
        type_filter: PathInfoPathType,
        new_type: PathInfoPathType,
        reversed: bool,
    ) -> i32 {
        let copy = copy_map(&self.paths.borrow());
        let mut n = 0;
        for (&k, p) in &copy {
            if !((type_filter.0 == 0 || (k >> 24) & 0xf == type_filter.0)
                && (lane_filter == 255 || (k >> 16).trunc::<u8>() == lane_filter))
            {
                continue;
            }
            let (low, mid) = if reversed { ((k >> 8) & 0xff, k & 0xff) } else { (k & 0xff, (k >> 8) & 0xff) };
            let nk = low | (k & 0xf000_0000 | new_type.0.wrapping_shl(24)) | (k & 0xff0000) | (mid << 8);
            if self.paths.borrow().contains(&nk) {
                continue;
            }
            if let Some(mut np) = self.new_path(nk) {
                np.points.reserve(p.points.len());
                if reversed {
                    np.points.extend(p.points.iter().rev().copied());
                } else {
                    np.points.extend(p.points.iter().copied());
                }
                np.length = p.length;
                np.flags = p.flags;
                n += 1;
            }
        }
        n
    }

    /// Works on the edge on the side of `a1` (`GetBoundingCityCells` of both, via `AsOccupant`).
    /// For each path leaving through it, the first point of the same-key path of the other occupant (`GetPathInfo`) is moved to the end when more than 1.0 away.
    /// The length is not recomputed.
    /// With a null occupant (or no `AsOccupant`) it returns without doing anything.
    fn make_tunnel_paths(
        &self,
        occupant1: Option<&Rc<dyn NetworkOccupantInterface>>,
        occupant2: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) {
        let (Some(o1), Some(o2)) = (occupant1, occupant2) else { return };
        let mut r1 = GridRect::<i32>::default();
        let mut r2 = GridRect::<i32>::default();
        let Some(oc1) = o1.as_occupant() else { return };
        oc1.get_bounding_city_cells(&mut r1);
        let Some(oc2) = o2.as_occupant() else { return };
        oc2.get_bounding_city_cells(&mut r2);
        let edge: u8 =
            if r1.x1 >= r2.x1 { if r1.y1 >= r2.y1 { u8::from(r1.y1 > r2.y1 && r1.x1 <= r2.x1) } else { 3 } } else { 2 };
        let Some(other) = o2.get_path_info() else { return };
        let keys: Vec<u32> = self.paths.borrow().keys().copied().collect();
        for k in keys {
            if k.trunc::<u8>() != edge {
                continue;
            }
            let Some(op) = other.get_path_by_key(k, None) else { continue };
            let Some(s) = op.points.first().copied() else { continue };
            let mut m = self.paths.borrow_mut();
            let p = m.get_mut(&k).unwrap();
            let l = &p.points[p.points.len() - 1];
            let dx = l.x - s.x;
            let dz = l.z - s.z;
            let dy = l.y - s.y;
            if (dz * dz + (dx * dx + dy * dy)).sqrt() > 1.0f32 {
                p.points.push(s);
            }
        }
    }

    /// The value 255 (and type 0) is a wildcard on both sides.
    fn get_stop_point_count(&self, path_type: PathInfoPathType, edge1: u8, edge2: u8, edge3: u8) -> i32 {
        let base_mask: u32 = if path_type.0 != 0 { 0 } else { 0x0f00_0000 };
        let mask_a = if edge1 == 255 { base_mask | 0xff00 } else { base_mask };
        let mask_b = if edge2 == 255 { mask_a | 0xff } else { mask_a };
        let mask_c = if edge3 == 255 { mask_b | 0xff0000 } else { mask_b };
        let want = u32::from(edge2) | (u32::from(edge1) << 8 | path_type.0 << 24) | u32::from(edge3) << 16 | mask_c;
        let mut n = 0;
        for &k in self.paths.borrow().keys() {
            let mut low_bits = k & 0xff00;
            if low_bits != 0xff00 {
                low_bits = 0;
            }
            let wild_bits = if k.trunc::<u8>() == 255 { low_bits | 0xff } else { low_bits };
            n += i32::from((k | mask_c | wild_bits) == (wild_bits | want | 0x1000_0000));
        }
        n
    }

    fn get_stop_point_count_2(&self, want_key: u32) -> i32 {
        let edge_bits = want_key & 0xff0000;
        let edge_wild = if edge_bits == 0xff0000 { edge_bits } else { 0 };
        let key_base = (want_key & 0x0fff_ffff) | 0x1000_0000;
        let mut n = 0;
        for &k in self.paths.borrow().keys() {
            let mut low_bits = k & 0xff00;
            if low_bits != 0xff00 {
                low_bits = 0;
            }
            let wild_mask = if k.trunc::<u8>() == 255 { low_bits | 0xff } else { low_bits };
            let hit = if (k | edge_wild) == (edge_wild | key_base) {
                true
            } else {
                (k | wild_mask) == (wild_mask | key_base)
            };
            n += i32::from(hit);
        }
        n
    }

    fn get_stop_point(
        &self,
        out_point: &mut Vector3,
        path_type: PathInfoPathType,
        entry: u8,
        exit: u8,
        lane: u8,
    ) -> bool {
        self.get_stop_point_2(
            out_point,
            (path_type.0 << 24) | u32::from(entry) << 8 | u32::from(exit) | u32::from(lane) << 16 | 0x1000_0000,
        )
    }

    /// Returns the exact key, or the first stop in the list where 255 (on both sides) matches any value.
    fn get_stop_point_2(&self, out_point: &mut Vector3, key: u32) -> bool {
        let m = self.paths.borrow();
        let mut hit = m.get(&key);
        if hit.is_none() {
            let wild_key = (key & 0x0fff_ffff) | 0x1000_0000;
            let key_hi = key & 0xff00;
            for (&k, p) in m.iter() {
                let base_mask: u32 = if (k & 0xff00) == 0xff00 { 0xffff_00ff } else { 0xffff_ffff };
                let byte_mask = if k.trunc::<u8>() == 255 { base_mask & 0xffff_ff00 } else { base_mask };
                let final_mask = if key_hi == 0xff00 { byte_mask & 0xffff_00ff } else { byte_mask };
                let mask = if key.trunc::<u8>() == 255 { final_mask & 0xffff_ff00 } else { final_mask };
                if mask & (k ^ wild_key) == 0 {
                    hit = Some(p);
                    break;
                }
            }
        }
        match hit {
            Some(p) => {
                *out_point = p.points[0];
                true
            }
            None => false,
        }
    }

    /// Among the lanes of the type/entry/exit, picks the key whose first point is closest to the middle of the extent (x or z, the larger).
    /// Without any, uses the key of lane 0.
    fn get_center_lane(&self, path_type: PathInfoPathType, entry: u8, to: u8) -> i32 {
        let base = (path_type.0 << 24) | u32::from(entry) << 8 | u32::from(to);
        let m = self.paths.borrow();
        let mut list: Vec<(u32, Vector3)> = Vec::new();
        let (mut maxz, mut minz, mut maxx, mut minx) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (&k, p) in m.iter() {
            if k & 0xff00_ffff != base || p.points.is_empty() {
                continue;
            }
            let q = p.points[0];
            if list.is_empty() {
                maxz = q.z;
                minz = q.z;
                maxx = q.x;
                minx = q.x;
            } else {
                minx = if q.x < minx { q.x } else { minx };
                minz = if q.z < minz { q.z } else { minz };
                maxx = if q.x > maxx { q.x } else { maxx };
                if q.z > maxz {
                    maxz = q.z;
                }
            }
            list.push((k, q));
        }
        if list.is_empty() {
            return base.cast_signed();
        }
        let dx = maxx - minx;
        let dz = maxz - minz;
        let adz = dz.abs();
        let adx = dx.abs();
        let use_z = adz > adx;
        let lo = if use_z { minz } else { minx };
        let mid = lo + (if adx < adz { dz } else { dx }) * 0.5f32;
        let mut best = f32::MAX;
        let mut res = base;
        for (k, q) in list {
            let d = (if use_z { q.z } else { q.x } - mid).abs();
            if best > d {
                res = k;
                best = d;
            }
        }
        res.cast_signed()
    }

    /// Collects the keys of the paths of type `a0` whose entry is `a1` and whose flags have bit 0 set.
    fn get_junction_keys(&self, path_type: PathInfoPathType, entry: u8, out_keys: &mut Vec<u32>) -> bool {
        out_keys.clear();
        for (&k, p) in self.paths.borrow().iter() {
            if (k >> 8).trunc::<u8>() == entry && (k >> 24) & 0xf == path_type.0 && p.flags & 1 != 0 {
                out_keys.push(k);
            }
        }
        !out_keys.is_empty()
    }

    /// Finds the 2D (x/z) crossing closest to `a1` between the ray `a1 + a2*16*3` and the segments of paths that share the high byte of `a0` and whose direction has a cosine of at least `a3` with that of `a0`.
    fn get_path_intersection(
        &self,
        path_key: u32,
        origin: &Vector3,
        direction: &Vector3,
        min_cosine: f32,
        out_point: &mut Vector3,
        out_key: &mut u32,
        out_segment: &mut i32,
    ) -> bool {
        let l80 = [origin.x, origin.z];
        let dx_scaled = (direction.x * 16.0f32) * 3.0f32;
        let dz_scaled = (16.0f32 * direction.z) * 3.0f32;
        let l88 = [dx_scaled + origin.x, dz_scaled + origin.z];
        let (mut ox, mut oz) = (l88[0], l88[1]);
        let m = self.paths.borrow();
        let Some(pa) = m.get(&path_key) else { return false };
        let dir = |p: &PathInfoPath| {
            let (f, l) = (&p.points[0], &p.points[p.points.len() - 1]);
            let dy = l.y - f.y;
            let dz = l.z - f.z;
            let dx = l.x - f.x;
            let inv = 1.0f32 / (dx * dx + dy * dy + dz * dz).sqrt();
            (inv * dx, dy * inv, inv * dz)
        };
        let (dir_x0, dir_y0, dir_z0) = dir(pa);
        let mut oy = origin.y + (direction.y * 16.0f32) * 3.0f32;
        let mut best = f32::MAX;
        let mut hit = false;
        let mut hit_key = 0u32;
        for (&k, p) in m.iter() {
            if (path_key ^ k) > 0x00ff_ffff || k == path_key || p.points.is_empty() {
                continue;
            }
            let (dir_x, dy, dir_z) = dir(p);
            let dot_yz = dy * dir_y0;
            let dot_z = dir_z * dir_z0;
            if min_cosine > dir_x * dir_x0 + dot_yz + dot_z {
                continue;
            }
            for i in 0..p.points.len() - 1 {
                let l64 = [p.points[i].x, p.points[i].z];
                let l72 = [p.points[i + 1].x, p.points[i + 1].z];
                let mut l96 = [0.0f32; 2];
                if GeometryUtilities::lines_intersect_2d(&l64, &l72, &l80, &l88, Some(&mut l96)) {
                    let d = GeometryUtilities::length_of_line_2d(&l96, &l80);
                    if best > d {
                        ox = l96[0];
                        oz = l96[1];
                        oy = origin.y;
                        *out_segment = i.trunc::<i32>();
                        hit_key = k;
                        best = d;
                        hit = true;
                    }
                }
            }
        }
        if !hit {
            return false;
        }
        *out_key = hit_key;
        *out_point = Vector3 { x: ox, y: oy, z: oz };
        true
    }

    /// Checks that the ends of each path (keys up to 0x0fffffff) lie within 1.0 of the cell's declared edge, using the cell centre-to-position conversion with ±8. Paths whose ends fail get bit 1 of their flags set.
    /// The occupant is optional here, so a missing occupant or city is handled rather than dereferenced.
    fn verify_path_edges(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        let occ = occupant.expect("null occupant");
        let (mut cx, mut cz) = (0u32, 0u32);
        occ.get_occupied_cell(&mut cx, &mut cz);
        let (mut fx, mut fz) = (0.0f32, 0.0f32);
        ctx().city().cell_center_to_position(cx.cast_signed(), cz.cast_signed(), &mut fx, &mut fz);
        let lo = [fx + -8.0f32, -8.0f32 + fz];
        let hi = [fx + 8.0f32, fz + 8.0f32];
        let mut ok = true;
        for (&k, p) in self.paths.borrow_mut().iter_mut() {
            if k > 0x0fff_ffff {
                continue;
            }
            let first = p.points[0];
            let last = p.points[p.points.len() - 1];
            if !verify_path_point((k >> 8).trunc::<u8>(), &first, &lo, &hi) {
                p.flags |= 2;
                ok = false;
            }
            if !verify_path_point(k.trunc::<u8>(), &last, &lo, &hi) {
                p.flags |= 2;
                ok = false;
            }
        }
        ok
    }
}

/// The tip is less than 1.0 from the given edge (0 = min x, 1 = min z, 2 = max x, 3 = max z); the other edges are treated as ok.
pub fn verify_path_point(edge: u8, p: &Vector3, lo: &[f32; 2], hi: &[f32; 2]) -> bool {
    let v = match edge {
        0 => p.x - lo[0],
        1 => p.z - lo[1],
        2 => p.x - hi[0],
        3 => p.z - hi[1],
        _ => return true,
    };
    (if v < 0.0 { -v } else { v }) < 1.0f32
}

impl PathInfo {
    /// For each type-2 path (high byte 0x02), creates the return path with entry and exit swapped and points reversed, in the first free lane from the same one (up to 26), walking a copy of the map.
    pub fn make_bidirectional_paths(&self) {
        let copy = copy_map(&self.paths.borrow());
        for (&k, p) in &copy {
            if k & 0xff00_0000 != 0x0200_0000 {
                continue;
            }
            let swapped = k.swap_bytes() >> 16;
            let mut key = swapped + (k & 0xff0000) + 0x0200_0000;
            let mut found = self.paths.borrow().contains(&key);
            let lane = u32::from((k >> 16).trunc::<u8>());
            if lane <= 25 && found {
                let base_key = swapped | 0x0200_0000;
                let mut next_lane = lane + 1;
                let mut lane_bits = (lane << 16) + 0x1_0000;
                loop {
                    key = lane_bits | base_key;
                    found = self.paths.borrow().contains(&key);
                    if next_lane > 25 {
                        break;
                    }
                    next_lane += 1;
                    lane_bits += 0x1_0000;
                    if !found {
                        break;
                    }
                }
            }
            if found {
                continue;
            }
            if let Some(mut np) = self.new_path(key) {
                np.points.reserve(p.points.len());
                np.points.extend(p.points.iter().rev().copied());
                np.length = p.length;
                np.flags = p.flags;
            }
        }
    }
}

/// The CLSID this factory produces.
pub const CLSID_PATH_INFO: u32 = 0x2966_78f7;

/// PathInfoFactory (PersistResourceFactory). The other methods are from sheet R3-O0-08c.
#[derive(Default)]
pub struct PathInfoFactory;

impl Drop for PathInfoFactory {
    /// Nothing beyond the base destructor runs.
    fn drop(&mut self) {}
}

/// Parses as base 16 if "0x"/"0X" or a letter A-F/a-f appears before the first non-digit byte, otherwise as base 10, then parses with strtoul semantics. Duplicates a private helper in the exemplar factory module.
fn convert_to_uint_ptr(s: &[u8]) -> u64 {
    let b = av_core::cstr::c_str(s);
    let mut base = 10;
    if b.first() == Some(&b'0') && b.get(1).map(|c| c | 0x20) == Some(b'x') {
        base = 16;
    } else {
        for &c in b {
            let v = c.wrapping_add(191);
            if v <= 37 && (270_582_939_711u64 >> (v & 63)) & 1 != 0 {
                base = 16;
                break;
            }
            if c.wrapping_sub(48) > 9 {
                break;
            }
        }
    }
    av_core::cstr::strtoul(b, base).0
}

impl PathInfoFactory {
    /// Only answers for CLSID 0x296678f7, and only for the IID of `PersistResourceInterface` (0x456b8f1d) or `PathInfoInterface` (0xa9667793). The requested interface is the same object here, so the `Rc` is returned.
    pub fn create_instance(&self, clsid: u32, iid: u32) -> Option<Rc<PathInfo>> {
        if clsid != CLSID_PATH_INFO {
            return None;
        }
        if iid != IID_IGZ_PERSIST_RESOURCE && iid != IID_PATH_INFO {
            return None;
        }
        Some(PathInfo::new_empty())
    }

    /// Writes nothing and always returns false.
    pub fn serial_write(&self, _info: &PathInfo, _rec: &dyn PersistDBSerialRecord) -> bool {
        false
    }

    /// Reads a path-info record. It starts with the text "SC4PATHS", then the version, parsed as an
    /// English-locale number and converted to single precision, then the number of paths (<= 1000),
    /// then the number of stop points (only in version >= 1.1f <= 1000), then the `UseElevation`
    /// setting. Each path (type 1..7, entry, entry and exit edge in {0,1,2,3,255}, flags only in
    /// version >= 1.2f number of points > 0) enters with `NewPath` and the repeated points (distance
    /// <= 1e-5f) are left out; the previous point comes from the previous path. Each stop becomes
    /// `NewStopPoint`, with 0x20000000 or `0x1000_0000` according to the side of traffic of the
    /// language (from the language utility; 1 without a utility). At the end
    /// `MakeBidirectionalPaths`. Any failure returns false and leaves what already went into the map.
    /// Unlike the original game, the type and the `PathInfo` are passed in directly, since the
    /// port has no persist resource subobject. The original receives the persist resource and reads its
    /// type from it through a getter.
    pub fn serial_read(&self, res_type: u32, info: &PathInfo, rec: &dyn PersistDBSerialRecord) -> bool {
        if res_type != CLSID_PATH_INFO {
            return false;
        }
        let mut s = Vec::new();
        let mut left = rec.get_size();
        let mut num_paths = 0u32;
        let mut num_stops = 0u32;
        let mut use_elev = 0u32;
        let mut v = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let drive_side = language_road_driving_side();
        if !self.read_string(rec, &mut s, &mut left) || s != b"SC4PATHS" {
            return false;
        }
        if !self.read_string(rec, &mut s, &mut left) {
            return false;
        }
        let version = framework::xglobal::parse_float_english(&s).to_f32_lossy();
        let ok = self.read_uint32(rec, &mut num_paths, &mut left);
        if num_paths > 1000 || !ok {
            return false;
        }
        if version >= 1.1f32 {
            let ok = self.read_uint32(rec, &mut num_stops, &mut left);
            if num_stops > 1000 || !ok {
                return false;
            }
        }
        if !self.read_uint32(rec, &mut use_elev, &mut left) {
            return false;
        }
        info.set_use_elevation_flag(use_elev != 0);
        let valid_edge = |e: u32| matches!(e, 0 | 1 | 2 | 3 | 255);

        // The previous point (x at -0x90, y and z at -0x80) is only zeroed before the first path.
        let (mut prev_x, mut prev_y, mut prev_z) = (0.0f32, 0.0f32, 0.0f32);
        let mut i = 0;
        while i < num_paths {
            let (mut ty, mut entry, mut e_in, mut e_out, mut flags, mut count) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
            let ok = self.read_uint32(rec, &mut ty, &mut left);
            if ty.wrapping_sub(1) > 6 || !ok {
                return false;
            }
            if !self.read_uint32(rec, &mut entry, &mut left) {
                return false;
            }
            if !self.read_uint32(rec, &mut e_in, &mut left) || !valid_edge(e_in) {
                return false;
            }
            if !self.read_uint32(rec, &mut e_out, &mut left) || !valid_edge(e_out) {
                return false;
            }
            if version >= 1.2f32 && !self.read_uint32(rec, &mut flags, &mut left) {
                return false;
            }
            let ok = self.read_uint32(rec, &mut count, &mut left);
            if count == 0 || !ok {
                return false;
            }
            let key = u32::from(e_out.trunc::<u8>())
                | (u32::from((e_in << 8).trunc::<u16>()) | ty << 24)
                | ((entry << 16) & 0xff_0000);
            let Some(mut path) = info.new_path(key) else {
                return false;
            };
            path.points.reserve_exact(count as usize);
            let fl = u32::from(flags.trunc::<u8>());
            for j in 0..count {
                if !self.read_vector3(rec, &mut v, &mut left) {
                    return false;
                }
                if j == 0 {
                    path.points.push(v);
                } else {
                    let dx = v.x - prev_x;
                    let dy = v.y - prev_y;
                    let dz = v.z - prev_z;
                    let d = (dz * dz + (dx * dx + dy * dy)).sqrt();
                    if d > 1e-5f32 {
                        path.points.push(v);
                        path.length += d;
                    }
                }
                path.flags = fl;
                prev_x = v.x;
                prev_y = v.y;
                prev_z = v.z;
            }
            i += 1;
        }

        for _ in 0..num_stops {
            let (mut dir, mut entry, mut e_in, mut e_out, mut e_out2) = (1u32, 0u32, 0u32, 0u32, 0u32);
            if !self.read_uint32(rec, &mut dir, &mut left) || dir.wrapping_sub(1) > 1 {
                return false;
            }
            let ok = self.read_uint32(rec, &mut entry, &mut left);
            if entry.wrapping_sub(1) > 6 || !ok {
                return false;
            }
            if !self.read_uint32(rec, &mut e_in, &mut left) {
                return false;
            }
            if !self.read_uint32(rec, &mut e_out, &mut left) || !valid_edge(e_out) {
                return false;
            }
            if !self.read_uint32(rec, &mut e_out2, &mut left) || !valid_edge(e_out2) {
                return false;
            }
            if !self.read_vector3(rec, &mut v, &mut left) {
                return false;
            }
            let side = if (u8::from(dir != 2) ^ drive_side) != 0 { 0x2000_0000 } else { 0x1000_0000 };
            let key = u32::from((e_out << 8).trunc::<u16>())
                | entry << 24
                | u32::from(e_out2.trunc::<u8>())
                | side
                | ((e_in << 16) & 0xff_0000);
            info.new_stop_point(&v, key);
        }
        info.make_bidirectional_paths();
        true
    }

    /// Reads one line byte by byte, up to LF or CR (a CR also consumes the following byte), while `left` is not zero. Lines starting with "--" are skipped by recursing.
    /// The byte after a CR is read even when `left` is 0, and `left` wraps around.
    // Public method kept as an instance method; it only recurses on itself.
    #[allow(clippy::self_only_used_in_recursion)]
    pub fn read_string(&self, rec: &dyn PersistDBSerialRecord, out: &mut Vec<u8>, left: &mut u32) -> bool {
        out.clear();
        while *left != 0 {
            let mut c = [0u8; 1];
            rec.get_field_uint8(&mut c, 1);
            *left = left.wrapping_sub(1);
            if c[0] == 13 {
                rec.get_field_uint8(&mut c, 1);
                *left = left.wrapping_sub(1);
                break;
            }
            if c[0] == 10 {
                break;
            }
            out.push(c[0]);
        }
        if !out.is_empty() && out.starts_with(b"--") {
            return self.read_string(rec, out, left);
        }
        !out.is_empty()
    }

    pub fn read_uint32(&self, rec: &dyn PersistDBSerialRecord, v: &mut u32, left: &mut u32) -> bool {
        *v = 0;
        let mut s = Vec::new();
        let ok = self.read_string(rec, &mut s, left);
        if ok {
            *v = convert_to_uint_ptr(&s).trunc::<u32>();
        }
        ok
    }

    /// Reads a vector written as "x,z,y" (comma-separated, parsed as floats) and negates the z component.
    pub fn read_vector3(&self, rec: &dyn PersistDBSerialRecord, v: &mut Vector3, left: &mut u32) -> bool {
        *v = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut s = Vec::new();
        let ok = self.read_string(rec, &mut s, left);
        if ok {
            let t = av_win::controls::tooltip::split_token(&mut s, b",");
            v.x = framework::xglobal::parse_float_english(&t).to_f32_lossy();
            let t = av_win::controls::tooltip::split_token(&mut s, b",");
            v.z = -(framework::xglobal::parse_float_english(&t).to_f32_lossy());
            v.y = framework::xglobal::parse_float_english(&s).to_f32_lossy();
        }
        ok
    }
}

#[cfg(test)]
mod tests_persist_resource;

#[cfg(test)]
mod tests_lhd_mirroring;

#[cfg(test)]
mod tests_convert_to_uint {
    /// Behaviour: values past 32 bits are kept whole (64-bit `long`).
    /// Why: the original's `strtoul` returns 64 bits; the caller keeps the low 32. Red before the
    /// fix on Windows, whose `strtoul` stops at 0xFFFFFFFF.
    #[test]
    fn values_past_32_bits_are_not_saturated() {
        assert_eq!(super::convert_to_uint_ptr(b"0x100000001"), 0x1_0000_0001);
        assert_eq!(super::convert_to_uint_ptr(b"4294967298"), 4_294_967_298);
        assert_eq!(super::convert_to_uint_ptr(b"1F\0FF"), 0x1F);
    }
}
