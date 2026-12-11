use super::*;

/// The `this` of the base's Init and Shutdown: the initialized check reads bit 0 of the base's flag
/// word, and the post-occupant-message and set-highlight calls are recorded.
struct Occ {
    base: Occupant,
    posts: RefCell<Vec<(u32, u32)>>,
    highlights: RefCell<Vec<(i32, bool)>>,
}
impl framework::Object for Occ {}
impl av_iface::FakeOccupantInterface for Occ {
    fn is_initialized(&self) -> bool {
        self.base.is_initialized()
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.posts.borrow_mut().push((msg_type, msg_data));
    }
    fn set_highlight(&self, highlight: i32, on: bool) {
        self.highlights.borrow_mut().push((highlight, on));
    }
}
fn occ(state: u8) -> Occ {
    let base = Occupant::new();
    base.set_state_byte(state);
    Occ { base, posts: RefCell::default(), highlights: RefCell::default() }
}

/// Init of an occupant that was not loaded by Read posts `0x99ef1140` with data 0, not the `0x99ef1142` that the occupant manager posts on insert. A loaded occupant posts nothing and receives `SetHighlight(0, false)`.
/// Shutdown posts `0x99ef1141`, not `0x99ef1143`. The `0x99ef1142`/`0x99ef1143` pair is a separate message.
/// Both are no-ops in the state they leave.
#[test]
fn init_and_shutdown_post_0x99ef1140_and_0x99ef1141() {
    let o = occ(0);
    let this: &dyn OccupantInterface = &o;
    assert!(o.base.init(this));
    assert_eq!(*o.posts.borrow(), vec![(0x99ef_1140, 0)]);
    assert_eq!(o.base.state_byte() & 1, 1, "bit 0: initialized");
    assert!(o.base.init(this), "a second Init is a no-op");
    assert_eq!(o.posts.borrow().len(), 1);
    assert!(o.base.shutdown(this));
    assert_eq!(*o.posts.borrow(), vec![(0x99ef_1140, 0), (0x99ef_1141, 0)]);
    assert_eq!(o.base.state_byte() & 1, 0);
    assert!(o.base.shutdown(this), "Shutdown of an occupant not initialized is a no-op");
    assert_eq!(o.posts.borrow().len(), 2);
    assert!(o.highlights.borrow().is_empty());

    let loaded = occ(2);
    assert!(loaded.base.init(&loaded));
    assert!(loaded.posts.borrow().is_empty(), "a loaded occupant posts nothing");
    assert_eq!(*loaded.highlights.borrow(), vec![(0, false)]);
}
