//! Covers the airplane's state changes that reach outside it: the airplane state with its sounds, the dispatch state callback, the player drive commands for the skywriter and the water bomber, the exit-state cleanup, and the save round trip.
use super::*;
use crate::automata_leaves::SC4AirplaneCom;
use av_testkit::api::{FakeVisualEffectInterface, Object};
use std::cell::Cell;

/// Records the sounds and callbacks the airplane sends.
#[derive(Default)]
struct Host {
    driven: bool,
    log: RefCell<Vec<String>>,
}

impl AirplaneHost for Host {
    fn ap_pos(&self) -> Vector3 {
        unreachable!()
    }
    fn ap_set_pos(&self, _p: Vector3) {
        unreachable!()
    }
    fn ap_dest(&self) -> Vector3 {
        unreachable!()
    }
    fn ap_set_dest(&self, _p: Vector3) {
        unreachable!()
    }
    fn ap_ori(&self) -> Vector3 {
        unreachable!()
    }
    fn ap_set_ori(&self, _o: Vector3) {
        unreachable!()
    }
    fn ap_driven(&self) -> bool {
        self.driven
    }
    fn ap_clip_to_world(&self, _p: &mut Vector3) {
        unreachable!()
    }
    fn ap_altitude(&self, _p: &Vector3) -> f32 {
        unreachable!()
    }
    fn ap_max_height(&self) -> f32 {
        unreachable!()
    }
    fn ap_tallest_building(&self) -> f32 {
        unreachable!()
    }
    fn ap_city_size_x(&self) -> f32 {
        unreachable!()
    }
    fn ap_city_size_z(&self) -> f32 {
        unreachable!()
    }
    fn ap_aems_start(&self, ev: u32) {
        self.log.borrow_mut().push(format!("start {ev}"));
    }
    fn ap_aems_end(&self, ev: u32) {
        self.log.borrow_mut().push(format!("end {ev}"));
    }
    fn ap_pick_runway_direction(&self, _pos: &Vector3, _s: &mut Vector3, _d: &mut Vector3, _landing: bool) {
        unreachable!()
    }
    fn ap_take_off(&self, _dt: f32) -> bool {
        unreachable!()
    }
    fn ap_find_fire(&self, _p: &Vector3, _out: &mut Vector3) -> bool {
        unreachable!()
    }
    fn ap_behavior(&self) -> u32 {
        unreachable!()
    }
    fn ap_pop_state(&self) {
        unreachable!()
    }
    fn ap_push_state(&self, _state: u32) {
        unreachable!()
    }
    fn ap_set_dispatch_state(&self, _s: u32) {
        unreachable!()
    }
    fn ap_opacity(&self) -> f32 {
        unreachable!()
    }
    fn ap_set_opacity(&self, _o: f32, _t: f32) {
        unreachable!()
    }
    fn ap_same_lot(&self, _a: &Vector3, _b: &Vector3) -> bool {
        unreachable!()
    }
}

fn run_state(from: i32, to: i32, driven: bool) -> (Airplane, Vec<String>) {
    let a = Airplane::fields();
    a.put_airplane_state(from);
    a.put_drops_left(0);
    let h = Host { driven, ..Host::default() };
    a.set_airplane_state(&h, to);
    let log = h.log.borrow().clone();
    (a, log)
}

/// Behaviour: setting the state the airplane is already in does nothing. Why: the original returns at once when the new state equals the current one.
#[test]
fn same_airplane_state_is_ignored() {
    let (a, log) = run_state(0, 0, true);
    assert!(log.is_empty());
    assert_eq!(a.rd(|s| s.drops_left), 0);
}

/// Behaviour: stopping a driven plane (state 0) ends three engine sounds and starts the idle one. Why: the original ends sounds 9, 8 and 10 and starts 10 when the airplane is under player control.
#[test]
fn driven_plane_going_to_state_zero_swaps_the_engine_sounds() {
    let (a, log) = run_state(1, 0, true);
    assert_eq!(log, ["end 9", "end 8", "end 10", "start 10"]);
    assert_eq!(a.rd(|s| s.airplane_state), 0);
}

/// Behaviour: an undriven plane going to state 0 makes no sound. Why: the original plays the sounds only for the driven airplane.
#[test]
fn undriven_plane_going_to_state_zero_is_silent() {
    let (a, log) = run_state(1, 0, false);
    assert!(log.is_empty());
    assert_eq!(a.rd(|s| s.airplane_state), 0);
}

/// Behaviour: going from the parked state to state 1 under player control starts sound 9, and the drop count refills to 3. Why: the original sets the count to 3 and starts the take-off sound for a driven plane.
#[test]
fn driven_plane_starting_up_plays_sound_nine_and_refills_drops() {
    let (a, log) = run_state(0, 1, true);
    assert_eq!(log, ["start 9"]);
    assert_eq!(a.rd(|s| s.drops_left), 3);
    assert_eq!(a.rd(|s| s.airplane_state), 1);
}

/// Behaviour: an undriven plane starting up plays nothing but still refills the drops and changes state. Why: the sound is guarded by the driven check; the count and state are not.
#[test]
fn undriven_start_up_refills_drops_silently() {
    let (a, log) = run_state(0, 1, false);
    assert!(log.is_empty());
    assert_eq!(a.rd(|s| s.drops_left), 3);
    assert_eq!(a.rd(|s| s.airplane_state), 1);
}

/// Behaviour: coming back from state 3 to state 1 under player control restarts sound 13. Why: the original ends and starts sound 13 for a driven plane leaving state 3.
#[test]
fn driven_plane_leaving_state_three_restarts_sound_thirteen() {
    let (_, log) = run_state(3, 1, true);
    assert_eq!(log, ["end 13", "start 13"]);
    let (_, log) = run_state(3, 1, false);
    assert!(log.is_empty());
}

/// Behaviour: going to state 1 from state 2 makes no sound. Why: only the origins 0 and 3 have a sound in the original.
#[test]
fn state_two_to_one_is_silent() {
    let (a, log) = run_state(2, 1, true);
    assert!(log.is_empty());
    assert_eq!(a.rd(|s| s.drops_left), 3);
}

/// Behaviour: moving between flying states changes only the state. Why: the original has no side effects for targets other than 0 and 1.
#[test]
fn other_state_changes_only_store_the_state() {
    let (a, log) = run_state(1, 2, true);
    assert!(log.is_empty());
    assert_eq!(a.rd(|s| s.airplane_state), 2);
    assert_eq!(a.rd(|s| s.drops_left), 0);
}

/// Records the callbacks and effects the airplane asks of its host.
#[derive(Default)]
struct Host2 {
    groups: Vec<u32>,
    base_result: bool,
    log: RefCell<Vec<String>>,
    effects: RefCell<Vec<Rc<Effect>>>,
}

#[derive(Default)]
struct Effect {
    name: String,
    started: Cell<bool>,
    stops: Cell<u32>,
}
impl Object for Effect {}
impl FakeVisualEffectInterface for Effect {
    fn start(&self, _t: VisualEffectTransitionType) {
        self.started.set(true);
    }
    fn stop(&self, _t: VisualEffectTransitionType) {
        self.started.set(false);
        self.stops.set(self.stops.get() + 1);
    }
    fn is_started(&self) -> bool {
        self.started.get()
    }
}

impl AirplaneHost2 for Host2 {
    fn ap_send_callback(&self, event: u32, payload: u32) {
        self.log.borrow_mut().push(format!("callback {event} {payload}"));
    }
    fn ap_is_occupant_group(&self, group: u32) -> bool {
        self.groups.contains(&group)
    }
    fn ap_aircraft_handle_exit_state(&self, _s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        self.base_result
    }
    fn ap_load_drive_parameters(&self) {
        self.log.borrow_mut().push("load".to_string());
    }
    fn ap_automaton_handle_player_drive_command(&self, _cmd: u32, _pressed: bool) -> bool {
        self.base_result
    }
    fn ap_create_visual_effect(&self, name: &str) -> Option<Rc<dyn VisualEffectInterface>> {
        let e = Rc::new(Effect { name: name.to_string(), ..Effect::default() });
        self.effects.borrow_mut().push(e.clone());
        Some(e)
    }
}

const SKYWRITER: u32 = 0x4311;
const WATER_BOMBER: u32 = 0x4303;

fn host(groups: &[u32], base_result: bool) -> Host2 {
    Host2 { groups: groups.to_vec(), base_result, ..Host2::default() }
}

/// Behaviour: a new dispatch state is stored and announced with message 7. Why: the original stores the value and sends message 7 carrying it.
#[test]
fn dispatch_state_change_is_announced() {
    let a = Airplane::fields();
    let h = host(&[], false);
    a.set_dispatch_state(&h, 4);
    assert_eq!(a.get_dispatch_state(), 4);
    assert_eq!(*h.log.borrow(), ["callback 7 4"]);
}

/// Behaviour: setting the same dispatch state again sends nothing. Why: the original returns early when the value is unchanged.
#[test]
fn repeated_dispatch_state_is_silent() {
    let a = Airplane::fields();
    let h = host(&[], false);
    a.set_dispatch_state(&h, 0);
    a.set_dispatch_state(&h, 2);
    a.set_dispatch_state(&h, 2);
    assert_eq!(*h.log.borrow(), ["callback 7 2"]);
}

/// Behaviour: the base result passes through when the key is released. Why: the original returns the automaton's answer straight away for a release.
#[test]
fn released_command_returns_the_base_result_only() {
    let a = Airplane::fields();
    assert!(a.handle_player_drive_command(&host(&[SKYWRITER], true), 7, false));
    assert!(!a.handle_player_drive_command(&host(&[SKYWRITER], false), 7, false));
    assert_eq!(a.rd(|s| s.dropping_active), 0);
}

/// Behaviour: the skywriter's command 7 toggles writing on and off. Why: the original flips the active flag for the skywriter group and reports the command as handled.
#[test]
fn skywriter_command_seven_toggles_writing() {
    let a = Airplane::fields();
    let h = host(&[SKYWRITER], false);
    assert!(a.handle_player_drive_command(&h, 7, true));
    assert_eq!(a.rd(|s| s.dropping_active), 1);
    assert!(a.handle_player_drive_command(&h, 7, true));
    assert_eq!(a.rd(|s| s.dropping_active), 0);
    assert_eq!(a.rd(|s| s.drops_left), 3, "the skywriter does not use drops");
}

/// Behaviour: the water bomber's command 7 drops once: one drop fewer, active, a 2.0 timer. Why: the original decrements the drop count, sets the active flag and starts a 2.0 timer.
#[test]
fn water_bomber_command_seven_makes_one_drop() {
    let a = Airplane::fields();
    let h = host(&[WATER_BOMBER], false);
    assert!(a.handle_player_drive_command(&h, 7, true));
    assert_eq!(a.rd(|s| s.drops_left), 2);
    assert_eq!(a.rd(|s| s.dropping_active), 1);
    assert_eq!(a.rd(|s| s.drop_timer), 2.0);
}

/// Behaviour: pressing the water bomber's command again while dropping does nothing more. Why: the original returns when the active flag is already set.
#[test]
fn water_bomber_ignores_a_second_press_while_dropping() {
    let a = Airplane::fields();
    let h = host(&[WATER_BOMBER], false);
    a.handle_player_drive_command(&h, 7, true);
    a.put_drop_timer(0.5);
    assert!(a.handle_player_drive_command(&h, 7, true));
    assert_eq!(a.rd(|s| s.drops_left), 2);
    assert_eq!(a.rd(|s| s.drop_timer), 0.5);
}

/// Behaviour: with no drops left the count stays at zero but the drop still starts. Why: the original decrements only while the count is above zero.
#[test]
fn water_bomber_with_no_drops_left_still_drops() {
    let a = Airplane::fields();
    a.put_drops_left(0);
    let h = host(&[WATER_BOMBER], false);
    a.handle_player_drive_command(&h, 7, true);
    assert_eq!(a.rd(|s| s.drops_left), 0);
    assert_eq!(a.rd(|s| s.dropping_active), 1);
}

/// Behaviour: command 7 on any other airplane only returns the base result. Why: neither the skywriter nor the water bomber group matches.
#[test]
fn command_seven_on_another_airplane_is_not_handled() {
    let a = Airplane::fields();
    assert!(!a.handle_player_drive_command(&host(&[], false), 7, true));
    assert!(a.handle_player_drive_command(&host(&[], true), 7, true));
    assert_eq!(a.rd(|s| s.dropping_active), 0);
    assert_eq!(a.rd(|s| s.drops_left), 3);
}

/// Behaviour: command 9 on a skywriter advances the text and creates its effect without starting it while not writing. Why: the original steps the index, creates the named effect, and starts it only when the active flag is set.
#[test]
fn skywriter_command_nine_picks_the_next_text() {
    let a = Airplane::fields();
    let h = host(&[SKYWRITER], false);
    assert!(a.handle_player_drive_command(&h, 9, true));
    assert_eq!(a.rd(|s| s.skywriting_index), 1);
    let made = h.effects.borrow();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].name, K_SKYWRITING_EFFECT_NAME[1]);
    assert!(!made[0].started.get());
}

/// Behaviour: while writing, the new effect starts at once. Why: the original starts the freshly created effect when the active flag is set.
#[test]
fn skywriter_command_nine_while_writing_starts_the_effect() {
    let a = Airplane::fields();
    a.put_dropping_active(1);
    let h = host(&[SKYWRITER], false);
    a.handle_player_drive_command(&h, 9, true);
    assert!(h.effects.borrow()[0].started.get());
}

/// Behaviour: the text index wraps from 5 back to 0, and the previous effect is stopped each time. Why: the original sets the index to 0 when it is above 4 after the step, and stops the old effect before replacing it.
#[test]
fn skywriter_text_index_wraps_and_the_old_effect_stops() {
    let a = Airplane::fields();
    let h = host(&[SKYWRITER], false);
    let seen: Vec<i32> = (0..8)
        .map(|_| {
            a.handle_player_drive_command(&h, 9, true);
            a.rd(|s| s.skywriting_index)
        })
        .collect();
    assert_eq!(seen, [1, 2, 3, 4, 5, 0, 1, 2]);
    let made = h.effects.borrow();
    assert_eq!(made[0].stops.get(), 1);
    assert_eq!(made[7].stops.get(), 0, "the newest effect is still held");
}

/// Behaviour: command 9 on a plane that is not a skywriter does nothing. Why: the original checks the skywriter group first.
#[test]
fn command_nine_needs_a_skywriter() {
    let a = Airplane::fields();
    let h = host(&[WATER_BOMBER], false);
    assert!(!a.handle_player_drive_command(&h, 9, true));
    assert_eq!(a.rd(|s| s.skywriting_index), 0);
    assert!(h.effects.borrow().is_empty());
}

/// Behaviour: leaving any state clears the writing flag and returns the base result. Why: the original always zeroes the active flag after the aircraft's exit handling.
#[test]
fn exit_state_clears_the_dropping_flag() {
    let a = Airplane::fields();
    a.put_dropping_active(1);
    a.put_take_off_state(5);
    let h = host(&[], true);
    assert!(a.handle_exit_state(&h, None));
    assert_eq!(a.rd(|s| s.dropping_active), 0);
    assert_eq!(a.rd(|s| s.take_off_state), 5, "only leaving player drive resets the flight state");
    assert!(h.log.borrow().is_empty());
}

fn version_of(rec: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([rec[at], rec[at + 1]])
}

/// Behaviour: the airplane saves its own version 1 first and the home position floats last. Why: the original writes the version, the aircraft data, then the three floats.
#[test]
fn save_writes_version_first_and_home_position_last() {
    let a = SC4AirplaneCom::new();
    a.airplane().put_home_position(Vector3 { x: 1.5, y: -2.0, z: 3.25 });
    let seg = av_testkit::RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let rec = seg.record(1, 2, 3).expect("record");
    assert_eq!(version_of(&rec, 0), 1);
    let tail: Vec<f32> = rec[rec.len() - 12..].chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    assert_eq!(tail, [1.5, -2.0, 3.25]);
}

/// Behaviour: loading restores the home position and marks it as read. Why: the original reads the three floats and sets the "read" byte that Init later uses.
#[test]
fn load_restores_the_home_position() {
    let a = SC4AirplaneCom::new();
    a.airplane().put_home_position(Vector3 { x: 10.0, y: 20.0, z: 30.0 });
    let seg = av_testkit::RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let b = SC4AirplaneCom::new();
    assert_eq!(b.airplane().rd(|s| s.home_read), 0);
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.airplane().rd(|s| s.home_position), Vector3 { x: 10.0, y: 20.0, z: 30.0 });
    assert_eq!(b.airplane().rd(|s| s.home_read), 1);
}

/// Behaviour: a second save of a loaded airplane is byte-identical to the first. Why: the format is fixed by the original, so a round trip must not change a byte.
#[test]
fn save_load_save_is_byte_identical() {
    let a = SC4AirplaneCom::new();
    a.airplane().put_home_position(Vector3 { x: 4.0, y: 5.0, z: 6.0 });
    let s1 = av_testkit::RamSegment::new();
    assert!(s1.write(&*a, 1, 2, 3));
    let b = SC4AirplaneCom::new();
    assert!(s1.read(&*b, 1, 2, 3));
    let s2 = av_testkit::RamSegment::new();
    assert!(s2.write(&*b, 1, 2, 3));
    assert_eq!(s1.record(1, 2, 3), s2.record(1, 2, 3));
}

/// Behaviour: a record with an airplane version above 1 is refused and nothing is read. Why: the original returns false when the version is greater than 1.
#[test]
fn newer_airplane_version_is_refused() {
    let seg = av_testkit::RamSegment::new();
    seg.set_record(1, 2, 3, vec![2, 0, 1, 0]);
    let b = SC4AirplaneCom::new();
    assert!(!seg.read(&*b, 1, 2, 3));
    assert_eq!(b.airplane().rd(|s| s.home_read), 0);
}

/// Behaviour: a record whose aircraft part has another version than 1 still reads as a success,
/// but the home position is not read. Why: the original airplane Read skips the home position when
/// the aircraft part refuses its version, then returns only whether the stream had an error.
#[test]
fn wrong_aircraft_version_skips_the_home_position() {
    let seg = av_testkit::RamSegment::new();
    seg.set_record(1, 2, 3, vec![1, 0, 2, 0]);
    let b = SC4AirplaneCom::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.airplane().rd(|s| s.home_read), 0);
}
