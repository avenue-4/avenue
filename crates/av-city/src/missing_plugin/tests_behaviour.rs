//! Behaviour of the missing-plugin reporter: its init and shutdown (subscription to the city-init
//! message and the occupant filter it owns), its reference counting and interface answers, and
//! the post-city-init scan that gathers the unique plugin pack IDs of occupants with missing models
//! and decides whether to show the packs dialog.

use super::*;
use av_testkit::{FakeOccupant, FakeValue, Msg, World};

const TYPE_BUILDING: u32 = 0x278128a0;

/// View utilities that report a fixed zoom and rotation.
struct View(i32, i32);
impl av_iface::FakeViewUtilityStatics for View {
    fn get_zoom_and_rotation(&self, zoom: &mut i32, rotation: &mut i32) {
        *zoom = self.0;
        *rotation = self.1;
    }
}

/// An occupant manager that answers the whole-city filtered query with its seeded occupants and records the arguments.
#[derive(Default)]
struct Occupants {
    seeded: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    queries: RefCell<Vec<(bool, bool, bool, u32)>>,
    filters: RefCell<Vec<*const ()>>,
}
impl Object for Occupants {}
impl av_iface::FakeOccupantManagerInterface for Occupants {
    fn get_occupants_by_occupant_manager_cells_filter(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        value: u32,
    ) -> bool {
        self.queries.borrow_mut().push((cell.is_none(), cell2.is_none(), filter.is_some(), value));
        if let Some(f) = filter {
            self.filters.borrow_mut().push(Rc::as_ptr(f).cast::<()>());
        }
        out.extend(self.seeded.borrow().iter().cloned());
        true
    }
}

impl Occupants {
    fn with_packs(packs: &[Option<u32>]) -> Rc<Occupants> {
        let om = Rc::new(Occupants::default());
        for (i, p) in packs.iter().enumerate() {
            let o = FakeOccupant::at_cell(TYPE_BUILDING, i32::try_from(i).unwrap(), 0);
            let o = match p {
                Some(v) => o.with(PROPERTY_PLUGIN_PACK, FakeValue::Uint32(*v)),
                None => o,
            };
            om.seeded.borrow_mut().push(o.occupant());
        }
        om
    }
}

/// Runs the scan with the given environment pieces; returns the result and the pack sets the dialog saw.
fn scan(
    r: &MissingPluginDataReporter,
    view: Option<&View>,
    om: Option<Rc<Occupants>>,
    popups: bool,
    dialog_result: bool,
) -> (bool, Vec<Vec<u32>>) {
    let shown = RefCell::new(Vec::new());
    let popups_fn = move || popups;
    let dialog_fn = |d: &Rc<MissingPluginPacksDialog>, packs: &UnorderedSet<u32>| {
        assert_eq!(d.ref_count.get(), 1, "the reporter holds one reference while the dialog runs");
        let mut v: Vec<u32> = packs.iter().copied().collect();
        v.sort_unstable();
        shown.borrow_mut().push(v);
        dialog_result
    };
    let env = PostCityInitEnv {
        view_utilities: view.map(|v| v as &dyn ViewUtilityStatics),
        occupant_manager: om.map(|o| o as Rc<dyn OccupantManagerInterface>),
        popup_modal_dialogs_enabled: &popups_fn,
        do_dialog: &dialog_fn,
    };
    let result = r.do_post_city_init_in(&env);
    (result, shown.into_inner())
}

fn initialised() -> Rc<MissingPluginDataReporter> {
    let r = MissingPluginDataReporter::new();
    assert!(r.init());
    r
}

/// A plain world (no bus) and an initialised reporter living in it.
fn rig() -> (World, Rc<MissingPluginDataReporter>) {
    let w = World::builder().build();
    let r = initialised();
    (w, r)
}

/// Behaviour: a new reporter has no references, is not initialised and owns no filter.
/// Why: the app creates it at boot and initialises it later.
#[test]
fn new_reporter_is_idle() {
    let r = MissingPluginDataReporter::new();
    assert_eq!(r.ref_count.get(), 0);
    assert!(!r.initialized.get());
    assert!(!r.has_occupant_filter());
    assert!(r.as_target().is_some());
}

/// Behaviour: init creates the occupant filter at zoom 0 and rotation 0 and marks the reporter initialised; a second init keeps the same filter.
/// Why: the filter is created once and refreshed with the view's zoom and rotation before each scan.
#[test]
fn init_creates_one_filter_at_zoom_and_rotation_zero() {
    let _w = World::builder().build();
    let r = initialised();
    let f = r.occupant_filter.borrow().clone().expect("filter");
    assert_eq!((f.zoom.get(), f.rotation.get()), (0, 0));
    assert!(r.init());
    assert!(Rc::ptr_eq(&f, r.occupant_filter.borrow().as_ref().unwrap()), "init is a no-op the second time");
}

/// Behaviour: init subscribes the reporter to the city-init message and shutdown unsubscribes it.
/// Why: the scan runs once per city load, triggered by that message.
#[test]
fn init_and_shutdown_manage_the_city_init_subscription() {
    let w = World::builder().bus().build();
    let r = MissingPluginDataReporter::new();
    assert!(w.subscriptions(&r).is_empty());
    r.init();
    assert_eq!(w.subscriptions(&r), vec![MSG_MISSING_PLUGIN_CHECK]);
    assert!(r.shutdown());
    assert!(w.subscriptions(&r).is_empty());
    assert!(!r.initialized.get() && !r.has_occupant_filter());
}

/// Behaviour: shutdown of a reporter that was never initialised does nothing; init after shutdown makes a fresh filter.
/// Why: init and shutdown are guarded by the initialised flag.
#[test]
fn shutdown_is_guarded_and_reinit_makes_a_new_filter() {
    let _w = World::builder().build();
    let r = MissingPluginDataReporter::new();
    assert!(r.shutdown());
    assert!(!r.initialized.get());
    r.init();
    let first = r.occupant_filter.borrow().clone().unwrap();
    r.shutdown();
    r.init();
    let second = r.occupant_filter.borrow().clone().unwrap();
    assert!(!Rc::ptr_eq(&first, &second));
    assert_eq!(Rc::strong_count(&first), 1, "the old filter was released");
}

/// Behaviour: the interface lookup answers the message-target IID and the base IID with the reporter itself, adding a reference; anything else is refused without one.
/// Why: the message server asks for the message-target face when it subscribes the reporter.
#[test]
fn query_interface_answers_message_target_and_base() {
    let r = MissingPluginDataReporter::new();
    let got = r.query_interface(IID_IGZ_MESSAGE_TARGET2).expect("message target");
    assert!(Rc::ptr_eq(&got, &r));
    assert_eq!(r.ref_count.get(), 1);
    assert!(r.query_interface(framework::object::IID_OBJECT).is_some());
    assert_eq!(r.ref_count.get(), 2);
    assert!(r.query_interface(0x1234_5678).is_none());
    assert!(r.query_interface(0).is_none());
    assert_eq!(r.ref_count.get(), 2);
    assert!(r.query_rc(IID_IGZ_MESSAGE_TARGET2).is_some());
    assert!(r.query_rc(framework::object::IID_OBJECT).is_none());
    assert_eq!(r.ref_count.get(), 2, "the Rc form does not count");
}

/// Behaviour: add_ref and release move the count by one; release at 0 stays at 0.
/// Why: the counter must never wrap below zero.
#[test]
fn reference_count_saturates_at_zero() {
    let r = MissingPluginDataReporter::new();
    assert_eq!((r.add_ref(), r.add_ref(), r.release(), r.release()), (1, 2, 1, 0));
    assert_eq!(r.release(), 0);
    assert_eq!(r.ref_count.get(), 0);
}

/// Behaviour: without an occupant manager the scan returns false and shows no dialog.
/// Why: there is no city to scan.
#[test]
fn scan_without_occupant_manager_fails() {
    let (_w, r) = rig();
    let (ok, shown) = scan(&r, None, None, true, true);
    assert!(!ok);
    assert!(shown.is_empty());
}

/// Behaviour: the view's zoom and rotation are copied into the filter before the query, and the query is the whole-city one (no cells, all types) with the reporter's filter.
/// Why: model availability depends on the view the player is looking through.
#[test]
fn scan_refreshes_the_filter_and_queries_the_whole_city() {
    let (_w, r) = rig();
    let om = Occupants::with_packs(&[]);
    let (ok, _) = scan(&r, Some(&View(3, 2)), Some(om.clone()), true, true);
    assert!(ok);
    let f = r.occupant_filter.borrow().clone().unwrap();
    assert_eq!((f.zoom.get(), f.rotation.get()), (3, 2));
    assert_eq!(*om.queries.borrow(), vec![(true, true, true, 0xffff_ffff)]);
    assert_eq!(*om.filters.borrow(), vec![Rc::as_ptr(&f).cast::<()>()], "the reporter's own filter");
}

/// Behaviour: without view utilities the filter keeps its last zoom and rotation.
/// Why: the copy only happens when the view utilities are available.
#[test]
fn scan_without_view_keeps_the_filter_view() {
    let (_w, r) = rig();
    scan(&r, Some(&View(4, 1)), Some(Occupants::with_packs(&[])), true, true);
    scan(&r, None, Some(Occupants::with_packs(&[])), true, true);
    let f = r.occupant_filter.borrow().clone().unwrap();
    assert_eq!((f.zoom.get(), f.rotation.get()), (4, 1));
}

/// Behaviour: when no occupant carries a plugin pack ID the scan succeeds without a dialog.
/// Why: a city with every model present must not bother the player.
#[test]
fn scan_with_no_packs_shows_nothing() {
    let (_w, r) = rig();
    let (ok, shown) = scan(&r, None, Some(Occupants::with_packs(&[None, None])), true, false);
    assert!(ok);
    assert!(shown.is_empty());
}

/// Behaviour: pack IDs are de-duplicated and occupants without the property are skipped; the dialog's answer is the scan's answer.
/// Why: the dialog lists each missing pack once, however many buildings use it.
#[test]
fn scan_dedups_packs_and_returns_the_dialog_result() {
    let (_w, r) = rig();
    let packs = [Some(7), None, Some(3), Some(7), Some(3), Some(0)];
    let (ok, shown) = scan(&r, None, Some(Occupants::with_packs(&packs)), true, true);
    assert!(ok);
    assert_eq!(shown, vec![vec![0, 3, 7]]);
    let (ok, shown) = scan(&r, None, Some(Occupants::with_packs(&packs)), true, false);
    assert!(!ok, "a dialog dismissed without the confirm button reports false");
    assert_eq!(shown.len(), 1);
}

/// Behaviour: with popup dialogs disabled the scan succeeds without showing the packs.
/// Why: the player can switch modal popups off in the options.
#[test]
fn scan_respects_disabled_popups() {
    let (_w, r) = rig();
    let (ok, shown) = scan(&r, None, Some(Occupants::with_packs(&[Some(1), Some(2)])), false, false);
    assert!(ok);
    assert!(shown.is_empty());
}

/// Behaviour: a city with ten thousand affected occupants across two thousand packs yields exactly two thousand IDs, including the extremes of the u32 range.
/// Why: large plugin-heavy cities must not lose or duplicate entries.
#[test]
fn scan_handles_huge_lists() {
    let (_w, r) = rig();
    let mut packs: Vec<Option<u32>> = (0..10_000u32).map(|i| Some(i % 1998 + 1)).collect();
    packs.push(Some(0));
    packs.push(Some(u32::MAX));
    let (ok, shown) = scan(&r, None, Some(Occupants::with_packs(&packs)), true, true);
    assert!(ok);
    let got = &shown[0];
    assert_eq!(got.len(), 2000);
    assert_eq!((got[0], got[1], got[1998], got[1999]), (0, 1, 1998, u32::MAX));
}

/// Behaviour: the city-init message runs the scan over the live services; other messages are ignored; both answer true.
/// Why: the reporter is a message target driven only by the city-init message.
#[test]
fn city_init_message_triggers_the_live_scan() {
    let _w = World::builder().build();
    let om = Occupants::with_packs(&[Some(5)]);
    let c = av_iface::prelude::ctx();
    c.set_view_utility_statics(Some(Rc::new(View(1, 3)) as Rc<dyn ViewUtilityStatics>));
    c.set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    let r = initialised();
    assert!(MessageTarget2Interface::do_message(&*r, &Msg::new().message(0x1234_5678)));
    assert!(om.queries.borrow().is_empty());
    assert!(MessageTarget2Interface::do_message(&*r, &Msg::new().message(MSG_MISSING_PLUGIN_CHECK)));
    assert_eq!(om.queries.borrow().len(), 1, "scanned once; no app, so popups count as disabled");
    let f = r.occupant_filter.borrow().clone().unwrap();
    assert_eq!((f.zoom.get(), f.rotation.get()), (1, 3));
}

/// Behaviour: without an app object, popup dialogs count as disabled.
/// Why: the reporter must not open a modal window when no app is running (tests, tools).
#[test]
fn popups_are_disabled_without_an_app() {
    let _w = World::builder().build();
    assert!(!popup_modal_dialogs_enabled());
}
