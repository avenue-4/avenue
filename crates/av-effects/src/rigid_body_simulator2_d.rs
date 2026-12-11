//! A 2D simulator of oriented boxes (the particles' physics effects). It integrates the objects, keeps each one in the 64-unit sectors it covers (in an unordered map), and resolves collisions pairwise in that map's iteration order.
//! Counts are kept in `f32`, summed in the same order and grouping throughout.
//! Design notes:
//! Object lists are `Vec<*mut Object>` of boxed objects (`Box::into_raw`). Insertion and sweep order is kept for dead objects, and each object's address stays stable because sectors, links and callers hold the pointer. Links are a `Vec<Link>`, since nothing keeps a pointer to a link.
//! Fields that are otherwise uninitialized in a newly added object (cos/sin of a moving object until the first `advance_time`, the field at 0x84, padding) start at zero.
//! `sincos` is computed in double and rounded to `f32`, so the result is the same on any host. Platform libm can differ by one ulp at rare angles.

use av_scene3d::utilities::random_direction2;
use framework::libcxx::UnorderedMap;
use framework::random::Random;

/// The first 0x60 bytes of `Object`, copied one field at a time by `add_object` (the padding at bytes 0x3d..0x40 is not copied).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObjectDesc {
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    /// Height and its velocity (offsets 0x10 and 0x14).
    pub z: f32,
    pub vz: f32,
    /// The rotation angle and the angular velocity.
    pub angle: f32,
    pub angular_vel: f32,
    /// Half width and half height of the box.
    pub half_size: [f32; 2],
    /// Half thickness in z, used by the overlap test of `DoCollisions`.
    pub half_height: f32,
    /// The inverse of the mass (below 1e-5 the object has infinite mass).
    pub inv_mass: f32,
    /// Linear friction on the local axes, and the angular friction.
    pub friction: [f32; 2],
    pub angular_friction: f32,
    /// Whether friction is enabled, stored as a byte.
    pub has_friction: bool,
    /// Acceleration.
    pub accel: [f32; 2],
    /// Last contact point (x, half height z of the contact, y), written by the collisions.
    pub contact_point: [f32; 3],
    /// Last contact normal.
    pub contact_normal: [f32; 2],
    /// Number of collisions.
    pub collisions: u32,
}
const _: () = assert!(core::mem::size_of::<ObjectDesc>() == 0x60);

/// `Object`: `ObjectDesc` plus the simulator state. Size 0x88 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Object {
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub z: f32,
    pub vz: f32,
    pub angle: f32,
    pub angular_vel: f32,
    pub half_size: [f32; 2],
    pub half_height: f32,
    pub inv_mass: f32,
    pub friction: [f32; 2],
    pub angular_friction: f32,
    pub has_friction: bool,
    pub accel: [f32; 2],
    pub contact_point: [f32; 3],
    pub contact_normal: [f32; 2],
    pub collisions: u32,
    /// Half extent of the box aligned to the axes.
    pub extent: [f32; 2],
    /// Inverse of the moment of inertia (`48 * inv_mass / (w² + h²)`).
    pub inv_inertia: f32,
    /// Cosine and sine of the angle.
    pub cos: f32,
    pub sin: f32,
    /// Infinite mass, static, and alive flags.
    pub infinite_mass: bool,
    pub is_static: bool,
    pub alive: bool,
    /// Key of the first sector: `(sx + 0x4000) << 16 | (sy + 0x4000)`; 0 = off the map.
    pub sector: u32,
    /// How many sectors it covers in x and in y.
    pub sectors_x: u32,
    pub sectors_y: u32,
    /// The simulator does not use it.
    pub user: u32,
}
const _: () = assert!(core::mem::size_of::<Object>() == 0x88);

/// A link between two objects. Size 0x28 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub a: *mut Object,
    pub b: *mut Object,
    /// Anchor points in each object's frame of reference.
    pub anchor_a: [f32; 2],
    pub anchor_b: [f32; 2],
    /// Distance from which the link pulls.
    pub max_length: f32,
    /// Relative momentum that breaks the link.
    pub break_momentum: f32,
}

/// A sector. Size 0x50 bytes.
#[derive(Clone, Debug, Default)]
pub struct Sector {
    /// Movables of finite mass.
    pub objects: Vec<*mut Object>,
    /// Movables of infinite mass.
    pub infinite_mass: Vec<*mut Object>,
    /// Statics.
    pub statics: Vec<*mut Object>,
    /// How many objects the sector has (reaches zero: the sector leaves the map).
    pub count: i32,
}

use framework::cast::*;
/// `__sincosf_stret`: (seno, cosseno), the `x86_64` libm the original binds, emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::sincosf;

/// Ceiling via the magic-number trick: `(x + 0.5) + 1.5*2^23`, take the bits minus 0x4B400000, and subtract one when `x` was already that integer minus one. Used to count how many sectors an object covers.
#[inline]
fn ceil_magic(x: f32) -> i32 {
    let b = (x + 0.5 + 12582912.0f32).to_bits().cast_signed();
    let n = b.wrapping_sub(1262485504);
    let m = b.wrapping_sub(1262485505);
    if x == m.to_f32_lossy() { m } else { n }
}

/// Floor via the same trick: `(x - 0.5) + 1.5*2^23`, and add one when `x` was already that integer plus one. The raw bits in the upper half of the key give the same result after the `<< 16`.
#[inline]
fn floor_magic(x: f32) -> i32 {
    let b = (x + -0.5 + 12582912.0f32).to_bits().cast_signed();
    let n = b.wrapping_sub(1262485504);
    let m = b.wrapping_sub(1262485503);
    if x == m.to_f32_lossy() { m } else { n }
}

/// The sector key: `y + (x << 16) + 0x40004000` (1073758208), with overflow.
#[inline]
fn sector_key(x: i32, y: i32) -> u32 {
    (y.cast_unsigned()).wrapping_add((x.cast_unsigned()) << 16).wrapping_add(0x4000_4000)
}

/// RigidBodySimulator2D (sizeof 0x90).
pub struct RigidBodySimulator2D {
    /// A list of objects: movables of finite mass.
    pub objects: Vec<*mut Object>,
    /// Movables of infinite mass.
    pub infinite_mass_objects: Vec<*mut Object>,
    /// Statics.
    pub static_objects: Vec<*mut Object>,
    /// A list of `Link`.
    pub links: Vec<Link>,
    /// A map from `u32` to `Sector` with a maximum load factor of 1.0.
    pub sectors: UnorderedMap<u32, Sector>,
    /// 1115684864 = 64.0f, the sector side.
    pub sector_size: f32,
    /// 1015021568 = 1/64.
    pub inv_sector_size: f32,
}

impl Default for RigidBodySimulator2D {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RigidBodySimulator2D {
    /// Clears the map, then the links, then the three object lists, in that order.
    fn drop(&mut self) {
        self.sectors.clear();
        self.links.clear();
        for list in [&mut self.static_objects, &mut self.infinite_mass_objects, &mut self.objects] {
            for p in list.drain(..) {
                // SAFETY: each pointer of the lists came from Box::into_raw and only leaves here.
                unsafe { drop(Box::from_raw(p)) };
            }
        }
    }
}

impl RigidBodySimulator2D {
    /// Creates an empty simulator.
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
            infinite_mass_objects: Vec::new(),
            static_objects: Vec::new(),
            links: Vec::new(),
            sectors: UnorderedMap::new(),
            sector_size: f32::from_bits(1115684864),
            inv_sector_size: f32::from_bits(1015021568),
        }
    }

    /// Adds an object built from `d` and returns a pointer to it. The pointer stays valid until `remove_dead_objects` frees the object.
    pub fn add_object(&mut self, d: &ObjectDesc, is_static: bool) -> *mut Object {
        let mut o = Object {
            pos: d.pos,
            vel: d.vel,
            z: d.z,
            vz: d.vz,
            angle: d.angle,
            angular_vel: d.angular_vel,
            half_size: d.half_size,
            half_height: d.half_height,
            inv_mass: d.inv_mass,
            friction: d.friction,
            angular_friction: d.angular_friction,
            has_friction: d.has_friction,
            accel: d.accel,
            contact_point: d.contact_point,
            contact_normal: d.contact_normal,
            collisions: d.collisions,
            ..Object::default()
        };
        let inv_mass = d.inv_mass;
        let w = d.half_size[0];
        let h = d.half_size[1];
        let r2 = h * h + w * w;
        o.inv_inertia = 48.0f32 * inv_mass / r2;
        o.infinite_mass = false;
        o.is_static = false;
        o.sector = 0;
        o.alive = true;
        if is_static {
            o.is_static = true;
            let (s, c) = sincosf(o.angle);
            o.cos = c;
            o.sin = s;
            let ac = c.abs();
            let as_ = s.abs();
            let ex = as_ * h + ac * w;
            let ey = as_ * w + ac * h;
            o.extent = [ex, ey];
            let scale = self.inv_sector_size;
            let kx = floor_magic((o.pos[0] - ex) * scale);
            let ky = floor_magic((o.pos[1] - ey) * scale);
            o.sector = sector_key(kx, ky);
            o.sectors_x = ceil_magic((ex + ex) * scale).cast_unsigned();
            o.sectors_y = ceil_magic((ey + ey) * scale).cast_unsigned();
            let p = Box::into_raw(Box::new(o));
            self.static_objects.push(p);
            // SAFETY: p just came out of Box::into_raw.
            unsafe { self.add_to_sector_map(p) };
            p
        } else {
            let n = ceil_magic(r2.sqrt() * self.inv_sector_size);
            o.sectors_y = n.cast_unsigned();
            o.sectors_x = n.cast_unsigned();
            let list = if inv_mass < 1e-5f32 {
                o.infinite_mass = true;
                &mut self.infinite_mass_objects
            } else {
                &mut self.objects
            };
            let p = Box::into_raw(Box::new(o));
            list.push(p);
            p
        }
    }

    /// Adds the object to each sector of the `sectors_x` × `sectors_y` rectangle starting at its key, creating sectors as needed.
    /// # Safety
    /// `obj` is a live object of this simulator.
    unsafe fn add_to_sector_map(&mut self, obj: *mut Object) {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // one object walked through its raw pointer; splitting every field read adds no information
        // SAFETY: `obj` is a live object of this simulator (this fn's # Safety), and the sector map is only borrowed through `self`, which does not alias the object.
        unsafe {
            let mut row = (*obj).sector;
            let mut i = 0u32;
            while i < (*obj).sectors_x {
                let mut j = 0u32;
                while j < (*obj).sectors_y {
                    let s = self.sectors.get_or_insert_with(row.wrapping_add(j), Sector::default);
                    if (*obj).is_static {
                        s.statics.push(obj);
                    } else if (*obj).infinite_mass {
                        s.infinite_mass.push(obj);
                    } else {
                        s.objects.push(obj);
                    }
                    s.count += 1;
                    j += 1;
                }
                i += 1;
                row = row.wrapping_add(0x1_0000);
            }
        }
    }

    /// Removes the object's links, removes it from the sectors, and marks it dead. `remove_dead_objects` frees it.
    /// # Safety
    /// `obj` is an object of this simulator not yet freed.
    pub unsafe fn remove_object(&mut self, obj: *mut Object) {
        self.links.retain(|l| l.a != obj && l.b != obj);
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // sequential field accesses of one live object through its raw pointer; splitting each read adds no information
        // SAFETY: this fn's `# Safety` contract: every object pointer is a live object of the simulator (or one not yet freed), and no other reference to it is live.
        unsafe {
            if (*obj).sector != 0 {
                self.remove_from_sector_map(obj);
            }
            (*obj).alive = false;
        }
    }

    /// The sector's counter is decremented even if the object was not in the sector's vector.
    /// # Safety
    /// `obj` is an object of this simulator not yet freed.
    unsafe fn remove_from_sector_map(&mut self, obj: *mut Object) {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // sequential field accesses of one live object through its raw pointer; splitting each read adds no information
        // SAFETY: this fn's `# Safety` contract: every object pointer is a live object of the simulator (or one not yet freed), and no other reference to it is live.
        unsafe {
            let k = (*obj).sector;
            let mut i = 0u32;
            while i < (*obj).sectors_x {
                let hi = (k >> 16).wrapping_add(49152);
                let lo = (k & 0xffff) | 0x4000_0000;
                let row = (hi.wrapping_add(i) << 16).wrapping_add(lo);
                let mut j = 0u32;
                while j < (*obj).sectors_y {
                    let key = row.wrapping_add(j);
                    if let Some(s) = self.sectors.get_mut(&key) {
                        let v = if (*obj).is_static {
                            &mut s.statics
                        } else if (*obj).infinite_mass {
                            &mut s.infinite_mass
                        } else {
                            &mut s.objects
                        };
                        if let Some(at) = v.iter().position(|&p| p == obj) {
                            v.remove(at);
                        }
                        s.count -= 1;
                        if s.count == 0 {
                            self.sectors.remove(&key);
                        }
                    }
                    j += 1;
                }
                i += 1;
            }
        }
    }

    /// Appends the link to the links list.
    pub fn link_objects(&mut self, link: &Link) {
        self.links.push(*link);
    }

    /// Sweeps the three object lists in turn, freeing the dead objects.
    pub fn remove_dead_objects(&mut self) {
        Self::sweep_object_list(&mut self.static_objects);
        Self::sweep_object_list(&mut self.infinite_mass_objects);
        Self::sweep_object_list(&mut self.objects);
    }

    /// Frees the dead objects in the list, in order.
    fn sweep_object_list(list: &mut Vec<*mut Object>) {
        list.retain(|&p| {
            // SAFETY: the list's pointers came from Box::into_raw and are not freed yet.
            let alive = unsafe { (*p).alive };
            if alive {
                true
            } else {
                // SAFETY: the pointer came from Box::into_raw and leaves the list here, so it is freed exactly once.
                drop(unsafe { Box::from_raw(p) });
                false
            }
        });
    }

    /// Advances the simulation by `dt`.
    pub fn advance_time(&mut self, dt: f32) {
        let l = std::mem::take(&mut self.objects);
        self.advance_time_list(&l, dt);
        self.objects = l;
        let l = std::mem::take(&mut self.infinite_mass_objects);
        self.advance_time_list(&l, dt);
        self.infinite_mass_objects = l;
        self.do_collisions();
    }

    /// Integrates each live object, applies friction, rebuilds the aligned box, and moves the object to another sector if its key changed.
    fn advance_time_list(&mut self, list: &[*mut Object], dt: f32) {
        for &p in list {
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // sequential field accesses of one live object through its raw pointer; splitting each read adds no information
            // SAFETY: the list's pointers are live objects or dead ones not yet freed.
            unsafe {
                let key = {
                    let o = &mut *p;
                    if !o.alive {
                        continue;
                    }
                    let v = o.vel;
                    let x = v[0] * dt + o.pos[0];
                    o.pos[0] = x;
                    let y = v[1] * dt + o.pos[1];
                    o.pos[1] = y;
                    o.z += o.vz * dt;
                    let w = o.angular_vel;
                    let mut a = w * dt + o.angle;
                    if a.abs() > 3.1415927f32 {
                        a = (f64::from(a) % 6.2831854820251465f64).to_f32_lossy();
                    }
                    o.angle = a;
                    let (s, c) = sincosf(a);
                    let as_ = s.abs();
                    let ac = c.abs();
                    o.cos = c;
                    o.sin = s;
                    let acc = o.accel;
                    let vx = v[0] + acc[0] * dt;
                    let vy = v[1] + acc[1] * dt;
                    o.vel = [vx, vy];
                    if o.has_friction {
                        let lx = vx * c + vy * s - o.friction[0] * dt;
                        let lx = if 0.0 > lx { 0.0 } else { lx };
                        let ly = vy * c - vx * s - o.friction[1] * dt;
                        let ly = if 0.0 > ly { 0.0 } else { ly };
                        o.vel = [c * lx - ly * s, c * ly + lx * s];
                        let aw = w - o.angular_friction * dt;
                        o.angular_vel = if 0.0 > aw { 0.0 } else { aw };
                    }
                    let hs = o.half_size;
                    let ex = hs[0] * ac + hs[1] * as_;
                    let ey = hs[1] * ac + hs[0] * as_;
                    o.extent = [ex, ey];
                    let kx = floor_magic(self.inv_sector_size * (x - ex));
                    let ky = floor_magic(self.inv_sector_size * (y - ey));
                    sector_key(kx, ky)
                };
                if key != (*p).sector {
                    if (*p).sector != 0 {
                        self.remove_from_sector_map(p);
                    }
                    (*p).sector = key;
                    self.add_to_sector_map(p);
                }
            }
        }
    }

    /// Shared by `do_collisions` and `check_against_infinite_mass_objects`. Checks that the two boxes touch in the plane and in z thickness. The sector used is the first of the two (larger high half and larger low half of the keys). Calls `test_for_collision` and `resolve_collision`, and writes the contact to both objects.
    /// # Safety
    /// `a` and `b` are live objects of the simulator.
    unsafe fn collide_pair(key: u32, a: *mut Object, b: *mut Object) {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // sequential field accesses of one live object through its raw pointer; splitting each read adds no information
        // SAFETY: this fn's `# Safety` contract: every object pointer is a live object of the simulator (or one not yet freed), and no other reference to it is live.
        unsafe {
            if !((*a).extent[0] + (*b).extent[0] >= ((*b).pos[0] - (*a).pos[0]).abs()) {
                return;
            }
            if !((*a).extent[1] + (*b).extent[1] >= ((*b).pos[1] - (*a).pos[1]).abs()) {
                return;
            }
            if !((*a).half_height + (*b).half_height >= ((*a).z - (*b).z).abs()) {
                return;
            }
            let ka = (*a).sector;
            let kb = (*b).sector;
            let hi = (ka & 0xffff_0000).max(kb & 0xffff_0000);
            let lo = u32::from((ka.trunc::<u16>()).max(kb.trunc::<u16>()));
            if lo | hi != key {
                return;
            }
            let mut normal = [0.0f32; 2];
            let mut point = [0.0f32; 2];
            if Self::test_for_collision(&*a, &*b, &mut normal, &mut point) {
                Self::resolve_collision(a, b, &normal, &point, &[0.0, 0.0]);
                let lo_a = (*a).z - (*a).half_height;
                let lo_b = (*b).z - (*b).half_height;
                let bottom = if lo_b > lo_a { lo_b } else { lo_a };
                let hi_a = (*a).z + (*a).half_height;
                let hi_b = (*b).z + (*b).half_height;
                let mid = (if hi_b < hi_a { hi_b } else { hi_a }) + bottom;
                (*a).collisions = (*a).collisions.wrapping_add(1);
                (*b).collisions = (*b).collisions.wrapping_add(1);
                let mid = mid * 0.5;
                (*b).contact_point[0] = point[0];
                (*b).contact_point[1] = mid;
                (*b).contact_point[2] = point[1];
                (*a).contact_point[0] = point[0];
                (*a).contact_point[1] = (*b).contact_point[1];
                (*a).contact_point[2] = (*b).contact_point[2];
                (*b).contact_normal[0] = normal[0];
                (*b).contact_normal[1] = normal[1];
                (*a).contact_normal[0] = normal[0];
                (*a).contact_normal[1] = (*b).contact_normal[1];
            }
        }
    }

    /// For each sector in the map's iteration order: pairs of finite-mass movers first, then each mover against the infinite-mass and static objects of that sector. Finally the links, in order, which pull the two objects together and blow up on too much momentum.
    pub fn do_collisions(&mut self) {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // sequential field accesses of one live object through its raw pointer; splitting each read adds no information
        // SAFETY: the sectors' vectors and the links only hold live objects of the simulator.
        unsafe {
            for (&key, s) in &self.sectors {
                let n = s.objects.len();
                for i in 0..n {
                    let a = s.objects[i];
                    for j in i + 1..n {
                        Self::collide_pair(key, a, s.objects[j]);
                    }
                    Self::check_against_infinite_mass_objects(key, a, &s.infinite_mass);
                    Self::check_against_infinite_mass_objects(key, a, &s.statics);
                }
            }
            let mut i = 0;
            while i < self.links.len() {
                let l = self.links[i];
                let (a, b) = (l.a, l.b);
                let (ca, sa) = ((*a).cos, (*a).sin);
                let ax = l.anchor_a[0] * ca - l.anchor_a[1] * sa;
                let ay = l.anchor_a[0] * sa + l.anchor_a[1] * ca;
                let pa = (*a).pos;
                let wax = ax + pa[0];
                let way = ay + pa[1];
                let (cb, sb) = ((*b).cos, (*b).sin);
                let bx = l.anchor_b[0] * cb - l.anchor_b[1] * sb;
                let by = l.anchor_b[0] * sb + l.anchor_b[1] * cb;
                let pb = (*b).pos;
                let wbx = bx + pb[0];
                let wby = by + pb[1];
                let dx = wbx - wax;
                let dy = wby - way;
                if (dx * dx + dy * dy).sqrt().abs() > l.max_length {
                    let mx = f32::midpoint(wax, wbx);
                    let my = f32::midpoint(way, wby);
                    let rax = mx - pa[0];
                    let ray = my - pa[1];
                    let rbx = mx - pb[0];
                    let rby = my - pb[1];
                    let wa = (*a).angular_vel;
                    let va = (*a).vel;
                    let ua_y = va[1] + wa * rax;
                    let ua_x = va[0] - wa * ray;
                    let wb = (*b).angular_vel;
                    let vb = (*b).vel;
                    let ub_x = vb[0] - wb * rby;
                    let rel_y = vb[1] + wb * rbx - ua_y;
                    let rel_x = ub_x - ua_x;
                    if dx * rel_x + dy * rel_y >= 0.0 {
                        let point = [mx, my];
                        if (rel_x * rel_x + rel_y * rel_y).sqrt() > 1e-5f32 {
                            Self::resolve_collision(a, b, &[dx, dy], &point, &[0.0, 0.0]);
                        }
                        let m = Self::get_relative_momentum_at_point(&*a, &*b, &point);
                        if (m[0] * m[0] + m[1] * m[1]).sqrt() > l.break_momentum {
                            self.links.remove(i);
                            continue;
                        }
                    }
                }
                i += 1;
            }
        }
    }

    /// The corner of `o`'s box that advances most against direction `d`, seen from `p`.
    pub fn get_closest_approach(p: &[f32; 2], d: &[f32; 2], o: &Object) -> [f32; 2] {
        let ox = o.pos[0];
        let oy = o.pos[1];
        let rel_x = ox - p[0];
        let rel_y = oy - p[1];
        let (dir_x, dir_y) = (d[0], d[1]);
        let (cos, sin) = (o.cos, o.sin);
        let hx_cos = cos * o.half_size[0];
        let mut hx_sin = o.half_size[0] * sin;
        let hy_sin = sin * o.half_size[1];
        let neg_hy_sin = -hy_sin;
        let mut hy_cos = cos * o.half_size[1];
        let term_a = dir_x * hx_cos;
        let dot_x = dir_x * rel_x;
        let term_b = dir_y * hx_sin;
        let dot = dir_y * rel_y + dot_x;
        let score = dot * (term_b + term_a);
        if score > 0.0 {
            hx_sin = -hx_sin;
        }
        let off_x = if 0.0 < score { -hx_cos } else { hx_cos };
        let cross_a = dir_x * hy_sin;
        let cross_score = dot * (dir_y * hy_cos - cross_a);
        let off_y = if 0.0 < cross_score { hy_sin } else { neg_hy_sin };
        if cross_score > 0.0 {
            hy_cos = -hy_cos;
        }
        let base_x = ox + off_x;
        let base_y = oy + hx_sin + hy_cos;
        [base_x + off_y, base_y]
    }

    /// Velocity of `b` minus that of `a` at point `p`.
    pub fn get_relative_velocity_at_point(a: &Object, b: &Object, p: &[f32; 2]) -> [f32; 2] {
        let (px, py) = (p[0], p[1]);
        let rel_ax = px - a.pos[0];
        let rel_ay = py - a.pos[1];
        let rel_bx = px - b.pos[0];
        let rel_by = py - b.pos[1];
        let avel_a = a.angular_vel;
        let va_x = a.vel[0] - rel_ay * avel_a;
        let va_y = rel_ax * avel_a + a.vel[1];
        let avel_b = b.angular_vel;
        let rel_vx = b.vel[0] - rel_by * avel_b - va_x;
        let rel_vy = rel_bx * avel_b + b.vel[1] - va_y;
        [rel_vx, rel_vy]
    }

    /// Like the relative velocity, but the velocity is divided by the inverse of the mass and the rotation by the inverse of the inertia.
    pub fn get_relative_momentum_at_point(a: &Object, b: &Object, p: &[f32; 2]) -> [f32; 2] {
        let (px, py) = (p[0], p[1]);
        let ra_x = px - a.pos[0];
        let ra_y = py - a.pos[1];
        let rb_x = px - b.pos[0];
        let rb_y = py - b.pos[1];
        let mass_a = 1.0f32 / a.inv_mass;
        let mom_ax = a.vel[0] * mass_a;
        let mom_ay = mass_a * a.vel[1];
        let spin_a = 1.0f32 / a.inv_inertia * a.angular_vel;
        let lin_ax = mom_ax - ra_y * spin_a;
        let lin_ay = spin_a * ra_x + mom_ay;
        let mass_b = 1.0f32 / b.inv_mass;
        let mom_bx = b.vel[0] * mass_b;
        let mom_by = mass_b * b.vel[1];
        let spin_b = 1.0f32 / b.inv_inertia * b.angular_vel;
        let mom_rel_x = mom_bx - rb_y * spin_b - lin_ax;
        let mom_rel_y = spin_b * rb_x + mom_by - lin_ay;
        [mom_rel_x, mom_rel_y]
    }

    /// Checks the separating axes of the two boxes. If none separates them, the corner of least penetration that approaches gives the normal and the point. Writes `normal` and `point` only when a corner wins.
    pub fn test_for_collision(first: &Object, second: &Object, normal: &mut [f32; 2], point: &mut [f32; 2]) -> bool {
        let first_half_x = first.half_size[0];
        let (cos_f, sin_f) = (first.cos, first.sin);
        let dx = second.pos[0] - first.pos[0];
        let dy = second.pos[1] - first.pos[1];
        let proj_x = cos_f * dx + dy * sin_f;
        let cos_prod = cos_f * second.cos;
        let sin_s = second.sin;
        let sin_prod = cos_f * sin_s;
        let axis_a = sin_s * sin_f + cos_prod;
        let axis_b = sin_prod - second.cos * sin_f;
        let abs_proj_x = proj_x.abs();
        let half_sx = second.half_size[0];
        let reach_x = (half_sx * axis_a).abs() + first_half_x;
        let half_sy = second.half_size[1];
        let neg_axis_b = -axis_b;
        if abs_proj_x - ((half_sy * neg_axis_b).abs() + reach_x) > 0.0 {
            return false;
        }
        let cross_dx = dx * sin_f;
        let proj_y = dy * cos_f - cross_dx;
        let abs_proj_y = proj_y.abs();
        let half_fy = first.half_size[1];
        if abs_proj_y - ((half_sx * axis_b).abs() + half_fy + (axis_a * half_sy).abs()) > 0.0 {
            return false;
        }
        let mixed_a = (proj_x * axis_a + proj_y * axis_b).abs();
        let abs_axis_a = axis_a.abs();
        if mixed_a - (half_sx + first_half_x * abs_axis_a + axis_b.abs() * half_fy) > 0.0 {
            return false;
        }
        if (proj_x * neg_axis_b + proj_y * axis_a).abs()
            - (half_sy + first_half_x * neg_axis_b.abs() + abs_axis_a * half_fy)
            > 0.0
        {
            return false;
        }
        let p1 = Self::get_closest_approach(&first.pos, &[first.cos, first.sin], second);
        let p2 = Self::get_closest_approach(&first.pos, &[-first.sin, first.cos], second);
        let p3 = Self::get_closest_approach(&second.pos, &[second.cos, second.sin], first);
        let p4 = Self::get_closest_approach(&second.pos, &[-second.sin, second.cos], first);

        // Corner 1: x axis of first.
        let (first_y, first_x) = (first.pos[1], first.pos[0]);
        let dy_p1 = p1[1] - first_y;
        let dx_p1 = p1[0] - first_x;
        let (sin_first, half_h, cos_first) = (first.sin, first.half_size[1], first.cos);
        let mut corner_depth;
        if half_h >= (cos_first * dy_p1 - sin_first * dx_p1).abs() {
            let rel_p1x = p1[0] - second.pos[0];
            let rel_p1y = p1[1] - second.pos[1];
            let avel_first = first.angular_vel;
            let vel_x_rel = first.vel[0] - dy_p1 * avel_first;
            let vel_y_rel = avel_first * dx_p1 + first.vel[1];
            let avel_second = second.angular_vel;
            let vel_x2 = second.vel[0] - rel_p1y * avel_second;
            let vel_y2 = rel_p1x * avel_second + second.vel[1];
            let dvx = vel_x2 - vel_x_rel;
            let dvy = vel_y2 - vel_y_rel;
            let cos_dx = cos_first * dx_p1;
            let cos_dvx = cos_first * dvx;
            let sin_dvy = sin_first * dvy;
            let sin_dy_sum = sin_first * dy_p1 + cos_dx;
            if sin_dy_sum * (sin_dvy + cos_dvx) <= 0.0 {
                corner_depth = sin_dy_sum.abs();
                *point = p1;
                *normal = [first.cos, first.sin];
            } else {
                corner_depth = 1e37f32;
            }
        } else {
            corner_depth = 1e37f32;
        }

        // Corner 2: y axis of first.
        let (sin_dx, cos_dy) = (first.sin, first.cos);
        let (sin_dvx, corner_t) = (p2[0], p2[1]);
        let corner_dist = sin_dvx - first_x;
        let corner_hit = corner_t - first_y;
        let edge_dot_a = corner_hit * sin_dx + corner_dist * cos_dy;
        if first.half_size[0] >= edge_dot_a.abs() {
            let edge_dot_b = -sin_dx;
            let edge_cross = sin_dvx - second.pos[0];
            let face_dot = corner_t - second.pos[1];
            let face_cross = first.angular_vel;
            let face_len = first.vel[0] - corner_hit * face_cross;
            let face_scale = face_cross * corner_dist + first.vel[1];
            let clip_lo = second.angular_vel;
            let clip_hi = second.vel[0] - face_dot * clip_lo;
            let clip_t = edge_cross * clip_lo + second.vel[1];
            let contact_x = clip_hi - face_len;
            let contact_y = clip_t - face_scale;
            let contact_dist = cos_dy * corner_hit;
            let contact_depth = edge_dot_b * contact_x;
            let contact_sep = contact_y * cos_dy;
            let corner_sep = edge_dot_b * corner_dist + contact_dist;
            let corner_dot = corner_sep.abs();
            if corner_sep * (contact_sep + contact_depth) <= 0.0 && corner_depth > corner_dot {
                *point = [sin_dvx, corner_t];
                *normal = [-first.sin, first.cos];
                corner_depth = corner_dot;
            }
        }

        // Corner 3: x axis of second.
        let (corner_cross, corner_len) = (p3[0], p3[1]);
        let pen_x = corner_cross - second.pos[0];
        let pen_y = corner_len - second.pos[1];
        let (pen_mag, pen_axis) = (second.sin, second.cos);
        let pen_best = pen_y * pen_axis - pen_x * pen_mag;
        if second.half_size[1] >= pen_best.abs() {
            let side_dot = corner_cross - first.pos[0];
            let side_cross = corner_len - first.pos[1];
            let side_len = first.angular_vel;
            let side_scale = first.vel[0] - side_cross * side_len;
            let side_t = side_dot * side_len + first.vel[1];
            let bound_lo = second.angular_vel;
            let bound_hi = second.vel[0] - pen_y * bound_lo;
            let bound_t = bound_lo * pen_x + second.vel[1];
            let ext_x = bound_hi - side_scale;
            let ext_y = bound_t - side_t;
            let ext_mag = pen_axis * pen_x;
            let ext_axis = pen_axis * ext_x;
            let ext_best = pen_mag * ext_y;
            let probe_x = pen_mag * pen_y + ext_mag;
            let probe_y = probe_x.abs();
            if probe_x * (ext_best + ext_axis) >= 0.0 && corner_depth > probe_y {
                *point = [corner_cross, corner_len];
                *normal = [second.cos, second.sin];
                corner_depth = probe_y;
            }
        }

        // Corner 4: y axis of second.
        let (probe_dot, probe_cross) = (second.sin, second.cos);
        let (probe_len, probe_scale) = (p4[0], p4[1]);
        let probe_t = probe_len - second.pos[0];
        let probe_sep = probe_scale - second.pos[1];
        let hit_x = probe_sep * probe_dot + probe_t * probe_cross;
        if second.half_size[0] >= hit_x.abs() {
            let hit_y = -probe_dot;
            let hit_dot = probe_len - first.pos[0];
            let hit_cross = probe_scale - first.pos[1];
            let hit_len = first.angular_vel;
            let hit_scale = first.vel[0] - hit_cross * hit_len;
            let hit_t = hit_dot * hit_len + first.vel[1];
            let span_lo = second.angular_vel;
            let span_hi = second.vel[0] - probe_sep * span_lo;
            let span_t = span_lo * probe_t + second.vel[1];
            let span_x = span_hi - hit_scale;
            let span_y = span_t - hit_t;
            let span_dot = probe_cross * probe_sep;
            let span_cross = hit_y * span_x;
            let span_len = span_y * probe_cross;
            let span_scale = hit_y * probe_t + span_dot;
            let span_sep = span_scale.abs();
            if span_scale * (span_len + span_cross) >= 0.0 && corner_depth > span_sep {
                *point = [probe_len, probe_scale];
                *normal = [-second.sin, second.cos];
                corner_depth = span_sep;
            }
        }
        f64::from(corner_depth) < 1e35
    }

    /// Computes the impulse with `-1.4` plus a `±1e-4` term from a table. Centers less than 4 units apart are pushed to 4. When centers are equal, the direction is drawn with the clock-seeded random generator and the random-direction helper.
    /// # Safety
    /// `first` and `second` point to valid objects. They may be the same; the reads and writes happen in a fixed order.
    pub unsafe fn resolve_collision(
        first: *mut Object,
        second: *mut Object,
        n: &[f32; 2],
        p: &[f32; 2],
        extra: &[f32; 2],
    ) {
        // SAFETY: forwards this fn's own contract: `first` and `second` point to valid objects.
        unsafe { Self::resolve_collision_with(first, second, n, p, extra, &mut || Random::new(u32::MAX)) }
    }

    /// `ResolveCollision` with the equal-centers case generator coming from outside (test).
    unsafe fn resolve_collision_with(
        first: *mut Object,
        second: *mut Object,
        n: &[f32; 2],
        p: &[f32; 2],
        extra: &[f32; 2],
        new_rng: &mut dyn FnMut() -> Random,
    ) {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // sequential field accesses of one live object through its raw pointer; splitting each read adds no information
        // SAFETY: this fn's `# Safety` contract: every object pointer is a live object of the simulator (or one not yet freed), and no other reference to it is live.
        unsafe {
            let (p_x, p_y) = (p[0], p[1]);
            let first_x = (*first).pos[0];
            let first_y = (*first).pos[1];
            let dpx_second = p_x - (*second).pos[0];
            let dx_first = p_x - first_x;
            let dy_second = p_y - (*second).pos[1];
            let dy_first = p_y - first_y;
            let neg_dy = -dy_first;
            let neg_dpx = -dy_second;
            let rel = Self::get_relative_velocity_at_point(&*second, &*first, p);
            let rel_vy_ext = extra[1] + rel[1];
            let rel_vx_ext = extra[0] + rel[0];
            let (nx, ny) = (n[0], n[1]);
            let impulse_num = (rel_vx_ext * nx + rel_vy_ext * ny) * f32::from_bits(0xbfb3_3333);
            let norm_sq = nx * nx + ny * ny;
            let inv_mass_first = (*first).inv_mass;
            let inv_inertia_first = (*first).inv_inertia;
            let denom_lin = ((*second).inv_mass + inv_mass_first) * norm_sq;
            let cross_a = nx * dy_second;
            let cross_b = nx * dy_first;
            let r_a = dx_first * ny;
            let cross_c = dpx_second * ny - cross_a;
            let cross_d = r_a - cross_b;
            let cross_e_sq = cross_c * cross_c;
            let cross_f_sq = cross_d * cross_d;
            let inv_inertia_term = (*second).inv_inertia * cross_e_sq;
            let impulse = impulse_num / (inv_inertia_term + (denom_lin + inv_inertia_first * cross_f_sq));
            let impulse_adj =
                impulse + if impulse < 0.0 { f32::from_bits(0xb8d1_b717) } else { f32::from_bits(0x38d1_b717) };
            let impulse_first = inv_mass_first * impulse_adj;
            let dvx_first = nx * impulse_first;
            let dvy_first = impulse_first * ny;
            (*first).vel[0] += dvx_first;
            (*first).vel[1] += dvy_first;
            let impulse_second = (*second).inv_mass * impulse_adj;
            let dvx_second = n[0] * impulse_second;
            let dvy_second = impulse_second * n[1];
            let new_vx_second = (*second).vel[0] - dvx_second;
            let new_vy_second = (*second).vel[1] - dvy_second;
            (*second).vel[0] = new_vx_second;
            (*second).vel[1] = new_vy_second;
            (*first).angular_vel += (n[0] * neg_dy + n[1] * dx_first) * impulse_adj * (*first).inv_inertia;
            let torque_second = dpx_second * n[1] + neg_dpx * n[0];
            let torque_scaled = torque_second * impulse_adj * (*second).inv_inertia;
            (*second).angular_vel -= torque_scaled;

            let pa = (*first).pos;
            let pb = (*second).pos;
            let dy_pos = pa[1] - pb[1];
            let dx_pos = pa[0] - pb[0];
            let mut dir = [dx_pos, dy_pos];
            let dist = (dx_pos * dx_pos + dy_pos * dy_pos).sqrt();
            if dist < 4.0 {
                if dist == 0.0 {
                    let mut rng = new_rng();
                    dir = random_direction2(&mut rng);
                }
                let rand_x = dir[0] * dir[0] + dir[1] * dir[1];
                let mut d = [dir[0], dir[1], dir[0], dir[1]];
                if rand_x > 0.0 {
                    let rand_y = 4.0f32 - dist;
                    let rand_len = rand_x.sqrt();
                    let rand_sq = rand_y / rand_len;
                    let rand_norm = 1.0f32 / rand_len;
                    d = [rand_sq * dir[0], rand_sq * dir[1], rand_norm * dir[0], rand_norm * dir[1]];
                }
                let (x, y, vx, vy) = ((*first).pos[0], (*first).pos[1], (*first).vel[0], (*first).vel[1]);
                (*first).pos = [x + d[0], y + d[1]];
                (*first).vel = [vx + d[2], vy + d[3]];
                let (x, y, vx, vy) = ((*second).pos[0], (*second).pos[1], (*second).vel[0], (*second).vel[1]);
                (*second).pos = [x - d[0], y - d[1]];
                (*second).vel = [vx - d[2], vy - d[3]];
            }
        }
    }

    /// Checks `obj` against each object of `others` (infinite mass or static) in sector `key`.
    /// # Safety
    /// All the pointers are live objects of the simulator.
    unsafe fn check_against_infinite_mass_objects(key: u32, obj: *mut Object, others: &[*mut Object]) {
        for &o in others {
            // SAFETY: forwards this fn's contract: `obj` and every `o` are live objects of the simulator.
            unsafe { Self::collide_pair(key, obj, o) };
        }
    }
}
