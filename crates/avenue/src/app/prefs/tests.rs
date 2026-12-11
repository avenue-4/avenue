//! Checks command-line parsing, startup resolution validation and fixing, and cfg save/load against recorded reference output.
//! `tests/prefs.rs` keeps those fixtures in sync; this port must print the same lines and match them.

use super::*;

fn app() -> std::rc::Rc<Application> {
    Application::new("SimCity 4")
}

fn temp_dir(tag: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4-prefs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    format!("{}/", d.display())
}

/// The block left behind by saving: byte 0x4a8 = 1, bytes 0x4ac..0x4ec = 0, and byte 0x4ef = 1.
fn as_saved(mut raw: [u8; SIZE]) -> [u8; SIZE] {
    raw[0x4a8..0x4ac].copy_from_slice(&1u32.to_le_bytes());
    raw[0x4ac..0x4ec].fill(0);
    raw[0x4ef] = 1;
    raw
}

#[test]
fn prefs_save_then_read_round_trips() {
    let dir = temp_dir("rt");
    let a = app();
    *a.dirs.user_data.borrow_mut() = dir.clone();
    {
        let mut p = a.preferences.borrow_mut();
        p.raw[0x4a8] = 7;
        p.raw[0x4ad] = 0x55;
        p.raw[0x4ef] = 0;
        p.raw[0x1000] = 0xab;
        p.set_u32(off::VIDEO_WIDTH, 1600);
    }
    let before = *a.preferences.borrow().raw;
    assert!(a.save_preferences());
    assert_eq!(*a.preferences.borrow().raw, as_saved(before), "Save's own adjustments");

    let b = app();
    *b.dirs.user_data.borrow_mut() = dir.clone();
    assert!(b.is_run_first_time_after_install());
    assert!(b.read_preferences());
    assert_eq!(*b.preferences.borrow().raw, as_saved(before));
    assert!(!b.is_run_first_time_after_install());

    // A record of another version is ignored (Read checks f18 == 21).
    let mut rec = encode_record(&Preferences::new());
    rec[0] = 20;
    assert!(decode_record(&rec).is_none());
    assert!(decode_record(&rec[..100]).is_none());
    let _ = std::fs::remove_dir_all(dir.trim_end_matches('/'));
}

/// A ConfigRuleManagerInterface double for Get/ApplyVideoPreferences: `GetOptionGroupAutoSetting`
/// returns `auto(group)`, every call is logged, and each call reads the app's preferences block
/// (a crm that reaches spPreferences must find no borrow of it held by the caller).
mod video {
    use super::*;
    use av_iface::{
        ConfigRuleManagerInterface, RenderPropertiesInterface, VideoPreferences as V, tVideoOptionGroup, tVideoSetting,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Crm {
        log: RefCell<Vec<(char, u32, u32)>>,
        auto: fn(u32) -> i32,
        block: Rc<RefCell<Preferences>>,
    }
    impl framework::Object for Crm {}
    impl ConfigRuleManagerInterface for Crm {
        fn init(&self, _a0: Option<&Rc<dyn RenderPropertiesInterface>>) -> bool {
            unreachable!()
        }
        fn set_options_from_configuration(&self) {
            unreachable!()
        }
        fn log_configuration_to_file(&self, _a0: &str) -> bool {
            unreachable!()
        }
        fn apply_option_group_setting(&self, option_group: tVideoOptionGroup, setting: tVideoSetting) {
            let _reentrant_read = self.block.borrow_mut().u8_at(0);
            self.log.borrow_mut().push(('A', option_group.0, setting.0));
        }
        fn get_option_group_auto_setting(&self, option_group: tVideoOptionGroup) -> i32 {
            let _reentrant_read = self.block.borrow_mut().u8_at(0);
            self.log.borrow_mut().push(('G', option_group.0, 0));
            (self.auto)(option_group.0)
        }
    }

    fn with_crm(auto: fn(u32) -> i32) -> (Rc<Application>, Rc<Crm>) {
        let a = app();
        let crm = Rc::new(Crm { log: RefCell::new(Vec::new()), auto, block: a.preferences.clone() });
        *a.config_rule_manager.borrow_mut() = Some(crm.clone() as Rc<dyn ConfigRuleManagerInterface>);
        (a, crm)
    }

    /// `GetAutoVideoPreferences` writes groups 0..10 and 15 into their bytes in call order, setting byte 0xb = 1 before group 15, then groups 11 and 12.
    /// Group 12 = 1 gives depth 32; the resolution is kept (`MacDisplay` is not reachable, see the doc).
    #[test]
    fn get_auto_video_preferences_fills_the_record_in_order() {
        let (a, crm) = with_crm(|g| if g == 12 { 1 } else { 0x40 + g.cast_signed() });
        let vp = a.video_preferences();
        assert_eq!(vp.base, 0xf0c);
        assert!(a.get_auto_video_preferences(&vp));
        let groups: Vec<u32> = crm.log.borrow().iter().map(|e| e.1).collect();
        assert_eq!(groups, [0, 1, 2, 3, 6, 4, 5, 8, 7, 9, 10, 15, 11, 12]);
        let p = a.preferences.borrow();
        for (g, at) in V::GROUPS {
            assert_eq!(p.u8_at(0xf0c + at), 0x40 + g.trunc::<u8>(), "group {g} at +{at:#x}");
        }
        assert_eq!(p.u8_at(0xf0c + 0xb), 1);
        assert_eq!(p.u32_at(0xf0c + V::DEPTH), 32);
        assert_eq!((p.u32_at(0xf1c), p.u32_at(0xf20)), (1024, 768), "ctor resolution kept");
    }

    /// Group 12: 0 gives 16; any other value leaves the depth as it was.
    #[test]
    fn get_auto_video_preferences_depth_cases() {
        let (a, _) = with_crm(|g| i32::from(g != 12));
        a.get_auto_video_preferences(&a.video_preferences());
        assert_eq!(a.preferences.borrow().u32_at(0xf24), 16);
        let (a, _) = with_crm(|g| if g == 12 { 7 } else { 1 });
        a.preferences.borrow_mut().set_u32(0xf24, 24);
        a.get_auto_video_preferences(&a.video_preferences());
        assert_eq!(a.preferences.borrow().u32_at(0xf24), 24);
    }

    /// `ApplyVideoPreferences` passes each byte to ApplyOptionGroupSetting(group, byte) in order; the record is not written.
    #[test]
    fn apply_video_preferences_sends_each_group_setting() {
        let (a, crm) = with_crm(|_| 0);
        for (k, (_, at)) in V::GROUPS.iter().enumerate() {
            a.preferences.borrow_mut().set_u8(0xf0c + at, 10 + k.trunc::<u8>());
        }
        let before = a.preferences.borrow().raw.clone();
        a.apply_video_preferences(&a.video_preferences());
        let want: Vec<(char, u32, u32)> =
            V::GROUPS.iter().enumerate().map(|(k, &(g, _))| ('A', g, 10 + k.trunc::<u32>())).collect();
        assert_eq!(*crm.log.borrow(), want);
        assert_eq!(a.preferences.borrow().raw, before);
    }

    /// The record over another block (what the region screen's dialog passes, spPreferences'
    /// face): `GetAutoVideoPreferences` writes that block, not the app's.
    #[test]
    fn get_auto_video_preferences_writes_the_given_record() {
        let (a, _) = with_crm(|_| 2);
        let other = Rc::new(RefCell::new(Preferences::new()));
        let face: Rc<av_iface::app::Preferences> = Rc::new(crate::sl::PrefsBytes(other.clone()));
        a.get_auto_video_preferences(&V::in_preferences(face));
        assert_eq!(other.borrow().u8_at(0xf0d), 2);
        assert_eq!(a.preferences.borrow().u8_at(0xf0d), Preferences::new().u8_at(0xf0d));
    }
}

/// The debug console: `GetDebugConsole` hands it out. Shutdown's step closes it once, drops it and
/// leaves the field empty; without a console nothing happens.
mod debug_console {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    struct Console {
        shutdowns: Rc<Cell<u32>>,
        app: std::rc::Weak<Application>,
    }
    impl framework::Object for Console {}
    impl av_iface::DebugConsoleFace for Console {
        fn shutdown(&self) {
            // A console that asks the app back must not hit a held borrow.
            let a = self.app.upgrade().expect("app");
            assert!(a.get_debug_console().is_none());
            self.shutdowns.set(self.shutdowns.get() + 1);
        }
    }

    #[test]
    fn shutdown_calls_slot_4_then_releases() {
        let a = app();
        a.shutdown_debug_console();
        assert!(a.get_debug_console().is_none());
        let n = Rc::new(Cell::new(0));
        let c: Rc<av_iface::DebugConsole> = Rc::new(Console { shutdowns: n.clone(), app: Rc::downgrade(&a) });
        *a.debug_console.borrow_mut() = Some(c.clone());
        assert!(Rc::ptr_eq(&a.get_debug_console().unwrap(), &c));
        a.shutdown_debug_console();
        assert_eq!(n.get(), 1);
        assert!(a.get_debug_console().is_none());
        assert_eq!(Rc::strong_count(&c), 1, "the app's reference is released");
        a.shutdown_debug_console();
        assert_eq!(n.get(), 1);
    }
}

mod wr5_language {
    use super::super::{StartupLanguages, choose_startup_language};

    /// A language manager double: English names "English"=1, local "Deutsch"=4,
    /// `switchable` IDs, system language `sys`.
    struct Lm {
        switchable: Vec<u32>,
        sys: u32,
    }
    impl StartupLanguages for Lm {
        fn id_from_english_name(&self, n: &str) -> Option<u32> {
            (n == "English").then_some(1)
        }
        fn id_from_local_name(&self, n: &str) -> Option<u32> {
            (n == "Deutsch").then_some(4)
        }
        fn can_switch(&self, id: u32) -> bool {
            self.switchable.contains(&id)
        }
        fn system_language(&self) -> u32 {
            self.sys
        }
    }
    fn none(l: &mut u32, c: &mut u32) -> bool {
        crate::app::get_installed_language_and_country_ids(l, c)
    }
    fn installed_7(l: &mut u32, c: &mut u32) -> bool {
        *l = 7;
        *c = 1;
        true
    }

    /// Covers the language branches of `DoPreferencesChanged(true)`.
    #[test]
    fn startup_language_choice() {
        let lm = Lm { switchable: vec![1, 4, 7, 9], sys: 9 };
        assert_eq!(choose_startup_language("English", &lm, none), Some(1));
        assert_eq!(choose_startup_language("Deutsch", &lm, none), Some(4));
        // Unknown / empty name: GetInstalledLanguageAndCountryIDs, then the system language.
        assert_eq!(choose_startup_language("Klingon", &lm, none), Some(9));
        assert_eq!(choose_startup_language("", &lm, none), Some(9));
        assert_eq!(choose_startup_language("", &lm, installed_7), Some(7));
        // Named language not switchable: falls to the installed one.
        let lm2 = Lm { switchable: vec![7, 9], sys: 9 };
        assert_eq!(choose_startup_language("English", &lm2, installed_7), Some(7));
        // Installed and system not switchable: the first switchable in 1..45.
        let lm3 = Lm { switchable: vec![12, 30], sys: 2 };
        assert_eq!(choose_startup_language("", &lm3, installed_7), Some(12));
        let lm4 = Lm { switchable: vec![45], sys: 2 };
        assert_eq!(choose_startup_language("", &lm4, none), None);
    }
}

/// `DoPreferencesChanged(true)` reaches `GetInstalledLanguageAndCountryIDs` when no language name is stored.
#[test]
fn startup_language_calls_installed_language_ids() {
    use framework::language::{LANGUAGE_MANAGER_IID, LANGUAGE_SERVICE_ID, LanguageManager};
    let lm = std::rc::Rc::new(std::cell::RefCell::new(LanguageManager::new()));
    av_iface::prelude::ctx().add_service_face_any(LANGUAGE_SERVICE_ID, LANGUAGE_MANAGER_IID, lm);
    crate::app::CALLS.with(|c| c.borrow_mut().clear());
    let a = app();
    a.apply_startup_language();
    let calls = crate::app::CALLS.with(|c| c.borrow().clone());
    assert_eq!(calls.iter().filter(|&&c| c == "langids").count(), 1);
}

/// Covers the first two statements of `PreFrameWorkInit`.
#[test]
fn pre_framework_init_calls_fpu_and_alerts_first() {
    crate::app::CALLS.with(|c| c.borrow_mut().clear());
    let a = app();
    let _ = a.pre_framework_init();
    let calls = crate::app::CALLS.with(|c| c.borrow().clone());
    assert_eq!(&calls[..2], &["fpu", "alerts"]);
}

/// The default block stores 0x0101010103030303 at offset 0xf0d, so byte 0xf11 (region screen clouds, read by the region screen init for `SetFlag(1, prefs[0xf11])`) is 1 by default.
/// The clouds are hidden only when `GetAutoVideoPreferences` (option group 4 = $`CloudsFog`, Graphics Rules.sgr) or a saved cfg writes 0 there.
#[test]
fn prefs_default_region_clouds_flag_is_on() {
    let p = Preferences::new();
    assert_eq!(p.u8_at(off::REGION_CLOUDS), 1);
    assert_eq!(p.u8_at(0xf10), 3);
    assert_eq!(p.u8_at(0xf12), 1);
}

/// `-UserDir:` takes a Windows absolute path (drive or UNC, either separator), so the test
/// kernel's isolated user dir is honoured there instead of the real `%APPDATA%\sc4port` folder.
#[test]
fn is_full_path_accepts_windows_absolute_paths() {
    assert!(is_full_path(b"/tmp/av-test/0000001/"));
    assert!(is_full_path(b"C:/Users/a/AppData/Local/Temp/av-test/1/"));
    assert!(is_full_path(b"c:\\Users\\a\\Temp\\av-test\\1\\"));
    assert!(is_full_path(b"\\\\server\\share\\sc4"));
    assert!(!is_full_path(b"relative/dir"));
    assert!(!is_full_path(b"C:relative"));
    assert!(!is_full_path(b"C:/a/./b"));
    assert!(!is_full_path(b"C:\\a\\.\\b"));
    assert!(!is_full_path(b""));
}
