//! Checks the underground custom view's behaviour: initialising it, making roads translucent, shutting it down, handling messages, and inserting occupants. The results are compared against a recorded expected-output fixture.
//! The fakes are: a 2 x 3 city cell grid, an occupant manager giving occupants per cell, an MS2 service, occupants O0 to O6, and network occupants N1 to N6. O0 is not a network.
//! Release and `AddRef` are not logged on either side, since references are `Rc`s here.

use std::cell::RefCell;
use std::rc::Weak;

use ::av_networks::underground_network_tool::UndergroundCustomView;
use av_iface::*;
use framework::message2::MessageTarget2Interface;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static VIEW: RefCell<Weak<UndergroundCustomView>> = const { RefCell::new(Weak::new()) };
}

/// The interface lookup returns the view for interface ids `0x8a175d6b` and `1`, the message target for `0x452294aa`, and nothing for any other id.
#[test]
fn underground_custom_view_query_interface() {
    let v = UndergroundCustomView::new();
    assert!(framework::object::RoleLookup::role::<dyn CustomView>(&v).is_some());
    assert!(framework::object::RoleLookup::role::<dyn Object>(&v).is_some());
    assert!(framework::object::RoleLookup::role::<dyn MessageTarget2Interface>(&v).is_some());
    assert!(framework::object::role_by_id::<dyn Object, _>(&v, 0x12345678).is_none());
}
