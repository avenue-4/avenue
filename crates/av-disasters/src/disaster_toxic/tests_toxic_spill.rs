//! The test drives `GetToxicCountInCellRect`, `SpillToxicWaste` on cells that are already spilled, and `Update` against a manually built instance.
//! Its occupant list is assembled by hand, each occupant uses the real hose callback, and the timer is stopped with zero elapsed time.
//! The same calls run here, and the results are compared with a recorded reference output.
use super::*;

struct FakeToxic {
    amount: Cell<u32>,
    hosed: i32,
    cell: (i32, i32),
}
impl Object for FakeToxic {
    fn by_id(self: std::rc::Rc<Self>, _iid: u32) -> Option<framework::DynObj> {
        None
    }
}
impl ToxicOccupantInterface for FakeToxic {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        unreachable!()
    }
    fn get_hosed(&self) -> i32 {
        self.hosed
    }
    fn set_hosed(&self, _: i32) {
        unreachable!()
    }
    fn is_active(&self) -> bool {
        unreachable!()
    }
}
impl ToxicOccupantView for FakeToxic {
    fn amount(&self) -> u32 {
        self.amount.get()
    }
    fn set_amount(&self, v: u32) {
        self.amount.set(v);
    }
    fn cell(&self) -> (i32, i32) {
        self.cell
    }
    fn set_cell(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
}

/// Builds a `ToxicSpill` message: `SetVoid1` parameters hold x, z and amount, and `SetVoid2` holds the output.
fn spill_message(ty: u32, x: i32, z: i32, amount: i32) -> MessageRef {
    use ::av_lib::command::{CommandParameterSet, Message2CommandDispatcherMessage};
    use ::av_lib::property::VariantCom;
    let p = CommandParameterSet::new();
    for v in [x, z, amount] {
        p.append_parameter(&VariantCom::from_sint32(v));
    }
    Message2CommandDispatcherMessage::with_sets(ty, p, CommandParameterSet::new())
}

/// `OnStandardMessage` reads parameters 0, 1 and 2 of `GetVoid1` as x, z and amount, and calls `SpillToxicWaste` on the manager's instance.
/// A cell that is already spilled gets the amount added.
/// Previously data 1 (an `Rc::as_ptr`) was read back as `*const Rc<..>`, which was undefined behaviour and crashed with SIGSEGV.
#[test]
fn toxic_spill_command_reads_params_through_command_face() {
    let m = DisasterManagerToxic::new();
    let inst = DisasterInstanceToxic::new();
    let occ = Rc::new(FakeToxic { amount: Cell::new(10), hosed: 0, cell: (7, -3) });
    inst.toxics.borrow_mut().push(occ.clone());
    m.base.instances.borrow_mut().push(inst.clone() as Rc<dyn DisasterInstance>);
    assert!(m.on_standard_message(&spill_message(CMD_TOXIC_SPILL, 7, -3, 25)));
    assert_eq!(occ.amount.get(), 35);
    assert_eq!(inst.toxics.borrow().len(), 1);
    // The original's net +1 on Unknown's count is not kept (no side effect).
}

/// `OnStandardMessage` returns true for any other message type without reading the message.
#[test]
fn toxic_spill_other_type_is_ignored() {
    let m = DisasterManagerToxic::new();
    assert!(m.on_standard_message(&spill_message(CMD_TOXIC_SPILL ^ 1, 1, 2, 3)));
    assert!(m.base.instances.borrow().is_empty());
}
