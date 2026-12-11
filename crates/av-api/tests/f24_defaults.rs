//! F24: the former panicking defaults (`Preferences` byte views, `AddLotProp` occupant, view-utilities state).

use av_api::*;
use std::cell::{RefCell, RefMut};

struct Prefs(RefCell<Vec<u8>>);
impl PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> RefMut<'_, [u8]> {
        RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| &v[..])
    }
}

#[test]
fn preference_accessors_go_through_both_block_views() {
    let p = Prefs(RefCell::new(vec![0; 0x1734]));
    p.set_i32(0x10, -5);
    p.set_u8(0x20, 7);
    p.set_u32(0x30, 0xdead_beef);
    assert_eq!(p.i32_at(0x10), -5);
    assert_eq!(p.u8_at(0x20), 7);
    assert_eq!(p.u32_at(0x30), 0xdead_beef);
    assert_eq!(p.bytes().len(), 0x1734);
    assert_eq!(&p.bytes()[0x30..0x34], &0xdead_beefu32.to_le_bytes());
}
