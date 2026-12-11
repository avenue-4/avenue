//! Tests the default file-path lookup over a test double whose file-name lookup returns a fixed key and records each call.
use super::*;
use std::cell::RefCell;

struct Dir {
    path: EngineString,
    key: PersistResourceKey,
    name: &'static str,
    calls: RefCell<Vec<&'static str>>,
}
impl DirectoryFilesSegment for Dir {
    fn set_allowed_id_positions(&self, _: bool, _: bool) -> bool {
        true
    }
    fn get_file_name_from_key(&self, key: &PersistResourceKey, out: &mut EngineString) -> bool {
        self.calls.borrow_mut().push("name");
        if *key != self.key {
            return false;
        }
        out.copy_from(&EngineString::from_str(self.name));
        true
    }
    fn path(&self) -> EngineString {
        self.calls.borrow_mut().push("path");
        EngineString::from_str(self.path.as_str())
    }
}

fn key(i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x1234, instance_id: i }
}

fn dir() -> Dir {
    Dir {
        path: EngineString::from_str("/Plugins/Lots/"),
        key: key(7),
        name: "lot.SC4Desc",
        calls: RefCell::new(Vec::new()),
    }
}

/// A known key: the path is copied from the stored path field, then the name is appended (the old
/// contents of `out` are replaced), and the result is true.
#[test]
fn get_file_path_from_key_joins_path_and_name() {
    let d = dir();
    let mut out = EngineString::from_str("stale contents");
    assert!(d.get_file_path_from_key(&key(7), &mut out));
    assert_eq!(out.as_str(), "/Plugins/Lots/lot.SC4Desc");
    assert_eq!(*d.calls.borrow(), ["name", "path"]);
}

/// `GetFileNameFromKey` false: false, the path never read and `out` untouched.
#[test]
fn get_file_path_from_key_unknown_key() {
    let d = dir();
    let mut out = EngineString::from_str("untouched");
    assert!(!d.get_file_path_from_key(&key(8), &mut out));
    assert_eq!(out.as_str(), "untouched");
    assert_eq!(*d.calls.borrow(), ["name"]);
}

/// The path is copied as stored; no separator is added here, because the path setter adds it.
#[test]
fn get_file_path_from_key_path_as_stored() {
    let mut d = dir();
    d.path = EngineString::new();
    let mut out = EngineString::new();
    assert!(d.get_file_path_from_key(&key(7), &mut out));
    assert_eq!(out.as_str(), "lot.SC4Desc");
}
