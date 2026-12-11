//! B0023: the city-load progress message had a type the binary never uses, so no loading caption was shown.

use av_api::msg::{MessageId, Sc4MessageProgress};

/// Progress messages are sent with a dedicated message type id, which the 3D view window handles by forwarding the caption to the progress screen so it repaints.
/// The previously used id had no listener, so the loading screen never appeared.
#[test]
fn progress_message_is_the_type_send_progress_message_sets() {
    assert_eq!(<Sc4MessageProgress as MessageId>::ID, 0x4a44_667f);
}
