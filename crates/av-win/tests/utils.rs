//! Exercises the window utility helpers on a small window tree: every function, the window matching its own ID, recursive notification targets (descendants only), the button helpers, and the text edit and spinner calls obtained through the interface lookup.

mod common;

use std::rc::Rc;

use av_win::controls::btn::{WinBtn, WinBtnInterface};
use av_win::controls::utils::{self, WinSpinnerSetValue, WinTextEditSetText};
use av_win::flags::*;
use av_win::ids;
use av_win::testing;
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;

/// A window that records the virtual calls the helpers make on it.
struct Probe {
    win: Window,
    log: Log,
    /// Answers WinTextEditInterface (588913751) / WinSpinnerInterface (1630331075).
    answers: Option<u32>,
}

thread_local! {
    /// Whether the probes answer the slot behind their IID: off, a window answers the
    /// The interface lookup but has no SetText/SetValue to reach.
    static SLOTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Probe {
    fn new(id: u32, log: &Log) -> Rc<Probe> {
        Self::answering(id, log, None)
    }
    fn answering(id: u32, log: &Log, iid: Option<u32>) -> Rc<Probe> {
        let p = finish_new(Probe { win: Window::new(), log: log.clone(), answers: iid });
        p.set_id(id);
        p
    }
    fn push(&self, s: &str) {
        self.log.borrow_mut().push(format!("{}:{s}", self.get_id()));
    }
}

impl WinInterface for Probe {
    fn text_edit_set_text_face(&self) -> Option<&dyn WinTextEditSetText> {
        (SLOTS.with(std::cell::Cell::get) && self.answers == Some(ids::IID_IGZWINTEXTEDIT))
            .then_some(self as &dyn WinTextEditSetText)
    }
    fn spinner_set_value_face(&self) -> Option<&dyn WinSpinnerSetValue> {
        (SLOTS.with(std::cell::Cell::get) && self.answers == Some(ids::IID_IGZWINSPINNER))
            .then_some(self as &dyn WinSpinnerSetValue)
    }
    av_win::impl_win_plumbing!(win);
    fn query_interface(&self, iid: u32) -> bool {
        Some(iid) == self.answers || av_win::win::base::query_interface(iid)
    }
    fn invalidate_self_and_parents(&self) {
        self.push("InvalidateSelfAndParents");
        av_win::win::base::invalidate_self_and_parents(self);
    }
    fn set_caption(&self, caption: &str) {
        self.push(&format!("SetCaption({caption})"));
        av_win::win::base::set_caption(self, caption);
    }
}

impl WinTextEditSetText for Probe {
    fn set_text(&self, text: &str, notify: bool) -> bool {
        self.push(&format!("SetText({text},{notify})"));
        true
    }
}

impl WinSpinnerSetValue for Probe {
    fn set_value(&self, value: i32) -> bool {
        self.push(&format!("SetValue({value})"));
        true
    }
}

/// main
/// └─ root (100)
///    ├─ a (1)
///    │  └─ a1 (11)
///    │     └─ a11 (111)
///    ├─ buttons 200..=203
///    ├─ edit (3, a text edit)
///    ├─ spin (4, a spinner)
///    └─ plain (5, answers neither)
struct Tree {
    _wm: Rc<av_win::mgr::WindowManager>,
    log: Log,
    root: Rc<Probe>,
    a: Rc<Probe>,
    a1: Rc<Probe>,
    a11: Rc<Probe>,
    buttons: Vec<Rc<WinBtn>>,
    edit: Rc<Probe>,
    spin: Rc<Probe>,
    plain: Rc<Probe>,
}

fn tree() -> Tree {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let log = log();
    let root = Probe::new(100, &log);
    root.set_area(0, 0, 400, 300);
    assert!(main.child_add(&as_ref(&root)));
    let a = Probe::new(1, &log);
    let a1 = Probe::new(11, &log);
    let a11 = Probe::new(111, &log);
    assert!(root.child_add(&as_ref(&a)));
    assert!(a.child_add(&as_ref(&a1)));
    assert!(a1.child_add(&as_ref(&a11)));
    let mut buttons = Vec::new();
    for id in 200..=203 {
        let b = WinBtn::new();
        b.set_id(id);
        assert!(root.child_add(&as_ref(&b)));
        buttons.push(b);
    }
    let edit = Probe::answering(3, &log, Some(ids::IID_IGZWINTEXTEDIT));
    let spin = Probe::answering(4, &log, Some(ids::IID_IGZWINSPINNER));
    let plain = Probe::new(5, &log);
    for w in [&edit, &spin, &plain] {
        assert!(root.child_add(&as_ref(w)));
    }
    log.borrow_mut().clear();
    Tree { _wm: wm, log, root, a, a1, a11, buttons, edit, spin, plain }
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

#[test]
fn find_sibling_as() {
    let t = tree();
    // GetParentWin()->GetChildAs(id, iid): the parent's direct children.
    let b = utils::find_sibling_as(&*t.a, 201, ids::IID_IGZWINBTN).expect("sibling button");
    assert!(Rc::ptr_eq(&b, &as_ref(&t.buttons[1])));
    assert!(utils::find_sibling_as(&*t.a, 201, ids::IID_IGZWINTEXTEDIT).is_none(), "wrong interface");
    assert!(utils::find_sibling_as(&*t.a, 111, ids::IID_IGZWIN).is_none(), "not recursive");
    // The window is its own sibling.
    let me = utils::find_sibling_as(&*t.a, 1, ids::IID_IGZWIN).unwrap();
    assert!(Rc::ptr_eq(&me, &as_ref(&t.a)));
    let e = utils::find_sibling_as(&*t.buttons[0], 3, ids::IID_IGZWINTEXTEDIT).unwrap();
    assert!(Rc::ptr_eq(&e, &as_ref(&t.edit)));
    // No parent: nothing.
    let lone = Probe::new(9, &t.log);
    assert!(utils::find_sibling_as(&*lone, 9, ids::IID_IGZWIN).is_none());
}

#[test]
fn window_visible() {
    let t = tree();
    // A descendant found by ID (recursively).
    assert!(utils::get_window_visible(&*t.root, 111));
    assert!(utils::set_window_visible(&*t.root, 111, false, false));
    assert!(!t.a11.is_visible());
    assert!(!utils::get_window_visible(&*t.root, 111));
    // With `invalidate = false`, the window itself gets no `InvalidateSelfAndParents` call; the parent is invalidated via flag 1 instead.
    assert_eq!(take(&t.log), ["11:InvalidateSelfAndParents"]);
    // invalidate = true: the window's InvalidateSelfAndParents as well.
    t.a11.win.set_invalid_raw(false);
    assert!(utils::set_window_visible(&*t.root, 111, true, true));
    assert!(t.a11.is_visible());
    assert_eq!(take(&t.log), ["11:InvalidateSelfAndParents", "111:InvalidateSelfAndParents"]);
    assert!(t.a11.win.is_invalid());
    // Already in that state: true, nothing else.
    assert!(utils::set_window_visible(&*t.root, 111, true, true));
    assert!(take(&t.log).is_empty());
    // The window itself matches its own ID.
    assert!(utils::set_window_visible(&*t.a1, 11, false, false));
    assert!(!t.a1.is_visible());
    assert!(!utils::get_window_visible(&*t.a1, 11));
    // A descendant out of sight is still found.
    assert!(utils::get_window_visible(&*t.root, 111));
    // No such ID: false.
    assert!(!utils::set_window_visible(&*t.root, 999, true, true));
    assert!(!utils::get_window_visible(&*t.root, 999));
    // Not below the window: not found.
    assert!(!utils::set_window_visible(&*t.a, 3, false, false));
    assert!(t.edit.is_visible());
}

#[test]
fn window_enabled_and_caption() {
    let t = tree();
    assert!(utils::set_window_enabled(&*t.root, 11, false));
    assert!(!t.a1.get_flag(ENABLED));
    assert!(utils::set_window_enabled(&*t.root, 11, true));
    assert!(t.a1.get_flag(ENABLED));
    assert!(utils::set_window_enabled(&*t.root, 100, false), "the window itself");
    assert!(!t.root.get_flag(ENABLED));
    assert!(!utils::set_window_enabled(&*t.root, 999, false));
    // SetWindowCaption: the window's (virtual) SetCaption.
    assert!(utils::set_window_caption(&*t.root, 111, "Deep"));
    assert_eq!(take(&t.log), ["111:SetCaption(Deep)"]);
    assert_eq!(t.a11.get_caption(), "Deep");
    assert!(utils::set_window_caption(&*t.root, 201, "Btn"));
    assert_eq!(t.buttons[1].get_caption(), "Btn");
    assert!(!utils::set_window_caption(&*t.root, 999, "x"));
    assert!(take(&t.log).is_empty());
}

fn target_of(w: &dyn WinInterface) -> Option<WinRef> {
    w.get_notification_target()
}

fn same(a: Option<&WinRef>, b: &WinRef) -> bool {
    a.is_some_and(|a| Rc::ptr_eq(a, b))
}

#[test]
fn notification_targets() {
    let t = tree();
    let log2 = log();
    let target: WinRef = Probe::new(77, &log2);
    let other: WinRef = Probe::new(78, &log2);
    // One window by ID.
    assert!(utils::set_window_notification_target(&*t.root, 11, Some(&target)));
    assert!(same(target_of(&*t.a1).as_ref(), &target));
    assert!(utils::set_window_notification_target(&*t.root, 11, None));
    assert!(target_of(&*t.a1).is_none());
    assert!(!utils::set_window_notification_target(&*t.root, 999, Some(&target)));
    // Recursive: every descendant, not the window itself; EnumChildren's
    // result (true: sSetNotification always answers true).
    t.root.set_notification_target(Some(&other));
    assert!(utils::set_window_notification_target_recursive(&*t.root, Some(&target)));
    assert!(same(target_of(&*t.root).as_ref(), &other), "the window itself keeps its target");
    let descendants: Vec<WinRef> = vec![
        as_ref(&t.a),
        as_ref(&t.a1),
        as_ref(&t.a11),
        as_ref(&t.buttons[0]),
        as_ref(&t.buttons[3]),
        as_ref(&t.edit),
        as_ref(&t.spin),
        as_ref(&t.plain),
    ];
    for w in &descendants {
        assert!(same(target_of(&**w).as_ref(), &target), "{}", w.get_id());
    }
    // A window without children: EnumChildren is false, nothing changes.
    assert!(!utils::set_window_notification_target_recursive(&*t.a11, Some(&other)));
    assert!(same(target_of(&*t.a11).as_ref(), &target));
    // By ID: the descendants of the window with the ID, not that window.
    assert!(utils::set_window_notification_target_recursive_id(&*t.root, 1, Some(&other)));
    assert!(same(target_of(&*t.a).as_ref(), &target), "the window with the ID keeps its target");
    assert!(same(target_of(&*t.a1).as_ref(), &other) && same(target_of(&*t.a11).as_ref(), &other));
    assert!(same(target_of(&*t.edit).as_ref(), &target), "outside the subtree");
    // True even when the window with the ID has no children.
    assert!(utils::set_window_notification_target_recursive_id(&*t.root, 111, None));
    assert!(same(target_of(&*t.a11).as_ref(), &other));
    // None clears the subtree.
    assert!(utils::set_window_notification_target_recursive_id(&*t.root, 100, None));
    for w in &descendants {
        assert!(target_of(&**w).is_none(), "{}", w.get_id());
    }
    assert!(!utils::set_window_notification_target_recursive_id(&*t.root, 999, None));
}

#[test]
fn button_toggle_state_and_exclusion() {
    let t = tree();
    // ToggleOn / ToggleOff on the WinBtnInterface with the ID; IsOn.
    assert!(utils::set_button_toggle_state(&*t.root, 202, true));
    assert!(t.buttons[2].is_on());
    assert!(utils::get_button_toggle_state(&*t.root, 202));
    assert!(utils::set_button_toggle_state(&*t.root, 202, false));
    assert!(!t.buttons[2].is_on());
    assert!(!utils::get_button_toggle_state(&*t.root, 202));
    // Not a button / no such ID: false.
    assert!(!utils::set_button_toggle_state(&*t.root, 11, true));
    assert!(!utils::get_button_toggle_state(&*t.root, 11));
    assert!(!utils::set_button_toggle_state(&*t.root, 999, true));
    assert!(!utils::get_button_toggle_state(&*t.root, 999));
    // A button found from itself.
    assert!(utils::set_button_toggle_state(&*t.buttons[0], 200, true));
    assert!(utils::get_button_toggle_state(&*t.buttons[0], 200));
    // ExcludeButtonByRange(first, count, selected): on exactly for `selected`.
    let on = |t: &Tree| t.buttons.iter().map(|b| b.is_on()).collect::<Vec<_>>();
    utils::exclude_button_by_range(&*t.root, 200, 4, 202);
    assert_eq!(on(&t), [false, false, true, false]);
    // A range covering only part of the buttons leaves the others alone.
    utils::exclude_button_by_range(&*t.root, 200, 2, 201);
    assert_eq!(on(&t), [false, true, true, false]);
    // A selection outside the range turns the whole range off.
    utils::exclude_button_by_range(&*t.root, 201, 3, 0);
    assert_eq!(on(&t), [false, false, false, false]);
    // IDs without buttons in the range are skipped.
    utils::exclude_button_by_range(&*t.root, 198, 4, 200);
    assert_eq!(on(&t), [true, false, false, false]);
    // count 0, or a range that wraps (first + count <= first, unsigned):
    // nothing.
    utils::exclude_button_by_range(&*t.root, 200, 0, 201);
    assert_eq!(on(&t), [true, false, false, false]);
    utils::exclude_button_by_range(&*t.root, 200, u32::MAX - 100, 201);
    assert_eq!(on(&t), [true, false, false, false]);
}

#[test]
fn edit_text_and_spinner_value() {
    let t = tree();
    // A class without the slot: the interface lookup succeeds, so the result is
    // true, but no slot can be reached.
    assert!(utils::set_edit_text(&*t.root, 3, "early"));
    assert!(take(&t.log).is_empty());
    SLOTS.with(|s| s.set(true));
    // SetEditText: the interface lookup (588913751) then calls SetText(text, false) on it.
    assert!(utils::set_edit_text(&*t.root, 3, "hello"));
    assert_eq!(take(&t.log), ["3:SetText(hello,false)"]);
    // A window that is not a text edit, or no window: false, no call.
    assert!(!utils::set_edit_text(&*t.root, 4, "x"));
    assert!(!utils::set_edit_text(&*t.root, 5, "x"));
    assert!(!utils::set_edit_text(&*t.root, 999, "x"));
    assert!(take(&t.log).is_empty());
    // SetSpinnerValue: the interface lookup (1630331075) then calls SetValue(v) on it.
    assert!(utils::set_spinner_value(&*t.root, 4, -7));
    assert_eq!(take(&t.log), ["4:SetValue(-7)"]);
    assert!(!utils::set_spinner_value(&*t.root, 3, 1));
    assert!(!utils::set_spinner_value(&*t.root, 5, 1));
    assert!(!utils::set_spinner_value(&*t.root, 999, 1));
    assert!(take(&t.log).is_empty());
    // Found recursively, from any ancestor.
    let deep_edit = Probe::answering(1234, &t.log, Some(ids::IID_IGZWINTEXTEDIT));
    assert!(t.a11.child_add(&as_ref(&deep_edit)));
    take(&t.log);
    assert!(utils::set_edit_text(&*t.root, 1234, "deep"));
    assert_eq!(take(&t.log), ["1234:SetText(deep,false)"]);
}
