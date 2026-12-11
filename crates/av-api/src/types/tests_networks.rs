//! The solved-cell record used by the network tool, and the network faces.
use super::*;

#[test]
fn solved_cell_record() {
    // The record is 12 bytes: three 4-byte slots, which the vector sizing depends on.
    assert_eq!(std::mem::size_of::<NetworkToolSolvedCell>(), 12);
    let d = NetworkToolSolvedCell::default();
    assert_eq!((d.id, d.rotation, d.cell), (0, 0, 0));
    let c = NetworkToolSolvedCell { id: 0x5d00, rotation: 0x83, cell: 3 | 7 << 16 };
    assert_eq!(c.rotation_only(), 3);
    assert_eq!(c.flipped(), 1);
    let n = NetworkToolSolvedCell { rotation: 0x02, ..c };
    assert_eq!((n.rotation_only(), n.flipped()), (2, 0));
    assert_eq!(c, c.clone());
    assert_ne!(c, n);
}

#[test]
fn pipe_faces_are_the_primary_bases() {
    // The aliases name the interface the original object starts with, at the first slot.
    fn takes_occ(_: Option<std::rc::Rc<PipeConnectionOccupant>>) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        None
    }
    fn takes_net(_: Option<std::rc::Rc<PipeOccupant>>) -> Option<std::rc::Rc<dyn NetworkOccupantInterface>> {
        None
    }
    fn takes_tool(t: Option<std::rc::Rc<NetworkTool>>) -> Option<std::rc::Rc<dyn NetworkToolInterface>> {
        t
    }
    assert!(takes_occ(None).is_none() && takes_net(None).is_none() && takes_tool(None).is_none());
}
