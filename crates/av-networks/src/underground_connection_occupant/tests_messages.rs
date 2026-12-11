//! The underground connection's handling of the underground piece messages (`0x8b87a974` placed,
//! `0x8b87a975` removed). Every connection in the city hears every one of them, so the handlers
//! must not query the message's occupant once per connection: the occupant is decoded once per
//! message and each connection only compares its own cell and piece with the decoded ones.
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::FakeOccupantInterface;
use framework::message2::{MessageRef, TargetRef};

use super::*;

thread_local! {
    /// The `query_occupant_interface` calls made on [`This`] so far.
    static QUERIES: Cell<u64> = const { Cell::new(0) };
}

fn queries() -> u64 {
    QUERIES.with(Cell::get)
}

fn decodes() -> u64 {
    MESSAGE_DECODES.with(Cell::get)
}

/// An underground piece (a run of pipe) on a cell; records each `slot_108` call.
struct Piece {
    me: Weak<Piece>,
    cell: (i32, i32),
    walls: RefCell<Vec<bool>>,
}

impl Piece {
    fn at(x: i32, z: i32) -> Rc<Piece> {
        Rc::new_cyclic(|me| Piece { me: me.clone(), cell: (x, z), walls: RefCell::default() })
    }
    fn occupant(self: &Rc<Self>) -> Rc<dyn OccupantInterface> {
        let o: Rc<dyn OccupantInterface> = self.clone();
        framework::concrete_slot::publish_role(&o);
        o
    }
    fn underground(self: &Rc<Self>) -> Rc<dyn UndergroundOccupantVirtuals> {
        self.clone()
    }
}

impl framework::Object for Piece {}

impl FakeOccupantInterface for Piece {
    fn underground_piece_kind(&self) -> Option<UndergroundPieceKind> {
        Some(UndergroundPieceKind::Pipe)
    }
    fn as_underground_occupant(&self) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        self.me.upgrade().map(|p| p as Rc<dyn UndergroundOccupantVirtuals>)
    }
}

impl UndergroundOccupantVirtuals for Piece {
    fn get_hidden_triangles(&self, _a: &mut bool, _b: &mut bool, _c: &mut bool) {}
    fn model_state_changed(&self, _changed: bool) {}
    fn get_cell(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.cell;
    }
    fn slot_108(&self, v: bool) {
        self.walls.borrow_mut().push(v);
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me.upgrade().expect("alive")
    }
    fn get_query_data(&self, _a: &mut u32, _b: &mut i32, _c: &mut [f32; 4], _d: &mut f32) {}
}

/// The connection's own occupant (a building hookup): not an underground piece.
struct Hookup;
impl framework::Object for Hookup {}
impl FakeOccupantInterface for Hookup {
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = [8.0, 10.0, 8.0];
    }
}

/// The complete object behind a connection: its own occupant, and the pipe query the subclasses
/// make (an underground pipe piece, nothing else), counted.
struct This {
    occ: Rc<dyn OccupantInterface>,
}

impl UndergroundConnectionThis for This {
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.occ.clone()
    }
    fn message_target(&self) -> TargetRef {
        unreachable!("no message target in these tests")
    }
    fn query_occupant_interface(&self, occ: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        QUERIES.with(|n| n.set(n.get() + 1));
        if occ.underground_piece_kind() != Some(UndergroundPieceKind::Pipe) {
            return None;
        }
        occ.as_underground_occupant()
    }
    fn update_network_occupant(&self) {}
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        None
    }
}

/// A connection on cell (x, z) with its complete object, which the caller keeps alive.
struct Conn {
    c: UndergroundConnectionOccupant,
    this: Rc<dyn UndergroundConnectionThis>,
}

impl Conn {
    fn at(x: i32, z: i32) -> Conn {
        let occ: Rc<dyn OccupantInterface> = Rc::new(Hookup);
        framework::concrete_slot::publish_role(&occ);
        let this: Rc<dyn UndergroundConnectionThis> = Rc::new(This { occ });
        let c = UndergroundConnectionOccupant::new();
        c.set_this(Rc::downgrade(&this));
        c.cell_x_set(x);
        c.cell_z_set(z);
        Conn { c, this }
    }
    fn own_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.this.occupant()
    }
    fn piece_ptr(&self) -> Option<*const ()> {
        self.c.underground_occupant.borrow().as_ref().map(|u| Rc::as_ptr(u).cast::<()>())
    }
}

/// The message `ty` posted by `occ`: its address in data 1 and the occupant itself as the unknown.
fn message_from(ty: u32, occ: &Rc<dyn OccupantInterface>) -> MessageRef {
    let m = framework::message2::make::<msg::OccupantInit>(&msg::OccupantInit {
        occupant_ptr: occ_addr(&**occ),
        occupant: Some(occ.clone()),
        flag4: false,
        occupant_type: 0,
        data: 0,
    });
    m.set_type(ty);
    m
}

fn deliver(conns: &[Conn], m: &MessageRef) {
    for k in conns {
        assert!(k.c.do_message(m));
    }
}

/// Behaviour: a placed pipe piece is adopted by the connections on its cell only, the others keep
/// what they had. Why: the original compares the piece's cell with each connection's cell.
#[test]
fn a_placed_piece_is_adopted_by_the_connections_on_its_cell() {
    let conns = [Conn::at(1, 1), Conn::at(2, 1), Conn::at(1, 1)];
    let piece = Piece::at(1, 1);
    deliver(&conns, &message_from(MSG_UNDERGROUND_CONNECTION_8B87A974, &piece.occupant()));
    let want = Some(Rc::as_ptr(&piece.underground()).cast::<()>());
    assert_eq!([conns[0].piece_ptr(), conns[1].piece_ptr(), conns[2].piece_ptr()], [want, None, want]);
}

/// Behaviour: a removed piece is dropped by the connections holding it only. Why: the original
/// compares the removed piece with the one each connection holds.
#[test]
fn a_removed_piece_is_dropped_by_the_connections_holding_it() {
    let conns = [Conn::at(1, 1), Conn::at(2, 1)];
    let (held, other) = (Piece::at(1, 1), Piece::at(2, 1));
    *conns[0].c.underground_occupant.borrow_mut() = Some(held.underground());
    *conns[1].c.underground_occupant.borrow_mut() = Some(other.underground());
    deliver(&conns, &message_from(MSG_UNDERGROUND_CONNECTION_8B87A975, &held.occupant()));
    assert_eq!(conns[0].piece_ptr(), None);
    assert_eq!(conns[1].piece_ptr(), Some(Rc::as_ptr(&other.underground()).cast::<()>()));
}

/// Behaviour: inside a giant city's replay, a connection's own placement message still opens the
/// walls of the pipe it sits on. Why: the replay only skips the search for a foreign piece to
/// adopt; the original handles the connection's own message by calling the piece's wall rebuild,
/// and without it pipes under replayed buildings keep walls built before the building existed.
#[test]
fn inside_the_replay_a_connections_own_message_still_rebuilds_its_pipe_walls() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let conn = Conn::at(3, 4);
    let pipe = Piece::at(3, 4);
    *conn.c.underground_occupant.borrow_mut() = Some(pipe.underground());
    let own = message_from(MSG_UNDERGROUND_CONNECTION_8B87A974, &conn.own_occupant());
    with_giant_replay_defer_underground_connections(|| {
        assert!(giant_replay_defer_underground_connections());
        assert!(conn.c.do_message(&own));
    });
    assert_eq!(*pipe.walls.borrow(), vec![true]);
}

/// Behaviour: inside a giant city's replay, a removed piece is still dropped by the connection
/// holding it. Why: deferring the removal leaves the connection pointing at a piece that is gone.
#[test]
fn inside_the_replay_a_removed_piece_is_still_dropped() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let conn = Conn::at(1, 1);
    let held = Piece::at(1, 1);
    *conn.c.underground_occupant.borrow_mut() = Some(held.underground());
    let removed = message_from(MSG_UNDERGROUND_CONNECTION_8B87A975, &held.occupant());
    with_giant_replay_defer_underground_connections(|| assert!(conn.c.do_message(&removed)));
    assert_eq!(conn.piece_ptr(), None);
}

/// The occupant decodes and pipe queries made delivering `messages` placements, on a far cell, to
/// `n` connections.
fn decode_work_delivering(n: i32, messages: usize) -> u64 {
    let conns: Vec<Conn> = (0..n).map(|i| Conn::at(i % 1000, i / 1000)).collect();
    let pieces: Vec<Rc<Piece>> = (0..messages).map(|_| Piece::at(5000, 5000)).collect();
    let before = queries() + decodes();
    for p in &pieces {
        deliver(&conns, &message_from(MSG_UNDERGROUND_CONNECTION_8B87A974, &p.occupant()));
    }
    queries() + decodes() - before
}

/// Behaviour: a placed piece no connection sits on is decoded once, whatever the number of
/// connections, and costs no pipe query. Why: every water and subway hookup in the city hears every
/// placement; one decode and query per hookup per placed pipe made a long pipe drag cost
/// connections times pieces queries.
#[test]
fn a_placement_far_from_every_connection_is_decoded_once() {
    assert_eq!(decode_work_delivering(100, 3), 3);
}

/// Guardrail: a pipe drag of N pieces heard by N connections (both grow with the city) costs decode
/// work linear in N, measured at N = 100 and N = 2000. Each connection only compares integers.
#[test]
fn a_drag_heard_by_every_connection_decodes_linearly() {
    let (small, large) = (decode_work_delivering(100, 100), decode_work_delivering(2000, 2000));
    let ratio = framework::complexity::assert_linear("connection decode work", 100, small, 2000, large);
    assert_eq!(ratio, 20.0, "{small} -> {large}");
}

/// Negative control: one decode and one query per connection per message (the broadcast without the
/// shared decode) is quadratic in such a drag, which the guardrail rejects.
#[test]
fn a_drag_guardrail_rejects_a_decode_per_connection_per_message() {
    let per_pair = |n: u64| 2 * n * n;
    assert!(!framework::complexity::grows_linearly(100, per_pair(100), 2000, per_pair(2000)));
}
