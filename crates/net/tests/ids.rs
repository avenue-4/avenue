//! IDs and constants: the hard-coded decimal/hex pairs agree.

use net::ids::*;

#[test]
fn hex_and_signed_forms_agree() {
    assert_eq!(COMMAND_PORT, 0x64C3);
    assert_eq!(IDLE_MESSAGE_TYPE, 0x0BBD947B);
    assert_eq!(SID_MESSAGE_SERVER2, 0x04FA845B);
    assert_eq!(IID_MESSAGE_SERVER2, 0x652294C7);
    assert_eq!(SID_COMMAND_SERVER.cast_signed(), -342869454);
    assert_eq!(IID_COMMAND_SERVER.cast_signed(), -879745734);
    assert_eq!(CLSID_COMMAND_SERVER.cast_signed(), -1952951178);
    assert_eq!(IID_IGZMESSAGETARGET2, 0x452294AA);
}
