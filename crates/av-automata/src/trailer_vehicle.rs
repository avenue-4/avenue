//! A vehicle that pulls cars. It holds the car types still to spawn, the cars spawned so far (shared references), and where the tail was when the trailer started (spawn position, network occupant, path key). `add_car_at_end` spawns the next car from that state.
//! Each tick the cars follow the leader back along its path history, or straight behind it off road when the off-road flag is set.
//! As with the other types in this crate, the struct, a trait of the class slots over `VehicleClass`, and bodies taking `self` as that trait. The leaf object and its impls are provided by the module that assembles the automata.
//! There is no `Drop` impl: the fields drop themselves. Dropping the car vector releases the `Rc`s, so any cars that `shutdown` did not release are released then.
//! Floats use plain f32 operations in the same order. No NaN case is reachable: each division is guarded by a length test or follows the segment tolerance.

use ::av_lib::load_save::write_serializable_rc;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::geometry_utilities::GeometryUtilities;
use ::av_lib::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use av_iface::*;

use crate::automata::Automaton;
use crate::vehicle::{KF_AUTOMATON_ORIENTATION_EPSILON, Vehicle, VehicleClass};
use framework::cast::*;

/// The class ID for this type, and the interface ID whose query answers with the object itself.
pub const CLSID_TRAILER_VEHICLE: u32 = 0x4a5b_69ed;
/// Automata flag bit (`0x1000_0000`) that initialisation sets to mark a trailer.
const FLAG_TRAILER: u32 = 0x1000_0000;
/// The automata flag that selects the off-road following-cars tick.
const FLAG_OFF_ROAD: u32 = 0x2000;
/// tAutomataStatePlayerDrive's state id (FindState(0x10) in `TickFollowingCarsOffRoad`).
const STATE_PLAYER_DRIVE: u32 = 0x10;
/// Opacity rate the cars use while the trailer fades (0.01).
const CAR_OPACITY_RATE: f32 = f32::from_bits(0x3c23_d70a);
/// Tolerance for the point-on-segment search (0.0001).
const SEGMENT_TOL: f32 = f32::from_bits(0x38d1_b717);
/// Half length of the cross line that the point-on-segment search intersects (100.0).
const CROSS_HALF_LENGTH: f32 = 100.0;

/// Speed field of the player-drive state, which the off-road follower tests for being negative (reversing).
fn player_drive_f3c(s: &RefCell<tAutomataState>) -> f32 {
    s.borrow()
        .as_state::<crate::automata::AutomataStatePlayerDrive>()
        .expect("FindState(16) = tAutomataStatePlayerDrive")
        .speed
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

fn same_occupant(a: Option<&Rc<dyn NetworkOccupantInterface>>, b: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
        _ => false,
    }
}

/// The base vehicle plus the trailer-specific fields.
pub struct TrailerVehicle {
    /// The base vehicle data.
    pub vehicle: Vehicle,
    /// A list of the car types, in order.
    pub desired: RefCell<Vec<u32>>,
    /// A list of the cars, each held by a shared reference.
    pub cars: RefCell<Vec<Rc<dyn VehicleClass>>>,
    /// The 3D vector where the next car spawns; (-1, -1, -1) until the animation tick records
    /// the tail.
    pub end_pos: Cell<Vector3>,
    /// The network occupant under the tail then, held by a shared reference.
    pub end_occupant: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    /// The tail's path key then.
    pub end_path_key: Cell<u32>,
}

/// Methods the trailer adds to the vehicle interface, plus the base interface it requires. Defaults hold the trailer behaviour.
pub trait TrailerVehicleClass: VehicleClass {
    /// The embedded class.
    fn trailer(&self) -> &TrailerVehicle;
    /// The object as this trait (for the default bodies).
    fn as_trailer_class(&self) -> &dyn TrailerVehicleClass;
    /// Returns the traffic automata manager as the automaton-manager interface, whose `CreateAutomaton` is used when adding a car.
    /// The trailer's version returns the city's vehicle manager.
    fn get_traffic_automata_manager_iface(&self) -> Option<Rc<dyn AutomataManagerInterface>>;
    framework::delegate! { to self.trailer();
        /// Appends a type to the trailer's type list.
        fn add_trailer(&self, t: u32);
        /// Current number of cars.
        fn get_num_cars(&self) -> u32;
        /// Desired number of cars.
        fn get_desired_num_cars(&self) -> u32;
    }
    /// Adds a car at the end of the trailer.
    fn add_car_at_end(&self) -> bool {
        TrailerVehicle::add_car_at_end(self.as_trailer_class())
    }
    /// Advances the cars that follow the path by dt.
    fn tick_following_cars(&self, dt: f32) {
        TrailerVehicle::tick_following_cars(self.as_trailer_class(), dt);
    }
    /// Advances the cars that follow off the road by dt.
    fn tick_following_cars_off_road(&self, dt: f32) {
        TrailerVehicle::tick_following_cars_off_road(self.as_trailer_class(), dt);
    }
    /// Finds the point on a path segment crossed by a line through a position.
    fn find_point_on_path_segment(&self, pos: &Vector3, p: &Vector3, q: &Vector3, out: &mut Vector3) -> bool {
        TrailerVehicle::find_point_on_path_segment(pos, p, q, out)
    }
}

impl TrailerVehicle {
    /// Builds a trailer around a base vehicle, with no cars or types, the spawn point at (-1, -1, -1), and no occupant. The path key stays 0 until the first animation tick.
    pub fn new(vehicle: Vehicle) -> Self {
        TrailerVehicle {
            vehicle,
            desired: RefCell::new(Vec::new()),
            cars: RefCell::new(Vec::new()),
            end_pos: Cell::new(Vector3 { x: -1.0, y: -1.0, z: -1.0 }),
            end_occupant: RefCell::new(None),
            end_path_key: Cell::new(0),
        }
    }

    /// Returns true if the queried IID is the trailer's own, answered with this object; other IIDs go to the base vehicle.
    pub fn query_interface_is_this(iid: u32) -> bool {
        iid == CLSID_TRAILER_VEHICLE || Vehicle::query_interface_is_this(iid)
    }

    /// Returns the class ID `0x4a5b69ed`.
    pub fn get_gzclsid() -> u32 {
        CLSID_TRAILER_VEHICLE
    }

    /// Turns on the trailer automata flag, then returns the base init result.
    pub fn init(this: &dyn TrailerVehicleClass) -> bool {
        this.set_automata_flag(FLAG_TRAILER, true);
        Vehicle::init(this.as_vehicle_class())
    }

    /// Shuts down the base vehicle, releases the held network occupant, and removes and releases each car before emptying the car list. Returns the base result.
    /// The car list is taken first, so each car is released right after being removed.
    pub fn shutdown(this: &dyn TrailerVehicleClass) -> bool {
        let r = Vehicle::shutdown(this.as_vehicle_class());
        let t = this.trailer();
        let occ = t.end_occupant.borrow_mut().take();
        drop(occ);
        let cars = std::mem::take(&mut *t.cars.borrow_mut());
        for car in cars {
            car.remove(false);
            drop(car);
        }
        r
    }

    /// Sets the automata group, then adds a trailer type for each type in the group's list, in order.
    pub fn set_automata_group(this: &dyn TrailerVehicleClass, g: Option<&Rc<OccupantGroupTemplate>>) {
        this.automaton().set_automata_group(this.as_class(), g);
        let Some(g) = g else { return };
        let types = g.uint_list_a8.borrow().clone();
        for ty in types {
            this.add_trailer(ty);
        }
    }

    /// Trims the trailer's own path history to the desired car count plus one node (stored as bytes), then sets the path as the base does and returns its result.
    pub fn set_path(
        this: &dyn TrailerVehicleClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        keep: bool,
    ) -> bool {
        let max = (this.trailer().desired.borrow().len().trunc::<u32>()).wrapping_add(1).trunc::<u8>();
        let v = this.vehicle();
        let mut h = std::mem::take(&mut *v.path_history.borrow_mut());
        this.save_path_history(&mut h, max);
        *v.path_history.borrow_mut() = h;
        Vehicle::set_path(this.as_vehicle_class(), occ, key, path, keep)
    }

    /// Turns the headlights on or off, delegating to the base vehicle.
    pub fn show_headlights(this: &dyn TrailerVehicleClass, on: bool, fade: bool) {
        Vehicle::show_headlights(this.as_vehicle_class(), on, fade);
    }

    /// Runs the base animation tick. While the spawn point has a negative x or z, the tail (the last car, or the trailer itself) records its position, network occupant and path key there, swapping the occupant reference when it changes.
    /// Adds cars while there are fewer cars than types, then advances the following cars: off-road when flag 0x2000 is set, otherwise on-road. Returns the base result.
    pub fn do_animation_tick(this: &dyn TrailerVehicleClass, ticks: u32, dt: f32) -> bool {
        let r = Vehicle::do_animation_tick(this.as_vehicle_class(), ticks, dt);
        let t = this.trailer();
        let e = t.end_pos.get();
        if e.x < 0.0 || e.z < 0.0 {
            let last = t.cars.borrow().last().cloned();
            let tail: &dyn VehicleClass = match &last {
                Some(c) => &**c,
                None => this.as_vehicle_class(),
            };
            let mut p = [e.x, e.y, e.z];
            tail.get_position(&mut p);
            t.end_pos.set(v3(p));
            let occ = tail.get_network_occupant();
            let old = t.end_occupant.borrow().clone();
            if !same_occupant(old.as_ref(), occ.as_ref()) {
                let prev = std::mem::replace(&mut *t.end_occupant.borrow_mut(), occ);
                drop(prev);
            }
            t.end_path_key.set(tail.get_path_key());
        }
        if t.desired.borrow().len() > t.cars.borrow().len() {
            this.add_car_at_end();
        }
        if this.check_automata_flag(FLAG_OFF_ROAD) {
            this.tick_following_cars_off_road(dt);
        } else {
            this.tick_following_cars(dt);
        }
        r
    }

    /// Moves the cars that follow the trailer along its path. Does nothing without a path.
    /// The search starts at the path position and walks backward one segment at a time; past the path's start it continues into the trailer's history, newest first. A history node missing its occupant, key or path ends the whole tick. The search state carries from car to car.
    /// Each car found fades in (at rate 0.01) while the trailer's opacity is below 1 and it has flag 1. It is moved to the point found on the segment and given the path, and its heading is the average of the segment direction and its previous orientation. It is placed half its length field back along that heading, and becomes the leader of the next car.
    pub fn tick_following_cars(this: &dyn TrailerVehicleClass, dt: f32) {
        let _ = ctx().city().get_traffic_network();
        let tr = this.traffic();
        let mut path: Option<PathInfoPath> = tr.path.borrow().clone();
        let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut path_point = zero;
        let mut prev_point = zero;
        let mut result = zero;
        // The history iterator as the index of the deque's base iterator: `begin()` at first.
        let mut hpos: usize = 0;
        let opacity = this.get_opacity();
        let mut occ = tr.network_occupant.borrow().clone();
        let mut key = tr.rd(|s| s.path_key);
        let mut idx: u32 = 0;
        let valid = path.is_some();
        if valid {
            prev_point = this.vehicle().path_pos();
            idx = tr.path_index.get().cast_unsigned();
        }
        let t = this.trailer();
        let mut leader: Option<Rc<dyn VehicleClass>> = None;
        let mut i = 0usize;
        loop {
            let car = t.cars.borrow().get(i).cloned();
            let Some(car) = car else { break };
            if 1.0f32 > opacity && this.check_automata_flag(1) {
                car.set_opacity(opacity, CAR_OPACITY_RATE);
                car.update_opacity(dt);
            }
            let l: &dyn VehicleClass = match &leader {
                Some(c) => &**c,
                None => this.as_vehicle_class(),
            };
            let mut p = [0.0f32; 3];
            l.get_position(&mut p);
            let mut o = [0.0f32; 3];
            l.get_orientation(&mut o);
            let r = l.get_radius();
            let back = Vector3 { x: p[0] - o[0] * r, y: p[1] - o[1] * r, z: p[2] - r * o[2] };
            if !valid {
                return;
            }
            loop {
                if let Some(pp) = &path {
                    let n = pp.points.len();
                    if (idx as usize) < n {
                        path_point = pp.points[idx as usize];
                        if this.find_point_on_path_segment(&back, &path_point, &prev_point, &mut result) {
                            break;
                        }
                    } else if idx != 0 {
                        // The original steps down one index at a time, each step `prev =
                        // path_point` with path_point unchanged (2^32 steps from `size - 2` of a
                        // one-point path): straight to the last index in range.
                        idx = if n > 0 { (n - 1).trunc::<u32>() } else { 0 };
                        prev_point = path_point;
                        continue;
                    }
                }
                if idx != 0 {
                    idx -= 1;
                    prev_point = path_point;
                    continue;
                }
                let node = {
                    let h = this.vehicle().path_history.borrow();
                    hpos = if hpos == 0 { h.len() } else { hpos - 1 };
                    if hpos == 0 {
                        return;
                    }
                    h[hpos - 1].clone()
                };
                let Some(nocc) = node.occupant else { return };
                let Some(info) = nocc.get_path_info() else { return };
                let Some(np) = info.get_path_by_key(node.key, None) else { return };
                idx = (np.points.len().trunc::<u32>()).wrapping_sub(2);
                key = node.key;
                occ = Some(nocc);
                path = Some(np);
                prev_point = path_point;
            }
            car.vehicle().put_path_pos(result);
            car.set_path(occ.as_ref(), key, path.as_ref(), true);
            let dx = prev_point.x - path_point.x;
            let dy = prev_point.y - path_point.y;
            let dz = prev_point.z - path_point.z;
            let len = ((dz * dz) + ((dy * dy) + (dx * dx))).sqrt();
            let inv = 1.0f32 / len;
            let (nx, ny, nz) = (dx * inv, dy * inv, inv * dz);
            let po = car.vehicle().prev_orient();
            let h = Vector3 { x: (nx + po.x) * 0.5, y: (ny + po.y) * 0.5, z: (nz + po.z) * 0.5 };
            let rr = this.automaton().rd(|s| s.radius) * 0.5;
            let np = [result.x - h.x * rr, result.y - h.y * rr, result.z - rr * h.z];
            car.move_to(Some(&np), Some(&[h.x, h.y, h.z]));
            car.vehicle().put_prev_orient(h);
            leader = Some(car);
            i += 1;
        }
    }

    /// Moves each following car behind its leader; the trailer leads the first car.
    /// If the player-drive speed is negative (reversing), the target is two radii further back than the leader's back, along its orientation, at road altitude. Otherwise the target is the car's back moved by the trailer's actual speed along the average of its orientation and the direction to the leader (that direction only when longer than a small epsilon, else just the orientation).
    /// The car's heading points from the target to the leader. It is moved to a point one radius behind the leader along that heading, its path position is set to the leader's back, and its previous orientation is set to the heading. The fade is as in the on-road follower.
    pub fn tick_following_cars_off_road(this: &dyn TrailerVehicleClass, dt: f32) {
        let opacity = this.get_opacity();
        let netmap = ctx().try_traffic_network_map();
        let state = this.find_state(STATE_PLAYER_DRIVE);
        let t = this.trailer();
        if t.cars.borrow().is_empty() {
            return;
        }
        let eps = KF_AUTOMATON_ORIENTATION_EPSILON;
        let mut leader: Option<Rc<dyn VehicleClass>> = None;
        let mut i = 0usize;
        loop {
            let car = t.cars.borrow().get(i).cloned();
            let Some(car) = car else { break };
            if 1.0f32 > opacity && this.check_automata_flag(1) {
                car.set_opacity(opacity, CAR_OPACITY_RATE);
                car.update_opacity(dt);
            }
            let l: &dyn VehicleClass = match &leader {
                Some(c) => &**c,
                None => this.as_vehicle_class(),
            };
            let mut lp = [0.0f32; 3];
            l.get_position(&mut lp);
            let mut lo = [0.0f32; 3];
            l.get_orientation(&mut lo);
            let lr = l.get_radius();
            let b = [lp[0] - lo[0] * lr, lp[1] - lo[1] * lr, lp[2] - lr * lo[2]];
            let mut cp = [0.0f32; 3];
            car.get_position(&mut cp);
            let mut co = [0.0f32; 3];
            car.get_orientation(&mut co);
            let cr = car.get_radius();
            let reversing = match &state {
                Some(s) => 0.0f32 > player_drive_f3c(s),
                None => false,
            };
            let q: [f32; 3] = if reversing {
                let o = this.automaton().orientation.get();
                let kx = cr * o.x;
                let kz = cr * o.z;
                let (kx, kz) = (kx + kx, kz + kz);
                let (qx, qz) = (b[0] - kx, b[2] - kz);
                let y = netmap.as_ref().expect("SL::spTrafficNetworkMap").get_road_altitude(qx, qz);
                [qx, y, qz]
            } else {
                let ry = cp[1] - cr * co[1];
                let rx = cp[0] - cr * co[0];
                let rz = cp[2] - cr * co[2];
                let dx = b[0] - rx;
                let dy = b[1] - ry;
                let dz = b[2] - rz;
                let len = ((dz * dz) + ((dy * dy) + (dx * dx))).sqrt();
                let (nx, ny, nz) = if len > eps {
                    let inv = 1.0f32 / len;
                    (dx * inv, dy * inv, dz * inv)
                } else {
                    (co[0], co[1], co[2])
                };
                let my = (co[1] + ny) * 0.5;
                let mx = (co[0] + nx) * 0.5;
                let mz = (co[2] + nz) * 0.5;
                let s = this.get_actual_speed();
                [rx + s * mx, ry + my * s, rz + s * mz]
            };
            let dx = b[0] - q[0];
            let dy = b[1] - q[1];
            let dz = b[2] - q[2];
            let len = ((dz * dz) + ((dy * dy) + (dx * dx))).sqrt();
            let d = if len > eps {
                let inv = 1.0f32 / len;
                [dx * inv, dy * inv, dz * inv]
            } else {
                co
            };
            let np = [b[0] - d[0] * cr, b[1] - d[1] * cr, b[2] - d[2] * cr];
            car.move_to(Some(&np), Some(&d));
            car.vehicle().put_path_pos(v3(b));
            car.vehicle().put_prev_orient(v3(d));
            leader = Some(car);
            i += 1;
        }
    }

    /// Finds where a line through `pos`, perpendicular to segment `p` to `q` in x/z, crosses that segment. The cross line runs 100 units each way from pos.
    /// Returns false when `q - p` is tiny on all three axes or when there is no crossing. Otherwise `out` takes the crossing's x and z, and its y interpolated between `p.y` and `q.y` by squared-length ratio (0 when the segment is too short); returns true.
    pub fn find_point_on_path_segment(pos: &Vector3, p: &Vector3, q: &Vector3, out: &mut Vector3) -> bool {
        let dx = q.x - p.x;
        let dy = q.y - p.y;
        let dz = q.z - p.z;
        let abs = |v: f32| if v < 0.0 { -v } else { v };
        if abs(dx) < SEGMENT_TOL && abs(dy) < SEGMENT_TOL && abs(dz) < SEGMENT_TOL {
            return false;
        }
        let len = ((dz * dz) + ((dy * dy) + (dx * dx))).sqrt();
        let inv = 1.0f32 / len;
        let nx = dx * inv;
        let nz = inv * dz;
        let nz100 = nz * CROSS_HALF_LENGTH;
        let nx100 = nx * CROSS_HALF_LENGTH;
        let a0 = [pos.x + nz100, pos.z - nx100];
        let a1 = [pos.x - nz100, nx100 + pos.z];
        let b0 = [p.x, p.z];
        let b1 = [q.x, q.z];
        let mut hit = [0.0f32; 2];
        if !GeometryUtilities::lines_intersect_2d(&a0, &a1, &b0, &b1, Some(&mut hit)) {
            return false;
        }
        out.x = hit[0];
        out.z = hit[1];
        let l1 = GeometryUtilities::length_of_line_squared_2d(&b0, &b1);
        let l2 = GeometryUtilities::length_of_line_squared_2d(&b0, &hit);
        let f = if KF_AUTOMATON_ORIENTATION_EPSILON < l1 { l2 / l1 } else { 0.0 };
        out.y = (q.y - p.y) * f + p.y;
        true
    }

    /// Appends a car type to the type list.
    pub fn add_trailer(&self, t: u32) {
        self.desired.borrow_mut().push(t);
    }

    /// Spawns a new car at the end of the trailer and returns whether it was created. The tail is the last car, or the trailer itself if there are none.
    /// Fails if any coordinate of the spawn point is negative, if the tail is within two radii of the spawn point, if there is no automata manager or no car types, or if creation fails.
    /// The new car takes the type for the current car count, has its flag 2 cleared, follows the tail, and is placed at the spawn point facing the tail's orientation. It is given the stored network occupant and path key, and kept in the car list with a reference added.
    pub fn add_car_at_end(this: &dyn TrailerVehicleClass) -> bool {
        let t = this.trailer();
        let last = t.cars.borrow().last().cloned();
        let tail: &dyn VehicleClass = match &last {
            Some(c) => &**c,
            None => this.as_vehicle_class(),
        };
        let r = tail.get_radius();
        let p = tail.get_path_pos();
        if p.x < 0.0 || p.z < 0.0 || p.y < 0.0 {
            return false;
        }
        let e = t.end_pos.get();
        let dy = p.y - e.y;
        let dx = p.x - e.x;
        let dz = p.z - e.z;
        let len = ((dz * dz) + ((dy * dy) + (dx * dx))).sqrt();
        if !(len >= r + r) {
            return false;
        }
        let Some(mgr) = this.get_traffic_automata_manager_iface() else { return false };
        if t.desired.borrow().is_empty() {
            return false;
        }
        let ty = t.desired.borrow()[t.cars.borrow().len()];
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let a = this.automaton();
        let Some(created) =
            mgr.create_automaton(ty, &e, a.rd(|s| s.automata_flags), &key, None, a.rd(|s| s.priority), None)
        else {
            return false;
        };
        let car = crate::automata::automaton_class_of(&created)
            .and_then(|c| c.as_vehicle())
            .expect("cSC4TrailerVehicle::AddCarAtEnd: the trailer type is a cSC4Vehicle");
        car.set_automata_flag(2, false);
        let lead: Rc<dyn AutomatonInterface> = match &last {
            Some(c) => c.clone(),
            None => this.me_automaton().expect("cSC4TrailerVehicle: me"),
        };
        car.set_leader(Some(&lead));
        let mut o = [0.0f32; 3];
        tail.get_orientation(&mut o);
        let e = t.end_pos.get();
        car.move_to(Some(&[e.x, e.y, e.z]), Some(&o));
        let occ = t.end_occupant.borrow().clone();
        car.set_path(occ.as_ref(), t.end_path_key.get(), None, true);
        t.cars.borrow_mut().push(car);
        true
    }

    /// Returns false for the trailer's own cars, otherwise defers to the base.
    pub fn should_collide(this: &dyn TrailerVehicleClass, other: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        if let Some(o) = other {
            let p = Rc::as_ptr(o).cast::<()>();
            if this.trailer().cars.borrow().iter().any(|c| Rc::as_ptr(c).cast::<()>() == p) {
                return false;
            }
        }
        Automaton::should_collide(this.as_class(), other)
    }

    /// Uses the last car's collide position if there are cars, otherwise the base's.
    pub fn get_collide_position(this: &dyn TrailerVehicleClass, out: &mut Vector3) {
        let last = this.trailer().cars.borrow().last().cloned();
        match last {
            Some(c) => c.get_collide_position(out),
            None => this.automaton().get_collide_position(out),
        }
    }

    /// Writes version 2, the base vehicle, the car count and cars, the type count and types, the spawn point, the held occupant and the path key. Returns the base result, or false if the base write fails.
    pub fn write(this: &dyn TrailerVehicleClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        let r = Vehicle::write(this.as_vehicle_class(), os);
        if !r {
            return r;
        }
        let t = this.trailer();
        let cars = t.cars.borrow().clone();
        os.set_uint32(cars.len().trunc::<u32>());
        for c in &cars {
            write_serializable_rc(os, Some(c));
        }
        let types = t.desired.borrow().clone();
        os.set_uint32(types.len().trunc::<u32>());
        for ty in &types {
            os.set_uint32(*ty);
        }
        write_s3d_vector3(os, &t.end_pos.get());
        let occ = t.end_occupant.borrow().clone();
        write_serializable_rc(os, occ.as_ref());
        os.set_uint32(t.end_path_key.get());
        r
    }

    /// Reads the trailer back in the same order. Requires version 2 and a successful base read.
    /// Reads cars and types (null or zero entries are skipped), the spawn point, the occupant (released before being replaced) and the path key; returns true.
    /// Both counts share one temporary, as do the types.
    pub fn read(this: &dyn TrailerVehicleClass, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 2 {
            return false;
        }
        if !Vehicle::read(this.as_vehicle_class(), is) {
            return false;
        }
        let t = this.trailer();
        let mut count = 0u32;
        is.get_uint32(&mut count);
        if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return false;
        }
        let mut i = 0u32;
        while i < count {
            let car: Option<Rc<dyn VehicleClass>> = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            if is.get_error() {
                return false;
            }
            if let Some(c) = car {
                t.cars.borrow_mut().push(c);
            }
            i += 1;
        }
        is.get_uint32(&mut count);
        if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return false;
        }
        let mut ty = 0u32;
        let mut i = 0u32;
        while i < count {
            is.get_uint32(&mut ty);
            if is.get_error() {
                return false;
            }
            if ty != 0 {
                t.desired.borrow_mut().push(ty);
            }
            i += 1;
        }
        let mut e = t.end_pos.get();
        read_s3d_vector3(is, &mut e);
        t.end_pos.set(e);
        let old = t.end_occupant.borrow_mut().take();
        drop(old);
        let occ: Option<Rc<dyn NetworkOccupantInterface>> =
            ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *t.end_occupant.borrow_mut() = occ;
        let mut k = t.end_path_key.get();
        is.get_uint32(&mut k);
        t.end_path_key.set(k);
        true
    }

    /// Current number of cars.
    pub fn get_num_cars(&self) -> u32 {
        self.cars.borrow().len().trunc::<u32>()
    }

    /// Desired number of cars.
    pub fn get_desired_num_cars(&self) -> u32 {
        self.desired.borrow().len().trunc::<u32>()
    }
}
