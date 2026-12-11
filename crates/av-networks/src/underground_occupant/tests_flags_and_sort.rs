//! Tests of the underground piece's flag bookkeeping, sort value, message forwarding, imaginary-connection lookup, vertex heights and save record, each derived from the original game's behaviour.
//! The host is a small stand-in for the full pipe or subway object: it keeps the network flags, the base occupant flags and the draw attributes, records the posted messages, and hands out queued neighbours.
use super::*;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static POSTS: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
    static NEIGHBOURS: RefCell<Vec<Option<Rc<dyn UndergroundOccupantHost>>>> = const { RefCell::new(Vec::new()) };
}

struct Host {
    u: UndergroundOccupant,
    n: NetworkOccupant,
    flags: Cell<u32>,
    attrs: Cell<DrawAttributes>,
}

impl UndergroundOccupantHost for Host {
    fn network_hooks(&self) -> &dyn crate::network_occupant::NetworkOccupantVirtuals {
        &crate::network_occupant::BaseVirtuals
    }
    fn underground(&self) -> &UndergroundOccupant {
        &self.u
    }
    fn network(&self) -> &NetworkOccupant {
        &self.n
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        // Slot 82 of the driver forwards to the network occupant's const position getter.
        self.n.get_position(out);
    }
    fn find_underground_occupant(&self, x: i32, z: i32, iid: u32) -> Option<Rc<dyn UndergroundOccupantHost>> {
        let n = NEIGHBOURS.with(|v| {
            let mut v = v.borrow_mut();
            if v.is_empty() { None } else { v.remove(0) }
        });
        LOG.with(|l| write!(l.borrow_mut(), " find({x},{z},{iid:08x})={}", i32::from(n.is_some())).unwrap());
        n
    }
    fn get_hookup_data(&self, y: &mut f32, hookup_flag: &mut bool, edge: i32) {
        self.u.get_hookup_data(self, y, hookup_flag, edge);
    }
    fn draw_attributes(&self) -> DrawAttributes {
        self.attrs.get()
    }
    fn set_draw_attributes(&self, a: DrawAttributes) {
        self.attrs.set(a);
    }
    fn is_initialized(&self) -> bool {
        unreachable!("is_initialized")
    }
    fn occupant_flags(&self) -> u32 {
        self.flags.get()
    }
    fn occupant_post_message(&self, msg_type: u32, msg_data: u32) {
        POSTS.with(|p| p.borrow_mut().push((msg_type, msg_data)));
    }
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("as_model_instance")
    }
    fn add_ref(&self) -> u32 {
        unreachable!("add_ref")
    }
    fn network_construct(&self) {
        unreachable!("network_construct")
    }
    fn network_init(&self) -> bool {
        unreachable!("network_init")
    }
    fn network_init_verts(&self, _verts: &[[f32; 3]; 4]) -> bool {
        unreachable!("network_init_verts")
    }
    fn network_shutdown(&self) -> bool {
        unreachable!("network_shutdown")
    }
    fn network_write(&self, _s: &dyn OStream) -> bool {
        true
    }
    fn network_read(&self, _s: &dyn IStream) -> bool {
        true
    }
    fn has_network_flag(&self, f: u32) -> bool {
        self.n.has_network_flag(f)
    }
    // Slots 24/25/12 are the network occupant's rotation, flip and network-flag getters, and slots 10/11 are this type's overrides, matching the vtable layout in the test script below.
    framework::delegate! { to self.n;
        fn get_rotation(&self) -> i32;
        fn get_flip(&self) -> bool;
        fn get_network_flag(&self) -> u32;
    }
    fn set_network_flag(&self, f: u32) {
        self.u.set_network_flag(self, f);
    }
    fn clear_network_flag(&self, f: u32) {
        self.u.clear_network_flag(self, f);
    }
    fn compute_bounding_box(&self, _mn: &mut [f32; 3], _mx: &mut [f32; 3]) {
        unreachable!("compute_bounding_box")
    }
    fn get_gziid(&self) -> u32 {
        unreachable!("get_gziid")
    }
    fn create_underground_model(&self, _rotation: i32, _flip: bool, _b: bool) {
        unreachable!("create_underground_model")
    }
    fn get_model_instance_offset(&self) -> u32 {
        unreachable!("get_model_instance_offset")
    }
    fn occupant_unknown(&self) -> Rc<dyn Object> {
        unreachable!("occupant_unknown")
    }
    fn get_zipper_candidate_count(&self, _other: &dyn UndergroundOccupantHost, _edge: i32, _depth: i32) -> i32 {
        unreachable!("get_zipper_candidate_count")
    }
    fn get_custom_geometry_info(&self) -> Option<CustomGeometryRef> {
        unreachable!("get_custom_geometry_info")
    }
    fn get_network_type(&self) -> u32 {
        unreachable!("get_network_type")
    }
    fn get_draw_color(&self) -> [f32; 3] {
        unreachable!("get_draw_color")
    }
    fn get_current_texture_bindings(
        &self,
        _a: &mut Option<Rc<TextureBindingRef>>,
        _b: &mut Option<Rc<TextureBindingRef>>,
    ) {
        unreachable!("get_current_texture_bindings")
    }
    fn find_underground_connection_occupant(&self, _x: i32, _z: i32, _kind: u32) -> bool {
        unreachable!("find_underground_connection_occupant")
    }
    fn underground_host_of(&self, _n: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundOccupantHost>> {
        unreachable!("underground_host_of")
    }
}

fn host() -> Host {
    Host { u: UndergroundOccupant::new(), n: NetworkOccupant::default(), flags: Cell::new(0), attrs: Cell::new([0; 5]) }
}

use crate::fakes::{FakeIStream, FakeOStream, log_take};

const QUAD: u32 = 0x100_0000;
const TRI_A: u32 = 0x200_0000;
const TRI_B: u32 = 0x400_0000;
const ALL_THREE: u32 = QUAD | TRI_A | TRI_B;

type Posts = Vec<(u32, u32)>;

fn reset() {
    LOG.with(|l| l.borrow_mut().clear());
    POSTS.with(|p| p.borrow_mut().clear());
    NEIGHBOURS.with(|n| n.borrow_mut().clear());
}

fn posts() -> Posts {
    POSTS.with(|p| p.borrow().clone())
}

fn host_with(piece: i32, rotation_and_flip: u8, flags: u32) -> Host {
    let h = host();
    h.n.piece_id.set(piece);
    h.n.rotation_and_flip.set(rotation_and_flip);
    h.n.network_flag.set(flags);
    h
}

/// Behaviour: a piece with no sort-relevant network flags sorts under the underground occupant's class id. Why: the original returns the fixed id 0x4a10afc2 whenever the test for the 0x6000000 flags fails, and reports the failed test as its result.
#[test]
fn sort_value_without_flags_is_the_class_id() {
    let h = host_with(0x800, 0, 0);
    let mut out = 0u32;
    assert!(!h.u.get_sort_value(&h, &mut out));
    assert_eq!(out, 0x4a10_afc2);
}

/// Behaviour: with both triangle-hide flags set the sort value is the piece id. Why: the original answers the piece id (the network occupant's piece field) when all of 0x6000000 are set, and returns true.
#[test]
fn sort_value_with_both_flags_is_the_piece() {
    let h = host_with(0x1400, 0, TRI_A | TRI_B);
    let mut out = 0u32;
    assert!(h.u.get_sort_value(&h, &mut out));
    assert_eq!(out, 0x1400);
}

/// Behaviour: one of the two flags alone is not enough for the piece sort value. Why: the original's flag test requires every requested bit (`(flags & mask) == mask`), so a single bit falls back to the class id.
#[test]
fn sort_value_with_one_flag_falls_back() {
    for only in [TRI_A, TRI_B] {
        let h = host_with(0x1400, 0, only);
        let mut out = 0u32;
        assert!(!h.u.get_sort_value(&h, &mut out));
        assert_eq!(out, 0x4a10_afc2);
    }
}

/// Behaviour: a message other than inserted/removed is forwarded once and nothing else is posted. Why: the original forwards to the base occupant and returns unless the type, with its low bit set, is 0x99ef1143.
#[test]
fn post_message_other_types_are_forwarded_only() {
    reset();
    let h = host();
    h.u.post_occupant_message(&h, 0x1234_5678, 9);
    assert_eq!(posts(), vec![(0x1234_5678, 9)]);
    reset();
    h.u.post_occupant_message(&h, 0x99ef_1141, 3);
    assert_eq!(posts(), vec![(0x99ef_1141, 3)]);
}

/// Behaviour: an occupant-inserted message also announces itself as the underground-inserted message with the same data. Why: the original builds a second message of type 0x8b87a974 for type 0x99ef1142 carrying the same data word.
#[test]
fn post_message_inserted_adds_underground_inserted() {
    reset();
    let h = host();
    h.u.post_occupant_message(&h, 0x99ef_1142, 77);
    assert_eq!(posts(), vec![(0x99ef_1142, 77), (0x8b87_a974, 77)]);
}

/// Behaviour: an occupant-removed message also announces the underground-removed message. Why: the original sends 0x8b87a975 for 0x99ef1143, with the same data word.
#[test]
fn post_message_removed_adds_underground_removed() {
    reset();
    let h = host();
    h.u.post_occupant_message(&h, 0x99ef_1143, 5);
    assert_eq!(posts(), vec![(0x99ef_1143, 5), (0x8b87_a975, 5)]);
}

/// Behaviour: the terrain heights read back as stored. Why: the original copies the four floats at its terrain-height field out unchanged.
#[test]
fn terrain_heights_read_back() {
    let h = host();
    h.u.terrain_heights_set([1.0, 2.5, -3.0, 4.25]);
    let mut out = [0.0f32; 4];
    h.u.get_terrain_heights(&mut out);
    assert_eq!(out, [1.0, 2.5, -3.0, 4.25]);
}

/// Behaviour: a new piece has flat zero terrain heights. Why: the original constructor leaves the height block zeroed.
#[test]
fn new_piece_has_zero_heights() {
    let h = host();
    let mut out = [9.0f32; 4];
    h.u.get_terrain_heights(&mut out);
    assert_eq!(out, [0.0; 4]);
}

/// Behaviour: the vertex heights are the y of each of the four corner vertices. Why: the original reads the second float of each of the four vertices in the base vertex array.
#[test]
fn vertex_heights_are_vertex_y() {
    let h = host();
    for (i, y) in [3.0f32, 4.0, 5.0, 6.0].into_iter().enumerate() {
        h.n.vertices.borrow_mut()[i].pos = [100.0, y, 200.0];
    }
    let mut out = [0.0f32; 4];
    h.u.get_vertex_heights(&h, &mut out);
    assert_eq!(out, [3.0, 4.0, 5.0, 6.0]);
}

/// Behaviour: the draw colour is white. Why: the original always writes (1, 1, 1).
#[test]
fn draw_colour_is_white() {
    assert_eq!(host().u.get_draw_color(), [1.0, 1.0, 1.0]);
}

/// Behaviour: a piece is not placed while the occupant's first flag is clear. Why: the original requires bit 0 of the occupant flags before looking at the model or custom geometry.
#[test]
fn not_placed_without_flag() {
    let h = host();
    h.flags.set(0);
    assert!(!h.u.is_placed(&h));
    h.flags.set(2);
    assert!(!h.u.is_placed(&h));
}

/// Behaviour: with the flag set but neither a model nor custom geometry the piece is still not placed. Why: the original needs one of the two to exist.
#[test]
fn not_placed_without_model_or_geometry() {
    let h = host();
    h.flags.set(1);
    assert!(!h.u.is_placed(&h));
}

/// Behaviour: with the flag set and custom geometry attached the piece counts as placed. Why: the original accepts the custom geometry info in place of a model.
#[test]
fn placed_with_custom_geometry() {
    let h = host();
    h.flags.set(1);
    h.u.geometry.replace(Some(Rc::new(RefCell::new(CustomGeometryInfo::default()))));
    assert!(h.u.is_placed(&h));
}

/// Behaviour: pieces outside the triangle and diagonal groups clear the quad flip and both triangle-hide bits. Why: the original stores (0, 1, 1) for the quad flip and the two triangle flags for every other piece and then clears the three network bits.
#[test]
fn other_pieces_clear_all_three_bits() {
    for piece in [0, 0x100, 0x300, 0x400, 0x600, 0x1000, 0x2000] {
        let h = host_with(piece, 0, ALL_THREE);
        h.u.set_quad_flip_and_tri_hide(&h);
        assert_eq!(h.n.get_network_flag(), 0, "piece {piece:#x}");
        assert_eq!((h.u.quad_flip_328_get(), h.u.tri_a_329_get(), h.u.tri_b_32a_get()), (false, true, true));
    }
}

/// Behaviour: the diagonal tip piece picks its three flags from the rotation, unflipped. Why: the original keeps a four-entry table keyed by the rotation-and-flip byte: rotation 0 hides triangle B only, 1 flips the quad and hides B, 2 shows only triangle A, 3 flips the quad and shows A.
#[test]
fn diagonal_tip_unflipped_table() {
    let expected = [TRI_B, QUAD | TRI_B, TRI_A, QUAD | TRI_A];
    for (rot, want) in expected.into_iter().enumerate() {
        let h = host_with(0x200, u8::try_from(rot).unwrap(), 0);
        h.u.set_quad_flip_and_tri_hide(&h);
        assert_eq!(h.n.get_network_flag(), want, "rotation {rot}");
    }
}

/// Behaviour: the flipped diagonal tip uses the mirrored table. Why: the original has a second four-entry table for rotation-and-flip bytes 0x80 to 0x83.
#[test]
fn diagonal_tip_flipped_table() {
    let expected = [QUAD | TRI_A, TRI_A, QUAD | TRI_B, TRI_B];
    for (rot, want) in expected.into_iter().enumerate() {
        let h = host_with(0x200, 0x80 + u8::try_from(rot).unwrap(), 0);
        h.u.set_quad_flip_and_tri_hide(&h);
        assert_eq!(h.n.get_network_flag(), want, "flipped rotation {rot}");
    }
}

/// Behaviour: a diagonal tip with an out-of-range rotation byte keeps its earlier flags and applies them again. Why: the original's default arm leaves the stored quad and triangle flags untouched and falls through to the network-bit update.
#[test]
fn diagonal_tip_unknown_rotation_keeps_flags() {
    let h = host_with(0x200, 4, 0);
    h.u.quad_flip_328_set(true);
    h.u.tri_a_329_set(true);
    h.u.tri_b_32a_set(false);
    h.u.set_quad_flip_and_tri_hide(&h);
    assert_eq!(h.n.get_network_flag(), QUAD | TRI_B);
    assert_eq!((h.u.quad_flip_328_get(), h.u.tri_a_329_get(), h.u.tri_b_32a_get()), (true, true, false));
}

/// Behaviour: the triangle pieces take their flags from the rotation. Why: for pieces 0x800, 0xa00, 0xc00, 0x1400 and 0x1e00 the original reads its which-triangle table by rotation: rotations 0 and 3 show triangle B, rotations 1 and 2 show triangle A, and the quad flips only for rotations 0 and 2.
#[test]
fn triangle_pieces_by_rotation() {
    let expected = [QUAD | TRI_A, TRI_B, QUAD | TRI_B, TRI_A];
    for piece in [0x800, 0xa00, 0xc00, 0x1400, 0x1e00] {
        for (rot, want) in expected.into_iter().enumerate() {
            let h = host_with(piece, u8::try_from(rot).unwrap(), ALL_THREE ^ want);
            h.u.set_quad_flip_and_tri_hide(&h);
            assert_eq!(h.n.get_network_flag(), want, "piece {piece:#x} rotation {rot}");
        }
    }
}

/// Behaviour: flipping a triangle piece inverts the quad flip and both triangle flags. Why: the original toggles all three stored flags when the flip bit is set.
#[test]
fn triangle_piece_flip_inverts_everything() {
    let plain = host_with(0x800, 0, 0);
    plain.u.set_quad_flip_and_tri_hide(&plain);
    assert_eq!(plain.n.get_network_flag(), QUAD | TRI_A);
    let flipped = host_with(0x800, 0x80, 0);
    flipped.u.set_quad_flip_and_tri_hide(&flipped);
    assert_eq!(flipped.n.get_network_flag(), TRI_B);
    assert_eq!(
        (flipped.u.quad_flip_328_get(), flipped.u.tri_a_329_get(), flipped.u.tri_b_32a_get()),
        (false, true, false)
    );
}

/// Behaviour: updating the flags leaves unrelated network bits alone. Why: the original sets or clears only the three bits it manages.
#[test]
fn flag_update_keeps_other_bits() {
    let h = host_with(0x400, 0, 0x8000_0001 | ALL_THREE);
    h.u.set_quad_flip_and_tri_hide(&h);
    assert_eq!(h.n.get_network_flag(), 0x8000_0001);
}

/// Behaviour: without bit 31 a piece is never an imaginary connection and nobody is searched. Why: the original returns 0 straight away when the sign bit of the network flags is clear.
#[test]
fn imaginary_connection_needs_bit_31() {
    reset();
    let h = host_with(0, 0, 0x7fff_ffff);
    assert!(!h.u.is_imaginary_connection(&h, 0));
    assert_eq!(LOG.with(|l| l.borrow().clone()), "");
}

/// Behaviour: with no neighbour across the edge the answer is false. Why: the original returns 0 when the lookup finds nobody.
#[test]
fn imaginary_connection_without_neighbour() {
    reset();
    let h = host_with(0, 0, 0x8000_0000);
    NEIGHBOURS.with(|n| n.borrow_mut().push(None));
    assert!(!h.u.is_imaginary_connection(&h, 1));
}

/// Behaviour: a neighbour that lacks bit 31 makes the connection imaginary; one that has it does not. Why: the original returns whether the neighbour's flags are non-negative.
#[test]
fn imaginary_connection_depends_on_neighbour_bit() {
    for (nb_flags, want) in [(0u32, true), (0x8000_0000, false)] {
        reset();
        let h = host_with(0, 0, 0x8000_0000);
        let nb = host();
        nb.n.network_flag.set(nb_flags);
        let nb: Rc<dyn UndergroundOccupantHost> = Rc::new(nb);
        NEIGHBOURS.with(|n| n.borrow_mut().push(Some(nb)));
        assert_eq!(h.u.is_imaginary_connection(&h, 2), want);
    }
}

/// Behaviour: the neighbour is looked up one cell over in the direction of the edge, with this piece's network id. Why: the original adds edgeToCellOffset[edge] to its cell and passes its own network id.
#[test]
fn imaginary_connection_looks_one_cell_over() {
    let offsets = [(-1, 0), (0, -1), (1, 0), (0, 1)];
    for (edge, (dx, dz)) in offsets.into_iter().enumerate() {
        reset();
        let h = host_with(0, 0, 0x8000_0000);
        h.u.cell_x_set(10);
        h.u.cell_z_set(20);
        h.u.gziid_set(0x55);
        NEIGHBOURS.with(|n| n.borrow_mut().push(None));
        let _ = h.u.is_imaginary_connection(&h, i32::try_from(edge).unwrap());
        let want = format!(" find({},{},00000055)=0", 10 + dx, 20 + dz);
        assert_eq!(LOG.with(|l| l.borrow().clone()), want);
    }
}

/// Behaviour: changing a texture-selecting network bit marks the piece dirty. Why: the original sets its dirty byte when bits 0x30000 differ before and after the flag change.
#[test]
fn texture_flag_change_marks_dirty() {
    for bit in [0x1_0000, 0x2_0000] {
        let h = host();
        h.u.set_network_flag(&h, bit);
        assert!(h.u.dirty_340_get());
        assert_eq!(h.n.get_network_flag(), bit);
    }
}

/// Behaviour: setting a bit outside the texture bits, or one already set, leaves the dirty byte alone. Why: the original only reacts to a change inside 0x30000.
#[test]
fn other_flag_change_leaves_clean() {
    let h = host();
    h.u.set_network_flag(&h, QUAD);
    assert!(!h.u.dirty_340_get());
    h.n.network_flag.set(0x1_0000);
    h.u.set_network_flag(&h, 0x1_0000);
    assert!(!h.u.dirty_340_get());
}

/// Behaviour: clearing a texture bit marks the piece dirty, and clearing a bit that is not set does not. Why: the original's clear mirrors the set: it compares the flags before and after under the 0x30000 mask.
#[test]
fn clearing_texture_flag_marks_dirty() {
    let h = host_with(0, 0, 0x2_0000);
    h.u.clear_network_flag(&h, 0x1_0000);
    assert!(!h.u.dirty_340_get());
    h.u.clear_network_flag(&h, 0x2_0000);
    assert!(h.u.dirty_340_get());
    assert_eq!(h.n.get_network_flag(), 0);
}

/// Behaviour: the save record starts with version 3, the two draw-attribute bytes, the attribute float and the wall count. Why: the original writes the version word, then the base occupant, then those fields in that order.
#[test]
fn save_starts_with_version_and_draw_attributes() {
    let _ = log_take();
    let h = host();
    h.attrs.set([0x0201, 0, 0, 0, 1.5f32.to_bits()]);
    h.u.wall_count_set(4);
    let s = FakeOStream::new("s");
    assert!(h.u.write(&h, &*s));
    let log = log_take();
    let lines: Vec<&str> = log.lines().take(5).collect();
    assert_eq!(
        lines,
        ["s.SetUint16(0x3)", "s.SetUint8(0x1)", "s.SetUint8(0x2)", "s.SetFloat32(1.5)", "s.SetUint32(0x4)"]
    );
}

/// Behaviour: the save record ends with the matrix, the cell, the three flags, the terrain heights, the model height and the two ids. Why: the original writes the transform as sixteen floats, then both cell coordinates, three booleans as bytes, four floats, one float and two unsigned words.
#[test]
fn save_tail_order() {
    let _ = log_take();
    let h = host();
    h.u.cell_x_set(5);
    h.u.cell_z_set(-3);
    h.u.quad_flip_328_set(true);
    h.u.tri_b_32a_set(true);
    h.u.terrain_heights_set([1.5, 2.5, 3.5, 4.5]);
    h.u.model_y_set(0.25);
    h.u.gziid_set(0x1234);
    h.u.value_348_set(7);
    let s = FakeOStream::new("s");
    assert!(h.u.write(&h, &*s));
    let log = log_take();
    let lines: Vec<&str> = log.lines().collect();
    let identity = ["1", "0", "0", "0", "0", "1", "0", "0", "0", "0", "1", "0", "0", "0", "0", "1"];
    let mut want: Vec<String> = identity.iter().map(|v| format!("s.SetFloat32({v})")).collect();
    for tail in [
        "s.SetSint32(0x5)",
        "s.SetSint32(0xfffffffd)",
        "s.SetUint8(0x1)",
        "s.SetUint8(0x0)",
        "s.SetUint8(0x1)",
        "s.SetFloat32(1.5)",
        "s.SetFloat32(2.5)",
        "s.SetFloat32(3.5)",
        "s.SetFloat32(4.5)",
        "s.SetFloat32(0.25)",
        "s.SetUint32(0x1234)",
        "s.SetUint32(0x7)",
    ] {
        want.push(tail.to_string());
    }
    let end = lines.len() - 1;
    assert_eq!(lines[end - want.len()..end], want[..]);
}

/// Behaviour: a save record of any other version is rejected after reading only the version. Why: the original returns 0 right after the version word unless it is 3.
#[test]
fn load_rejects_other_versions() {
    let _ = log_take();
    let h = host();
    let s = FakeIStream::new("s");
    assert!(!h.u.read(&h, &*s));
    assert_eq!(log_take().lines().count(), 1);
}
