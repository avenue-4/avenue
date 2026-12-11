//! Checks reference counting and the interface lookup on the video preferences object, using real av_win windows.

use std::cell::RefCell;
use std::rc::Rc;

use av_ui::video_preferences::*;

struct Prefs(RefCell<Vec<u8>>);
impl PreferencesBytes for Prefs {
    fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
        std::cell::RefMut::map(self.0.borrow_mut(), |v| v.as_mut_slice())
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| v.as_slice())
    }
    fn u8_at(&self, off: usize) -> u8 {
        self.0.borrow()[off]
    }
    fn set_u8(&self, off: usize, v: u8) {
        self.0.borrow_mut()[off] = v;
    }
    fn i32_at(&self, off: usize) -> i32 {
        i32::from_le_bytes(self.0.borrow()[off..off + 4].try_into().unwrap())
    }
    fn set_i32(&self, off: usize, v: i32) {
        self.0.borrow_mut()[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// The interface lookup and the reference count and `Shutdown` on the video preferences object.
/// `Release` calls `FinalRelease` once the count drops below 2. `FinalRelease` runs Shutdown, which zeroes the field at offset 0x10.
#[test]
fn refcount_and_query_interface() {
    let t = VideoPreferencesWinProc::new();
    assert!(t.query_interface(1) && t.query_interface(0x22e85d8e) && !t.query_interface(0x5386d516));
    let p: Rc<dyn PreferencesBytes> = Rc::new(Prefs(RefCell::new(vec![0u8; 0x1800])));
    *t.prefs.borrow_mut() = Some(p);
    assert_eq!(t.add_ref(), 1);
    assert_eq!(t.add_ref(), 2);
    assert_eq!(t.release(), 1);
    assert!(t.prefs.borrow().is_some());
    assert_eq!(t.release(), 0);
    assert!(t.prefs.borrow().is_none());
}
