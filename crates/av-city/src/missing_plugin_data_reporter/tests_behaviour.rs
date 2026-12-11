//! Behaviour of the missing-plugin occupant filter and the missing packs dialog: what the filter
//! accepts before it asks for models, the dialog's button-message test, its reference counting and
//! interface answers, and its window message handling.

use super::*;
use av_testkit::{FakeOccupant, FakeValue, World};
use av_win::controls::r#gen::WinGen;
use av_win::win::WinInterface;

fn window(id: u32) -> WinRef {
    let w = WinGen::new();
    w.set_id(id);
    w as WinRef
}

fn button(msg_type: u32, p1: u64, p2: u64) -> Message {
    Message::new(msg_type, p1, p2, 0)
}

/// Behaviour: the filter keeps the zoom and rotation it was built with, and both can be changed later.
/// Why: the reporter refreshes them from the view before every scan.
#[test]
fn filter_stores_zoom_and_rotation() {
    let f = MissingPluginPackOccupantFilter::new(4, 3);
    assert_eq!((f.zoom.get(), f.rotation.get()), (4, 3));
    f.zoom.set(-1);
    f.rotation.set(i32::MAX);
    assert_eq!((f.zoom.get(), f.rotation.get()), (-1, i32::MAX));
}

/// Behaviour: every occupant type and every property holder (even none) passes the coarse checks.
/// Why: the filter only decides per occupant, on the plugin-pack property and model availability.
#[test]
fn filter_accepts_every_type_and_holder() {
    let f = MissingPluginPackOccupantFilter::new(0, 0);
    for ty in [0, 1, 0x278128a0, u32::MAX] {
        assert!(f.is_occupant_type_included(ty));
    }
    assert!(f.is_property_holder_included(None));
    let o = FakeOccupant::at_cell(1, 0, 0).occupant();
    assert!(f.is_property_holder_included(o.as_property_holder().as_ref()));
}

/// Behaviour: an occupant without the plugin-pack property is excluded before any model lookup, whatever its other properties.
/// Why: only plugin content can be reported as a missing pack.
#[test]
fn filter_excludes_occupants_without_the_pack_property() {
    let f = MissingPluginPackOccupantFilter::new(0, 0);
    let plain = FakeOccupant::at_cell(1, 0, 0).occupant();
    assert!(!f.is_occupant_included(Some(&plain)));
    let flagged = FakeOccupant::at_cell(1, 0, 0).with(PROPERTY_MODEL_FLAG, FakeValue::Bool(true)).occupant();
    assert!(!f.is_occupant_included(Some(&flagged)));
}

/// Behaviour: a null occupant is a crash, as in the original.
/// Why: the original dereferences the occupant without a check.
#[test]
#[should_panic(expected = "null cISC4Occupant")]
fn filter_panics_on_a_null_occupant() {
    MissingPluginPackOccupantFilter::new(0, 0).is_occupant_included(None);
}

/// Behaviour: a button message matches only with the dialog's window ID, type 3 and the dialog's message word; only the low 32 bits of the word count.
/// Why: the dialog filters every message of its window and must react only to its own button notification.
#[test]
fn button_message_truth_table() {
    let ok = button(3, u64::from(DIALOG_MSG_ID), 0);
    assert!(is_dialog_button_message(DIALOG_WIN_ID, &ok));
    assert!(!is_dialog_button_message(DIALOG_WIN_ID + 1, &ok));
    assert!(!is_dialog_button_message(0, &ok));
    assert!(!is_dialog_button_message(DIALOG_WIN_ID, &button(2, u64::from(DIALOG_MSG_ID), 0)));
    assert!(!is_dialog_button_message(DIALOG_WIN_ID, &button(4, u64::from(DIALOG_MSG_ID), 0)));
    assert!(!is_dialog_button_message(DIALOG_WIN_ID, &button(3, u64::from(DIALOG_MSG_ID) + 1, 0)));
    assert!(!is_dialog_button_message(DIALOG_WIN_ID, &button(3, 0, u64::from(DIALOG_MSG_ID))));
    let high = button(3, (1u64 << 32) | u64::from(DIALOG_MSG_ID), 0);
    assert!(is_dialog_button_message(DIALOG_WIN_ID, &high), "the high half of the word is ignored");
}

/// Behaviour: a new dialog has no references; add_ref counts up and release counts down while the count is 2 or more.
/// Why: the dialog is reference counted like the original's objects.
#[test]
fn dialog_reference_count() {
    let d = MissingPluginPacksDialog::new();
    assert_eq!(d.ref_count.get(), 0);
    assert_eq!((d.add_ref(), d.add_ref(), d.add_ref()), (1, 2, 3));
    assert_eq!((d.release(), d.release()), (2, 1));
}

/// Behaviour: release at a count of 1 or 0 answers 0 and leaves the count as it was.
/// Why: in the original that is the release that destroys the object; here the owning `Rc` frees it.
#[test]
fn dialog_last_release_answers_zero() {
    let d = MissingPluginPacksDialog::new();
    assert_eq!(d.release(), 0);
    assert_eq!(d.ref_count.get(), 0);
    d.add_ref();
    assert_eq!(d.release(), 0);
    assert_eq!(d.ref_count.get(), 1, "the count is not touched by the destroying release");
}

/// Behaviour: the interface lookup answers the window message filter IID and the base IID 1 with the dialog itself, adding a reference; any other IID is refused without one.
/// Why: the window registers the dialog as its message filter through that interface.
#[test]
fn dialog_query_interface() {
    let d = MissingPluginPacksDialog::new();
    assert!(Rc::ptr_eq(&d.query_interface(IID_IGZ_WIN_MESSAGE_FILTER).unwrap(), &d));
    assert!(d.query_interface(1).is_some());
    assert_eq!(d.ref_count.get(), 2);
    assert!(d.query_interface(0).is_none());
    assert!(d.query_interface(IID_MODEL_RESOURCE).is_none());
    assert_eq!(d.ref_count.get(), 2);
    assert!(d.query_rc(IID_IGZ_WIN_MESSAGE_FILTER).is_some());
    assert!(d.query_rc(1).is_some());
    assert!(d.query_rc(2).is_none());
    assert_eq!(d.ref_count.get(), 2, "the Rc form does not count");
}

/// Behaviour: without the app window the dialog is not shown and answers false, for an empty or a full pack list.
/// Why: there is nothing to parent the modal window to.
#[test]
fn dialog_without_app_window_answers_false() {
    let _w = World::builder().build();
    let d = MissingPluginPacksDialog::new();
    assert!(!d.do_dialog(&UnorderedSet::new()));
    let mut packs = UnorderedSet::new();
    packs.insert(1u32);
    packs.insert(u32::MAX);
    assert!(!d.do_dialog(&packs));
    assert_eq!(d.ref_count.get(), 0);
}

/// Behaviour: a message from another window, of another type or with another word is not handled.
/// Why: the filter passes everything that is not its own button notification on to the window.
#[test]
fn dialog_ignores_foreign_messages() {
    let d = MissingPluginPacksDialog::new();
    let ours = window(DIALOG_WIN_ID);
    let other = window(DIALOG_WIN_ID ^ 1);
    let mut m = button(3, u64::from(DIALOG_MSG_ID), u64::from(DIALOG_OK_BUTTON));
    assert!(!d.do_message(Some(&other), &mut m));
    let mut m = button(1, u64::from(DIALOG_MSG_ID), 0);
    assert!(!d.do_message(Some(&ours), &mut m));
    let mut m = button(3, 0, 0);
    assert!(!d.do_message(Some(&ours), &mut m));
}

/// Behaviour: the dialog's own button message from a button other than the confirm one is handled without ending the dialog.
/// Why: only the confirm button closes the modal loop; other buttons are swallowed.
#[test]
fn dialog_swallows_other_buttons() {
    let d = MissingPluginPacksDialog::new();
    let ours = window(DIALOG_WIN_ID);
    for b in [0u64, 1, u64::from(DIALOG_OK_BUTTON) + 1, u64::from(DIALOG_LIST_BOX_ID)] {
        let mut m = button(3, u64::from(DIALOG_MSG_ID), b);
        assert!(d.do_message(Some(&ours), &mut m));
        assert_eq!(m.p2, b, "the message is not rewritten");
    }
}

/// Behaviour: handling a message without a window is a crash, as in the original.
/// Why: the original asks the window for its ID without a check.
#[test]
#[should_panic(expected = "cIGZWin*")]
fn dialog_message_without_window_panics() {
    let d = MissingPluginPacksDialog::new();
    let mut m = button(3, u64::from(DIALOG_MSG_ID), 0);
    d.do_message(None, &mut m);
}
