//! The traffic simulator's work passes read the clock through a dynamic limit timer whose drop runs at every return and adapts its history: a pass whose counter reaches `0x5400` (21 clock checks' worth of 1024-steps) raises the trend, and the 16th such pass halves the step, so the clock is read every 2048, 4096, ... cells instead of every cell.
//! Without this adaptation the clock was read on every cell and the daily traffic pass took about twice the sim steps (day 2000-01-18 lasts 42 steps without it, 20 with it).
use super::*;

struct City;
impl ::av_lib::sim_grid::SimGridCity for City {
    fn cell_count_x(&self) -> i32 {
        64
    }
    fn cell_count_z(&self) -> i32 {
        64
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn sized<T: ::av_lib::sim_grid::SimGridValue + 'static>() -> Rc<::av_lib::sim_grid::SimGrid<T>> {
    let g = ::av_lib::sim_grid::SimGrid::<T>::new();
    g.set_tract_size_on(1, &City);
    g
}

fn final_map_pass(s: &TrafficSimulator) -> bool {
    let rect = IntRect { left: 0, top: 0, right: 63, bottom: 63 };
    *s.scanning_iterator.borrow_mut() = Some(Box::new(::av_lib::load_save_help::ScanningIterator {
        byte_0: 0,
        value_4: 0,
        value_8: 0,
        value_c: 1,
        rect,
    }));
    // A timer without a deadline never runs out: the whole 64x64 map in one call.
    s.work_on_create_final_map(&::av_lib::limit_timer::LimitTimer::unlimited())
}

#[test]
fn create_final_map_halves_its_clock_step_after_sixteen_long_passes() {
    let s = TrafficSimulator::new();
    *s.message_server.borrow_mut() = Some(framework::message2::MessageServer2::new());
    *s.air_polluting_traffic_map.borrow_mut() = Some(sized::<u8>());
    *s.congestion_map.borrow_mut() = Some(sized::<u8>());
    *s.grid_float_50.borrow_mut() = Some(sized::<f32>());
    *s.congestion_grid.borrow_mut() = Some(sized::<f32>());
    let step = || TIMER_HISTORY_CREATE_FINAL_MAP.interval.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(step(), 1024, "the guard's first value (WorkOnCreateFinalMap)");
    // 4097 heads of 1024 each: count 0x400400, far over 0x5400.
    for pass in 1..=15 {
        assert!(final_map_pass(&s));
        assert_eq!(step(), 1024, "pass {pass}: the trend only rises");
    }
    assert!(final_map_pass(&s));
    assert_eq!(step(), 512, "the 16th long pass halves the step (~cSC4DynamicLimitTimer)");
}
