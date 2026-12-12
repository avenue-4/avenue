//! The guest's object handlers and Part adapters (declaration 7, hook 78), run natively against `fake_host`.

use std::cell::RefCell;

use super::{DECLARE_OBJECT_HANDLER, GuestSimHost, PART_HANDLER_BIT, dispatch, fake_host, register};
use crate::abi::{BatchHeader, deliver_batch};
use crate::events::{ChangeKind, ObjectChangeEvent, ObjectKey, ObjectKind, object_events};
use crate::hooks::{Hook, Hooks};
use crate::host::SimHost;
use crate::parts::{LotPart, VehiclePart};
use crate::registrar::{ObjectHandlerSpec, Registrar};
use crate::types::{CellXZ, LotConfigId, ObjRef, VehicleId, VehicleType};
use crate::wire::{Wire, to_bytes};

thread_local! {
    static SEEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn seen(line: String) {
    SEEN.with(|seen| seen.borrow_mut().push(line));
}

fn take_seen() -> Vec<String> {
    SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()))
}

struct Station;

impl LotPart for Station {
    fn placed(&self, _host: &mut dyn SimHost, lot: ObjRef) {
        seen(format!("placed {}", lot.raw()));
    }
    fn removed(&self, _host: &mut dyn SimHost, lot: ObjRef) {
        seen(format!("removed {}", lot.raw()));
    }
}

struct Bus;

impl VehiclePart for Bus {
    fn spawned(&self, _host: &mut dyn SimHost, vehicle: VehicleId) {
        seen(format!("spawned {}", vehicle.0));
    }
}

const QUEUE: ObjectHandlerSpec =
    ObjectHandlerSpec { handler: 7, kind: ObjectKind::Lot, type_filter: Some(0x1234), events: 0b0101 };

/// A guest with one Part of each of two kinds and one handler of its own.
struct Guest;

impl Hooks for Guest {
    fn register(&self, r: &mut dyn Registrar) {
        r.lot_part(LotConfigId(0x1234), Box::new(Station));
        r.object_handler(QUEUE);
        r.vehicle_part(VehicleType(9), Box::new(Bus));
    }
    fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        seen(format!("handler {} change {} saved {}", e.handler, e.change, e.key.saved));
    }
}

fn change(handler: u32, kind: ObjectKind, change: ChangeKind, live: u64) -> ObjectChangeEvent {
    ObjectChangeEvent {
        handler,
        kind: kind as u8,
        change: change as u8,
        key: ObjectKey { saved: 3, generation: 1 },
        type_id: 0x1234,
        cell: CellXZ { x: 1, z: 2 },
        live: ObjRef::from_raw(live),
    }
}

/// Behaviour: a Part and a handler each reach the host as one declaration 7: the Part's with the SDK's handler id
/// (its table index with the top bit), its kind and type, and the changes its methods take; the author's as given.
/// Why: a Part is an object that cannot cross the boundary, so the host only learns what to select for it.
#[test]
fn parts_and_handlers_are_declared_as_object_handlers() {
    fake_host::with(|host| host.declared.clear());
    register(|| Box::new(Guest));
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    let part = |index: u32, kind, type_id| ObjectHandlerSpec {
        handler: PART_HANDLER_BIT | index,
        kind,
        type_filter: Some(type_id),
        events: object_events::CREATED | object_events::REMOVED,
    };
    assert_eq!(
        declared,
        [
            (DECLARE_OBJECT_HANDLER, to_bytes(&part(0, ObjectKind::Lot, 0x1234))),
            (DECLARE_OBJECT_HANDLER, to_bytes(&QUEUE)),
            (DECLARE_OBJECT_HANDLER, to_bytes(&part(1, ObjectKind::Vehicle, 9))),
        ]
    );
}

/// Behaviour: a record for a Part's handler calls the Part's method with the object's live handle; a record for the
/// author's handler reaches `Hooks::object_changed`; a record for a Part index the guest does not have is dropped.
/// Why: the guest's Parts fire from the host's object sites through this routing only.
#[test]
fn records_reach_their_part_or_the_hooks() {
    register(|| Box::new(Guest));
    take_seen();
    let mut out = Vec::new();
    for record in [
        change(PART_HANDLER_BIT, ObjectKind::Lot, ChangeKind::Created, 42),
        change(PART_HANDLER_BIT | 1, ObjectKind::Vehicle, ChangeKind::Created, 77),
        change(7, ObjectKind::Lot, ChangeKind::Removed, 42),
        change(PART_HANDLER_BIT, ObjectKind::Lot, ChangeKind::Removed, 42),
        change(PART_HANDLER_BIT | 5, ObjectKind::Lot, ChangeKind::Created, 1),
    ] {
        assert!(!dispatch(Hook::ObjectChanged.wire_id(), &to_bytes(&record), &mut out), "a notice answers nothing");
    }
    assert_eq!(take_seen(), ["placed 42", "spawned 77", "handler 7 change 2 saved 3", "removed 42"]);
}

/// Behaviour: in a batch (ABI v2) the records of hook 78 are routed the same way, in order.
/// Why: a batching guest gets its object records in one crossing per flush, not through `dispatch`.
#[test]
fn a_batch_of_object_records_is_routed_in_order() {
    register(|| Box::new(Guest));
    take_seen();
    let mut batch = Vec::new();
    BatchHeader { hook: Hook::ObjectChanged.wire_id(), count: 3 }.encode(&mut batch);
    change(7, ObjectKind::Lot, ChangeKind::Created, 5).encode(&mut batch);
    change(PART_HANDLER_BIT, ObjectKind::Lot, ChangeKind::Created, 5).encode(&mut batch);
    change(PART_HANDLER_BIT, ObjectKind::Lot, ChangeKind::Removed, 5).encode(&mut batch);
    assert_eq!(deliver_batch(&Guest, &mut GuestSimHost, &batch), Ok(3));
    assert_eq!(take_seen(), ["handler 7 change 0 saved 3", "placed 5", "removed 5"]);
}
