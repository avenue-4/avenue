//! Bookkeeping of the pipe-burst instance and manager that needs no city services: identity getters, the wait list countdown, leak timers, leak removal by cell.
use super::*;

fn leak(x: i32, z: i32, elapsed: u32, burst_time: i32) -> LeakyPipe {
    LeakyPipe { x, z, elapsed, burst_time, ..LeakyPipe::default() }
}

fn waiting(ticks: i32) -> LeaksInWait {
    LeaksInWait { ticks, cells: Vec::new() }
}

/// Behaviour: the instance reports the pipe-burst disaster id. Why: the original returns the constant 1242772200 for every instance.
#[test]
fn instance_id_is_the_pipe_burst_constant() {
    let i = DisasterInstancePipeBurst::new();
    assert_eq!(DisasterInstance::get_id(&*i), 1_242_772_200);
}

/// Behaviour: the manager reports the same disaster id as its instances. Why: the original manager returns 1242772200 from `GetID`.
#[test]
fn manager_id_matches_instance_id() {
    let m = DisasterManagerPipeBurst::new();
    assert_eq!(m.get_id(), 1_242_772_200);
}

/// Behaviour: the manager's class id is fixed. Why: the original returns 1242771423 from `GetCLSID`.
#[test]
fn manager_class_id_is_fixed() {
    let m = DisasterManagerPipeBurst::new();
    assert_eq!(m.get_gzclsid(), 1_242_771_423);
}

/// Behaviour: a pipe burst is always in phase 1. Why: the original `GetPhase` returns the constant 1.
#[test]
fn phase_is_always_one() {
    let i = DisasterInstancePipeBurst::new();
    assert_eq!(DisasterInstance::get_phase(&*i), 1);
}

/// Behaviour: a pipe burst has no single location, so the query fails and leaves the outputs alone. Why: the original `GetLocation` returns 0 without writing.
#[test]
fn location_query_fails_and_keeps_outputs() {
    let i = DisasterInstancePipeBurst::new();
    let (mut x, mut z) = (11, 22);
    assert!(!DisasterInstance::get_location(&*i, &mut x, &mut z));
    assert_eq!((x, z), (11, 22));
}

/// Behaviour: no occupant is ever counted as damaged by a pipe burst. Why: the original returns 0 from `GetDamagedOccupantsCount`.
#[test]
fn damaged_occupant_count_is_zero() {
    let i = DisasterInstancePipeBurst::new();
    assert_eq!(i.get_damaged_occupants_count(), 0);
}

/// Behaviour: a fresh instance has no manager. Why: the original returns null from `GetManager` when the manager field is unset.
#[test]
fn fresh_instance_has_no_manager() {
    let i = DisasterInstancePipeBurst::new();
    assert!(DisasterInstance::get_manager(&*i).is_none());
}

/// Behaviour: the manager ignores standard messages. Why: the original `OnStandardMessage` just returns true.
#[test]
fn manager_standard_message_is_ignored() {
    let m = DisasterManagerPipeBurst::new();
    use ::av_lib::command::{CommandParameterSet, Message2CommandDispatcherMessage};
    let msg: MessageRef =
        Message2CommandDispatcherMessage::with_sets(1, CommandParameterSet::new(), CommandParameterSet::new());
    assert!(m.on_standard_message(&msg));
}

/// Behaviour: static shutdown clears the "initialized" flag and reports success. Why: the original `StaticShutdown` stores 0 into sbInited and returns 1.
#[test]
fn static_shutdown_clears_the_inited_flag() {
    INITED.store(true, Ordering::Relaxed);
    assert!(DisasterInstancePipeBurst::static_shutdown(std::ptr::null_mut()));
    assert!(!INITED.load(Ordering::Relaxed));
}

/// Behaviour: a waiting entry is held for four ticks and starts on the fourth. Why: the original post-increments the counter and starts the leaks when the old value was at least 3.
#[test]
fn waiting_entry_starts_on_fourth_tick() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().leaks_in_wait.push(waiting(0));
    for expected in 1..=3 {
        i.tick_leaks_in_wait();
        assert_eq!(i.st.borrow().leaks_in_wait.len(), 1);
        assert_eq!(i.st.borrow().leaks_in_wait[0].ticks, expected);
    }
    i.tick_leaks_in_wait();
    assert!(i.st.borrow().leaks_in_wait.is_empty());
}

/// Behaviour: an entry already past the threshold leaves the wait list on the next tick. Why: the original tests the value before the increment, so any counter at 3 or above fires immediately.
#[test]
fn waiting_entry_past_threshold_fires_at_once() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().leaks_in_wait.push(waiting(7));
    i.tick_leaks_in_wait();
    assert!(i.st.borrow().leaks_in_wait.is_empty());
}

/// Behaviour: a counter of exactly 2 does not fire yet. Why: the original fires only when the old value is at least 3.
#[test]
fn waiting_entry_at_two_does_not_fire() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().leaks_in_wait.push(waiting(2));
    i.tick_leaks_in_wait();
    assert_eq!(i.st.borrow().leaks_in_wait.len(), 1);
    assert_eq!(i.st.borrow().leaks_in_wait[0].ticks, 3);
}

/// Behaviour: entries count down independently and only the ripe ones are removed. Why: the original walks the list and erases just the entries whose counter was at least 3.
#[test]
fn waiting_entries_are_independent() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().leaks_in_wait.extend([waiting(0), waiting(3), waiting(1), waiting(9)]);
    i.tick_leaks_in_wait();
    let left: Vec<i32> = i.st.borrow().leaks_in_wait.iter().map(|w| w.ticks).collect();
    assert_eq!(left, vec![1, 2]);
}

/// Behaviour: ticking an empty wait list does nothing. Why: the original loop body never runs on an empty list.
#[test]
fn ticking_empty_wait_list_is_a_no_op() {
    let i = DisasterInstancePipeBurst::new();
    i.tick_leaks_in_wait();
    assert!(i.st.borrow().leaks_in_wait.is_empty());
}

/// Behaviour: every animation tick adds its elapsed time to each active leak. Why: the original adds the tick to the leak's elapsed field before checking the burst time.
#[test]
fn animation_tick_accumulates_elapsed_time() {
    let i = DisasterInstancePipeBurst::new();
    i.leaky_pipes.borrow_mut().extend([leak(1, 1, 0, 1_000_000), leak(2, 2, 50, 1_000_000)]);
    i.do_animation_tick(30);
    i.do_animation_tick(12);
    let e: Vec<u32> = i.leaky_pipes.borrow().iter().map(|p| p.elapsed).collect();
    assert_eq!(e, vec![42, 92]);
}

/// Behaviour: a leak without an effect never bursts, however long it has leaked. Why: the original bursts only when the effect pointer is set and the time has run out.
#[test]
fn leak_without_effect_never_bursts() {
    let i = DisasterInstancePipeBurst::new();
    i.leaky_pipes.borrow_mut().push(leak(4, 5, 0, 10));
    i.do_animation_tick(1_000);
    assert_eq!(i.leaky_pipes.borrow().len(), 1);
}

/// Behaviour: the animation tick also counts down the waiting entries. Why: the original calls `TickLeaksInWait` before it walks the active leaks.
#[test]
fn animation_tick_advances_the_wait_list() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().leaks_in_wait.push(waiting(0));
    i.leaky_pipes.borrow_mut().push(leak(1, 1, 0, 100));
    i.do_animation_tick(1);
    assert_eq!(i.st.borrow().leaks_in_wait[0].ticks, 1);
}

/// Behaviour: stopping a leak at a cell removes that leak only. Why: the original unlinks the first node whose x and z both match.
#[test]
fn stop_leak_removes_only_the_matching_cell() {
    let i = DisasterInstancePipeBurst::new();
    i.leaky_pipes.borrow_mut().extend([leak(1, 2, 0, 1), leak(3, 4, 0, 1), leak(5, 6, 0, 1)]);
    i.stop_leak_at_cell(3, 4);
    let cells: Vec<(i32, i32)> = i.leaky_pipes.borrow().iter().map(|p| (p.x, p.z)).collect();
    assert_eq!(cells, vec![(1, 2), (5, 6)]);
}

/// Behaviour: both coordinates must match for a leak to be stopped. Why: the original compares x and z together, so a matching x alone does nothing.
#[test]
fn stop_leak_needs_both_coordinates() {
    let i = DisasterInstancePipeBurst::new();
    i.leaky_pipes.borrow_mut().push(leak(3, 4, 0, 1));
    i.stop_leak_at_cell(3, 9);
    i.stop_leak_at_cell(9, 4);
    assert_eq!(i.leaky_pipes.borrow().len(), 1);
}

/// Behaviour: stopping a leak in an empty list or at an unknown cell is harmless. Why: the original returns when it reaches the list end without a match.
#[test]
fn stop_leak_on_unknown_cell_is_harmless() {
    let i = DisasterInstancePipeBurst::new();
    i.stop_leak_at_cell(0, 0);
    i.leaky_pipes.borrow_mut().push(leak(1, 1, 0, 1));
    i.stop_leak_at_cell(-1, -1);
    assert_eq!(i.leaky_pipes.borrow().len(), 1);
}

/// Behaviour: with duplicate leaks on one cell only the first is removed per call. Why: the original stops at the first match and unlinks just that node.
#[test]
fn stop_leak_removes_first_duplicate_only() {
    let i = DisasterInstancePipeBurst::new();
    i.leaky_pipes.borrow_mut().extend([leak(2, 2, 10, 1), leak(2, 2, 20, 1)]);
    i.stop_leak_at_cell(2, 2);
    assert_eq!(i.leaky_pipes.borrow().len(), 1);
    assert_eq!(i.leaky_pipes.borrow()[0].elapsed, 20);
}

/// Behaviour: a view-level change to the same level does nothing. Why: the original returns early when the new level equals the stored one.
#[test]
fn same_view_level_is_ignored() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().view_level = 5;
    i.do_view_level_change(5);
    assert_eq!(i.st.borrow().view_level, 5);
}

/// Behaviour: a different view level is stored even with no leaks to refresh. Why: the original stores the level before it walks the leak list.
#[test]
fn new_view_level_is_stored() {
    let i = DisasterInstancePipeBurst::new();
    i.do_view_level_change(3);
    assert_eq!(i.st.borrow().view_level, 3);
}

/// Behaviour: the filter starts with no plumbing simulator and dropping it keeps that. Why: the original constructor zeroes the cached reference and the destructor releases it only when set.
#[test]
fn filter_starts_without_plumbing() {
    let f = WateredPipeFilter::new();
    assert!(f.plumbing.borrow().is_none());
    f.drop_d2();
    assert!(f.plumbing.borrow().is_none());
}

/// Behaviour: shutting down a manager that was never initialised succeeds and leaves no filter. Why: the original Shutdown frees the filter only if present, runs the base shutdown and returns 1.
#[test]
fn manager_shutdown_without_init_succeeds() {
    let m = DisasterManagerPipeBurst::new();
    assert!(m.shutdown());
    assert!(m.filter.borrow().is_none());
}

/// Behaviour: shutdown clears an existing filter and its plumbing reference. Why: the original releases the filter's cached reference, releases the filter and zeroes the slot.
#[test]
fn manager_shutdown_clears_filter() {
    let m = DisasterManagerPipeBurst::new();
    *m.filter.borrow_mut() = Some(WateredPipeFilter::new());
    assert!(m.shutdown());
    assert!(m.filter.borrow().is_none());
}

/// Behaviour: the plain state is `Send + Sync` and starts zeroed with an empty wait list. Why: handles stay outside it, so it can move across threads.
#[test]
fn pipe_burst_state_is_send_sync_with_zeroed_defaults() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PipeBurstState>();
    let i = DisasterInstancePipeBurst::new();
    let st = i.st.borrow();
    assert!(!st.started);
    assert_eq!((st.view_level, st.cells_x, st.cells_z), (0, 0, 0));
    assert!(st.leaks_in_wait.is_empty());
}

/// Behaviour: accessors round-trip and the wait list can be ticked right after being filled. Why: no guard outlives its expression, so the tick may borrow again.
#[test]
fn pipe_burst_state_accessors_round_trip_without_borrow_panics() {
    let i = DisasterInstancePipeBurst::new();
    i.st.borrow_mut().view_level = 3;
    i.st.borrow_mut().cells_x = 64;
    i.st.borrow_mut().leaks_in_wait.push(waiting(0));
    assert_eq!((i.st.borrow().view_level, i.st.borrow().cells_x), (3, 64));
    i.tick_leaks_in_wait();
    assert_eq!(i.st.borrow().leaks_in_wait[0].ticks, 1);
}
