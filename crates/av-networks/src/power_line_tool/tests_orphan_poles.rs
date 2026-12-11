//! The orphan power pole sweep (`Fix::OrphanPowerPoles`).
use super::*;

/// Behaviour: poles without any connection are all reported as orphans, in their order.
/// Why: port-only; the community fix removes the poles that a demolished or zoned-over line left standing alone.
#[test]
fn unconnected_poles_are_orphans() {
    let first: Rc<dyn PowerPoleOccupantInterface> = PowerPoleOccupant::new();
    let second: Rc<dyn PowerPoleOccupantInterface> = PowerPoleOccupant::new();
    assert_eq!(first.get_number_of_connections(), 0);
    let found = orphan_poles(&[first.clone(), second.clone()]);
    assert_eq!(found.len(), 2);
    assert!(same_obj(&found[0], &first) && same_obj(&found[1], &second));
}

/// Behaviour: a list without poles has no orphans.
/// Why: port-only; the sweep runs after every zone change and must be a no-op in a city without power lines.
#[test]
fn no_poles_no_orphans() {
    assert!(orphan_poles(&[]).is_empty());
}

/// The power line notices a test hook heard.
static NOTICES: std::sync::Mutex<Vec<crate::extension_hooks::NetworkChange>> = std::sync::Mutex::new(Vec::new());

fn heard(change: &crate::extension_hooks::NetworkChange) {
    NOTICES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(*change);
}

/// Behaviour: the notice of a zone change names the rect's cells and the power line kind alone, and reaches a
/// registered network-changed hook.
/// Why: port-only; OrphanPowerPoles moves to a mod that sweeps the poles around a changed rect on this notice.
#[test]
fn a_zone_change_notice_names_the_rect_and_the_power_lines() {
    let _lock = crate::extension_hooks::test_lock::hold();
    NOTICES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    let change = power_lines_changed(GridRect { x1: 2, y1: 3, x2: 7, y2: 9 });
    assert_eq!(
        change,
        crate::extension_hooks::NetworkChange {
            x1: 2,
            z1: 3,
            x2: 7,
            z2: 9,
            kinds: crate::extension_hooks::POWER_LINE_KIND
        }
    );
    crate::extension_hooks::register_network_changed_hook(heard);
    crate::extension_hooks::notify_network_changed(&change);
    assert_eq!(*NOTICES.lock().unwrap_or_else(std::sync::PoisonError::into_inner), [change]);
}
