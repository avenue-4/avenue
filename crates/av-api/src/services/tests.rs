//! The table's shape and the agreement between the old `sl::` spelling and the context.

use std::collections::HashSet;
use std::rc::Rc;

use super::*;

#[test]
fn the_table_has_the_81_sl_globals_of_slaccessor_in_three_scopes() {
    // Startup stores 22 globals during app create and init, spCity plus 52 more during city create and init, and 6 during 3D view init.
    // Then come the static-class slots (ViewUtilities, cSC4ViewInputControlQuery, cSC4ViewInputControlPlaceLot, and the pylon, cSLString and cSLBuffer ones), which no init function writes, and the app's `sl` functions for the crates carved out of avenue (step 3a). VolcanoLava has no entry here: av_disasters constructs it directly.
    let count = |s: Scope| SERVICES.iter().filter(|r| r.scope == s).count();
    assert_eq!((count(Scope::App), count(Scope::City), count(Scope::View), count(Scope::Static)), (22, 53, 6, 11));
    let sl: HashSet<&str> = SERVICES.iter().filter(|r| r.scope != Scope::Static).map(|r| r.sl).collect();
    let names: HashSet<&str> = SERVICES.iter().filter(|r| r.scope != Scope::Static).map(|r| r.name).collect();
    assert_eq!((sl.len(), names.len()), (81, 81), "one row per global");
    assert!(SERVICES.iter().filter(|r| r.scope == Scope::Static).all(|r| r.set_by.is_empty() && r.reset_by.is_empty()));
    // Every writer of an SL row belongs to the row's scope, and every SL row has one.
    for r in SERVICES.iter().filter(|r| r.scope != Scope::Static) {
        assert!(!r.set_by.is_empty(), "{}", r.sl);
        assert!(r.set_by.iter().chain(r.reset_by).all(|f| f.scope() == r.scope), "{}", r.sl);
    }
    // The app scope: spSC4 is stored first on app create, and spWinApp and spWinAppWin last on app init 2, in that order. None is reset, since the app never shuts down.
    let app: Vec<&SlotInfo> = SERVICES.iter().filter(|r| r.scope == Scope::App).collect();
    assert_eq!((app[0].sl, app[0].set_by), ("spSC4", &[SlFn::AppCreate][..]));
    assert_eq!((app[20].sl, app[20].set_by), ("spWinSC4App", &[SlFn::AppInit2][..]));
    assert_eq!((app[21].sl, app[21].set_by), ("spWinSC4AppWin", &[SlFn::AppInit2][..]));
    assert!(app.iter().all(|r| r.reset_by.is_empty()));
}

#[test]
fn a_slot_set_is_recorded_with_its_sl_name() {
    struct Prefs(std::cell::RefCell<Vec<u8>>);
    impl crate::app::PreferencesBytesInterface for Prefs {
        fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
            std::cell::RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
        }
        fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
            std::cell::Ref::map(self.0.borrow(), |v| &v[..])
        }
    }
    let p: Rc<crate::app::Preferences> = Rc::new(Prefs(std::cell::RefCell::default()));
    let c = ctx();
    c.record_sets();
    c.set_preferences(Some(p.clone()));
    assert!(Rc::ptr_eq(&c.preferences(), &p));
    c.set_preferences(None);
    assert!(c.try_preferences().is_none());
    assert_eq!(
        c.stop_recording(),
        [
            SlotSet { slot: "spPreferences", by: None, set: true },
            SlotSet { slot: "spPreferences", by: None, set: false }
        ]
    );
}

#[test]
fn a_null_slot_names_its_sl_global_when_read() {
    let r = std::panic::catch_unwind(|| {
        ctx().lot_manager();
    });
    let msg = r.unwrap_err().downcast_ref::<&str>().copied();
    assert_eq!(msg, Some("SL::spLotManager is null (the original crashes here)"));
}
