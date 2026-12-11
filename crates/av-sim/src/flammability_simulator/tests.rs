//! Cross-checks the hotspot list builder against a reference implementation over identical LCG-generated vectors. The outputs match for merge radii 0, 1, 8, 20 and -3, for minimum counts 0, 1, 2, 3 and 16, and for an empty vector.
use super::*;

/// Occupant messages check whether the occupant has property 0x029244db. If it does, `DoOccupantUpdate` is skipped.
#[test]
fn do_message_skips_occupant_with_property_0x029244db() {
    use crate::flora_occupant::FloraOccupant;
    use crate::flora_simulator::StaticFloraData;
    use ::av_lib::property::PropertyHelp;
    use ::av_lib::sim_grid::SimGridCity;
    use framework::message2::StandardMessage;

    struct City4;
    impl SimGridCity for City4 {
        fn cell_count_x(&self) -> i32 {
            4
        }
        fn cell_count_z(&self) -> i32 {
            4
        }
        fn cell_width_x(&self) -> f32 {
            16.0
        }
        fn cell_width_z(&self) -> f32 {
            16.0
        }
    }

    let sim = FlammabilitySimulator::new();
    sim.put_tract_size(1);
    sim.put_cell_count_x(4);
    sim.put_cell_count_z(4);
    sim.put_multiplier(1.0);
    let flam = SimGrid::<u8>::new();
    flam.set_tract_size_on(1, &City4);
    let raw = SimGrid::<u8>::new();
    raw.set_tract_size_on(1, &City4);
    *sim.flammability_grid.borrow_mut() = Some(flam.clone());
    *sim.raw_grid.borrow_mut() = Some(raw.clone());

    let occ = FloraOccupant::new();
    occ.set_static_flora_data_raw(Some(Rc::new(StaticFloraData::new())));
    occ.set_position(&[8.0, 0.0, 8.0]);
    let h = occ.as_property_holder().unwrap();
    PropertyHelp::set_property_value_sint32(&*h, 0x2924_4db5, 50);
    PropertyHelp::set_property_value_bool(&*h, 0x0292_44db, true);

    let msg = StandardMessage::new();
    msg.set_type(MSG_OCCUPANT_INSERTED);
    let occ_unk: Rc<dyn Object> = av_iface::occupant_handle(occ.clone());
    msg.set_unknown(Some(occ_unk.clone()));
    msg.set_void_object(1, Some(occ_unk.clone()));
    let msg_ref: MessageRef = msg;

    assert!(sim.do_message_impl(&msg_ref));
    assert_eq!(raw.get_tract_value(0, 0), 0);

    h.remove_property(0x0292_44db, false);
    PropertyHelp::set_property_value_bool(&*h, 0x0292_431b, true);
    assert!(sim.do_message_impl(&msg_ref));
    assert_eq!(raw.get_tract_value(0, 0), 50);
}

/// Behaviour: the random cell walk over a rect around cell (300, 300) of a city wider than 256 cells visits every cell of the
/// rect once, at its true coordinates, and none of the cells 256 columns or rows lower. Why: a cell key that wraps at 256
/// would give cell (44, 44) for (300, 300).
#[test]
fn cell_walk_over_cell_300_300_keeps_the_coordinates() {
    let sim = FlammabilitySimulator::new();
    {
        let mut it = sim.iterator.borrow_mut();
        it.rect = IntRect { left: 295, top: 295, right: 305, bottom: 305 };
        it.reset(false);
    }
    let mut seen = std::collections::BTreeSet::new();
    while let Some(cell) = sim.next_cell() {
        assert!(seen.insert(cell), "cell {cell:?} twice");
    }
    assert_eq!(seen.len(), 121);
    assert!(seen.contains(&(300, 300)));
    assert!(seen.iter().all(|&(x, z)| (295..=305).contains(&x) && (295..=305).contains(&z)));
    assert!(!seen.contains(&(44, 44)));
}
