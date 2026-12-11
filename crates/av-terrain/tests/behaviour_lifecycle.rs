//! Behaviour tests of Terrain's Init/Shutdown on the bus, through the facade only
//! (docs/CONTRACT-TESTS.md).

mod common;

use av_testkit::original;
use common::*;

/// Init subscribes the terrain to ten messages on `SL::spMS2`: the city's post-init message 0x26d31ec1, the erosion messages 0x470bd214, 0x6716a4e6 and 0xa6b79602, and the command messages 0x0c4a6af0, 0x0c4a6af1, 0x0c4a6af2, 0x0c4a6af4, 0x0c4a6af5 and 0x0c4a6af6.
/// The command message 0x0c4a6af3 (`SetCellAltitude`) is registered but never subscribed.
/// Shutdown removes all eleven, including 0x0c4a6af3.
/// Why: erosion, view-change and command messages reach the terrain only through these subscriptions. A missing one silently disables a feature, and the `SetCellAltitude` command is such a case.
#[test]
fn the_terrain_subscribes_its_ten_messages_and_drops_them() {
    let init = original!("cSTETerrain::Init", "AddNotification of the ten, 0x0c4a6af3 not among them");
    let shutdown = original!("cSTETerrain::Shutdown", "RemoveNotification of the eleven");
    let t = terrain(4);
    let mut want = vec![
        0x26d3_1ec1,
        0x470b_d214,
        0x6716_a4e6,
        0xa6b7_9602,
        0x0c4a_6af0,
        0x0c4a_6af1,
        0x0c4a_6af2,
        0x0c4a_6af4,
        0x0c4a_6af5,
        0x0c4a_6af6,
    ];
    want.sort_unstable();
    assert_eq!(t.w.subscriptions(&t.t), want, "{init}");
    assert!(t.t.shutdown(), "{shutdown}");
    assert!(t.w.subscriptions(&t.t).is_empty(), "{shutdown}");
    assert!(!t.t.is_initialized(), "{shutdown}");
}
