//! AlphaBlt as a COM object and system service, the process-wide alpha
//! tables, and the out-of-bounds behaviour of the `NoClip` blits (where the
//! original overruns its buffers, the port must drop what falls outside
//! without touching memory there, and finish).

use std::rc::Rc;
use std::sync::MutexGuard;

use framework::Object;
use framework::SystemServiceInterface;
use framework::math::Rect;
use graphic::blt::alpha::{self, ShadeTable};
use graphic::blt::alpha_blt::{AlphaBlt, AlphaBltInterface, IID_IGZALPHABLT, PRIORITY_GZALPHABLT, SERVICE_GZALPHABLT};
use graphic::blt::alpha_draw;
use graphic::blt::tables::{init_alpha_system, is_alpha_system_initialized, reset_alpha_system};
use graphic::director::com_object;
use graphic::ids;
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

/// The alpha tables are the process's: the tests that set them take the binary's one turn.
fn alpha_turn() -> MutexGuard<'static, ()> {
    crate::alpha_turn()
}

fn buffer(w: u32, h: u32, t: u32) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    let bpp = match t {
        8 | 9 => 32,
        2 => 8,
        _ => 16,
    };
    assert!(b.init(w, h, BufferColorType::new(t, bpp)));
    b
}

#[test]
fn query_interface_and_service_identity() {
    let ab = AlphaBlt::new();
    // The interface lookup succeeds for the alpha-blt interface, then for the system-service and unknown interfaces; each successful query adds a reference.
    assert!(framework::Object::by_id(ab.clone(), IID_IGZALPHABLT).is_some());
    assert!(framework::Object::by_id(ab.clone(), ids::IID_IGZSYSTEMSERVICE).is_some());
    assert!(framework::Object::by_id(ab.clone(), ids::IID_IGZUNKNOWN).is_some());
    assert!(framework::Object::by_id(ab.clone(), ids::IID_IGZBUFFER).is_none());
    // The class keeps no reference count of its own since step 5; the Rc is its count, so the count read is removed from this fixture (owner 2026-11).
    // Releasing when the count is below 2 deletes the object and returns 0.
    assert_eq!(ab.service_id(), SERVICE_GZALPHABLT);
    assert_eq!(SERVICE_GZALPHABLT, 1142124508);
    assert_eq!(ab.service_priority(), PRIORITY_GZALPHABLT);
    // The service tick priority is not overridden here, so it uses the system-service default, a constant 0.
    assert_eq!(ab.service_tick_priority(), 0);
    assert!(!ab.is_service_running());
    assert_eq!(IID_IGZALPHABLT, 0xe326_0321);
    assert_eq!(ab.get_alpha_level_count(), 32);
}

#[test]
fn class_factory_hands_out_the_object() {
    let obj: Rc<dyn Object> = AlphaBlt::create_object();
    let ab = com_object::<AlphaBlt>(&obj).expect("cIGZAlphaBlt");
    let ab: &dyn AlphaBltInterface = ab.as_ref();
    assert_eq!(ab.get_alpha_level_count(), 32);
}

#[test]
fn no_clip_blits_drop_what_falls_outside() {
    let _turn = alpha_turn();
    reset_alpha_system();
    init_alpha_system(&BufferColorType::new(5, 16));
    let src = buffer(8, 8, 5);
    let dst = buffer(8, 8, 5);
    let mask = buffer(8, 8, 2);
    src.write_surface_bytes(&[0x5a; 128]);
    mask.write_surface_bytes(&[3; 64]);
    let before = dst.surface_bytes();
    // Rectangles reaching past the source, the mask and the destination:
    // the original would read and write outside the surfaces.
    let far = Rect::new(4, 4, 40, 40);
    assert!(alpha::alpha_blt_no_clip(src.as_ref(), dst.as_ref(), mask.as_ref(), &far, (2, 2)));
    assert!(alpha::alpha_blt_const_alpha_no_clip(src.as_ref(), dst.as_ref(), 0.5, &far, (-3, 0)));
    assert!(alpha::alpha_blt_const_source_no_clip(0xffff, dst.as_ref(), mask.as_ref(), &far, (6, 6)));
    assert!(alpha::shade_blt_const_alpha_no_clip(dst.as_ref(), mask.as_ref(), &far, (6, 6), ShadeTable::DefaultShadow));
    assert!(alpha::shade_blt_no_clip(dst.as_ref(), mask.as_ref(), &far, (0, 7)));
    assert!(alpha::alpha_blt_self_alpha_no_clip(src.as_ref(), dst.as_ref(), &far, (7, 7)));
    assert!(alpha::alpha_blt_half_alpha_variable_source1_const_source2_no_clip(
        src.as_ref(),
        dst.as_ref(),
        0,
        &far,
        (5, 5)
    ));
    // The stretch walks shade a row pair past the rectangle: at the bottom
    // of the buffer that pair is (partly) outside.
    assert!(alpha::shade_blt_stretch_no_clip(
        dst.as_ref(),
        mask.as_ref(),
        &Rect::new(0, 0, 2, 3),
        &Rect::new(0, 5, 4, 8)
    ));
    assert!(alpha::shade_blt_stretch_with_additional_alpha_no_clip(
        dst.as_ref(),
        mask.as_ref(),
        0.5,
        &Rect::new(6, 6, 8, 8),
        &Rect::new(4, 4, 8, 8)
    ));
    // Inverted rectangles: the original walks (2^32 - 1)-pixel rows and
    // 4 GiB-long stretch rows. Only the part inside the buffer is run.
    let inverted = Rect::new(5, 5, 2, 2);
    assert!(alpha::alpha_blt_no_clip(src.as_ref(), dst.as_ref(), mask.as_ref(), &inverted, (0, 0)));
    assert!(alpha::shade_blt_no_clip(dst.as_ref(), mask.as_ref(), &inverted, (0, 0)));
    assert!(alpha::alpha_blt_half_alpha_variable_source1_const_source2_no_clip(
        src.as_ref(),
        dst.as_ref(),
        0,
        &inverted,
        (1, 1)
    ));
    assert!(alpha::shade_blt_stretch_no_clip(
        dst.as_ref(),
        mask.as_ref(),
        &Rect::new(3, 3, 1, 1),
        &Rect::new(6, 6, 2, 2)
    ));
    assert!(alpha_draw::alpha_fill_no_clip(0x1234, 0.5, dst.as_ref(), &inverted));
    // Rows far above and left of the buffer, and lines around it.
    assert!(alpha::alpha_blt_const_alpha_no_clip(
        src.as_ref(),
        dst.as_ref(),
        0.5,
        &Rect::new(0, 0, 8, 8),
        (i32::MIN, -1)
    ));
    assert!(alpha_draw::draw_line_antialiased_no_clip(dst.as_ref(), -1000, -900, 1000, 900, 0xf00f, 1));
    assert!(alpha_draw::draw_line_antialiased_no_clip(
        dst.as_ref(),
        i32::MIN,
        i32::MIN,
        i32::MAX,
        i32::MAX - 7,
        0x0ff0,
        1
    ));
    assert!(alpha_draw::draw_line_antialiased(
        dst.as_ref(),
        3,
        -100000,
        9,
        100000,
        0x0ff0,
        1,
        Some(&Rect::new(-200000, -200000, 200000, 200000))
    ));
    // Something inside was drawn, and the surfaces are intact around it.
    assert_ne!(dst.surface_bytes(), before);
    assert_eq!(dst.surface_bytes().len(), before.len());
    reset_alpha_system();
}

#[test]
fn the_blits_read_the_tables_of_the_first_init_on_any_thread() {
    let _turn = alpha_turn();
    reset_alpha_system();
    // InitAlphaSystem::bInitialized is the process's: a first call on
    // another thread fills the tables this thread blits with.
    assert!(std::thread::spawn(|| init_alpha_system(&BufferColorType::new(5, 16))).join().unwrap());
    assert!(is_alpha_system_initialized());
    assert!(init_alpha_system(&BufferColorType::new(4, 16)));
    let dst = buffer(4, 1, 5);
    let mask = buffer(4, 1, 2);
    dst.write_surface_bytes(&[0xff; 8]);
    mask.write_surface_bytes(&[1; 4]);
    assert!(alpha::shadow_blit_const_alpha_no_clip(dst.as_ref(), mask.as_ref(), &Rect::new(0, 0, 4, 1), (0, 0)));
    // defaultShadowTable of RGB565: (0xffff >> 1) & 0x7bef.
    assert_eq!(dst.surface_bytes(), [0xef, 0x7b].repeat(4));
    reset_alpha_system();
}

#[test]
fn thick_antialiased_lines_go_to_draw_line() {
    // Thickness other than 1 is the buffer's DrawLine, clipped there to
    // the buffer less the thickness; none of these crash. (Thicknesses
    // that are negative as an int widen that clip area instead, and the
    // thick path then runs up to 65535 rows of `thickness` stores per
    // step: see PixelBuffer::draw_line.)
    let b = buffer(40, 30, 5);
    for thickness in [0, 2, 3, 39, 1000, i32::MIN] {
        for (x1, y1, x2, y2) in [(1, 1, 30, 20), (5, 5, 5, 25), (2, 7, 35, 7), (39, 0, 0, 29), (-50, -50, 100, 80)] {
            assert!(alpha_draw::draw_line_antialiased(b.as_ref(), x1, y1, x2, y2, 0xffff, thickness, None));
            assert!(alpha_draw::draw_line_antialiased(
                b.as_ref(),
                x1,
                y1,
                x2,
                y2,
                0xffff,
                thickness,
                Some(&Rect::new(-9, -9, 99, 99))
            ));
            assert!(alpha_draw::draw_line_antialiased_no_clip(b.as_ref(), x1, y1, x2, y2, 0xffff, thickness));
        }
    }
}

#[test]
fn blits_only_run_on_16_bit_destinations() {
    let _turn = alpha_turn();
    reset_alpha_system();
    init_alpha_system(&BufferColorType::new(5, 16));
    let src = buffer(4, 4, 9);
    let dst = buffer(4, 4, 9);
    let mask = buffer(4, 4, 2);
    dst.write_surface_bytes(&[0x11; 64]);
    let r = Rect::new(0, 0, 4, 4);
    let c0 = dst.get_change_counter();
    assert!(alpha::alpha_blt_no_clip(src.as_ref(), dst.as_ref(), mask.as_ref(), &r, (0, 0)));
    // Locked (with the write flag, so the change counter moved) and left
    // alone.
    assert_eq!(dst.get_change_counter(), c0 + 1);
    assert_eq!(dst.surface_bytes(), vec![0x11; 64]);
    // An uninitialized buffer cannot be locked: nothing happens.
    let empty = PixelBuffer::new();
    assert!(!alpha::alpha_blt_no_clip(empty.as_ref(), dst.as_ref(), mask.as_ref(), &r, (0, 0)));
    reset_alpha_system();
}
