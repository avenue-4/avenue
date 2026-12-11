//! A4: the records and faces that replaced the `dyn Any` placeholders (`NewCityPrefs`,
//! `VideoPreferences`, ViewFilterInformation, ViewLevelInfo, the debug console,
//! OverlayManager).

use av_api::*;
use std::cell::{Cell, RefCell, RefMut};
use std::rc::Rc;

struct Prefs(RefCell<Vec<u8>>);
impl PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> RefMut<'_, [u8]> {
        RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| &v[..])
    }
}

/// `SetupPreferences` writes the record's three fields, at offsets 0x0, 0x200 and 0x400.
#[test]
fn new_city_preferences_fields() {
    let d = NewCityPrefs::default();
    assert_eq!((d.city_name.as_str(), d.mayor_name.as_str(), d.difficulty_level), ("", "", 0));
    let p = NewCityPrefs::new("Ville", "Mayor", 2);
    assert_eq!(p.city_name, "Ville");
    assert_eq!(p.mayor_name, "Mayor");
    assert_eq!(p.difficulty_level, 2);
    assert_eq!(p.clone(), p);
}

/// The record is `&spPreferences[0xf0c]`: every access lands at base + offset in the block, and
/// no borrow of the block outlives an access.
#[test]
fn video_preferences_address_the_block() {
    let block = Rc::new(Prefs(RefCell::new(vec![0; 0x1734])));
    let face: Rc<Preferences> = block.clone();
    let vp = VideoPreferences::in_preferences(face);
    assert_eq!(vp.base, 0xf0c);
    assert_eq!(VideoPreferences::OFFSET + VideoPreferences::SIZE, 0xf34);
    vp.set_u8(VideoPreferences::FB, 1);
    vp.set_u8(VideoPreferences::F1C, 3);
    vp.set_i32(VideoPreferences::WIDTH, 1280);
    vp.set_i32(VideoPreferences::HEIGHT, 1024);
    vp.set_i32(VideoPreferences::DEPTH, 32);
    {
        let b = block.0.borrow();
        assert_eq!(b[0xf0c + 0xb], 1);
        assert_eq!(b[0xf28], 3);
        assert_eq!(&b[0xf1c..0xf20], &1280i32.to_le_bytes());
        assert_eq!(&b[0xf20..0xf24], &1024i32.to_le_bytes());
        assert_eq!(&b[0xf24..0xf28], &32i32.to_le_bytes());
    }
    // Reads go through the block too (a write from the block shows in the record).
    block.0.borrow_mut()[0xf0c] = 9;
    assert_eq!(vp.u8_at(VideoPreferences::AUTO), 9);
    assert_eq!(vp.i32_at(VideoPreferences::WIDTH), 1280);
    // A clone is the same pointer.
    let other = vp.clone();
    other.set_u8(1, 4);
    assert_eq!(vp.u8_at(1), 4);
    // The block is free between accesses.
    assert!(block.0.try_borrow_mut().is_ok());
}

/// The `ApplyVideoPreferences` (group, byte) table covers groups 0..=10 and 15, bytes 1..=10, 12 and 28.
/// Its order must be kept: 6 comes before 4, and 8 comes before 7.
#[test]
fn video_preferences_group_table() {
    let groups: Vec<u32> = VideoPreferences::GROUPS.iter().map(|g| g.0).collect();
    let bytes: Vec<usize> = VideoPreferences::GROUPS.iter().map(|g| g.1).collect();
    assert_eq!(groups, [0, 1, 2, 3, 6, 4, 5, 8, 7, 9, 10, 15]);
    assert_eq!(bytes, [1, 2, 3, 4, 7, 5, 6, 9, 8, 10, 12, 28]);
}

/// The view-level record stores the level at offset 0x0. `SetCurrentViewLevel` zeroes the field at offset 0x8.
#[test]
fn view_level_information_fields() {
    assert_eq!(ViewLevelInfo::new(4), ViewLevelInfo { level: 4, reserved: 0 });
    assert_eq!(ViewLevelInfo::default().level, 0);
}

struct Console(Cell<u32>);
impl Object for Console {}
impl DebugConsoleFace for Console {
    fn shutdown(&self) {
        self.0.set(self.0.get() + 1);
    }
}

/// The debug console face: slot 4 through `Rc<DebugConsole>`.
#[test]
fn debug_console_face_slot_4() {
    let c = Rc::new(Console(Cell::new(0)));
    let face: Rc<DebugConsole> = c.clone();
    face.shutdown();
    face.shutdown();
    assert_eq!(c.0.get(), 2);
}
