//! Patrol car: an emergency vehicle that deploys riot police at riots and arrests sims. It holds the riot police it deploys and has the arrest state (104). Its struct, the trait over its class slots, and its method bodies work on `this`, like the other leaf types; the object is created together with the COM director.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::emergency_vehicle::{EmergencyVehicle, EmergencyVehicleClass};
use crate::riot_police::{RiotPolice, RiotPoliceCar, RiotPoliceClass};

/// The class ID this type reports: `0x4a222b98`.
pub const CLSID_PATROL_CAR: u32 = 0x4a22_2b98;
/// The stream version written on save and required on load: 2.
const STREAM_VERSION: u16 = 2;
/// The interface ID requested when reading the riot police back from a stream (`-1447817467`).
pub const IID_RIOT_POLICE_SERIALIZABLE: u32 = 0xa9b4_0f05;
/// The riot state (FindState(16) / `HandleEnterState` id 16).
const STATE_RIOT: u32 = 16;
/// The arrest state (PushState(104), `DoStateTick`, `HandleExitState`).
const STATE_ARREST: u32 = 104;
/// The state pushed when there is nothing to arrest (PushState(7)).
const STATE_IDLE: u32 = 7;
/// The crime search radius: 20.0.
const CRIME_RADIUS: f32 = 20.0;
/// How long the states pushed by a dispatch-state change last: 2000.0.
const DISPATCH_STATE_TIME: f32 = 2000.0;
/// An arrested sim's state lasts 5000.0, and its opacity fades over 0.2.
const ARREST_STATE_TIME: f32 = 5000.0;
const ARREST_FADE: f32 = 0.2;
/// The radius used when there is no police station source: 16.0.
const DEFAULT_EFFECTIVE_RADIUS: f32 = 16.0;
/// The competence of the riot police without a station (`l40.f0 = 1.0f`).
const DEFAULT_COMPETENCE: f32 = 1.0;
/// Arrest animation instance keys, indexed by `(int)(efficiency * 100.0 / 40.0)`. Only three entries are reachable for efficiency in [0, 1]; larger values would index past the table, which this port treats as a panic.
pub const K_ARREST_ANIMATION_INSTANCE: [u32; 3] = [0x0340_0000, 0x0320_0000, 0x0330_0000];
/// The most props an arrest takes per tick: 5.
const MAX_ARRESTED_PROPS: u32 = 5;

/// Riot police are built as a leaf object linked back to the patrol car that deploys them, and are assembled alongside the other automata.
fn new_riot_police(car: Option<Rc<dyn RiotPoliceCar>>) -> Rc<dyn RiotPoliceClass> {
    crate::automata_leaves::SC4RiotPoliceCom::with_car(car)
}
/// The riot police officer behind the automaton read from the stream. The patrol car only saves
/// its officers, so anything else is a broken invariant.
fn riot_police_from_automaton(a: &Rc<dyn AutomatonInterface>) -> Rc<dyn RiotPoliceClass> {
    crate::automata::automaton_class_of(a)
        .and_then(|c| c.as_riot_police())
        .expect("static_cast<cSC4RiotPolice*>: the automaton is no cSC4RiotPolice")
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// The arrest model index for an efficiency: efficiency scaled by 100 and divided by 40, truncated to an integer.
pub fn arrest_model_index(efficiency: f32) -> i32 {
    cvttss2si(efficiency * 100.0f32 / 40.0f32)
}

/// PatrolCar (sizeof 0x458): EmergencyVehicle and the riot police.
pub struct PatrolCar {
    /// The base emergency vehicle data that this patrol car builds on.
    pub emergency: EmergencyVehicle,
    /// A reference-counted riot police unit, which this patrol car may hold.
    pub riot_police: RefCell<Option<Rc<dyn RiotPoliceClass>>>,
}

/// The PatrolCar slots beyond `EmergencyVehicleClass`.
pub trait PatrolCarClass: EmergencyVehicleClass {
    /// The embedded class.
    fn patrol_car(&self) -> &PatrolCar;
    /// The object as this trait.
    fn as_patrol_car_class(&self) -> &dyn PatrolCarClass;
    /// The `this` patrol car, as held by the riot police.
    fn me_patrol_car(&self) -> Option<Rc<dyn RiotPoliceCar>>;
    /// The radius this car works within. The base emergency-vehicle type leaves it abstract, so this car supplies it.
    fn get_effective_radius(&self) -> f32 {
        PatrolCar::get_effective_radius(self.as_patrol_car_class())
    }
    fn handle_crew_finished(&self) {
        PatrolCar::handle_crew_finished(self.as_patrol_car_class());
    }
    fn do_arrest_tick(&self, dt: f32) -> bool {
        PatrolCar::do_arrest_tick(self.as_patrol_car_class(), dt)
    }
}

fn state_id(s: &Rc<RefCell<tAutomataState>>) -> u32 {
    s.borrow().base().qword_8.trunc::<u32>()
}

fn disaster_ongoing() -> bool {
    let city = ctx().city();
    let layer = city.get_disaster_layer().expect("GetDisasterLayer (no null check in the original)");
    layer.is_a_disaster_ongoing()
}

impl PatrolCar {
    /// Creates a patrol car on top of an already-built emergency vehicle base, with no riot police yet.
    pub fn new(emergency: EmergencyVehicle) -> Self {
        PatrolCar { emergency, riot_police: RefCell::new(None) }
    }

    /// The class ID for patrol cars: `0x4a222b98`.
    pub fn get_gzclsid() -> u32 {
        CLSID_PATROL_CAR
    }

    /// The dispatch type for patrol cars: 0.
    pub fn get_dispatch_type() -> u32 {
        0
    }

    /// Reaching the route destination is handled as for the base emergency vehicle.
    pub fn handle_reached_route_destination(this: &dyn PatrolCarClass) {
        EmergencyVehicle::handle_reached_route_destination(this.as_emergency_class());
    }

    /// The check for being close enough to the dispatch destination is inherited from the base emergency vehicle.
    pub fn close_enough_to_dispatch_destination(this: &dyn PatrolCarClass) -> bool {
        EmergencyVehicle::close_enough_to_dispatch_destination(this.as_emergency_class())
    }

    /// If riot police exist, removes them from the city's pedestrian manager with the flag set to false, without null checks on the city or manager. Then clears the reference and releases it.
    pub fn release_riot_police(this: &dyn PatrolCarClass) {
        let p = this.patrol_car();
        let rp = p.riot_police.borrow().clone();
        let Some(rp) = rp else { return };
        let city = ctx().city();
        let pm = city.get_pedestrian_manager().expect("GetPedestrianManager (no null check in the original)");
        let a: Rc<dyn AutomatonInterface> = rp;
        pm.remove_automaton(Some(&a), false);
        drop(a);
        let old = p.riot_police.borrow_mut().take();
        drop(old);
    }

    /// Releases the riot police, then returns the base emergency vehicle's shutdown result.
    pub fn shutdown(this: &dyn PatrolCarClass) -> bool {
        Self::release_riot_police(this);
        EmergencyVehicle::shutdown(this.as_emergency_class())
    }

    /// The radius this car covers. The police simulator is fetched without a null check. If the source occupant is a police station, the radius is that station's dispatch radius; otherwise it is 16.0.
    pub fn get_effective_radius(this: &dyn PatrolCarClass) -> f32 {
        let city = ctx().city();
        let police = city.get_police_simulator();
        let src = this.emergency().source.borrow().clone();
        if let Some(src) = src.as_ref() {
            let police = police.as_ref().expect("GetPoliceSimulator (no null check in the original)");
            if police.is_police_station(Some(src)) {
                return police.get_station_dispatch_radius(Some(src));
            }
        }
        DEFAULT_EFFECTIVE_RADIUS
    }

    /// Releases the riot police and sets the dispatch state to 2.
    pub fn handle_crew_finished(this: &dyn PatrolCarClass) {
        Self::release_riot_police(this);
        this.set_dispatch_state(DispatchManagerDispatchState(2));
    }

    /// Does nothing if riot police already exist. Otherwise creates riot police linked to this car, stores them and releases any previous reference. The police simulator is held during setup. Competence is 1.0, or, if the source occupant is a police station, that station's efficiency; the simulator is used without a null check. The riot police are then given the competence, added to the pedestrian manager, set up, and the simulator is released.
    pub fn create_riot_police(this: &dyn PatrolCarClass) {
        let p = this.patrol_car();
        if p.riot_police.borrow().is_some() {
            return;
        }
        let rp = new_riot_police(this.me_patrol_car());
        let old = p.riot_police.borrow_mut().replace(rp.clone());
        drop(old);
        let mut pct = Percentage(DEFAULT_COMPETENCE);
        let police = ctx().try_police_sim();
        let src = this.emergency().source.borrow().clone();
        if let Some(src) = src.as_ref() {
            let ps = police.as_ref().expect("SL::spPoliceSim (no null check in the original)");
            if ps.is_police_station(Some(src)) {
                pct = Percentage(ps.get_station_efficiency(Some(src)));
            }
        }
        rp.riot_police().set_competence(&pct);
        let city = ctx().city();
        let pm = city.get_pedestrian_manager().expect("GetPedestrianManager (no null check in the original)");
        let a: Rc<dyn AutomatonInterface> = rp.clone();
        pm.add_automaton(Some(&a));
        RiotPolice::setup_riot_police(&*rp);
        drop(police);
    }

    /// Applies a dispatch state change after the base handling. In the riot state, the riot police are released. Otherwise the dispatch state decides: state 5 releases the riot police; during a disaster new riot police are created, otherwise the car looks for a crime sim and a crime prop within 20 units. If either is found it pushes the arrest state, else it pushes state 7 for 2000 units with no controller. State 1 releases and then recreates the riot police. Any other state releases them.
    pub fn set_dispatch_state(this: &dyn PatrolCarClass, st: DispatchManagerDispatchState) {
        EmergencyVehicle::set_dispatch_state(this.as_emergency_class(), st);
        if this.find_state(STATE_RIOT).is_some() {
            Self::release_riot_police(this);
            return;
        }
        let disaster = disaster_ongoing();
        let ds = this.get_dispatch_state().0;
        if ds == 5 {
            Self::release_riot_police(this);
            let crime = ctx().crime_sim();
            let pos = this.automaton().position.get();
            let sim = crime.get_nearest_crime_sim(&pos, CRIME_RADIUS);
            let prop = crime.get_nearest_crime_prop(&pos, CRIME_RADIUS);
            if !disaster {
                let state = if sim.is_none() && prop.is_none() { STATE_IDLE } else { STATE_ARREST };
                this.push_state(state, None, DISPATCH_STATE_TIME, false, 0, 0, None);
                return;
            }
        } else if ds == 1 {
            Self::release_riot_police(this);
        } else {
            Self::release_riot_police(this);
            return;
        }
        Self::create_riot_police(this);
    }

    /// Handles a tick while on an event. It checks for an ongoing disaster and the dispatch state. Without a disaster, state 5 sets the dispatch state to 2, and state 2 returns to the source occupant. Always returns true.
    pub fn do_handling_event_tick(this: &dyn PatrolCarClass, _dt: f32) -> bool {
        let disaster = disaster_ongoing();
        let ds = this.get_dispatch_state().0;
        if ds == 5 {
            if !disaster {
                this.set_dispatch_state(DispatchManagerDispatchState(2));
            }
            return true;
        }
        if ds == 2 && !disaster {
            this.return_to_source_occupant();
        }
        true
    }

    /// Writes stream version 2 and the base emergency-vehicle data. If that succeeds, it also writes the riot police. Returns the base write result.
    pub fn write(this: &dyn PatrolCarClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        let r = EmergencyVehicle::write(this.as_emergency_class(), os);
        if !r {
            return r;
        }
        let rp = this.patrol_car().riot_police.borrow().clone();
        let su = os;
        ::av_lib::load_save::write_serializable_rc(su, rp.as_ref());
        r
    }

    /// Returns false unless the stream version is 2 and the base emergency-vehicle read succeeds. Then reads the riot police, replacing any previous reference, taking the read object without an extra reference count, and returns true.
    pub fn read(this: &dyn PatrolCarClass, is: &dyn IStream) -> bool {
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
            ::av_lib::load_save::read_serializable_as(su, IID_RIOT_POLICE_SERIALIZABLE, false).ok().flatten();
        let rp = a.as_ref().map(riot_police_from_automaton);
        // The stream's automaton handle is released before the old officer is.
        drop(a);
        let old = std::mem::replace(&mut *this.patrol_car().riot_police.borrow_mut(), rp);
        drop(old);
        true
    }

    /// The riot state (16) releases the riot police. The result is the base emergency-vehicle enter handler's answer, OR'ed with whether a state was given.
    pub fn handle_enter_state(this: &dyn PatrolCarClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(st) = s
            && state_id(st) == STATE_RIOT
        {
            Self::release_riot_police(this);
        }
        let some = s.is_some();
        let r = EmergencyVehicle::handle_enter_state(this.as_emergency_class(), s);
        r | some
    }

    /// Reads the current state; with none, returns false. For the arrest state (104), runs the arrest tick and returns true. Otherwise defers to the base emergency-vehicle tick.
    pub fn do_state_tick(this: &dyn PatrolCarClass, dt: f32) -> bool {
        let Some(st) = this.get_state() else { return false };
        let id = state_id(&st);
        drop(st);
        if id == STATE_ARREST {
            this.do_arrest_tick(dt);
            return true;
        }
        EmergencyVehicle::do_state_tick(this.as_emergency_class(), dt)
    }

    /// Counts down the top state's timer by `dt`. The top entry is read from the state stack without checking that the stack is non-empty.
    /// While the timer is positive it is decremented by `dt`. Once it is `<= 0` (NaN does not count), the crime simulator within 20 units of the vehicle's position field is notified, without a null check. Then up to 5 crime props each get `SetState(1)`, looked up one after another. If there are no props, the simulator, if present, gets `SetOpacity(0, 0.2)` and state 7 is pushed with a 5000.0 timeout.
    /// Lights are then switched off with `ShowEmergencyLights(false)`. If there is a model key instance and the model list is not empty, the police simulator (`AddRef`'d) supplies the arrest model index ([`arrest_model_index`] of the station efficiency, or 0 without a police station). The first model is replaced with the key using [`K_ARREST_ANIMATION_INSTANCE`] and its play mode is set to 1.
    /// When the timer is not positive (or is NaN), the first model's current frame is read without an empty check. If it is at or past its last frame (frame count minus 1), the state is popped. Always returns true.
    pub fn do_arrest_tick(this: &dyn PatrolCarClass, dt: f32) -> bool {
        let au = this.automaton();
        let top = au.state_stack.borrow().last().cloned().expect("state stack +0xf8 (no empty check in the original)");
        let timer = top.borrow().base().float_1c;
        if timer > 0.0 {
            let t = timer - dt;
            top.borrow_mut().base_mut().float_1c = t;
            drop(top);
            if !(t <= 0.0) {
                return true;
            }
            let crime = ctx().crime_sim();
            let pos = au.position.get();
            let sim = crime.get_nearest_crime_sim(&pos, CRIME_RADIUS);
            let mut prop = crime.get_nearest_crime_prop(&pos, CRIME_RADIUS);
            if prop.is_none() {
                if let Some(sim) = sim.as_ref() {
                    sim.set_opacity(0.0, ARREST_FADE);
                    sim.push_state(STATE_IDLE, None, ARREST_STATE_TIME, true, 0, 0, None);
                }
            } else {
                let mut n = 1u32;
                while let Some(p) = prop {
                    p.set_state(1);
                    prop = crime.get_nearest_crime_prop(&pos, CRIME_RADIUS);
                    if n >= MAX_ARRESTED_PROPS {
                        break;
                    }
                    n += 1;
                }
            }
            this.show_emergency_lights(false);
            let mut key = au.rd(|s| s.first_model_key);
            if key.instance_id == 0 || au.models.borrow().is_empty() {
                return true;
            }
            let police = ctx().try_police_sim();
            let src = this.emergency().source.borrow().clone();
            let mut idx = 0i32;
            if let Some(src) = src.as_ref() {
                let ps = police.as_ref().expect("SL::spPoliceSim (no null check in the original)");
                if ps.is_police_station(Some(src)) {
                    idx = arrest_model_index(ps.get_station_efficiency(Some(src)));
                }
            }
            key.instance_id = K_ARREST_ANIMATION_INSTANCE[(idx as isize).cast_unsigned()];
            let m = au.models.borrow()[0].clone();
            au.replace_model_instance(this.as_class(), Some(&m), &key);
            let m = au.models.borrow().first().cloned();
            if let Some(m) = m {
                m.set_play_mode(1);
            }
            drop(police);
            return true;
        }
        drop(top);
        let m = au.models.borrow()[0].clone();
        let frame = m.get_frame();
        let count = m.get_frame_count();
        if frame >= count.wrapping_sub(1) {
            this.pop_state();
        }
        true
    }

    /// Defers to the base emergency-vehicle exit handler; if that returns true, so does this. With no state, returns false. Leaving the arrest state (104) plays animation 0 and returns true.
    pub fn handle_exit_state(this: &dyn PatrolCarClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if EmergencyVehicle::handle_exit_state(this.as_emergency_class(), s) {
            return true;
        }
        let Some(st) = s else { return false };
        if state_id(st) != STATE_ARREST {
            return true;
        }
        this.play_anim_by_id(0);
        true
    }
}

impl Drop for PatrolCar {
    /// Drop releases the riot police reference first (`riot_police`), then the references
    /// held before it, then runs the base vehicle cleanup. This order is kept; the remaining
    /// fields drop with the struct.
    fn drop(&mut self) {
        drop(self.riot_police.get_mut().take());
        drop(self.emergency.pullover.get_mut().take());
        drop(self.emergency.lights.get_mut().take());
    }
}

#[cfg(test)]
mod tests_r_o4_01 {
    use super::*;

    /// The arrest model index is the station efficiency multiplied by 100, divided by 40, and truncated to an integer. The lookup table holds the reference values for this calculation.
    #[test]
    fn arrest_model_index_matches_asm() {
        assert_eq!(arrest_model_index(0.0), 0);
        assert_eq!(arrest_model_index(0.39), 0);
        assert_eq!(arrest_model_index(0.4), 1);
        assert_eq!(arrest_model_index(0.8), 2);
        assert_eq!(arrest_model_index(1.0), 2);
        assert_eq!(arrest_model_index(f32::NAN), i32::MIN);
        assert_eq!(K_ARREST_ANIMATION_INSTANCE, [54_525_952, 52_428_800, 53_477_376]);
    }
}
