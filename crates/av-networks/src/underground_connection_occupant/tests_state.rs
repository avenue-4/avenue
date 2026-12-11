//! Tests of the underground connection occupant: constants, fresh state, bounding box, wall/floor/highlight geometry, the building link and the vertex stream format.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{OccupantInterface, OccupantManagerInterface};

use super::*;
use crate::fakes::{FakeIStream, FakeOStream, FakeOccupantInterface, FakeOccupantManagerInterface};

type Words = Rc<RefCell<VecDeque<(char, u64)>>>;

fn vertex(x: f32, y: f32, z: f32, color: [u8; 4], u: f32, v: f32) -> VfV3fC4ubT2f {
    VfV3fC4ubT2f { x, y, z, color, u, v }
}

fn key(p: &VfV3fC4ubT2f) -> ([u32; 3], [u8; 4], [u32; 2]) {
    ([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()], p.color, [p.u.to_bits(), p.v.to_bits()])
}

/// A test occupant with a one-cell square of corners at y = -5 and distinct heights above them.
fn square() -> UndergroundConnectionOccupant {
    let o = UndergroundConnectionOccupant::new();
    o.corners_set([
        vertex(16.0, -5.0, 16.0, [1, 2, 3, 0x80], 0.0, 0.0),
        vertex(16.0, -5.0, 32.0, [4, 5, 6, 0x81], 0.0, 1.0),
        vertex(32.0, -5.0, 32.0, [7, 8, 9, 0x82], 1.0, 1.0),
        vertex(32.0, -5.0, 16.0, [10, 11, 12, 0x83], 1.0, 0.0),
    ]);
    o.top_heights_set([3.0, 4.0, 5.0, 6.0]);
    o
}

fn out_stream() -> (Rc<FakeOStream>, Words) {
    let words: Words = Rc::default();
    let s = FakeOStream::new("out");
    for (slot, kind) in [("SetUint32", 'u'), ("SetFloat32", 'f'), ("SetUint8", 'b')] {
        let w = words.clone();
        s.on(slot, move |c| w.borrow_mut().push_back((kind, c.int(0))));
    }
    (s, words)
}

fn in_stream(words: &Words) -> Rc<FakeIStream> {
    let s = FakeIStream::new("in");
    for (slot, kind) in [("GetUint32", 'u'), ("GetFloat32", 'f'), ("GetUint8", 'b')] {
        let w = words.clone();
        s.on(slot, move |c| {
            let (k, v) = w.borrow_mut().pop_front().expect("stream ran dry");
            assert_eq!(k, kind);
            c.out(0, v);
            c.ret = crate::fakes::Val::Int(1);
        });
    }
    s
}

/// Behaviour: the class id, the sort value and the second interface id are the original's. Why: the original returns -1978429052 for both the class id and the sort value, and accepts -1451864948 as a second interface id.
#[test]
fn class_ids() {
    let o = UndergroundConnectionOccupant::new();
    assert_eq!(o.get_gzclsid(), 0x8a13_9184);
    assert_eq!(o.get_gzclsid(), (-1_978_429_052i32).cast_unsigned());
    assert_eq!(IID_UNDERGROUND_CONNECTION_OCCUPANT_2, (-1_451_864_948i32).cast_unsigned());
    let mut v = 0;
    o.get_sort_value(&mut v);
    assert_eq!(v, 0x8a13_9184);
}

/// Behaviour: the connection has no view-dependent model. Why: the original returns 0.
#[test]
fn has_no_view_dependent_model() {
    assert!(!UndergroundConnectionOccupant::new().has_view_dependent_model());
}

/// Behaviour: the hidden-triangle flags are false, true, true. Why: the original writes 0, 1, 1 into its three out parameters.
#[test]
fn hidden_triangle_flags() {
    let o = UndergroundConnectionOccupant::new();
    let (mut a, mut b, mut c) = (true, false, false);
    o.get_hidden_triangles(&mut a, &mut b, &mut c);
    assert_eq!((a, b, c), (false, true, true));
}

/// Behaviour: the trench lies 15 units below the building and the highlight colour is the original's constant. Why: the original builds the bottom height as building - 15 and writes 1692960639 into the highlight vertex colour.
#[test]
fn trench_depth_and_highlight_color() {
    assert_eq!(TRENCH_DEPTH, -15.0);
    assert_eq!(HIGHLIGHT_COLOR, 1_692_960_639);
}

/// Behaviour: a new connection starts with identity matrices, empty geometry, no links and no pending rebuild. Why: the original constructor sets both matrices to identity and zeroes everything else.
#[test]
fn fresh_connection_state() {
    let o = UndergroundConnectionOccupant::new();
    assert_eq!(o.model_matrix_get(), IDENTITY4);
    assert_eq!(o.piece_matrix_get(), IDENTITY4);
    assert!(o.walls.borrow().iter().all(Vec::is_empty));
    assert!(o.floor.borrow().is_empty() && o.highlight.borrow().is_empty() && o.piece.borrow().is_empty());
    assert!(o.underground_occupant.borrow().is_none() && o.building_occupant.borrow().is_none());
    assert_eq!((o.wall_count_get(), o.watered_state_get(), o.connection_id_get()), (0, 0, 0));
    assert!(!o.model_state_changed_get() && !o.loaded_get());
    assert_eq!(o.position_get(), [0.0; 3]);
    assert_eq!(o.top_heights_get(), [0.0; 4]);
}

/// Behaviour: the stored position is what get returns after set. Why: the original copies the three floats to and from the same fields.
#[test]
fn position_round_trip() {
    let o = UndergroundConnectionOccupant::new();
    o.set_position(&[1.5, -2.0, 300.25]);
    let mut p = [0.0; 3];
    o.get_position(&mut p);
    assert_eq!(p, [1.5, -2.0, 300.25]);
}

/// Behaviour: the bounding box spans the four corners in x and z, and runs from the lowest corner to the highest top. Why: the original starts both ends at the position and widens them by each corner, taking the maximum y from the top heights.
#[test]
fn bounding_box_covers_the_corners_and_tops() {
    let o = square();
    o.set_position(&[20.0, 0.0, 20.0]);
    let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
    o.get_bounding_box(&mut lo, &mut hi);
    assert_eq!(lo, [16.0, -5.0, 16.0]);
    assert_eq!(hi, [32.0, 6.0, 32.0]);
}

/// Behaviour: a position outside the corners stretches the box. Why: both ends of the original's box start at the position, so a far position stays as an extreme.
#[test]
fn bounding_box_includes_the_position() {
    let o = square();
    o.set_position(&[100.0, 50.0, 2.0]);
    let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
    o.get_bounding_box(&mut lo, &mut hi);
    assert_eq!(lo, [16.0, -5.0, 2.0]);
    assert_eq!(hi, [100.0, 50.0, 32.0]);
}

/// Behaviour: the world bounds are the same box. Why: the original's world-bounds call just asks for the bounding box of both ends.
#[test]
fn world_bounds_equal_the_bounding_box() {
    let o = square();
    o.set_position(&[20.0, 0.0, 20.0]);
    let mut b = BoundingBox::default();
    o.get_world_bounds(&mut b);
    assert_eq!([b.min.x, b.min.y, b.min.z], [16.0, -5.0, 16.0]);
    assert_eq!([b.max.x, b.max.y, b.max.z], [32.0, 6.0, 32.0]);
}

/// Behaviour: the first model-state change records the bounding box and later ones leave it alone. Why: the original acts once, guarded by the geometry flag.
#[test]
fn model_state_changed_acts_once() {
    let o = square();
    o.set_position(&[20.0, 0.0, 20.0]);
    o.model_state_changed();
    assert!(o.model_state_changed_get());
    assert_eq!(o.bounding_box_get(), [[16.0, -5.0, 16.0], [32.0, 6.0, 32.0]]);
    o.top_heights_set([100.0; 4]);
    o.model_state_changed();
    assert_eq!(o.bounding_box_get()[1][1], 6.0);
}

/// Behaviour: building the walls creates four walls of four vertices each. Why: the original adds one quad for each of the corner pairs (1,0), (0,3), (3,2), (2,1) and counts them.
#[test]
fn create_walls_makes_four_quads() {
    let o = square();
    o.create_walls();
    assert_eq!(o.wall_count_get(), 4);
    assert!(o.walls.borrow().iter().all(|w| w.len() == 4));
    assert!(o.model_state_changed_get());
}

/// Behaviour: rebuilding the walls replaces them rather than adding more. Why: the original empties the four wall lists and restarts its counter before adding.
#[test]
fn create_walls_twice_does_not_grow() {
    let o = square();
    o.create_walls();
    o.create_walls();
    assert_eq!(o.wall_count_get(), 4);
    assert!(o.walls.borrow().iter().all(|w| w.len() == 4));
}

/// Behaviour: the floor repeats the four corners in white and keeps each corner's alpha. Why: the original copies each corner and overwrites only the red, green and blue colour bytes with 255.
#[test]
fn create_floor_copies_corners_in_white() {
    let o = square();
    o.create_floor();
    let floor = o.floor.borrow();
    assert_eq!(floor.len(), 4);
    let corners = o.corners_get();
    for (f, c) in floor.iter().zip(corners.iter()) {
        assert_eq!(([f.x, f.y, f.z], [f.u, f.v]), ([c.x, c.y, c.z], [c.u, c.v]));
        assert_eq!(f.color, [0xff, 0xff, 0xff, c.color[3]]);
    }
}

/// Behaviour: rebuilding the floor replaces it. Why: the original resets the floor's end to its start before it adds the corners.
#[test]
fn create_floor_twice_does_not_grow() {
    let o = square();
    o.create_floor();
    o.create_floor();
    assert_eq!(o.floor.borrow().len(), 4);
}

/// Behaviour: the highlight has one vertex per corner, raised to that corner's top height and tinted with the highlight colour. Why: the original copies each corner, sets its y to the top height and writes the colour constant.
#[test]
fn create_highlight_raises_each_corner() {
    let o = square();
    o.create_highlight();
    let h = o.highlight.borrow();
    assert_eq!(h.len(), 4);
    let corners = o.corners_get();
    let tops = o.top_heights_get();
    let mut seen = [false; 4];
    for v in h.iter() {
        let i = (0..4).find(|&i| corners[i].x == v.x && corners[i].z == v.z).expect("a corner");
        assert_eq!(v.y, tops[i]);
        assert_eq!(v.color, HIGHLIGHT_COLOR.to_le_bytes());
        seen[i] = true;
    }
    assert!(seen.iter().all(|&s| s));
}

/// Behaviour: highlight 0 empties the highlight and anything else rebuilds it. Why: the original resets the highlight's end for 0 and calls the highlight builder otherwise.
#[test]
fn set_highlight_toggles_the_highlight() {
    let o = square();
    o.set_highlight(1, false);
    assert_eq!(o.highlight.borrow().len(), 4);
    o.set_highlight(0, false);
    assert!(o.highlight.borrow().is_empty());
    o.set_highlight(2, true);
    assert_eq!(o.highlight.borrow().len(), 4);
}

/// Behaviour: updating the network occupant with no underground occupant does nothing. Why: the original returns when its underground occupant pointer is null.
#[test]
fn update_network_occupant_without_underground_is_harmless() {
    let o = square();
    o.update_network_occupant();
    assert!(o.underground_occupant.borrow().is_none());
}

/// Behaviour: the building link keeps one reference to the building and drops it again. Why: the original adds a reference for a new building and releases the old one when replacing it.
#[test]
fn building_link_holds_a_reference() {
    ctx().set_occupant_manager(Some(FakeOccupantManagerInterface::new("om") as Rc<dyn OccupantManagerInterface>));
    let o = square();
    let me: Rc<dyn OccupantInterface> = FakeOccupantInterface::new("me");
    let b: Rc<dyn OccupantInterface> = FakeOccupantInterface::new("b");
    o.set_building_occupant(&me, Some(&b));
    assert_eq!(Rc::strong_count(&b), 2);
    o.set_building_occupant(&me, Some(&b));
    assert_eq!(Rc::strong_count(&b), 2);
    ctx().set_occupant_manager(None);
}

/// Behaviour: clearing the building removes the connection from the occupant manager once. Why: the original asks the manager to remove this occupant (with the flag set) when the new building is null and differs from the old one.
#[test]
fn clearing_the_building_removes_the_connection() {
    let om = FakeOccupantManagerInterface::new("om");
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    let o = square();
    let me: Rc<dyn OccupantInterface> = FakeOccupantInterface::new("me");
    let b: Rc<dyn OccupantInterface> = FakeOccupantInterface::new("b");
    o.set_building_occupant(&me, Some(&b));
    assert_eq!(om.count("RemoveOccupant"), 0);
    o.set_building_occupant(&me, None);
    assert_eq!(om.count("RemoveOccupant"), 1);
    assert!(o.building_occupant.borrow().is_none());
    assert_eq!(Rc::strong_count(&b), 1);
    ctx().set_occupant_manager(None);
}

/// Behaviour: clearing a building that is already clear does nothing. Why: the original returns at once when the new value equals the stored one.
#[test]
fn clearing_an_empty_building_link_does_nothing() {
    let om = FakeOccupantManagerInterface::new("om");
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    let o = square();
    let me: Rc<dyn OccupantInterface> = FakeOccupantInterface::new("me");
    o.set_building_occupant(&me, None);
    assert_eq!(om.count("RemoveOccupant"), 0);
    ctx().set_occupant_manager(None);
}

/// Behaviour: a save with a version other than 2 is refused after reading only the version. Why: the original returns false when the 16-bit version is not 2, before it reads anything else.
#[test]
fn read_rejects_other_versions() {
    let o = UndergroundConnectionOccupant::new();
    let s = FakeIStream::new("in");
    s.on("GetUint16", |c| c.out(0, 3));
    assert!(!o.read(&*s));
    assert_eq!(s.count("GetUint32"), 0);
    assert!(!o.loaded_get());
}

/// Behaviour: the vertex list is written as a count followed by nine values per vertex (five floats and four colour bytes). Why: the original writes the vertex count, then x, y, z, u, v and the colour bytes of each vertex.
#[test]
fn vertex_list_stream_shape() {
    let (s, words) = out_stream();
    let list = vec![vertex(1.0, 2.0, 3.0, [4, 5, 6, 7], 0.25, 0.75), vertex(8.0, 9.0, 10.0, [1, 1, 1, 1], 0.0, 1.0)];
    write_to_stream(&*s, &list);
    let w = words.borrow();
    assert_eq!(w.len(), 1 + 2 * 9);
    assert_eq!(w[0], ('u', 2));
    assert_eq!(w.iter().filter(|(k, _)| *k == 'f').count(), 10);
    assert_eq!(w.iter().filter(|(k, _)| *k == 'b').count(), 8);
}

/// Behaviour: a vertex list survives a write and a read. Why: the original reads the count, resizes the list and reads each vertex's fields in the order they were written.
#[test]
fn vertex_list_round_trip() {
    let (s, words) = out_stream();
    let list =
        vec![vertex(1.0, 2.0, 3.0, [4, 5, 6, 7], 0.25, 0.75), vertex(-8.0, 9.5, 10.0, [250, 1, 0, 255], 0.0, 1.0)];
    write_to_stream(&*s, &list);
    let mut back = vec![vertex(9.0, 9.0, 9.0, [9; 4], 9.0, 9.0)];
    read_from_stream(&*in_stream(&words), &mut back);
    assert_eq!(back.iter().map(key).collect::<Vec<_>>(), list.iter().map(key).collect::<Vec<_>>());
}

/// Behaviour: an empty vertex list round trips as an empty list, replacing old contents. Why: the original resizes the destination to the count read, which is 0.
#[test]
fn empty_vertex_list_round_trip() {
    let (s, words) = out_stream();
    write_to_stream(&*s, &[]);
    assert_eq!(words.borrow().len(), 1);
    let mut back = vec![VfV3fC4ubT2f::default(); 3];
    read_from_stream(&*in_stream(&words), &mut back);
    assert!(back.is_empty());
}

/// Behaviour: a vertex count of u32::MAX in a corrupt record ends at the first failed read with the vertices read so far. Why: the count comes from the file and must not size an allocation.
#[test]
fn corrupt_vertex_count_does_not_allocate() {
    let dry = Rc::new(std::cell::Cell::new(false));
    let s = FakeIStream::new("in");
    let first = std::cell::Cell::new(true);
    let d = dry.clone();
    s.on("GetUint32", move |c| {
        if first.replace(false) {
            c.out(0, u64::from(u32::MAX));
        }
        c.ret = crate::fakes::Val::Int(1);
        // Every later read sees an exhausted stream.
        d.set(true);
    });
    for slot in ["GetFloat32", "GetUint8"] {
        let d = dry.clone();
        s.on(slot, move |c| {
            d.set(true);
            c.ret = crate::fakes::Val::Int(0);
        });
    }
    let d = dry.clone();
    s.on("GetError", move |c| c.ret = crate::fakes::Val::Int(u64::from(d.get())));
    let mut v = vec![VfV3fC4ubT2f::default(); 2];
    read_from_stream(&*s, &mut v);
    assert!(v.len() <= 1);
}

/// Behaviour: a watered state outside the two shade entries read from a save is clamped, so rendering never indexes past the shade table. Why: the saved value is untrusted and indexes a two-entry table.
#[test]
fn read_clamps_out_of_range_watered_state() {
    let o = UndergroundConnectionOccupant::new();
    let s = FakeIStream::new("in");
    // The first u16 is this class's version (2); the next is the embedded base occupant's version (4).
    // Any other value makes the read bail out before the watered state, which would hide the clamp.
    let reads = std::cell::Cell::new(0u32);
    s.on("GetUint16", move |c| {
        reads.set(reads.get() + 1);
        c.out(0, if reads.get() == 1 { 2 } else { 4 });
    });
    s.on("GetSint32", |c| c.out(0, 99));
    s.on("GetUint32", |c| c.out(0, 0));
    // A fresh occupant starts at 0, so reaching 1 proves the read ran and clamped 99 down.
    assert_eq!(o.watered_state_get(), 0);
    assert!(o.read(&*s));
    assert_eq!(o.watered_state_get(), 1);
}
