use super::*;
use crate::mac::IID_IDIRECTSOUND3DBUFFER;
use crate::mac::dsound_mac::direct_sound_create;

fn setup() -> (Snd, SndPtr, SndPtr, SndPtr, SndPtr) {
    let mut s = Snd::new();
    let t = s.alloc(0x100, "locals");
    direct_sound_create(&mut s, 0, t, 0);
    let ds = s.r64(t);
    let w = s.alloc(18, "wfx");
    s.w16(w + 2, 1);
    s.w32(w + 4, 8000);
    s.w16(w + 14, 16);
    let d = s.alloc(0x28, "desc");
    s.w32(d + 8, 8000);
    s.w64(d + 0x10, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    IDirectSoundBufferMac::query_interface(&mut s, b, IID_IDIRECTSOUND3DBUFFER, t);
    let b3 = s.r64(t);
    let l = s.r64(ds + 0x18);
    (s, ds, b, b3, l)
}

#[test]
fn xz_angle_quadrants_and_degenerate() {
    assert_eq!(get_xz_angle([0.0, 0.0, 0.0]), 0.0);
    assert_eq!(get_xz_angle([1.0, 0.0, 0.0]), 0.0, "z = 0");
    assert_eq!(get_xz_angle([0.0, 0.0, 1.0]), 0.0, "x = 0");
    let a = x86_libm::atanf(1.0);
    assert_eq!(get_xz_angle([-1.0, 0.0, -1.0]), a);
    assert_eq!(get_xz_angle([1.0, 0.0, 1.0]), (f64::from(a) + PI).to_f32_lossy());
    assert_eq!(get_xz_angle([1.0, 0.0, -1.0]), (f64::from(x86_libm::atanf(-1.0)) + PI).to_f32_lossy());
    assert_eq!(get_xz_angle([-1.0, 0.0, 1.0]), (f64::from(x86_libm::atanf(-1.0)) + TWO_PI).to_f32_lossy());
    // A NaN length gives inv = 0, so the normalized z is 0: angle 0.
    assert_eq!(get_xz_angle([f32::NAN, 0.0, 1.0]), 0.0);
}

#[test]
fn ctors_refcounts_and_release() {
    let (mut s, _ds, b, b3, l) = setup();
    assert_eq!((s.r64(b3), s.r32(b3 + 0x10), s.rf32(b3 + b3::MIN), s.rf32(b3 + b3::MAX)), (VT_3DBUF, 64, 1.0, 1e9));
    assert_eq!((s.r64(l), s.ri32(l + 8), s.r32(l + 0xc), s.rf32(l + li::DISTANCE)), (VT_LISTENER, 1, 64, 1.0));
    assert_eq!(IDirectSound3DBufferMac::add_ref(&mut s, b3), 2);
    assert_eq!(IDirectSound3DBufferMac::release(&mut s, b3), 1);
    assert_eq!(IDirectSound3DBufferMac::release(&mut s, b3), 0);
    assert_eq!(s.r64(b + buf::BUF3D), 0, "the buffer forgets its 3D buffer");
    assert!(!s.is_mapped(b3, 1));
    assert_eq!(IDirectSound3DListenerMac::add_ref(&mut s, l), 2);
    assert_eq!(IDirectSound3DListenerMac::release(&mut s, l), 1);
    assert_eq!(IDirectSound3DListenerMac::release(&mut s, l), 0);
    assert!(!s.is_mapped(l, 1));
    let t = s.alloc(8, "t");
    s.w64(t, 1);
    let b = s.alloc(BUFFER3D_SIZE, "x");
    assert_eq!(IDirectSound3DBufferMac::query_interface(&mut s, b, 0, t), E_NOINTERFACE);
    assert_eq!(s.r64(t), 0);
    s.w64(t, 1);
    assert_eq!(IDirectSound3DListenerMac::query_interface(&mut s, b, 0, t), E_NOINTERFACE);
    assert_eq!(s.r64(t), 0);
}

#[test]
fn buffer_setters_getters_and_flags() {
    let (mut s, _ds, b, b3, _l) = setup();
    let t = s.alloc(0x40, "t");
    assert_eq!(IDirectSound3DBufferMac::set_cone_angles(&mut s, b3, 30, 60, 2), DSERR_INVALIDPARAM);
    IDirectSound3DBufferMac::set_cone_angles(&mut s, b3, 30, 60, 1);
    IDirectSound3DBufferMac::set_cone_orientation(&mut s, b3, 1.0, 2.0, 3.0, 1);
    IDirectSound3DBufferMac::set_cone_outside_volume(&mut s, b3, -5, 1);
    IDirectSound3DBufferMac::set_mode(&mut s, b3, 2, 1);
    IDirectSound3DBufferMac::set_velocity(&mut s, b3, 4.0, 5.0, 6.0, 1);
    IDirectSound3DBufferMac::set_min_distance(&mut s, b3, 2.0, 1);
    IDirectSound3DBufferMac::set_max_distance(&mut s, b3, 20.0, 1);
    assert_eq!(s.bytes(b3 + 0x58, 6), &[1, 1, 1, 1, 1, 1]);
    IDirectSound3DBufferMac::get_cone_angles(&mut s, b3, t, t + 4);
    assert_eq!((s.r32(t), s.r32(t + 4)), (30, 60));
    IDirectSound3DBufferMac::get_cone_orientation(&mut s, b3, t);
    assert_eq!(rvec(&s, t), [1.0, 2.0, 3.0]);
    IDirectSound3DBufferMac::get_velocity(&mut s, b3, t);
    assert_eq!(rvec(&s, t), [4.0, 5.0, 6.0]);
    IDirectSound3DBufferMac::get_cone_outside_volume(&mut s, b3, t);
    IDirectSound3DBufferMac::get_mode(&mut s, b3, t + 4);
    IDirectSound3DBufferMac::get_min_distance(&mut s, b3, t + 8);
    IDirectSound3DBufferMac::get_max_distance(&mut s, b3, t + 12);
    assert_eq!((s.ri32(t), s.r32(t + 4), s.rf32(t + 8), s.rf32(t + 12)), (-5, 2, 2.0, 20.0));
    assert_eq!(IDirectSound3DBufferMac::get_position(&mut s, b3, 0), DSERR_INVALIDPARAM);
    // Deferred position: nothing applied until the listener commits.
    IDirectSound3DBufferMac::set_position(&mut s, b3, -1.0, 0.0, 0.0, 1);
    assert_eq!(s.rf32(b + buf::MULT_R), 1.0);
    let lst = s.r64(s.r64(b + buf::DS) + 0x18);
    IDirectSound3DListenerMac::commit_deferred_settings(&mut s, lst);
    assert_eq!((s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R), s.rf32(b + buf::MULT_VOL)), (1.0, F04, 1.0));
    assert_eq!(s.r8(b3 + b3::DIRTY_POS), 0);
    IDirectSound3DBufferMac::get_position(&mut s, b3, t);
    assert_eq!(rvec(&s, t), [-1.0, 0.0, 0.0]);
    // All parameters round-trip; a wrong dwSize is refused.
    s.w32(t, 63);
    assert_eq!(IDirectSound3DBufferMac::get_all_parameters(&mut s, b3, t), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSound3DBufferMac::set_all_parameters(&mut s, b3, t, 0), DSERR_INVALIDPARAM);
    s.w32(t, 64);
    IDirectSound3DBufferMac::get_all_parameters(&mut s, b3, t);
    assert_eq!(s.rf32(t + 0x34), 2.0);
    s.wf32(t + 4, 0.0);
    s.wf32(t + 12, -3.0);
    IDirectSound3DBufferMac::set_all_parameters(&mut s, b3, t, 0);
    assert_eq!((s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R)), (F03, F03), "straight behind (x = 0, z < 0)");
    assert_eq!(s.rf32(b + buf::MULT_VOL), 1.0 / (3.0 / 2.0), "beyond min distance 2");
}

#[test]
fn listener_matrix_flags_and_positions() {
    let (mut s, _ds, b, b3, l) = setup();
    let t = s.alloc(0x40, "t");
    IDirectSound3DListenerMac::set_distance_factor(&mut s, l, 2.0, 1);
    IDirectSound3DListenerMac::set_doppler_factor(&mut s, l, 3.0, 0);
    IDirectSound3DListenerMac::set_rolloff_factor(&mut s, l, 4.0, 1);
    IDirectSound3DListenerMac::set_velocity(&mut s, l, 1.0, 2.0, 3.0, 1);
    assert_eq!(s.bytes(l + 0x98, 5), &[1, 0, 0, 1, 1]);
    assert_eq!(IDirectSound3DListenerMac::set_velocity(&mut s, l, 0.0, 0.0, 0.0, 9), DSERR_INVALIDPARAM);
    for (f, v) in [(li::DISTANCE, 2.0f32), (li::DOPPLER, 3.0), (li::ROLLOFF, 4.0)] {
        match f {
            li::DISTANCE => IDirectSound3DListenerMac::get_distance_factor(&mut s, l, t),
            li::DOPPLER => IDirectSound3DListenerMac::get_doppler_factor(&mut s, l, t),
            _ => IDirectSound3DListenerMac::get_rolloff_factor(&mut s, l, t),
        };
        assert_eq!(s.rf32(t), v);
    }
    IDirectSound3DListenerMac::get_velocity(&mut s, l, t);
    assert_eq!(rvec(&s, t), [1.0, 2.0, 3.0]);
    // Facing +x at (10, 0, 0): the matrix rotates by atan-angle - pi/2 about y, row 3 = -pos.
    IDirectSound3DListenerMac::set_position(&mut s, l, 10.0, 0.0, 0.0, 1);
    assert_eq!(s.r8(l + li::F_MATRIX), 1);
    IDirectSound3DListenerMac::set_orientation(&mut s, l, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0);
    assert_eq!(s.r8(l + li::F_MATRIX), 0);
    assert_eq!(s.r8(b3 + b3::DIRTY_POS), 1, "every 3D buffer becomes dirty");
    let (sn, c) = x86_libm::sincosf((0.0f64 + MINUS_HALF_PI).to_f32_lossy());
    assert_eq!([s.rf32(l + 0x58), s.rf32(l + 0x60), s.rf32(l + 0x78)], [c, -sn, sn]);
    assert_eq!([s.rf32(l + 0x88), s.rf32(l + 0x8c), s.rf32(l + 0x90), s.rf32(l + 0x94)], [-10.0, -0.0, -0.0, 1.0]);
    IDirectSound3DListenerMac::get_orientation(&mut s, l, t, t + 12);
    assert_eq!((rvec(&s, t), rvec(&s, t + 12)), ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]));
    assert_eq!(IDirectSound3DListenerMac::get_orientation(&mut s, l, 0, t), DSERR_INVALIDPARAM);
    IDirectSound3DListenerMac::get_position(&mut s, l, t);
    assert_eq!(rvec(&s, t), [10.0, 0.0, 0.0]);
    // A source off both axes goes through the matrix: multipliers within 0.4..1.
    IDirectSound3DBufferMac::set_position(&mut s, b3, 3.0, 0.0, 4.0, 0);
    let (ml, mr) = (s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R));
    assert!((F04..=1.0).contains(&ml) && (F04..=1.0).contains(&mr), "{ml} {mr}");
    assert_eq!(s.rf32(b + buf::MULT_VOL), 1.0 / 5.0);
    // SetAllParameters copies the 64 bytes and commits.
    s.w32(t, 64);
    for i in 1..16 {
        s.wf32(t + 4 * i, i.to_f32_lossy());
    }
    assert_eq!(IDirectSound3DListenerMac::set_all_parameters(&mut s, l, t, 0), DS_OK);
    assert_eq!((s.rf32(l + 0x10), s.rf32(l + 0x48)), (1.0, 15.0));
    assert_eq!(s.bytes(l + 0x98, 5), &[0, 0, 0, 0, 0]);
    assert_eq!(IDirectSound3DListenerMac::set_all_parameters(&mut s, l, t, 2), DSERR_INVALIDPARAM);
    let p = s.alloc(64, "p");
    s.w32(p, 64);
    IDirectSound3DListenerMac::get_all_parameters(&mut s, l, p);
    assert_eq!(s.bytes(p, 64), s.bytes(t, 64));
    IDirectSound3DListenerMac::mac_process_3d_buffers(&mut s, l, 0);
}

#[test]
fn apply_position_axes_and_distance_clamps() {
    let (mut s, _ds, b, b3, _l) = setup();
    let cases: [([f32; 3], (f32, f32)); 5] = [
        ([0.0, 0.0, 0.0], (1.0, 1.0)),
        ([0.0, 0.0, 1.0], (1.0, 1.0)),
        ([0.0, 0.0, -1.0], (F03, F03)),
        ([1.0, 0.0, 0.0], (F04, 1.0)),
        ([-1.0, 0.0, 0.0], (1.0, F04)),
    ];
    for (p, (l, r)) in cases {
        IDirectSound3DBufferMac::set_position(&mut s, b3, p[0], p[1], p[2], 0);
        assert_eq!((s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R)), (l, r), "{p:?}");
    }
    IDirectSound3DBufferMac::set_max_distance(&mut s, b3, 4.0, 1);
    IDirectSound3DBufferMac::set_min_distance(&mut s, b3, 2.0, 1);
    IDirectSound3DBufferMac::set_position(&mut s, b3, 0.0, 100.0, 0.0, 0);
    assert_eq!(s.rf32(b + buf::MULT_VOL), 0.5, "max distance caps the attenuation");
    IDirectSound3DBufferMac::set_min_distance(&mut s, b3, 0.0, 0);
    assert_eq!(s.rf32(b + buf::MULT_VOL), 0.0, "1 / (d / 0) = 0");
    // Not dirty: nothing happens.
    s.wf32(b + buf::MULT_VOL, 7.0);
    IDirectSound3DBufferMac::mac_apply_position(&mut s, b3);
    assert_eq!(s.rf32(b + buf::MULT_VOL), 7.0);
}

/// A buffer with a 3D buffer applies the distance multiplier computed by `MacApplyPosition`, as `DirectSound3D` does on Windows. Skipping it would leave distant sounds at full volume.
#[test]
fn three_d_volume_multiplier_attenuates_the_queue_gain() {
    let (mut s, _ds, b, b3, _l) = setup();
    assert_eq!(s.rf32(b + buf::MULT_VOL), 1.0, "a new buffer starts unattenuated");
    IDirectSoundBufferMac::play(&mut s, b, 0, 0, 0);
    let q = s.r64(b + buf::QUEUE);
    // Before any position update the 3D buffer plays at full gain (not muted).
    IDirectSoundBufferMac::set_volume(&mut s, b, -99);
    assert_eq!(s.aq.queues[&q].volume, 1.0);
    // min 2, max 4, far away: 1 / (4 / 2) = 0.5 reaches the queue.
    IDirectSound3DBufferMac::set_max_distance(&mut s, b3, 4.0, 1);
    IDirectSound3DBufferMac::set_min_distance(&mut s, b3, 2.0, 1);
    IDirectSound3DBufferMac::set_position(&mut s, b3, 0.0, 100.0, 0.0, 0);
    assert_eq!(s.aq.queues[&q].volume, 0.5);
    // Inside the min distance: no attenuation.
    IDirectSound3DBufferMac::set_position(&mut s, b3, 0.0, 1.0, 0.0, 0);
    assert_eq!(s.aq.queues[&q].volume, 1.0);
    // Out-of-range multipliers are clamped to 0..1.
    IDirectSoundBufferMac::mac_set_pan_volume_multipliers(&mut s, b, 1.0, 1.0, 7.0);
    assert_eq!(s.aq.queues[&q].volume, 1.0);
    IDirectSoundBufferMac::mac_set_pan_volume_multipliers(&mut s, b, 1.0, 1.0, -1.0);
    assert_eq!(s.aq.queues[&q].volume, 0.0);
}
