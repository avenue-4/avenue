//! `FindPipeOccupant` and `FindPipeConnectionOccupant` return the network-occupant and occupant interfaces, which are the primary base interface of each occupant type.
//! The out pointer is cleared first. If several occupants in the cell answer the interface query, the last one wins.
use super::*;
use crate::fakes::Val;
use crate::fakes::{FakeNetworkOccupantInterface, FakeOccupantInterface, FakeOccupantManagerInterface};
use av_iface::prelude::ctx;

fn install(occs: Vec<Rc<dyn OccupantInterface>>) -> Rc<FakeOccupantManagerInterface> {
    let om = FakeOccupantManagerInterface::new("om");
    om.on("GetOccupantsByStandardCityCells_2", move |c| {
        let v = c.any_mut::<Vec<Rc<dyn OccupantInterface>>>(0).expect("out list");
        v.extend(occs.iter().cloned());
        c.ret = Val::Int(1);
    });
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    om
}

#[test]
fn find_pipe_occupant_keeps_the_last_hit_as_network_occupant() {
    let plain = FakeOccupantInterface::new("plain");
    let a = FakeOccupantInterface::new("a");
    let na = FakeNetworkOccupantInterface::new("na");
    a.iid(IID_FIND_PIPE_OCCUPANT, Some(na.clone() as framework::DynObj));
    let b = FakeOccupantInterface::new("b");
    let nb = FakeNetworkOccupantInterface::new("nb");
    b.iid(IID_FIND_PIPE_OCCUPANT, Some(nb.clone() as framework::DynObj));
    install(vec![a as Rc<dyn OccupantInterface>, b as Rc<dyn OccupantInterface>, plain as Rc<dyn OccupantInterface>]);
    let got = PipeTool::find_pipe_occupant(3, 4).expect("the pipe");
    assert_eq!(Rc::as_ptr(&got).cast::<u8>(), Rc::as_ptr(&nb).cast::<u8>());
    ctx().set_occupant_manager(None);
}

#[test]
fn find_pipe_occupant_is_none_when_nothing_answers() {
    let plain = FakeOccupantInterface::new("plain");
    install(vec![plain as Rc<dyn OccupantInterface>]);
    assert!(PipeTool::find_pipe_occupant(0, 0).is_none());
    ctx().set_occupant_manager(None);
}

#[test]
fn find_pipe_connection_occupant_hands_out_the_occupant() {
    let c = FakeOccupantInterface::new("conn");
    let face = FakeOccupantInterface::new("face");
    c.iid(IID_FIND_PIPE_CONNECTION_OCCUPANT, Some(face.clone() as framework::DynObj));
    // A pipe (QI 0x49c05b9f) is not a connection.
    let p = FakeOccupantInterface::new("pipe");
    p.iid(IID_FIND_PIPE_OCCUPANT, Some(FakeNetworkOccupantInterface::new("np") as framework::DynObj));
    install(vec![c as Rc<dyn OccupantInterface>, p as Rc<dyn OccupantInterface>]);
    let conn = PipeTool::find_pipe_connection_occupant(1, 1).expect("the connection");
    assert_eq!(Rc::as_ptr(&conn).cast::<u8>(), Rc::as_ptr(&face).cast::<u8>());
    assert!(PipeTool::find_pipe_occupant(1, 1).is_some());
    ctx().set_occupant_manager(None);
}

/// The typed getters answer exactly what the interface lookup by class id answered: a pipe is the
/// only occupant that is a pipe occupant, a pipe connection the only one that is a pipe connection.
/// The water view draws a pipe or a connection per cell from these two answers, so a subway (same
/// classes, other kind) must answer neither.
#[test]
fn typed_pipe_getters_match_the_class_kind() {
    use crate::underground_connection_occupant_com::UndergroundConnectionOccupantCom as Conn;
    use crate::underground_occupant_com::UndergroundOccupantCom as Under;
    let same = |a: *const u8, b: *const u8| a == b;

    let pipe = Under::new_pipe();
    let got = pipe.as_pipe_occupant().expect("a pipe is a pipe occupant");
    assert!(same(Rc::as_ptr(&got).cast(), Rc::as_ptr(&pipe).cast()));
    assert!(pipe.as_pipe_connection_occupant().is_none());

    let subway = Under::new_subway();
    assert!(subway.as_pipe_occupant().is_none());
    assert!(subway.as_pipe_connection_occupant().is_none());

    let conn = Conn::new_pipe();
    let got = conn.as_pipe_connection_occupant().expect("a pipe connection is a pipe connection occupant");
    assert!(same(Rc::as_ptr(&got).cast(), Rc::as_ptr(&conn).cast()));
    assert!(conn.as_pipe_occupant().is_none());

    let subway_conn = Conn::new_subway();
    assert!(subway_conn.as_pipe_connection_occupant().is_none());
    assert!(subway_conn.as_pipe_occupant().is_none());
}
