//! Fire truck: an emergency vehicle. This struct holds the members that sit past the emergency vehicle base: the crew and two occupant filters.
//! Crew creation, player drive commands and the destructor are implemented here; the constructor, shutdown, serialization and dispatch hooks are implemented elsewhere in the module.

/// CLSID of the fire truck class, used by the COM factory that creates it.
pub const CLSID_FIRE_TRUCK: u32 = 0xaa22_2b83;

/// Returns the class ID, 0xaa222b83 (-1440601213 as a signed value).
pub fn get_gzclsid() -> u32 {
    CLSID_FIRE_TRUCK
}

/// Returns the dispatch type, 1.
pub fn get_dispatch_type() -> u32 {
    1
}

// ChooseNewDestination: without a fire truck struct, `this` is taken as the traffic automaton trait, since the members it reads belong to that class.

use av_iface::prelude::ctx;
use av_iface::{PathInfoPathType, Vector3};

use crate::traffic_automata::{TrafficAutomaton, TrafficAutomatonClass};

/// Picks a new destination when the truck has a network occupant, no route left, pending lookahead nodes, and is close enough to the dispatch destination. Flags 0x80 and 0x40 must be set and 0x2000 clear, checked in that order.
/// Takes the occupant of the last lookahead node and looks up a dispatch destination on its path. If one is found, the path is set to that occupant's path key, the path pointer is cleared, flag 0x2000 is set, the destination is set to the point found, flag 4 is cleared, and true is returned.
/// If any condition is missing, defers to the traffic automaton's `ChooseNewDestination`.
/// The occupant is used without a null check, so a missing occupant panics here.
pub fn choose_new_destination(this: &dyn TrafficAutomatonClass) -> bool {
    if this.check_automata_flag(0x80) && this.check_automata_flag(0x40) && !this.check_automata_flag(0x2000) {
        let t = this.traffic();
        let ready = t.network_occupant.borrow().is_some()
            && t.route_info.borrow().is_empty()
            && !t.lookahead.borrow().is_empty();
        if ready && this.close_enough_to_dispatch_destination() {
            let occupant = t.lookahead.borrow().back().and_then(|n| n.occupant.clone());
            let occupant = occupant.expect("cSC4FireTruck::ChooseNewDestination: lookahead node without occupant");
            let mut l56 = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            if let Some(pi) = occupant.get_path_info() {
                let dest = this.get_dispatch_destination();
                if pi.get_dispatch_destination(PathInfoPathType(1), &dest, &mut l56, None) {
                    let key = this.get_path_key();
                    this.set_path(Some(&occupant), key, None, true);
                    *t.path.borrow_mut() = None;
                    this.set_automata_flag(0x2000, true);
                    this.set_destination(&[l56.x, l56.y, l56.z]);
                    this.set_automata_flag(4, false);
                }
            }
            drop(occupant);
            return true;
        }
    }
    TrafficAutomaton::choose_new_destination(this)
}

// ---------------------------------------------------------------------------------------------
// R-O3-06: the struct, CreateFireCrew, TranslatePlayerDriveCommands and ~FireTruck.
// ---------------------------------------------------------------------------------------------

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{AutomatonInterface, Percentage, Render3DInterface};

use crate::active_fire_occupant_filter::ActiveFireOccupantFilter;
use crate::active_toxic_occupant_filter::ActiveToxicOccupantFilter;
use crate::automata::{AutomataStatePlayerDrive, with_tuning_params};
use crate::emergency_vehicle::{EmergencyVehicle, EmergencyVehicleClass};
use crate::sim_fire_crew::{FireCrewTruck, SimFireCrew, SimFireCrewClass};

/// The crew's competence when the source is no fire station.
const DEFAULT_COMPETENCE: f32 = 1.0;
/// Converting cells to world units shifts left by 4; the clamp backs off by -1.0.
const CLAMP_BACKOFF: f32 = -1.0;

/// Creates the fire crew's leaf object (0x438 bytes, allocated from the pedestrian pool), linked to the truck. The crew is assembled together with the automata.
fn new_sim_fire_crew(truck: Option<Rc<dyn FireCrewTruck>>) -> Rc<dyn SimFireCrewClass> {
    crate::automata_leaves::SC4SimFireCrewCom::with_truck(truck)
}
/// Runs the base vehicle's player drive translation on the whole state, passed through unchanged.
fn vehicle_translate_player_drive_commands(
    this: &dyn FireTruckClass,
    s: &mut AutomataStatePlayerDrive,
    dt: f32,
) -> bool {
    crate::vehicle::Vehicle::translate_player_drive_commands(this.as_vehicle_class(), s, dt)
}
/// The mouse position in the player-drive state (`mouse_x`, `mouse_y`).
fn drive_mouse(s: &AutomataStatePlayerDrive) -> (i32, i32) {
    (s.mouse_x, s.mouse_y)
}
/// The player-drive state's stream target (three floats).
fn set_drive_target(s: &mut AutomataStatePlayerDrive, t: [f32; 3]) {
    s.spotlight_target = t;
}

/// The player-drive state's (state 16) time of command 8 and its stream target,
/// as the stream target lookup reads them.
fn state_drive_target(st: &RefCell<tAutomataState>) -> (f32, [f32; 3]) {
    let b = st.borrow();
    let p = b.as_state::<AutomataStatePlayerDrive>().expect("state 16 = tAutomataStatePlayerDrive");
    (p.command_press_times[8], p.spotlight_target)
}

/// Fallback effective radius when no fire station supplies one: 16.0.
const DEFAULT_EFFECTIVE_RADIUS: f32 = f32::from_bits(DEFAULT_EFFECTIVE_RADIUS_BITS);
const DEFAULT_EFFECTIVE_RADIUS_BITS: u32 = 0x4180_0000;

fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// The fire truck: the emergency vehicle base plus three smart pointers.
pub struct FireTruck {
    /// The base emergency vehicle data.
    pub emergency: EmergencyVehicle,
    /// A reference-counted holder of the active fire occupant filter (the constructor creates it).
    pub fire_filter: RefCell<Option<Rc<ActiveFireOccupantFilter>>>,
    /// A reference-counted holder of the active toxic occupant filter (the constructor creates it).
    pub toxic_filter: RefCell<Option<Rc<ActiveToxicOccupantFilter>>>,
    /// A reference-counted holder of the fire crew, which is created and released by the crew
    /// create and release calls.
    pub crew: RefCell<Option<Rc<dyn SimFireCrewClass>>>,
}

/// The FireTruck slots beyond `EmergencyVehicleClass`.
pub trait FireTruckClass: EmergencyVehicleClass {
    /// The embedded class.
    fn fire_truck(&self) -> &FireTruck;
    /// The object as this trait.
    fn as_fire_truck_class(&self) -> &dyn FireTruckClass;
    /// `this` as the fire truck that the crew keeps.
    fn me_fire_truck(&self) -> Option<Rc<dyn FireCrewTruck>>;
    /// Effective radius of the truck, overriding the emergency vehicle's pure virtual. The fire and toxic spill counts call it through the trait.
    fn get_effective_radius(&self) -> f32 {
        FireTruck::get_effective_radius(self.as_fire_truck_class())
    }
    /// Called by the crew when its animation tick finishes.
    fn handle_crew_finished(&self) {
        FireTruck::handle_crew_finished(self.as_fire_truck_class());
    }
}

/// Drive target from the picked point. With a city (cell counts given), x and z are clamped to the world extent [0, cells*16 - 1]: below 0 becomes 0.0, at or past cells*16 becomes that value minus 1.0, and NaN is left as is.
/// A target farther than `max` from `pos` is moved to `pos` plus the unit direction times `max`. The length is computed as sqrt(dz² + (dy² + dx²)), in that order.
pub fn drive_target(picked: [f32; 3], cells: Option<(i32, i32)>, pos: Vector3, max: f32) -> [f32; 3] {
    let [mut x, y, mut z] = picked;
    if let Some((cx, cz)) = cells {
        if x < 0.0 {
            x = 0.0;
        } else {
            let lim = cx.wrapping_shl(4).to_f32_lossy();
            if x >= lim {
                x = lim + CLAMP_BACKOFF;
            }
        }
        if z < 0.0 {
            z = 0.0;
        } else {
            let lim = cz.wrapping_shl(4).to_f32_lossy();
            if z >= lim {
                z = lim + CLAMP_BACKOFF;
            }
        }
    }
    let dx = x - pos.x;
    let dy = y - pos.y;
    let dz = z - pos.z;
    let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
    if len > max {
        let inv = 1.0f32 / len;
        let (dx, dy, dz) = (dx * inv, dy * inv, dz * inv);
        let (dx, dy, dz) = (dx * max, dy * max, dz * max);
        return [pos.x + dx, pos.y + dy, pos.z + dz];
    }
    [x, y, z]
}

/// The pick half of `TranslatePlayerDriveCommands` with the calls as closures (the order of the
/// original): command 8's time `>= 0` (NaN: no), PickTerrain(mouse, out zeroed, true, true), and
/// only when it hits `CellCountX` then `CellCountZ` (with spCity) and the limit: the target to store.
pub fn pick_drive_target(
    fc8: f32,
    mouse: (i32, i32),
    pick: &mut dyn FnMut(i32, i32, &mut [f32; 3]) -> bool,
    cells: &mut dyn FnMut() -> Option<(i32, i32)>,
    pos: Vector3,
    max: &dyn Fn() -> f32,
) -> Option<[f32; 3]> {
    if !(fc8 >= 0.0) {
        return None;
    }
    let mut out = [0.0f32; 3];
    if !pick(mouse.0, mouse.1, &mut out) {
        return None;
    }
    let c = cells();
    Some(drive_target(out, c, pos, max()))
}

impl FireTruck {
    /// Does nothing if a crew already exists. Otherwise creates a new crew and stores it in place of any old one.
    /// Competence is 1.0, or, when the source occupant is a fire station, that station's efficiency. The crew is then set up and registered with the city's pedestrian manager.
    /// When there is a source occupant, the fire protection simulator is used without a null check, so that path panics if it is missing.
    pub fn create_fire_crew(this: &dyn FireTruckClass) {
        let t = this.fire_truck();
        if t.crew.borrow().is_some() {
            return;
        }
        let crew = new_sim_fire_crew(this.me_fire_truck());
        let old = t.crew.borrow_mut().replace(crew.clone());
        drop(old);
        let mut pct = Percentage(DEFAULT_COMPETENCE);
        let fps = ctx().try_fire_protection_sim();
        let src = this.emergency().source.borrow().clone();
        if let Some(src) = src.as_ref() {
            let f = fps.as_ref().expect("SL::spFireProtectionSim (no null check in the original)");
            if f.is_fire_station(Some(src)) {
                pct = Percentage(f.get_station_efficiency(Some(src)));
            }
        }
        crew.fire_crew().set_competence(&pct);
        let city = ctx().city();
        let pm = city.get_pedestrian_manager().expect("GetPedestrianManager (no null check in the original)");
        let a: Rc<dyn AutomatonInterface> = crew.clone();
        pm.add_automaton(Some(&a));
        SimFireCrew::setup_fire_crew(&*crew);
        drop(fps);
    }

    /// Picks a drive target from the mouse position using the renderer, the city and the max drive distance tuning value, and stores it as raw float copies in the target fields. The renderer is used without a null check.
    /// Returns the base vehicle's answer for the whole state, which the player drive tick keeps current.
    pub fn translate_player_drive_commands(
        this: &dyn FireTruckClass,
        s: &mut AutomataStatePlayerDrive,
        dt: f32,
    ) -> bool {
        let fc8 = s.command_press_times[8];
        if fc8 >= 0.0 {
            let mouse = drive_mouse(s);
            let r = renderer().expect("SL::spRenderer (no null check in the original)");
            let mut pick = |x: i32, y: i32, out: &mut [f32; 3]| r.pick_terrain_screen(x, y, out, true, true);
            let mut cells = || ctx().try_city().map(|c| (c.cell_count_x(), c.cell_count_z()));
            let max = || with_tuning_params(|p| p.floats_184[5]);
            if let Some(t) = pick_drive_target(fc8, mouse, &mut pick, &mut cells, this.automaton().position.get(), &max)
            {
                set_drive_target(s, t);
            }
        }
        vehicle_translate_player_drive_commands(this, s, dt)
    }
}

impl Drop for FireTruck {
    /// Releases the crew, then the two filters, then the emergency vehicle's smart pointers, in that order; the base vehicle's cleanup follows. The remaining fields drop with the struct.
    fn drop(&mut self) {
        drop(self.crew.get_mut().take());
        drop(self.toxic_filter.get_mut().take());
        drop(self.fire_filter.get_mut().take());
        drop(self.emergency.pullover.get_mut().take());
        drop(self.emergency.lights.get_mut().take());
    }
}

// ---------------------------------------------------------------------------------------------
// R-O4-01: the ctor, Shutdown, the dispatch and drive slots, HandleExitState and Write/Read.
// ---------------------------------------------------------------------------------------------

use av_iface::{Automaton_ePlayerDriveCommand, DispatchManagerDispatchState, IStream, OStream, tAutomataState};
use av_iface::{GridRect, OccupantFilterInterface, OccupantInterface};

use crate::automata::tween_value;
use framework::cast::*;

/// Stream version written and required on read: 2.
const STREAM_VERSION: u16 = 2;
/// Interface ID used to read the crew back from the stream.
pub const IID_FIRE_CREW_SERIALIZABLE: u32 = 0xa9b4_0f05;
/// The fire state (FindState(16), `GetBehavior()` == 16, `HandleExitState` id 16).
const STATE_FIRE: u32 = 16;
/// Speed below which the truck counts as stopped: 0.001.
const STOPPED_SPEED: f32 = 0.001;

/// The fire crew member behind the automaton read from the stream. The truck only saves crew members, so anything else is a broken invariant.
fn crew_from_automaton(a: &Rc<dyn AutomatonInterface>) -> Rc<dyn SimFireCrewClass> {
    crate::automata::automaton_class_of(a)
        .and_then(|c| c.as_sim_fire_crew())
        .expect("cSC4SimFireCrew (static cast in the original)")
}

/// True when the absolute value of v is below 0.001. NaN is not below, so it returns false.
pub fn below_stopped_speed(v: f32) -> bool {
    let a = if v < 0.0 { -v } else { v };
    STOPPED_SPEED > a
}

impl FireTruck {
    /// Builds the truck from its emergency vehicle base with the trailing fields zeroed, then creates the active fire occupant filter and the active toxic occupant filter.
    pub fn new(emergency: EmergencyVehicle) -> Self {
        let t = FireTruck {
            emergency,
            fire_filter: RefCell::new(None),
            toxic_filter: RefCell::new(None),
            crew: RefCell::new(None),
        };
        *t.fire_filter.borrow_mut() = Some(ActiveFireOccupantFilter::new());
        *t.toxic_filter.borrow_mut() = Some(ActiveToxicOccupantFilter::new());
        t
    }

    /// If a crew exists, removes it from the city's pedestrian manager, then clears the field and releases the crew. The city and manager are used without null checks.
    pub fn release_fire_crew(this: &dyn FireTruckClass) {
        let t = this.fire_truck();
        let Some(crew) = t.crew.borrow().clone() else { return };
        let city = ctx().city();
        let pm = city.get_pedestrian_manager().expect("GetPedestrianManager (no null check in the original)");
        let a: Rc<dyn AutomatonInterface> = crew;
        pm.remove_automaton(Some(&a), false);
        drop(a);
        let old = t.crew.borrow_mut().take();
        drop(old);
    }

    /// In the fire state nothing happens. Otherwise releases the crew and sets dispatch state 2.
    pub fn handle_crew_finished(this: &dyn FireTruckClass) {
        if this.get_behavior() == STATE_FIRE {
            return;
        }
        Self::release_fire_crew(this);
        this.set_dispatch_state(DispatchManagerDispatchState(2));
    }

    /// Sets `a` to the fire count from the city's disaster layer (no null check on the layer).
    /// Sets `b` to the number of occupants in a box around the truck's position, with half-width equal to the effective radius and unbounded vertical extent, filtered by the truck's active fire filter. The occupant list is released afterwards when the query succeeds.
    pub fn get_fire_count(this: &dyn FireTruckClass, a: &mut i32, b: &mut i32) {
        *a = 0;
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("GetDisasterLayer (no null check in the original)");
        if let Some(m) = layer.get_disaster_manager(0x621c_da33)
            && let Some(fm) = m.as_fire_manager()
            && let Some(inst) = fm.get_fire_instance()
        {
            *a = inst.get_fire_count();
        }
        *b = 0;
        let r = this.get_effective_radius();
        let mut p = [0f32; 3];
        this.get_position(&mut p);
        let mn = [p[0] - r, f32::from_bits(0xff7f_ffff), p[2] - r];
        let mx = [r + p[0], f32::from_bits(0x7f7f_ffff), r + p[2]];
        let om = city.get_occupant_manager().expect("GetOccupantManager (the call is not null-checked)");
        let filter = this.fire_truck().fire_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_b_box_filter(&mut list, Some(&mn), Some(&mx), filter.as_ref(), 0xffff_ffff) {
            *b = list.len().trunc::<i32>();
            om.release_occupant_list(&mut list);
        }
    }

    /// Sets `a` to the toxic spill count from the city's disaster layer (no null check on the layer).
    /// Sets `b` to the toxic count in a square of cells around the truck's cell. The half-width is the effective radius times 3, divided by 16 to convert to cells and truncated to an integer.
    pub fn get_toxic_spill_count(this: &dyn FireTruckClass, a: &mut i32, b: &mut i32) {
        *a = 0;
        *b = 0;
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("GetDisasterLayer (no null check in the original)");
        let Some(m) = layer.get_disaster_manager(0xebfb_0404) else { return };
        let Some(tm) = m.as_toxic_manager() else { return };
        *a = tm.get_toxic_count();
        let pos = this.automaton().position.get();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        let n = (this.get_effective_radius() * 3.0f32 * 0.0625f32).trunc_sat::<i32>();
        let r = GridRect::<i32> {
            x1: cx.wrapping_sub(n),
            y1: cz.wrapping_sub(n),
            x2: cx.wrapping_add(n),
            y2: cz.wrapping_add(n),
        };
        *b = tm.get_toxic_count_in_cell_rect(&r);
    }

    /// Radius from the city's fire protection simulator (no null check). If the source occupant is a fire station, its dispatch radius is used; otherwise the default radius.
    pub fn get_effective_radius(this: &dyn FireTruckClass) -> f32 {
        let city = ctx().city();
        let fps = city.get_fire_protection_simulator();
        let src = this.emergency().source.borrow().clone();
        if let Some(src) = src.as_ref() {
            let f = fps.as_ref().expect("GetFireProtectionSimulator (no null check in the original)");
            if f.is_fire_station(Some(src)) {
                return f.get_station_dispatch_radius(Some(src));
            }
        }
        DEFAULT_EFFECTIVE_RADIUS
    }

    /// Reads the fire and toxic counts. In dispatch state 2 with no crew and fires or spills in the area, moves to state 5. In state 5 with no fires or spills and a behavior other than the fire state, moves to state 2. In state 2 with no fires or spills, returns to the source occupant.
    /// Always returns true.
    pub fn do_handling_event_tick(this: &dyn FireTruckClass, _dt: f32) -> bool {
        let (mut f0, mut f1, mut t0, mut t1) = (0i32, 0i32, 0i32, 0i32);
        Self::get_fire_count(this, &mut f0, &mut f1);
        Self::get_toxic_spill_count(this, &mut t0, &mut t1);
        if this.get_dispatch_state().0 == 2 && this.fire_truck().crew.borrow().is_none() && (f1 > 0 || t1 > 0) {
            this.set_dispatch_state(DispatchManagerDispatchState(5));
            return true;
        }
        if (f1 | t1) == 0 && this.get_dispatch_state().0 == 5 && this.get_behavior() != STATE_FIRE {
            this.set_dispatch_state(DispatchManagerDispatchState(2));
            return true;
        }
        if this.get_dispatch_state().0 != 2 || (f0 | t0) != 0 {
            return true;
        }
        EmergencyVehicle::return_to_source_occupant(this.as_emergency_class());
        true
    }

    /// If the fire state exists and its state value is non-negative, returns its stored target point. Otherwise returns `None`.
    pub fn stream_target_point(this: &dyn FireTruckClass) -> Option<Vector3> {
        let st = this.find_state(STATE_FIRE)?;
        let (fc8, t) = state_drive_target(&st);
        (fc8 >= 0.0).then(|| Vector3 { x: t[0], y: t[1], z: t[2] })
    }

    /// Releases the crew, clears and releases both filters, then returns the base's shutdown result.
    pub fn shutdown(this: &dyn FireTruckClass) -> bool {
        Self::release_fire_crew(this);
        let t = this.fire_truck();
        let f = t.fire_filter.borrow_mut().take();
        drop(f);
        let f = t.toxic_filter.borrow_mut().take();
        drop(f);
        EmergencyVehicle::shutdown(this.as_emergency_class())
    }

    /// Handled by the emergency vehicle base; not overridden here.
    pub fn handle_reached_route_destination(this: &dyn FireTruckClass) {
        EmergencyVehicle::handle_reached_route_destination(this.as_emergency_class());
    }

    /// Sets the state through the base class. While in the fire state nothing further happens.
    /// Entering state 5 releases the crew, then creates one if there are fires or spills in the area or the behavior is the fire state. Entering state 1 releases any crew, creates a new one, registers it with the pedestrian manager and sets it up. Any other state releases the crew.
    pub fn set_dispatch_state(this: &dyn FireTruckClass, st: DispatchManagerDispatchState) {
        EmergencyVehicle::set_dispatch_state(this.as_emergency_class(), st);
        if this.find_state(STATE_FIRE).is_some() {
            return;
        }
        let ds = this.get_dispatch_state().0;
        if ds == 5 {
            Self::release_fire_crew(this);
            let (mut f0, mut f1, mut t0, mut t1) = (0i32, 0i32, 0i32, 0i32);
            Self::get_fire_count(this, &mut f0, &mut f1);
            Self::get_toxic_spill_count(this, &mut t0, &mut t1);
            if f1 <= 0 && t1 <= 0 && this.get_behavior() != STATE_FIRE {
                return;
            }
            Self::create_fire_crew(this);
            return;
        }
        if ds != 1 {
            Self::release_fire_crew(this);
            return;
        }
        Self::release_fire_crew(this);
        let crew = new_sim_fire_crew(this.me_fire_truck());
        let old = this.fire_truck().crew.borrow_mut().replace(crew.clone());
        drop(old);
        let city = ctx().city();
        let pm = city.get_pedestrian_manager().expect("GetPedestrianManager (no null check in the original)");
        let a: Rc<dyn AutomatonInterface> = crew.clone();
        pm.add_automaton(Some(&a));
        SimFireCrew::setup_fire_crew(&*crew);
    }

    /// Commands 0 and 1 release the crew if there is one.
    /// Command 7 with a crew sets dispatch state 2, sends callback 7 with the current dispatch state, and releases the crew. Without a crew, when the current speed is below the stopped threshold, it sets state 5, sends the same callback and creates a crew.
    /// Command 8 without a crew does the same when the actual speed is below the threshold, with no absolute value taken.
    /// Returns the base vehicle's answer.
    pub fn handle_player_drive_command(
        this: &dyn FireTruckClass,
        cmd: Automaton_ePlayerDriveCommand,
        pressed: bool,
    ) -> bool {
        let c = cmd.0;
        let has_crew = |t: &dyn FireTruckClass| t.fire_truck().crew.borrow().is_some();
        if c <= 1 && has_crew(this) {
            Self::release_fire_crew(this);
        }
        let mut start = false;
        if c == 8 {
            if !has_crew(this) {
                start = STOPPED_SPEED > this.get_actual_speed();
            }
        } else if c == 7 && pressed {
            if has_crew(this) {
                this.emergency().put_dispatch_state(2);
                let d = this.get_dispatch_state().0;
                this.send_callback_msg(7, d);
                Self::release_fire_crew(this);
            } else {
                start = below_stopped_speed(tween_value(this.automaton().rd(|s| s.speed_tween)));
            }
        }
        if start {
            this.emergency().put_dispatch_state(5);
            let d = this.get_dispatch_state().0;
            this.send_callback_msg(7, d);
            Self::create_fire_crew(this);
        }
        EmergencyVehicle::handle_player_drive_command(this.as_emergency_class(), cmd, pressed)
    }

    /// Leaving the fire state releases the crew. Returns the base's exit handling result.
    pub fn handle_exit_state(this: &dyn FireTruckClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(st) = s
            && st.borrow().base().qword_8.trunc::<u32>() == STATE_FIRE
        {
            Self::release_fire_crew(this);
        }
        EmergencyVehicle::handle_exit_state(this.as_emergency_class(), s)
    }

    /// Writes stream version 2 and the base vehicle's data. If that succeeds, writes the crew too. Returns the base's result.
    pub fn write(this: &dyn FireTruckClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        let r = EmergencyVehicle::write(this.as_emergency_class(), os);
        if !r {
            return r;
        }
        let crew = this.fire_truck().crew.borrow().clone();
        let su = os;
        ::av_lib::load_save::write_serializable_rc(su, crew.as_ref());
        r
    }

    /// Returns false unless the version is 2 and the base read succeeds. Then reads the crew from the stream, storing it in place of any previous crew. Returns true.
    pub fn read(this: &dyn FireTruckClass, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != STREAM_VERSION {
            return false;
        }
        if !EmergencyVehicle::read(this.as_emergency_class(), is) {
            return false;
        }
        let su = is;
        let a: Option<Rc<dyn AutomatonInterface>> =
            ::av_lib::load_save::read_serializable_as(su, IID_FIRE_CREW_SERIALIZABLE, false).ok().flatten();
        let crew = a.map(|a| crew_from_automaton(&a));
        let old = std::mem::replace(&mut *this.fire_truck().crew.borrow_mut(), crew);
        drop(old);
        true
    }
}

#[cfg(test)]
mod tests_r_o4_01 {
    use super::*;

    /// The stopped check takes the absolute value of the speed and treats it as stopped when it is under `0.001`. A NaN speed is never treated as stopped.
    #[test]
    fn below_stopped_speed_matches_asm() {
        assert!(below_stopped_speed(0.0));
        assert!(below_stopped_speed(-0.0009));
        assert!(!below_stopped_speed(-0.001));
        assert!(!below_stopped_speed(0.001));
        assert!(!below_stopped_speed(f32::NAN));
        assert_eq!(STOPPED_SPEED.to_bits(), 0x3a83_126f);
    }
}
