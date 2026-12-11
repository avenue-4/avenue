use super::*;

/// Records the platform calls (cursor ID and flag for `SetCursor`).
#[derive(Default)]
struct Rec(RefCell<Vec<String>>);

impl CursorPlatform for Rec {
    fn show_cursor(&self) {
        self.0.borrow_mut().push("show".into());
    }
    fn hide_cursor(&self) {
        self.0.borrow_mut().push("hide".into());
    }
    fn set_cursor(&self, cursor: &Rc<Cursor>, on: bool) {
        self.0.borrow_mut().push(format!("set {} {} {on}", cursor.id, cursor.handle.get()));
    }
}

fn with_platform() -> Rc<Rec> {
    let r = Rc::new(Rec::default());
    set_cursor_platform(Some(r.clone()));
    r
}

fn take(r: &Rec) -> Vec<String> {
    std::mem::take(&mut *r.0.borrow_mut())
}

#[test]
fn init_adds_the_stock_cursors_and_sets_the_arrow_once() {
    let r = with_platform();
    let m = CursorManager::new();
    assert!(m.init());
    for (id, handle) in [(1, 1), (3, 5), (15, 8), (16, 1), (17, 11)] {
        assert_eq!(m.get_cursor(id).map(|c| c.handle.get()), Some(handle), "cursor {id}");
    }
    assert_eq!(m.cursors.borrow().len(), 5);
    assert_eq!(m.current_cursor().map(|c| c.id), Some(1));
    assert_eq!(take(&r), ["set 1 1 true"]);
    // A second Init returns at once: the current cursor stays.
    assert!(m.set_cursor_id(17));
    take(&r);
    assert!(m.init());
    assert_eq!(m.current_cursor().map(|c| c.id), Some(17));
    assert!(take(&r).is_empty());
    set_cursor_platform(None);
}

#[test]
fn set_cursor_always_reaches_the_cursor_but_notifies_only_changes() {
    let r = with_platform();
    let m = CursorManager::new();
    let a = m.add_cursor(7);
    let b = m.add_cursor(8);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s2 = seen.clone();
    m.set_on_change(Some(Rc::new(move |id| s2.borrow_mut().push(id))));
    assert!(m.set_cursor(Some(a.clone())));
    assert!(m.set_cursor(Some(a.clone())));
    assert!(m.set_cursor(Some(b)));
    // No cursor: nothing reaches the platform (the original would crash).
    assert!(m.set_cursor(None));
    assert_eq!(take(&r), ["set 7 0 true", "set 7 0 true", "set 8 0 true"]);
    assert_eq!(*seen.borrow(), [Some(7), Some(8), None]);
    assert!(m.current_cursor().is_none());
    set_cursor_platform(None);
}

/// Adds a cursor under the given ID. Any cursor already stored under that ID is released and erased before the new one is inserted.
/// A null cursor only erases the existing entry.
/// Startup code relies on this to place the game's loaded cursors into the manager.
#[test]
fn add_cursor_object_replaces_the_id_and_null_only_erases() {
    set_cursor_platform(None);
    let m = CursorManager::new();
    let first = m.add_cursor(40);
    struct Obj;
    impl framework::Object for Obj {}
    let obj: Rc<dyn framework::Object> = Rc::new(Obj);
    assert!(m.add_cursor_object(40, Some(obj.clone())));
    let got = m.get_cursor(40).expect("cursor 40");
    assert!(!Rc::ptr_eq(&got, &first), "the old cursor is replaced, not kept");
    assert!(got.object.as_ref().is_some_and(|o| Rc::ptr_eq(o, &obj)));
    assert_eq!(got.id, 40);
    assert_eq!(Rc::strong_count(&obj), 2, "the manager holds the object (AddRef)");
    assert!(m.add_cursor_object(40, None));
    assert!(m.get_cursor(40).is_none(), "a null cursor erases the ID");
    drop(got);
    assert_eq!(Rc::strong_count(&obj), 1, "the replaced cursor was released");
}

#[test]
fn show_and_hide_are_the_platform_calls() {
    let r = with_platform();
    let m = CursorManager::new();
    m.hide_cursor();
    assert!(!m.is_shown());
    m.hide_cursor();
    m.show_cursor();
    assert!(m.is_shown());
    assert_eq!(take(&r), ["hide", "hide", "show"]);
    // Without a platform the manager only keeps its own flag.
    set_cursor_platform(None);
    m.hide_cursor();
    assert!(!m.is_shown());
    assert!(take(&r).is_empty());
}

#[test]
fn shutdown_releases_everything_once_and_init_runs_again() {
    set_cursor_platform(None);
    let m = CursorManager::new();
    // Not initialized: true, the cursors added by hand stay.
    m.add_cursor(9);
    assert!(m.shutdown());
    assert!(m.get_cursor(9).is_some());
    assert!(m.init());
    assert!(m.shutdown());
    assert!(m.current_cursor().is_none());
    assert!(m.get_cursor(1).is_none() && m.get_cursor(9).is_none());
    assert!(m.init());
    assert_eq!(m.current_cursor().map(|c| c.id), Some(1));
}
