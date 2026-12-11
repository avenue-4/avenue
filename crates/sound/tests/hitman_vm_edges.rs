//! Edge cases and error paths of the `HitMan` track VM (`HitTrackPlayer::do_command` and
//! `handle_timer_callback`) on hand-written bytecode: the per-tick instruction limit and its
//! backstop, the call stack, wrapping arithmetic, the poll-and-wait opcodes, the zero-id and
//! missing-object error messages, and bytecode that runs off its buffer.

#[path = "hitman_common.rs"]
mod common;

use std::rc::Rc;

use common::*;
use sound::hitman::hit_list::HitList;
use sound::hitman::regs;
use sound::hitman::resource::HitPropertySetResource;
use sound::hitman::track::{HitTrackPlayer, INSTRUCTION_HARD_CAP, MAX_INSTRUCTIONS_WITHOUT_WAIT};
use sound::interfaces::*;
use sound::resources;

/// A track whose definition only sets `PARENT = 0`, running `code` from offset 0.
fn track_with(code: &[u8]) -> Rc<HitTrackPlayer> {
    let def = HitPropertySetResource::new_track(resources::key(0x0B8D821A, 0x1234, 0x5678));
    sound::hitman::any::set_u32(&def.property_set(), regs::PARENT.cast_unsigned(), 0);
    let t = HitTrackPlayer::new();
    t.set_track_def(def.property_set());
    t.set_code(Rc::from(code.to_vec().into_boxed_slice()), 0);
    t.set_running_for_test(true);
    t
}

fn loadl(r: u8, v: i32) -> Vec<u8> {
    let mut b = vec![5, r];
    b.extend_from_slice(&v.to_le_bytes());
    b
}

fn op_j(byte: u8, off: u32) -> Vec<u8> {
    let mut b = vec![byte];
    b.extend_from_slice(&off.to_le_bytes());
    b
}

fn run(t: &HitTrackPlayer, n: usize) {
    for _ in 0..n {
        t.do_command();
    }
}

fn reg(t: &HitTrackPlayer, r: i32) -> i32 {
    t.get_register_val(r)
}

/// A flow-error handler that only records the message (it never kills the track).
fn record_only(_t: &Rc<HitTrackPlayer>, m: &str) {
    ERRORS.with(|e| e.borrow_mut().push(m.trim_end().to_string()));
}

/// `n` × `inc r13`, then `wait r14`.
fn incs_then_wait(n: usize) -> Vec<u8> {
    let mut code = Vec::new();
    for _ in 0..n {
        code.extend([47, 13]);
    }
    code.extend([9, 14]);
    code
}

// -- instruction limit ------------------------------------------------------------------------

/// The limit counts instructions already executed in the call: the 101st instruction is still
/// allowed, so 100 instructions plus the wait finish the tick cleanly.
#[test]
fn a_tick_of_exactly_the_limit_raises_nothing() {
    let _env = setup();
    let t = track_with(&incs_then_wait(MAX_INSTRUCTIONS_WITHOUT_WAIT as usize - 1));
    t.set_register_val(14, 5, true);
    t.handle_timer_callback(20);
    assert!(take_errors().is_empty());
    assert!(t.is_running());
    assert_eq!(reg(&t, 13), 100);
    assert_eq!(t.wait_ms(), 5);
}

/// One more instruction and the 102nd (the wait) reports; the default handler kills the track.
#[test]
fn one_past_the_limit_reports_once_and_the_default_handler_kills() {
    let _env = setup();
    let t = track_with(&incs_then_wait(MAX_INSTRUCTIONS_WITHOUT_WAIT as usize));
    t.set_register_val(14, 5, true);
    t.handle_timer_callback(20);
    let e = take_errors();
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].ends_with("Too many instructions executed without wait (infinite loop?)"));
    assert_eq!(reg(&t, 13), 101);
    assert!(!t.is_running());
    // Kill resets the wait the last instruction set.
    assert_eq!(t.wait_ms(), 0);
}

/// The counter starts again on every timer callback: a loop that waits every 61 instructions
/// runs forever without an error.
#[test]
fn the_instruction_counter_restarts_every_tick() {
    let _env = setup();
    let mut code = incs_then_wait(60);
    code.extend(op_j(13, 0));
    let t = track_with(&code);
    t.set_register_val(14, 1, true);
    for _ in 0..10 {
        t.handle_timer_callback(1);
    }
    assert!(take_errors().is_empty());
    assert!(t.is_running());
    assert_eq!(reg(&t, 13), 600);
}

/// With a handler that does not stop the track, a loop that never waits would spin forever:
/// every instruction past the limit reports, and the backstop ends the track.
#[test]
fn a_never_waiting_loop_with_a_non_killing_handler_hits_the_backstop() {
    let env = setup();
    env.hm.set_track_flow_error_handler(record_only);
    // 0: inc r13 ; 2: jump 0
    let mut code = vec![47, 13];
    code.extend(op_j(13, 0));
    let t = track_with(&code);
    t.handle_timer_callback(20);
    let e = take_errors();
    assert_eq!(e.len(), (INSTRUCTION_HARD_CAP - MAX_INSTRUCTIONS_WITHOUT_WAIT + 1) as usize);
    assert!(e.iter().all(|m| m.starts_with("Too many instructions")));
    assert!(!t.is_running());
    // INSTRUCTION_HARD_CAP + 1 instructions ran, alternating inc / jump from an inc.
    assert_eq!(reg(&t, 13), (i32::try_from(INSTRUCTION_HARD_CAP).unwrap() + 2) / 2);
    // The next tick has nothing left to run.
    t.handle_timer_callback(20);
    assert!(take_errors().is_empty());
}

/// A paused track executes nothing on its timer callback.
#[test]
fn a_paused_track_runs_nothing() {
    let _env = setup();
    let t = track_with(&[47, 13, 12]);
    SndInterface::pause(t.as_ref(), true);
    t.handle_timer_callback(20);
    assert_eq!(reg(&t, 13), 0);
    assert_eq!(t.pc_offset(), Some(0));
    SndInterface::unpause(t.as_ref());
    assert_eq!(reg(&t, 13), 1, "unpause runs the timer callback once");
    assert!(!t.is_running());
}

/// A negative wait is consumed in one tick: `w - w` with `w < dt`.
#[test]
fn a_negative_wait_lasts_one_tick() {
    let _env = setup();
    let mut code = vec![9, 14]; // wait r14
    code.extend([47, 13, 12]); // inc r13 ; end
    let t = track_with(&code);
    t.set_register_val(14, -5, true);
    t.handle_timer_callback(20);
    assert_eq!((t.wait_ms(), reg(&t, 13)), (-5, 0));
    t.handle_timer_callback(20);
    assert_eq!(reg(&t, 13), 1);
    assert!(!t.is_running());
}

// -- control flow ---------------------------------------------------------------------------

/// Bytes past the end of the bytecode read as 0, an illegal opcode: running off the end of the
/// code raises an error instead of reading out of bounds.
#[test]
fn running_off_the_end_of_the_code_is_an_illegal_instruction() {
    let _env = setup();
    let t = track_with(&[47, 13]);
    t.handle_timer_callback(20);
    let e = take_errors();
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].ends_with("Illegal Instruction"));
    assert_eq!(reg(&t, 13), 1);
    assert!(!t.is_running());
}

/// A jump far past the buffer lands on zero bytes too.
#[test]
fn a_jump_far_outside_the_code_is_an_illegal_instruction() {
    let _env = setup();
    let t = track_with(&op_j(13, 0x7FFF_FFF0));
    t.do_command();
    assert_eq!(t.pc_offset(), Some(0x7FFF_FFF0));
    t.do_command();
    let e = take_errors();
    assert!(e.iter().any(|m| m.ends_with("Illegal Instruction")), "{e:?}");
}

/// `loop` with the mark cleared and `call` of an unknown entry point both leave no pc: the next
/// fetch reads 0 and raises an illegal instruction.
#[test]
fn a_missing_jump_target_is_an_illegal_instruction() {
    let _env = setup();
    let t = track_with(&op_j(10, 0xDEAD_BEEF)); // call entry point 0xDEADBEEF
    t.do_command();
    assert_eq!(t.pc_offset(), None);
    assert_eq!(t.call_depth(), 1, "the return address was pushed before the lookup");
    t.do_command();
    let e = take_errors();
    assert!(e.iter().any(|m| m.ends_with("Illegal Instruction")), "{e:?}");
    // The kill cleared the call stack.
    assert_eq!(t.call_depth(), 0);
}

/// Nested calls unwind in order: 0 call 12 → 12 call 20 → 20..22 return → 17..19 return → 5.
#[test]
fn nested_calls_return_in_order() {
    let _env = setup();
    let mut code = op_j(7, 12); // 0: call 12
    code.extend([47, 13, 12]); // 5: inc r13 ; 7: end
    code.extend([0, 0, 0, 0]); // 8..11: pad
    code.extend(op_j(7, 20)); // 12: call 20
    code.extend([47, 14, 8]); // 17: inc r14 ; 19: return
    code.extend([47, 15, 8]); // 20: inc r15 ; 22: return
    let t = track_with(&code);
    t.do_command();
    t.do_command();
    assert_eq!((t.pc_offset(), t.call_depth()), (Some(20), 2));
    run(&t, 2);
    assert_eq!((t.pc_offset(), t.call_depth()), (Some(17), 1));
    run(&t, 2);
    assert_eq!((t.pc_offset(), t.call_depth()), (Some(5), 0));
    run(&t, 2);
    assert!(!t.is_running());
    assert_eq!((reg(&t, 13), reg(&t, 14), reg(&t, 15)), (1, 1, 1));
    assert!(take_errors().is_empty());
}

/// The no-operation bytes 15, 29, 30, 93 and 94 advance pc by one and touch nothing.
#[test]
fn no_op_opcodes_only_advance_pc() {
    let _env = setup();
    let t = track_with(&[15, 29, 30, 93, 94, 12]);
    t.set_register_val(13, 42, true);
    for k in 1..=5 {
        t.do_command();
        assert_eq!(t.pc_offset(), Some(k));
    }
    assert_eq!(reg(&t, 13), 42);
    assert!(t.is_running());
    assert!(take_errors().is_empty());
}

// -- arithmetic and logic -------------------------------------------------------------------

/// Overflow wraps (two's complement) in every arithmetic opcode instead of trapping.
#[test]
fn arithmetic_wraps_instead_of_trapping() {
    let _env = setup();
    let cases: [(u8, i32, i32, i32); 7] = [
        (16, i32::MAX, 1, i32::MIN),  // add
        (17, i32::MIN, 1, i32::MAX),  // sub
        (19, i32::MAX, 2, -2),        // mul
        (18, i32::MIN, -1, i32::MIN), // div
        (18, -7, 2, -3),              // div truncates toward zero
        (18, 7, -2, -3),              // div truncates toward zero
        (18, i32::MIN, 0, 0),         // div by zero gives 0
    ];
    for (byte, a, b, want) in cases {
        let mut code = loadl(13, a);
        code.extend(loadl(14, b));
        code.extend([byte, 13, 14]);
        let t = track_with(&code);
        run(&t, 3);
        assert_eq!(reg(&t, 13), want, "byte {byte}: {a}, {b}");
    }
    // inc / dec / abs at the extremes
    for (byte, a, want) in [(47u8, i32::MAX, i32::MIN), (48, i32::MIN, i32::MAX), (25, i32::MIN, i32::MIN)] {
        let mut code = loadl(13, a);
        code.extend([byte, 13]);
        let t = track_with(&code);
        run(&t, 2);
        assert_eq!(reg(&t, 13), want, "byte {byte}: {a}");
    }
    assert!(take_errors().is_empty());
}

/// `less` (byte 21) and `greater` (bytes 22 and 40) write a boolean into the first register.
#[test]
fn less_and_greater_write_booleans() {
    let _env = setup();
    for (byte, a, b, want) in [
        (21u8, 3, 5, 1),
        (21, 5, 3, 0),
        (21, 4, 4, 0),
        (22, 5, 3, 1),
        (22, 3, 5, 0),
        (22, 4, 4, 0),
        (40, 5, 3, 1),
        (40, -1, 0, 0),
    ] {
        let mut code = loadl(13, a);
        code.extend(loadl(14, b));
        code.extend([byte, 13, 14]);
        let t = track_with(&code);
        run(&t, 3);
        assert_eq!(reg(&t, 13), want, "byte {byte}: {a} vs {b}");
        assert_eq!(reg(&t, 14), b, "the second register is untouched");
    }
}

/// `set` exists twice (bytes 6 and 74): reg[a] = reg[b].
#[test]
fn both_set_opcodes_copy_a_register() {
    let _env = setup();
    let t = track_with(&[6, 13, 14, 74, 15, 13]);
    t.set_register_val(14, -77, true);
    run(&t, 2);
    assert_eq!((reg(&t, 13), reg(&t, 15)), (-77, -77));
    // `set target local` (byte 76) is a local set as well.
    let t = track_with(&[76, 13, 14]);
    t.set_register_val(14, 9, true);
    t.do_command();
    assert_eq!(reg(&t, 13), 9);
    assert!(take_errors().is_empty());
}

/// `random` (byte 24) with equal bounds returns the bound without drawing a value.
#[test]
fn random_with_equal_bounds_returns_the_bound() {
    let env = setup();
    env.hm.seed_random(3);
    let mut code = loadl(14, 17);
    code.extend(loadl(15, 17));
    code.extend([24, 13, 14, 15]);
    let t = track_with(&code);
    run(&t, 3);
    assert_eq!(reg(&t, 13), 17);
}

// -- polls ------------------------------------------------------------------------------------

/// Every "wait while" opcode re-runs itself every 2 ms while its condition holds, and falls
/// through (pc + 3, no wait) otherwise.
#[test]
fn every_poll_opcode_waits_exactly_while_its_condition_holds() {
    let _env = setup();
    let cases: [(u8, i32, i32, bool); 14] = [
        (77, 1, 2, true), // while !=
        (77, 2, 2, false),
        (78, 2, 2, true), // while ==
        (78, 1, 2, false),
        (79, 1, 2, true), // while <=
        (79, 2, 2, true),
        (79, 3, 2, false),
        (80, 3, 2, true), // while >=
        (80, 2, 2, true),
        (80, 1, 2, false),
        (81, 1, 2, true), // while <
        (81, 2, 2, false),
        (82, 3, 2, true), // while >
        (82, 2, 2, false),
    ];
    for (byte, a, b, waits) in cases {
        let t = track_with(&[byte, 13, 14, 12]);
        t.set_register_val(13, a, true);
        t.set_register_val(14, b, true);
        t.do_command();
        let want = if waits { (Some(0), 2) } else { (Some(3), 0) };
        assert_eq!((t.pc_offset(), t.wait_ms()), want, "byte {byte}: {a} vs {b}");
    }
}

// -- stop / kill ------------------------------------------------------------------------------

/// `stop` (byte 27) on a track without a patch kills it; `stop if zero` (byte 28) only when the
/// register is 0.
#[test]
fn stop_opcodes() {
    let _env = setup();
    let t = track_with(&[27, 12]);
    t.do_command();
    assert!(!t.is_running());
    let t = track_with(&[28, 13, 28, 14, 12]);
    t.set_register_val(13, 1, true);
    t.do_command();
    assert!(t.is_running(), "non-zero register: keeps running");
    t.do_command();
    assert!(!t.is_running(), "zero register: stopped");
    assert!(take_errors().is_empty());
}

/// `kill` (byte 51) with id 0 kills the track itself; another id only kills other tracks with
/// that definition.
#[test]
fn kill_opcode_with_id_zero_kills_itself() {
    let _env = setup();
    let t = track_with(&[51, 13, 12]);
    t.do_command();
    assert!(!t.is_running());
    let t = track_with(&[51, 13, 12]);
    t.set_register_val(13, 0x1234_5678, true);
    t.do_command();
    assert!(t.is_running());
    // `stop tracks` (byte 90) with id 0 does nothing at all.
    let t = track_with(&[90, 13, 12]);
    t.do_command();
    assert!(t.is_running());
    assert_eq!(t.pc_offset(), Some(2));
    assert!(take_errors().is_empty());
}

// -- error messages ---------------------------------------------------------------------------

/// Opcodes whose operand must name something raise their own message when it is 0 or missing.
#[test]
fn zero_ids_and_missing_objects_raise_their_messages() {
    let env = setup();
    env.hm.set_track_flow_error_handler(record_only);
    let cases: [(&[u8], &str); 7] = [
        (&[50, 13], "Attempt to playtrack 0"),
        (&[70, 13], "kTrackCmdSeqGroupKill: No group ID"),
        (&[71, 13], "kTrackCmdSeqGroupKill: No group ID"),
        (&[73, 13, 14], "Illegal sequence group ID"),
        (&[72, 13, 14, 15], "App data request has no game object id"),
        (&[89, 13, 14, 15], "App data request has no game object id"),
        (&[88, 13, 14], "Track threw an exception (throw instruction)"),
    ];
    for (code, msg) in cases {
        let t = track_with(code);
        t.do_command();
        let e = take_errors();
        assert_eq!(e, vec![msg.to_string()], "code {code:?}");
        assert!(t.is_running(), "the recording handler does not kill");
    }
}

/// An illegal second register operand reports and reads register 1 (legacy 1 = `PLAY_ARG2`).
#[test]
fn an_illegal_second_operand_reads_register_1() {
    let env = setup();
    env.hm.set_track_flow_error_handler(record_only);
    let t = track_with(&[16, 13, 200]); // add r13, r200
    t.set_register_val(13, 2, true);
    t.set_register_val(regs::PLAY_ARG2, 5, true);
    t.do_command();
    assert_eq!(take_errors(), vec!["Illegal Register Id".to_string()]);
    assert_eq!(reg(&t, 13), 7);
    assert_eq!(t.pc_offset(), Some(3));
}

/// Selecting a hit list id that `HitMan` does not know reports "Undefined Hit List".
#[test]
fn selecting_an_unknown_hit_list_is_undefined() {
    let env = setup();
    env.hm.set_track_flow_error_handler(record_only);
    let t = track_with(&[68, 13]);
    t.set_register_val(13, 999, true);
    t.do_command();
    assert_eq!(take_errors(), vec!["Undefined Hit List".to_string()]);
    assert!(t.current_hit_list().is_none());
}

/// Indexing (byte 95) reports a missing or empty list; a negative index reads 0.
#[test]
fn hit_list_index_errors_and_negative_index() {
    let env = setup();
    env.hm.set_track_flow_error_handler(record_only);
    let t = track_with(&[95, 13, 14]);
    t.do_command();
    assert_eq!(take_errors(), vec!["HitList is NULL".to_string()]);
    // `set_hit_list` gives the definition's list; `[68, r16 = 0]` selects it.
    let t = track_with(&[68, 16, 95, 13, 14]);
    t.set_hit_list(Some(HitList::new()));
    run(&t, 2);
    assert_eq!(take_errors(), vec!["Attempt to index empty hitlist".to_string()]);
    let l = HitList::new();
    l.add(11);
    l.add(22);
    let t = track_with(&[68, 16, 95, 13, 14]);
    t.set_hit_list(Some(l));
    t.set_register_val(13, 5, true);
    t.set_register_val(14, -1, true);
    run(&t, 2);
    assert!(take_errors().is_empty());
    assert_eq!(reg(&t, 13), 0, "index 0xFFFFFFFF is past both lists");
}

/// Remove (36), remove all (37) and set criterion (38) edit the list; without a list they are
/// silent no-ops.
#[test]
fn hit_list_edit_opcodes() {
    let _env = setup();
    let t = track_with(&[36, 13, 37, 38, 13]);
    t.set_register_val(13, 4, true);
    run(&t, 3);
    assert!(take_errors().is_empty());
    assert_eq!(t.pc_offset(), Some(5));

    let l = HitList::new();
    for v in [1, 4, 2, 4] {
        l.add(v);
    }
    let t = track_with(&[68, 16, 36, 13, 38, 14, 37]);
    t.set_hit_list(Some(l.clone()));
    t.set_register_val(13, 4, true);
    t.set_register_val(14, 9, true);
    run(&t, 2);
    assert_eq!(l.lists().0, vec![1, 2], "every occurrence removed");
    t.do_command();
    assert_eq!(l.threshold(), 9);
    t.do_command();
    assert_eq!(l.num_items(), 0);
    assert_eq!(l.threshold(), 9, "remove all keeps the criterion");
}

/// Writing through a missing target (byte 75), setting a patch register (91) and playing the
/// patch (92) without a patch do nothing and raise nothing.
#[test]
fn opcodes_on_a_missing_target_or_patch_are_no_ops() {
    let _env = setup();
    let t = track_with(&[75, 13, 14, 91, 13, 14, 92, 12]);
    t.set_register_val(14, 3, true);
    t.do_command();
    assert_eq!(t.pc_offset(), Some(3));
    t.do_command();
    assert_eq!(t.pc_offset(), Some(6));
    t.do_command();
    assert_eq!(t.pc_offset(), Some(7));
    assert_eq!(reg(&t, 13), 0);
    assert!(take_errors().is_empty());
    assert!(t.is_running());
}

// -- fades --------------------------------------------------------------------------------------

/// A fade with rate 0 switches itself off and leaves the faded register where it was.
#[test]
fn a_zero_rate_fade_stops_without_moving() {
    let _env = setup();
    let t = track_with(&[9, 13]);
    t.set_register_val(13, 1000, true);
    t.set_register_val(regs::FADE_REGISTER, 5000, true);
    t.set_register_val(5000, 100, true);
    t.set_register_val(regs::FADE_TARGET, 300, true);
    t.set_register_val(regs::FADE_RATE, 0, true);
    t.set_register_val(regs::FADE_ACTIVE, 1, true);
    t.handle_timer_callback(20);
    assert_eq!(reg(&t, 5000), 100);
    assert_eq!(reg(&t, regs::FADE_ACTIVE), 0);
}

/// A zero-length tick moves a fade by nothing.
#[test]
fn a_zero_dt_tick_does_not_move_a_fade() {
    let _env = setup();
    let t = track_with(&[9, 13]);
    t.set_register_val(13, 1000, true);
    t.set_register_val(regs::FADE_REGISTER, 5000, true);
    t.set_register_val(5000, 100, true);
    t.set_register_val(regs::FADE_TARGET, 300, true);
    t.set_register_val(regs::FADE_RATE, 1000, true);
    t.set_register_val(regs::FADE_ACTIVE, 1, true);
    t.handle_timer_callback(0);
    assert_eq!(reg(&t, 5000), 100);
    assert_eq!(reg(&t, regs::FADE_ACTIVE), 1);
}
