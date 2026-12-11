use super::*;
use av_iface::prelude::ctx;
use std::cell::Cell;

struct Ms2;
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        true
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        true
    }
    fn add_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn remove_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        true
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        true
    }
    fn on_tick(&self, _: u32) -> bool {
        true
    }
    fn get_message_queue_size(&self) -> u32 {
        0
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {}
}

/// A wall clock (`now` ms) and a fixed perf clock, the spMS2 stub, no spCCM/command server.
fn setup(now: &Rc<Cell<u32>>) {
    ::av_lib::limit_timer::reset_limit_timer_coeffs();
    // Every read moves the wall clock 1 ms: OnTick's loop runs until `max_ms_per_tick` ms have
    // passed.
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || {
        n.set(n.get() + 1);
        n.get()
    })));
    set_perf_clock(Some(PerfClock {
        counter: Rc::new(|| 1_000_000_000),
        frequency: Rc::new(|| 1_000_000_000),
        mach_time: Rc::new(|| 1_000_000_000),
    }));
    ctx().set_ms2(Some(Rc::new(Ms2)));
    ctx().set_ccm(None);
    ctx().set_command_server(None);
}

fn teardown() {
    ctx().set_ms2(None);
    av_win::rz::set_clock(None);
    set_perf_clock(None);
}

fn is_sim(s: &ServiceRef, sim: &Rc<Simulator>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(s), Rc::as_ptr(sim))
}

#[test]
fn service_base_fields() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let sim = Simulator::new();
    assert_eq!(Service::service_id(&*sim), 0x46956659);
    assert_eq!(Service::service_priority(&*sim), -2_000_000);
    assert_eq!(Service::service_tick_priority(&*sim), 0);
    assert!(!Service::is_service_running(&*sim));
    Service::set_service_running(&*sim, true);
    assert!(Service::is_service_running(&*sim));
    Service::set_service_id(&*sim, 7);
    assert_eq!(Service::service_id(&*sim), 7);
    assert!(Service::on_idle(&*sim, 3));
}

#[test]
fn init_registers_and_framework_ticks_it() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Rc::new(Cell::new(1000u32));
    setup(&now);
    let fw = av_base::framework::Framework::new();
    av_iface::services::link_framework(&fw);
    let sim = Simulator::new();
    assert!(fw.get_system_service(SERVICE_SIMULATOR).is_none());
    assert!(SimulatorInterface::init(&*sim));
    let svc = fw.get_system_service(SERVICE_SIMULATOR).expect("AddSystemService");
    assert!(is_sim(&svc, &sim));
    // The service lookup used by the pause handler, `GetSystemService` with those IDs, answers with the same simulator.
    let found = av_iface::services::ctx()
        .service::<dyn SimulatorInterface>(SERVICE_SIMULATOR)
        .expect("GetSystemService after Init");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&found), Rc::as_ptr(&sim)));
    drop(found);
    assert!(fw.services_ascending().iter().any(|s| is_sim(s, &sim)));
    // A second Init returns at the f44 guard: nothing registered twice.
    assert!(SimulatorInterface::init(&*sim));
    assert_eq!(fw.services_ascending().iter().filter(|s| is_sim(s, &sim)).count(), 1);
    // Init leaves the hidden pause set, so OnTick only recomputes `max_ms_per_tick` with the paused
    // 30 fps, 1000/30 - elapsed (a few ms of clock reads) > 14. Before that, the ctor's 15.
    assert_eq!(sim.max_ms_per_tick(), 15);
    fw.on_idle();
    let m = sim.max_ms_per_tick();
    assert!((25..=33).contains(&m), "OnTick did not run from the framework tick: {m}");
    // Unpaused at speed 1, the day timer past the threshold: the framework's tick moves the date.
    SimulatorInterface::set_sim_speed(&*sim, 1);
    for _ in 0..8 {
        if sim.pause_count() > 0 {
            SimulatorInterface::resume(&*sim);
        }
        if sim.hidden_pause_count() > 0 {
            SimulatorInterface::hidden_resume(&*sim);
        }
    }
    assert_eq!((sim.pause_count(), sim.hidden_pause_count()), (0, 0));
    let d0 = sim.date.day_number();
    for _ in 0..50 {
        now.set(now.get() + 1000);
        fw.on_idle();
    }
    assert!(sim.date.day_number() > d0, "the date did not advance through the framework tick");
    // Shutdown takes it off the tick list and the service map.
    assert!(SimulatorInterface::shutdown(&*sim));
    assert!(fw.get_system_service(SERVICE_SIMULATOR).is_none());
    assert!(av_iface::services::ctx().service::<dyn SimulatorInterface>(SERVICE_SIMULATOR).is_none());
    assert!(!fw.services_ascending().iter().any(|s| is_sim(s, &sim)));
    sim.put_max_ms_per_tick(7);
    fw.on_idle();
    assert_eq!(sim.max_ms_per_tick(), 7);
    drop(fw);
    teardown();
}

/// A service ticked before the simulator in the same frame, which shuts it down (as a script's `QuitCity`
/// closes the city from the script server's tick).
struct Closer(Rc<Simulator>);
impl Service for Closer {
    fn service_id(&self) -> u32 {
        0x0b64_3001
    }
    fn set_service_id(&self, _: u32) {}
    fn service_priority(&self) -> i32 {
        0
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        true
    }
    fn set_service_running(&self, _: bool) {}
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn on_tick(&self, _: u32) -> bool {
        SimulatorInterface::shutdown(&*self.0)
    }
    fn on_idle(&self, _: u32) -> bool {
        true
    }
}

/// Behaviour (B0643): when a driven city's simulator is shut down by a service ticked earlier in the same frame,
/// the simulator's tick of that frame makes no driven step, and the drive is over.
/// Why: the original's per-step trace of sim_d10_industry.light_watered ends with the step that reaches the last
/// date the script polls (877 steps); its test driver stops stepping when the city closes, so the `QuitCity` frame
/// has no step. The framework ticks a copy of its tick list, and the closed city stays in the city slot, so the
/// port's simulator was still ticked once after its shutdown and made a 878th step.
#[test]
fn a_simulator_shut_down_earlier_in_the_frame_makes_no_driven_step() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Rc::new(Cell::new(1000u32));
    setup(&now);
    let fw = av_base::framework::Framework::new();
    av_iface::services::link_framework(&fw);
    let sim = Simulator::new();
    let closer: ServiceRef = Rc::new(Closer(sim.clone()));
    assert!(fw.add_to_tick(closer.clone()));
    assert!(SimulatorInterface::init(&*sim));
    // The closed city stays in the city slot, as after the app's CloseCity.
    let city: Rc<dyn av_iface::CityInterface> = av_testkit::FakeCity::new().rc();
    ctx().set_city(Some(city));
    e2e::DRIVING.with(|d| d.set(true));
    let steps = e2e::steps();
    fw.on_idle();
    let driving = e2e::driving();
    let stepped = e2e::steps() - steps;
    e2e::city_closed();
    ctx().set_city(None);
    fw.remove_from_tick(&closer);
    drop(fw);
    teardown();
    assert!(!driving, "the drive outlived the simulator's shutdown");
    assert_eq!(stepped, 0, "a driven step after the simulator's shutdown");
}

#[test]
fn init_without_framework_skips_registration() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Rc::new(Cell::new(1000u32));
    setup(&now);
    assert!(av_base::framework::Framework::current().is_none());
    let sim = Simulator::new();
    assert!(SimulatorInterface::init(&*sim));
    assert!(sim.initialized());
    assert!(SimulatorInterface::shutdown(&*sim));
    assert!(!sim.initialized());
    teardown();
}

/// The default frame caps stay in effect: the frames-per-second setting is 30, 20 or 15, and the loop
/// gives each tick `1000 / fps - frame time` ms (at least 15), i.e. 33-66 ms.
/// The decoupled path (display period) is specific to this port and is off unless the windowed app sets it,
/// so a test kernel and an automated run keep exactly this.
#[test]
fn original_frame_rate_caps_hold_without_a_display_period() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(FRAME_RATE_BY_SPEED, [30, 20, 15]);
    assert_eq!(frame_decoupling::display_period_ms(), None);
    let now = Rc::new(Cell::new(1000u32));
    setup(&now);
    let sim = Simulator::new();
    // `DoSetSimSpeed` posts the sim-speed message through a message-server slot that `Init` normally fills
    // from the system services. This simulator is never initialised, so the test hands it the stub server.
    sim.set_message_server(ctx().try_ms2());
    for (speed, fps) in [(0, 30), (1, 20), (2, 15)] {
        sim.do_set_sim_speed(speed);
        assert_eq!(sim.target_frame_rate(), fps);
    }
    // A speed above 2 is ignored (the `<= 2` guard).
    sim.do_set_sim_speed(3);
    assert_eq!(sim.target_frame_rate(), 15);
    teardown();
}

/// A daily agent (interval 4) that accepts every message and counts them.
struct DailyAgent(Cell<u32>);
impl framework::message2::MessageTarget2Interface for DailyAgent {
    fn do_message(&self, _: &MessageRef) -> bool {
        self.0.set(self.0.get() + 1);
        true
    }
}

/// The date must keep advancing on the decoupled path even when the draw leaves the sim loop only its 1 ms floor.
/// The day ends only when the walk over `SimulateAgents` has taken every interval-4 iterator to `end()`
/// (the time-passage step tests this). The frame budget (at least 15 ms) always leaves room for that walk.
/// With a slice, the walk's first budget check already fails, so the walk never gets past set 1, the pass sends
/// nothing, `on_tick` sees no work and ends the frame: the date would freeze for good.
#[test]
fn date_advances_on_the_decoupled_path_with_a_floor_slice() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Rc::new(Cell::new(1000u32));
    setup(&now);
    let sim = Simulator::new();
    assert!(SimulatorInterface::init(&*sim));
    SimulatorInterface::set_sim_speed(&*sim, 2);
    while sim.hidden_pause_count() > 0 {
        SimulatorInterface::hidden_resume(&*sim);
    }
    let agents: Vec<Rc<DailyAgent>> = (0..3).map(|_| Rc::new(DailyAgent(Cell::new(0)))).collect();
    for a in &agents {
        let t: TargetRef = a.clone();
        SimulatorInterface::add_agent(&*sim, Some(&t), 4, &EngineString::from_str("daily"), 3);
    }
    // A 1 ms display period: every frame gets the MIN_SLICE_MS floor.
    frame_decoupling::set_display_period_ms(Some(1));
    let d0 = sim.date.day_number();
    for _ in 0..40 {
        now.set(now.get() + 1000);
        sim.on_tick(0);
    }
    frame_decoupling::set_display_period_ms(None);
    let days = sim.date.day_number() - d0;
    assert!(days >= 10, "the date stalled on the decoupled path: {days} days in 40 frames");
    // One message per agent per day, sent either by the walk or by the new-interval start finishing what the walk
    // left; the current day's walk may still be under way.
    let heard: Vec<u32> = agents.iter().map(|a| a.0.get()).collect();
    assert!(heard.iter().all(|&n| n + 1 >= days), "every daily agent hears every day: {days} days, {heard:?}");
    assert!(SimulatorInterface::shutdown(&*sim));
    teardown();
}

/// Ledger smoothing (decoupled path only): the owed sim time is repaid at most half a display period per frame.
/// This way a big city whose draw leaves a 1 ms slice no longer alternates a 1 ms frame with one that fills the
/// whole `max_ms_per_tick` cap, which still bounds every slice. The non-decoupled path never calls `ledger_slice`.
#[test]
fn ledger_repayment_is_capped_at_half_a_period_per_frame() {
    use frame_decoupling::{MIN_SLICE_MS, ledger_slice};
    // 60 Hz period (16 ms), draw took the whole period, 33 ms cap, 32 ms owed: 1 + 8, not 33.
    assert_eq!(ledger_slice(16, 20, 33, 32), MIN_SLICE_MS + 8);
    // Nothing owed: only the base slice.
    assert_eq!(ledger_slice(16, 4, 33, 0), 12);
    // A small debt is paid in full.
    assert_eq!(ledger_slice(16, 4, 33, 3), 15);
    // Never above max_ms_per_tick, whatever the debt.
    assert_eq!(ledger_slice(60, 0, 33, 1000), 33);
    // Steady state on a heavy frame: each cut re-owes `max - spent`, and the slice settles at
    // base + period / 2 instead of swinging between the floor and the cap.
    let (max, mut owed) = (33, 0);
    let mut slices = Vec::new();
    for _ in 0..4 {
        let s = ledger_slice(16, 20, max, owed);
        slices.push(s);
        owed = max - s;
    }
    assert_eq!(slices, [1, 9, 9, 9]);
}

/// Behaviour: on the live decoupled path with the pacing wait reported, the slice is the time left before the frame deadline (period - present margin - average draw), floored at 1 ms and capped by `max_ms_per_tick`, with no blind repayment. Why: the old ledger saw the paced frame as fully drawn and stole `period / 2` ms every frame.
#[test]
fn deadline_slice_fits_the_frame_budget() {
    use frame_decoupling::{MIN_SLICE_MS, deadline_slice, smooth_draw_ms};
    // 120 Hz (8 ms period), 3 ms draw: 8 - 1 - 3 = 4 ms.
    assert_eq!(deadline_slice(8, 3.0, 33), 4);
    // A heavy draw leaves only the floor.
    assert_eq!(deadline_slice(8, 9.0, 33), MIN_SLICE_MS);
    // Never above the cap.
    assert_eq!(deadline_slice(100, 0.0, 33), 33);
    // The draw average moves a quarter toward each sample and starts at the first one.
    assert_eq!(smooth_draw_ms(0.0, 4.0), 4.0);
    assert_eq!(smooth_draw_ms(4.0, 8.0), 5.0);
}
