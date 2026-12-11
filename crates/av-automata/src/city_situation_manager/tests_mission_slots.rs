//! The mission list in the preferences holds up to 64 entries, 256 bytes in total.
//! The scan stops at a zero entry, which records the GUID before preferences are saved, or when the GUID itself is found.
//! Clearing the list zeroes all 256 bytes.
use super::*;
use std::cell::RefMut;

struct Prefs(RefCell<Vec<u8>>);
impl av_iface::PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> RefMut<'_, [u8]> {
        RefMut::map(self.0.borrow_mut(), |v| v.as_mut_slice())
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| v.as_slice())
    }
}

fn prefs() -> Rc<Preferences> {
    let b: Rc<dyn av_iface::PreferencesBytesInterface> = Rc::new(Prefs(RefCell::new(vec![0xcc; 0x1734])));
    b
}

#[test]
fn mission_slots_follow_the_original_loop() {
    let p = prefs();
    preferences_clear_missions(&p);
    {
        let b = av_iface::preferences_bytes(&p).bytes_mut();
        assert_eq!(b[0x1333], 0xcc);
        assert!(b[0x1334..0x1434].iter().all(|&x| x == 0));
        assert_eq!(b[0x1434], 0xcc);
    }
    let mut b = av_iface::preferences_bytes(&p).bytes_mut().to_vec();
    assert!(record_mission_in(&mut b, 0x1111_2222));
    assert_eq!(&b[0x1334..0x1338], &0x1111_2222u32.to_le_bytes());
    // Already there: the loop ends without a store (no SavePreferences).
    assert!(!record_mission_in(&mut b, 0x1111_2222));
    assert!(record_mission_in(&mut b, 7));
    assert_eq!(&b[0x1338..0x133c], &7u32.to_le_bytes());
    // 64 slots: all full and the GUID absent is no store.
    for k in 2..64u32 {
        assert!(record_mission_in(&mut b, 100 + k));
    }
    assert!(!record_mission_in(&mut b, 0xdead));
    assert_eq!(&b[0x1434..0x1438], &[0xcc; 4]);
    av_iface::preferences_bytes(&p).bytes_mut().copy_from_slice(&b);
    let ids = preferences_mission_ids(&p);
    assert_eq!(ids.len(), 64);
    assert_eq!((ids[0], ids[1], ids[63]), (0x1111_2222, 7, 163));
}
