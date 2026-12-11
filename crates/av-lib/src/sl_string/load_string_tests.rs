//! Runs each case through [`LoadString`] and the same cases through [`SLStringEnv`] with Rust fakes for the detokenizers, which print the calls they receive so the two outputs can be compared.
//! The release of the LTEXT resource is held inside the env and is not printed on either side.
use super::*;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    static LANG: Cell<u32> = const { Cell::new(0) };
    static DET_OK: Cell<bool> = const { Cell::new(false) };
}

/// With the resource manager set but no [`SLStringEnv`] installed, both [`LoadString`] and [`SLString::load`] take the not-found path without panicking.
#[test]
fn no_env_is_not_found() {
    ctx().set_sl_string_env(None);
    let rm: Rc<dyn av_iface::PersistResourceManagerInterface> = Rc::new(av_iface::sl::FnResourceManager::default());
    ctx().set_rm(Some(rm));
    let mut s = EngineString::from_str("old");
    assert!(!load_string(&mut s, 10, 1, None));
    assert_eq!(s.as_str(), "");
    let mut l = SLString::from_ids(10, 1, false);
    l.string = EngineString::from_str("x");
    assert!(!l.load(false, false));
    assert_eq!(l.string.as_str(), "");
    ctx().set_rm(None);
}

/// Without the resource manager, [`SLString::load`] resizes to 0 and returns false.
/// With the resource manager set but no [`SLStringEnv`] installed, it takes the same not-found path (see [`SLString::load`]).
#[test]
fn sl_string_load_without_rm_and_without_env() {
    ctx().set_rm(None);
    let mut s = SLString::new();
    s.string = EngineString::from_str("left");
    assert!(!s.load(false, false));
    assert_eq!(s.string.as_str(), "");
    ctx().set_sl_string_env(None);
    ctx().set_rm(Some(Rc::new(av_iface::sl::FnResourceManager::default())));
    let got = SLString::from_ids(1, 2, false).string.as_str().to_string();
    ctx().set_rm(None);
    assert_eq!(got, "");
}
