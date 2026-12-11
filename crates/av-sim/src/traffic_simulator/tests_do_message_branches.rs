use super::*;
use framework::message2::{Message2 as _, StandardMessage};

fn msg(t: u32, d: [u64; 3]) -> MessageRef {
    let m = StandardMessage::with_type(t);
    for (i, v) in d.iter().enumerate() {
        m.set_data(i + 1, *v);
    }
    m
}

/// `DoMessage` handles message `0x66956810` by setting a state flag to 1 and returning true.
/// Message types outside that match, a `0x99ef1142` message from an occupant whose `GetData3` is not `0xc772bf98`, and `0xc53d10aa` or `0x08dac3e7` messages with a wrong `GetData` only return true without changing state.
#[test]
fn r_o1_03b_do_message_branches() {
    let s = TrafficSimulator::new();
    assert!(s.do_message_impl(&msg(MSG_SIM_START_RECALC, [0; 3])));
    assert_eq!(s.trip_counter(4), 1);
    assert!(s.do_message_impl(&msg(0x1234_5678, [0; 3])));
    assert!(s.do_message_impl(&msg(MSG_OCCUPANT_INSERTED, [0, 0, 0x1234])));
    assert!(s.do_message_impl(&msg(MSG_TUNABLES_CHANGED, [u64::from(TUNABLES_D1), 0, 0])));
    assert!(s.do_message_impl(&msg(MSG_BUDGET_FUNDING_CHANGED, [0, 0xc921_ceea, 0])));
    assert!(s.do_message_impl(&msg(MSG_LOT_STATE_CHANGED, [3, 3, 0])));
    assert_eq!(s.transit_switch_entry_cost_value(), 1.0);
}

/// `GetFerryRoutesInUse` clears the output list first.
/// A link whose two use fields are both zero is not entered, and the same applies to the neighbour's pair of use fields.
#[test]
fn r_o1_03b_ferry_routes_skip_unused_links() {
    let s = TrafficSimulator::new();
    s.ferry_terminals.borrow_mut().push(FerryTerminal {
        end_cells: [1, 2, 3, 4],
        terminal_links: vec![FerryTerminalLink { other_key: 0x0304, ..Default::default() }],
        neighbor_links: vec![FerryNeighborLink::default()],
        ..Default::default()
    });
    let mut out = vec![TrafficSimulator_FerryRouteInfo::default()];
    s.ferry_routes_in_use(&mut out);
    assert!(out.is_empty());
    assert_eq!(pack_u16s(0x1234, 0xfffe), 0xfffe_1234u32.cast_signed());
}
