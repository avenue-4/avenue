//! `av_iface::gz` against the binary: IIDs of the framework interfaces (the immediate each
//! The interface lookup compares, as tools/sc4skel.py reports it) and the layout of IntRect/IntPoint.

use av_api::*;
use std::mem::{offset_of, size_of};

#[test]
fn iids_match_the_binary() {
    // Checks that the cursor interface ID is `0x834c471e`.
    assert_eq!(IID_IGZ_CURSOR, 0x834c471e);
    // Checks that the date interface ID is `0x43378255`.
    assert_eq!(IID_IGZ_DATE, 0x43378255);
    // Both segment stream types answer this stream interface ID, which is checked in three places per stream.
    assert_eq!(IID_IGZI_STREAM, 0x051b11bd);
    assert_eq!(IID_IGZO_STREAM, 0xc51b11cb);
    // The DB segment answers the persist-segment interface ID `0x656b8f0c`.
    assert_eq!(IID_IGZ_PERSIST_DB_SEGMENT, 0x656b8f0c);
    // Opening the input stream requests the serial record interface, ID `0xc56b8f08`.
    assert_eq!(IID_IGZ_PERSIST_DB_SERIAL_RECORD, 0xc56b8f08);
    // FSHTexture (PersistResource) the interface lookup (x11)
    assert_eq!(IID_IGZ_PERSIST_RESOURCE, 0x456b8f1d);
    // The serializable interface ID is `0xe4fda3d4`, queried from 89 call sites.
    assert_eq!(IID_IGZ_SERIALIZABLE, 0xe4fda3d4);
    // The unknown-list interface ID is 302.
    assert_eq!(IID_IGZ_UNKNOWN_LIST, 302);
    // The command parameter set interface ID is `0x4b8c39e4`.
    assert_eq!(IID_IGZ_COMMAND_PARAMETER_SET, 0x4b8c39e4);
    // cSCProperty (VariantValue) the interface lookup
    assert_eq!(IID_IGZ_VARIANT, 0x60fd4d2b);
}

#[test]
fn rzrect_layout() {
    // A rect is read from a stream as four signed 32-bit values at offsets 0, 4, 8 and 12.
    // Centering computes width as the value at offset `0xf8` minus the value at `0xf0`, and height as the value at `0xfc` minus the value at `0xf4`.
    assert_eq!(size_of::<IntRect>(), 16);
    assert_eq!(offset_of!(IntRect, left), 0);
    assert_eq!(offset_of!(IntRect, top), 4);
    assert_eq!(offset_of!(IntRect, right), 8);
    assert_eq!(offset_of!(IntRect, bottom), 12);
}

#[test]
fn rzpoint_layout() {
    // Reads the point as two 32-bit values at offsets 0 and 4.
    assert_eq!(size_of::<IntPoint>(), 8);
    assert_eq!(offset_of!(IntPoint, x), 0);
    assert_eq!(offset_of!(IntPoint, y), 4);
}
