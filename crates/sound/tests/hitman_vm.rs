//! Opcode semantics of `cHitTrackPlayer::DoCommand` on hand-written bytecode.

#[path = "hitman_common.rs"]
mod common;

use std::rc::Rc;

use common::*;
use framework::cast::*;
use sound::hitman::regs;
use sound::hitman::resource::HitPropertySetResource;
use sound::hitman::track::HitTrackPlayer;
use sound::interfaces::*;
use sound::resources;

/// A track whose definition only sets `PARENT = 0`, running `code` from 0.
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

#[test]
fn arithmetic_and_logic() {
    let _env = setup();
    // r13..r15 are not legacy-mapped (table entries 0), so they are plain ids.
    let mut code = Vec::new();
    code.extend(loadl(13, 7));
    code.extend(loadl(14, 3));
    code.extend([16, 13, 14]); // add → 10
    code.extend([17, 13, 14]); // sub → 7
    code.extend([19, 13, 14]); // mul → 21
    code.extend([18, 13, 14]); // div → 7
    code.extend([47, 13]); // inc → 8
    code.extend([48, 13]); // dec → 7
    code.extend([42, 13, 14]); // or 7|3 → 7
    code.extend([44, 13, 14]); // xor 7^3 → 4
    let t = track_with(&code);
    run(&t, 2);
    assert_eq!((reg(&t, 13), reg(&t, 14)), (7, 3));
    let expect = [10, 7, 21, 7, 8, 7, 7, 4];
    for e in expect {
        t.do_command();
        assert_eq!(reg(&t, 13), e);
    }
    assert!(take_errors().is_empty());
}

#[test]
fn unary_and_boolean_ops() {
    let _env = setup();
    let mut code = Vec::new();
    code.extend(loadl(13, -5));
    code.extend([25, 13]); // abs → 5
    code.extend([23, 13]); // not → 0
    code.extend([23, 13]); // not → 1
    code.extend(loadl(14, 0));
    code.extend([41, 13, 14]); // nand(1, 0) → 1
    code.extend([43, 13, 14]); // nor(1, 0) → 0
    code.extend([43, 13, 14]); // nor(0, 0) → 1
    code.extend(loadl(15, 100));
    code.extend([45, 15]);
    code.extend(50i32.to_le_bytes()); // min → 50
    code.extend([46, 15]);
    code.extend(70i32.to_le_bytes()); // max → 70
    let t = track_with(&code);
    t.do_command();
    for e in [5, 0, 1] {
        t.do_command();
        assert_eq!(reg(&t, 13), e);
    }
    t.do_command();
    for e in [1, 0, 1] {
        t.do_command();
        assert_eq!(reg(&t, 13), e);
    }
    t.do_command();
    t.do_command();
    assert_eq!(reg(&t, 15), 50);
    t.do_command();
    assert_eq!(reg(&t, 15), 70);
}

#[test]
fn division_by_zero_gives_zero() {
    let _env = setup();
    let mut code = loadl(13, 9);
    code.extend([18, 13, 14]); // r14 unset = 0
    let t = track_with(&code);
    run(&t, 2);
    assert_eq!(reg(&t, 13), 0);
}

#[test]
fn compare_and_branches() {
    let _env = setup();
    // 0: loadl r13, 5 ; 6: loadl r14, 9 ; 12: cmp r13, r14 ; 15: blt 26 ;
    // 20: loadl r15, 1 (skipped) ; 26: loadl r15, 2
    let mut code = Vec::new();
    code.extend(loadl(13, 5));
    code.extend(loadl(14, 9));
    code.extend([20, 13, 14]);
    code.extend(op_j(65, 26));
    code.extend(loadl(15, 1));
    code.extend(loadl(15, 2));
    let t = track_with(&code);
    run(&t, 3);
    assert_eq!(t.flags(), (false, false, true));
    t.do_command();
    assert_eq!(t.pc_offset(), Some(26));
    t.do_command();
    assert_eq!(reg(&t, 15), 2);
    // SetRegisterVal itself sets the flags from the value written.
    assert_eq!(t.flags(), (false, true, false));
}

#[test]
fn branch_conditions() {
    let _env = setup();
    // flags (zero, greater, less) → taken for beq bne bgt blt bge ble
    let cases = [
        ((true, false, false), [true, false, false, false, true, true]),
        ((false, true, false), [false, true, true, false, true, false]),
        ((false, false, true), [false, true, false, true, false, true]),
    ];
    for ((z, g, l), taken) in cases {
        for (k, byte) in [62u8, 63, 64, 65, 66, 67].iter().enumerate() {
            let mut code = Vec::new();
            // test r13 with a value giving the flags, then the branch
            let v = if z {
                0
            } else if g {
                4
            } else {
                -4
            };
            code.extend(loadl(13, v));
            code.extend([14, 13]);
            code.extend(op_j(*byte, 100));
            let t = track_with(&code);
            run(&t, 3);
            assert_eq!(t.flags(), (z, g, l));
            assert_eq!(t.pc_offset() == Some(100), taken[k], "byte {byte} flags {:?}", (z, g, l));
        }
    }
}

#[test]
fn range_compare_flags() {
    let _env = setup();
    let mut code = Vec::new();
    code.extend(loadl(13, 5));
    code.extend(loadl(14, 1));
    code.extend(loadl(15, 9));
    code.extend([85, 13, 14, 15]);
    let t = track_with(&code);
    run(&t, 4);
    // less = a > b, greater = a < c, zero = a > c || a < b
    assert_eq!(t.flags(), (false, true, true));
}

#[test]
fn waits_and_polls() {
    let env = setup();
    let mut code = Vec::new();
    code.extend(loadl(13, 50));
    code.extend([9, 13]); // wait r13 (50 ms)
    code.extend(loadl(14, 1));
    code.extend([79, 14, 15]); // wait while r14 <= r15 (until r14 > r15)
    code.extend(loadl(15, 2));
    code.push(12); // end
    let t = track_with(&code);
    let _ = &env;
    t.handle_timer_callback(0);
    assert_eq!(t.wait_ms(), 50);
    assert_eq!(t.pc_offset(), Some(8));
    t.handle_timer_callback(20);
    assert_eq!(t.wait_ms(), 30);
    t.handle_timer_callback(30);
    // wait reached 0: loadl r14, 1, then wait_gt 1 > 0 passes, loadl r15 2, end
    assert!(!t.is_running());
    assert_eq!(reg(&t, 15), 2);

    // A poll that does not pass: pc goes back 3 bytes, wait 2 ms.
    let mut code = Vec::new();
    code.extend([77, 13, 14]); // wait until r13 == r14
    code.push(12); // end
    let t = track_with(&code);
    t.set_register_val(13, 1, true);
    t.handle_timer_callback(0);
    assert_eq!((t.pc_offset(), t.wait_ms()), (Some(0), 2));
    t.handle_timer_callback(1);
    assert_eq!(t.wait_ms(), 1);
    t.set_register_val(14, 1, true);
    t.handle_timer_callback(5);
    assert!(!t.is_running());
    assert!(take_errors().is_empty());
}

#[test]
fn illegal_register_id_kills_and_uses_register_1() {
    let _env = setup();
    let mut code = Vec::new();
    code.extend([5, 75]); // loadl r75 (illegal) → r1, imm read from the reset pc
    code.extend(7i32.to_le_bytes());
    let t = track_with(&code);
    t.do_command();
    let e = take_errors();
    assert_eq!(e.len(), 1);
    assert!(e[0].ends_with("Illegal Register Id"), "{e:?}");
    // The default handler killed the track: pc back to start, not running.
    assert!(!t.is_running());
    // r1 = legacy 1 = PLAY_ARG2; the immediate came from offset 0 after the
    // kill reset pc (bytes 05 4b 07 00 → 0x00074b05).
    assert_eq!(reg(&t, regs::PLAY_ARG2), 0x0007_4b05);
}

#[test]
fn illegal_instruction() {
    let _env = setup();
    for byte in [0u8, 26, 52, 61, 98, 255] {
        let t = track_with(&[byte, 12]);
        t.do_command();
        let e = take_errors();
        assert_eq!(e.len(), 1, "byte {byte}");
        assert!(e[0].ends_with("Illegal Instruction"));
    }
}

#[test]
fn instruction_limit_per_tick() {
    let _env = setup();
    // 0: inc r13 ; 2: jump 0 — never waits.
    let mut code = vec![47, 13];
    code.extend(op_j(13, 0));
    let t = track_with(&code);
    t.handle_timer_callback(20);
    let e = take_errors();
    assert_eq!(e.len(), 1);
    assert!(e[0].contains("Too many instructions executed without wait"));
    // The error fires after the 102nd instruction (counter 101 before the
    // increment); 51 of the 102 were `inc`.
    assert_eq!(reg(&t, 13), 51);
    assert!(!t.is_running());
}

#[test]
fn instruction_limit_with_a_handler_that_does_not_kill() {
    let env = setup();
    fn count_only(_t: &Rc<HitTrackPlayer>, m: &str) {
        ERRORS.with(|e| e.borrow_mut().push(m.to_string()));
    }
    env.hm.set_track_flow_error_handler(count_only);
    // 103 × inc r13, then wait r14 (r14 = 7 is set below).
    let mut code = Vec::new();
    for _ in 0..103 {
        code.extend([47, 13]);
    }
    code.extend([9, 14]);
    let t = track_with(&code);
    t.set_register_val(14, 7, true);
    t.handle_timer_callback(20);
    // instructions 102, 103 and 104 (the wait) each report.
    assert_eq!(take_errors().len(), 3);
    assert_eq!(reg(&t, 13), 103);
    assert_eq!(t.wait_ms(), 7);
}

#[test]
fn call_return_mark_loop_end() {
    let _env = setup();
    // 0: call 9 ; 5: inc r13 ; 7: end ; 8: (pad) ; 9: inc r14 ; 11: return
    let mut code = op_j(7, 9);
    code.extend([47, 13, 12, 0, 47, 14, 8]);
    let t = track_with(&code);
    t.do_command();
    assert_eq!((t.pc_offset(), t.call_depth()), (Some(9), 1));
    run(&t, 2);
    assert_eq!((t.pc_offset(), t.call_depth()), (Some(5), 0));
    run(&t, 2);
    assert!(!t.is_running());
    assert_eq!((reg(&t, 13), reg(&t, 14)), (1, 1));

    // return with an empty stack ends the track
    let t = track_with(&[8]);
    t.do_command();
    assert!(!t.is_running());

    // mark / loop
    let t = track_with(&[33, 47, 13, 32]);
    run(&t, 3);
    assert_eq!((t.pc_offset(), reg(&t, 13)), (Some(1), 1));
    run(&t, 2);
    assert_eq!((t.pc_offset(), reg(&t, 13)), (Some(1), 2));
}

#[test]
fn set_direct_indirect_and_loads() {
    let _env = setup();
    let mut code = Vec::new();
    code.extend([4, 13, 200]); // loadb r13, 200
    code.extend(loadl(14, 13)); // r14 = 13
    code.extend([31, 15, 14]); // r15 = reg[reg[14]] = reg[13] = 200
    code.push(96);
    code.extend(1000i32.to_le_bytes());
    code.extend(15i32.to_le_bytes()); // p1000 = reg[15]
    code.push(97);
    code.extend(1001i32.to_le_bytes());
    code.extend(14i32.to_le_bytes()); // p1001 = reg[reg[14]] = 200
    let t = track_with(&code);
    run(&t, 5);
    assert_eq!(reg(&t, 13), 200);
    assert_eq!(reg(&t, 15), 200);
    assert_eq!(reg(&t, 1000), 200);
    assert_eq!(reg(&t, 1001), 200);
}

#[test]
fn registers_legacy_flags_and_types() {
    let _env = setup();
    let t = track_with(&[12]);
    // legacy 21 = volume
    t.set_register_val(21, 300, true);
    assert_eq!(reg(&t, regs::VOLUME), 300);
    assert_eq!(t.get_volume(), 300);
    // a float register is not seen by GetRegisterVal (CopyFrom type check)
    t.set_register_float(4000, 2.5, true);
    assert_eq!(reg(&t, 4000), 0);
    assert_eq!(t.get_register_float(4000), 2.5);
    // HasRegisterVal: local set or definition only
    assert!(t.has_register_val(4000));
    assert!(!t.has_register_val(4001));
}

#[test]
fn fade_moves_toward_target() {
    let _env = setup();
    let t = track_with(&[9, 13]); // wait r13 (= 0 → keeps executing … then 0)
    t.set_register_val(13, 1000, true);
    t.set_register_val(regs::FADE_REGISTER, 5000, true);
    t.set_register_val(5000, 100, true);
    t.set_register_val(regs::FADE_TARGET, 300, true);
    t.set_register_val(regs::FADE_RATE, 1000, true); // per second
    t.set_register_val(regs::FADE_ACTIVE, 1, true);
    t.handle_timer_callback(20);
    assert_eq!(reg(&t, 5000), 120);
    for _ in 0..9 {
        t.handle_timer_callback(20);
    }
    // Landing exactly on the target does not end the fade (only passing it
    // does): the next tick steps back, clamps to the target and stops.
    assert_eq!(reg(&t, 5000), 300);
    assert_eq!(reg(&t, regs::FADE_ACTIVE), 1);
    t.handle_timer_callback(20);
    assert_eq!(reg(&t, 5000), 300);
    assert_eq!(reg(&t, regs::FADE_ACTIVE), 0);
    // a negative rate still moves toward the target
    t.set_register_val(regs::FADE_TARGET, 0, true);
    t.set_register_val(regs::FADE_RATE, -10000, true);
    t.set_register_val(regs::FADE_ACTIVE, 1, true);
    t.handle_timer_callback(20);
    assert_eq!(reg(&t, 5000), 100);
}

#[test]
fn random_opcode_range() {
    let env = setup();
    env.hm.seed_random(1);
    let mut code = Vec::new();
    code.extend(loadl(14, 10));
    code.extend(loadl(15, 20));
    for _ in 0..50 {
        code.extend([24, 13, 14, 15]); // r13 = Random in [10, 20)
    }
    let t = track_with(&code);
    run(&t, 2);
    for _ in 0..50 {
        t.do_command();
        let v = reg(&t, 13);
        assert!((10..20).contains(&v), "{v}");
    }
}

#[test]
fn hit_list_opcodes() {
    let _env = setup();
    let mut code = Vec::new();
    code.extend([68, 16]); // r16 = 0 → the definition's hit list
    code.extend(loadl(13, 5));
    code.extend([35, 13]); // list.Add(5)
    code.extend(loadl(13, 6));
    code.extend([35, 13]); // list.Add(6)
    code.extend([39, 14]); // r14 = Choose()
    code.extend(loadl(15, 9));
    code.extend([95, 13, 15]); // r13 = list[min(9, n-1)]
    let t = track_with(&code);
    let l = sound::hitman::hit_list::HitList::new();
    t.set_hit_list(Some(l.clone()));
    run(&t, 8);
    assert!(take_errors().is_empty());
    assert_eq!(l.num_items(), 2);
    assert!([5, 6].contains(&reg(&t, 14)));
    // threshold (2 >> 1) = 1: unused = [other], recent = [chosen]; index 1 is
    // the first of recent.
    assert_eq!(reg(&t, 13), reg(&t, 14));
    // empty list
    let t2 = track_with(&[68, 16, 39, 14]);
    t2.set_hit_list(Some(sound::hitman::hit_list::HitList::new()));
    run(&t2, 2);
    let e = take_errors();
    assert!(e.iter().any(|m| m.ends_with("Attempt to choose from empty hitlist")), "{e:?}");
    // no list at all
    let t3 = track_with(&[39, 14]);
    t3.do_command();
    let e = take_errors();
    assert!(e.iter().any(|m| m.ends_with("HitList is NULL")), "{e:?}");
}

#[test]
fn track_lifetime_self_reference() {
    let _env = setup();
    let before = sound::hitman::track::num_sound_objects();
    {
        let t = track_with(&[12]);
        let w = Rc::downgrade(&t);
        drop(t);
        // running: the track holds itself
        let t = w.upgrade().expect("alive while running");
        t.do_command();
        drop(t);
        assert!(w.upgrade().is_none(), "end released the self reference");
    }
    assert_eq!(sound::hitman::track::num_sound_objects(), before);
}

#[test]
fn set_global_local_and_property_cache_quirk() {
    let env = setup();
    sound::gzsound::director::post_app_init(); // global property cache instance
    let pc = env.sys.get_snd_property_cache().unwrap();
    pc.set_global_property_u32(777, 42);
    let mut code = vec![87, 13];
    code.extend(777i32.to_le_bytes()); // r13 = global 777
    code.extend([86, 14, 13]); // global reg[14] = reg[13]
    let t = track_with(&code);
    t.set_register_val(14, 778, true);
    t.do_command();
    assert_eq!(reg(&t, 13), 42);
    assert!(take_errors().is_empty());
    t.do_command();
    // SetGlobalProperty(u32, u32) returns the result of the overload that takes a generic value. The write succeeds, so no flow error is raised.
    let e = take_errors();
    assert!(e.is_empty(), "{e:?}");
    assert_eq!(pc.get_global_property_u32(778), Some(42));
}

#[test]
fn hit_list_choose_two_lists() {
    let env = setup();
    env.hm.seed_random(7);
    let l = sound::hitman::hit_list::HitList::new();
    for v in 1..=6 {
        l.add(v);
    }
    assert_eq!(l.threshold(), 3);
    let mut seen = Vec::new();
    for _ in 0..12 {
        let v = l.choose();
        // the last `threshold` picks never repeat
        let tail: Vec<i32> = seen.iter().rev().take(3).copied().collect();
        assert!(!tail.contains(&v), "{v} repeated within {tail:?}");
        seen.push(v);
        let (u, r) = l.lists();
        assert_eq!(u.len() + r.len(), 6);
        assert!(r.len().trunc::<i32>() <= l.threshold());
    }
    // unused empty: the front of recent rotates
    let l = sound::hitman::hit_list::HitList::new();
    l.set_criterion(10);
    l.add(1);
    l.add(2);
    assert_eq!(l.choose() + l.choose(), 3);
    let (u, r) = l.lists();
    assert!(u.is_empty());
    let first = r[0];
    assert_eq!(l.choose(), first);
    assert_eq!(l.lists().1.last(), Some(&first));
}

#[test]
fn add_source_never_inserts() {
    // Adding a source only reaches the insertion when its id is already in the set, so the set stays empty.
    let _env = setup();
    let t = track_with(&[12]);
    assert!(t.add_source(5));
    assert!(t.source_list().is_empty());
    assert!(!t.remove_source(5));
    assert!(t.remove_all_sources());
    assert!(t.source_list().is_empty());
}
