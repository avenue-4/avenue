//! IDs and constants: the hard-coded decimal/hex pairs agree.

use tools::ids::*;

#[test]
fn signed_forms() {
    assert_eq!(CMD_GZLOG.cast_signed(), -1952371432);
    assert_eq!(CLSID_WIN_DEBUG_DISPLAY.cast_signed(), -1005274391);
    assert_eq!(SID_REALTIME_DEBUG_DISPLAY.cast_signed(), -2079022398);
    assert_eq!(SID_REALTIME_DEBUG_DISPLAY, 2215944898);
    assert_eq!(IID_MESSAGE_SERVER.cast_signed(), -1056418014);
    assert_eq!(MSG_RTD_HIDE.cast_signed(), -493881327);
    assert_eq!(WIN_RTD_ENTRY_ID.cast_signed(), -1978993246);
    assert_eq!(SID_WIN_MGR.cast_signed(), -1541979042);
    assert_eq!(SID_WIN_CTRL_MGR.cast_signed(), -1027413233);
    assert_eq!(IID_WIN_MESSAGE_FILTER.cast_signed(), -961646459);
    assert_eq!(SPY_WINDOW_ID.cast_signed(), -1989770367);
    assert_eq!(CLSID_WIN_GEN.cast_signed(), -2003419591);
    // Same IDs as the framework accessor table.
    assert_eq!(SID_REALTIME_DEBUG_DISPLAY, framework::accessor::SVC_REALTIME_DEBUG.service_id);
    assert_eq!(IID_REALTIME_DEBUG_DISPLAY, framework::accessor::SVC_REALTIME_DEBUG.iid);
    assert_eq!(SID_MESSAGE_SERVER, framework::accessor::SVC_MESSAGE_SERVER.service_id);
    assert_eq!(IID_MESSAGE_SERVER, framework::accessor::SVC_MESSAGE_SERVER.iid);
}
