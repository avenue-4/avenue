//! Legalizing gambling: the ordinance's income is a monthly constant. Repealing it demolishes every casino (building type `CASINO_BUILDING_TYPE`), marks the casino's conditional building status, and leaves the casino placement tool.
//! The `SafeListIterator<LotInterface*>` returned by `get_safe_lot_iterator` comes from `av_iface::safe_list`. Its list belongs to the lot manager, and releasing the iterator goes through to that list.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use crate::safe_list::SafeListIterator;

/// The class ID of this ordinance. A version-1 save also marks this ID as the income ordinance (`LEGACY_INCOME_ORDINANCE_ID` in `ordinance_simple.rs`).
pub const CLSID_ORDINANCE_LEGALIZE_GAMBLING: u32 = 0xa0d0_7129;
/// The casino: the building type that turning the ordinance off demolishes (`CASINO_BUILDING_TYPE`), and the conditional building it marks.
pub const CASINO_BUILDING_TYPE: u32 = 0x033a_0000;
/// The view input control that is removed when the ordinance is turned off (`CASINO_VIEW_INPUT_CONTROL_ID`).
pub const CASINO_VIEW_INPUT_CONTROL_ID: u32 = 0x88f1_54fb;

/// Returns the next lot of the safe lot iterator, or none if its list is null or the iterator has reached the end. Each call advances the iterator to the next node and returns that node's lot, via `SafeListIterator::next_value`.
fn safe_lot_iterator_next(it: &SafeListIterator) -> Option<Rc<dyn LotInterface>> {
    it.next_value().map(|l| l.0)
}

/// Releases the safe lot iterator; see [`SafeListIterator::release`].
// The iterator is dropped here, before the demolition that follows; a borrow would keep it alive past it.
#[allow(
    clippy::needless_pass_by_value,
    reason = "the iterator must be dropped here, before the demolition that follows"
)]
fn safe_lot_iterator_release(it: Rc<SafeListIterator>) {
    it.release();
}

/// Looks up the 3D view service (`spView3D`).
fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// OrdinanceLegalizeGambling (sizeof 0xe8: only the base).
pub struct OrdinanceLegalizeGambling {
    pub base: OrdinanceSimple,
}

impl OrdinanceLegalizeGambling {
    /// The inlined constructor: `OrdinanceSimple()` and the subclass vtables.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OrdinanceSimple::new_base() })
    }
}

impl Drop for OrdinanceLegalizeGambling {
    /// The destructor is empty; the base type's drop runs afterwards.
    fn drop(&mut self) {}
}

impl OrdinanceHooks for OrdinanceLegalizeGambling {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Returns the fixed monthly income for this ordinance.
    fn hook_get_current_monthly_income(&self) -> i64 {
        self.base.get_monthly_constant_income()
    }

    /// Sets the ordinance on or off and returns the base ordinance's result. Turning it on, or having no lot manager service, returns early.
    /// Otherwise, collects every lot whose building type (ignoring the flag) is the casino into a retained list, then releases the iterator. A non-empty list is passed to the demolition service's `DemolishLots(true, list, 0, 1, false, None, None, None)`, without checking whether that service exists.
    /// Then, if the civic building sim service and a casino conditional building status exist, a copy of that status (its first 4 bytes and its string) with the first byte set to 1 is passed to `UpdateConditionalBuildingStatus`.
    /// Last, the 3D view service (again without a presence check) has its current view input control removed with `RemoveCurrentViewInputControl(false)` if that control's ID is the casino view control ID.
    fn hook_set_on(&self, on: bool) -> bool {
        let result = self.base.set_on(on);
        if on {
            return result;
        }
        let Some(lot_manager) = ctx().try_lot_manager() else { return result };
        // No null check is needed: the `Rc` cannot be null.
        let it: Rc<SafeListIterator> = lot_manager.get_safe_lot_iterator();
        let mut casinos: Vec<Rc<dyn LotInterface>> = Vec::new();
        while let Some(lot) = safe_lot_iterator_next(&it) {
            if lot.get_building_type(false).cast_unsigned() == CASINO_BUILDING_TYPE {
                casinos.push(lot);
            }
        }
        safe_lot_iterator_release(it);
        if !casinos.is_empty() {
            let demolition = ctx().demolition();
            demolition.demolish_lots(true, &casinos, Demolition_PrivilegeType(0), 1, false, None, None, None);
        }
        drop(casinos);

        if let Some(civic) = ctx().try_civic_building_sim()
            && let Some(status) = civic.get_conditional_building_status(CASINO_BUILDING_TYPE)
        {
            let marked = CivicBuildingSimulator_ConditionalBuildingStatus {
                category: 1,
                _pad1: status._pad1,
                value_u16_2: status.value_u16_2,
                _pad2: 0,
                name: EngineString::from_str(status.name.as_str()),
            };
            civic.update_conditional_building_status(CASINO_BUILDING_TYPE, &marked);
        }

        let view = view3d().expect("SL::spView3D is null (the original crashes)");
        if let Some(control) = view.get_current_view_input_control()
            && control.get_id() == CASINO_VIEW_INPUT_CONTROL_ID
        {
            view.remove_current_view_input_control(false);
        }
        result
    }

    /// Returns the class ID for this ordinance.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_LEGALIZE_GAMBLING
    }
}

impl_ordinance_subclass!(OrdinanceLegalizeGambling);

#[cfg(test)]
mod tests;
