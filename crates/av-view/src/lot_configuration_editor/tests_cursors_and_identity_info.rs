use super::*;
use av_iface::prelude::ctx;

struct FakeDf {
    dir: String,
    hit: Option<u32>,
}
impl LotExemplarDirectoryFiles for FakeDf {
    fn get_path_for_key(&self, key: &ResourceKey, path: &mut String) {
        *path = format!("{}/lot_{:08x}.SC4Desc", self.dir, key.instance_id);
    }
    fn get_directory(&self, out: &mut EngineString) {
        *out = EngineString::from_str(&self.dir);
    }
    fn get_key_for_file_name(&self, name: &EngineString, ext: &EngineString, key: &mut ResourceKey) -> bool {
        assert_eq!((name.as_str(), ext.as_str()), ("lot_a", ".SC4Desc"));
        match self.hit {
            Some(i) => {
                *key = ResourceKey { type_id: LOT_EXEMPLAR_TYPE, group_id: LOT_EXEMPLAR_GROUP, instance_id: i };
                true
            }
            None => false,
        }
    }
}
struct FakeSeg;
impl LotExemplarSegment for FakeSeg {
    fn delete_record(&self, _key: &ResourceKey) -> bool {
        true
    }
    fn as_persist_db_segment(&self) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        None
    }
}

#[test]
fn editor_cursors_reach_the_window_as_gzwin_cursors() {
    let (wm, _gs) = av_win::testing::setup(64, 64);
    let cm = wm.get_cursor_manager().expect("cursor manager");
    let e = WinLotConfigurationEditor::new();
    // A cSLCursor's Cursor: the cursor manager's cursor of its resource instance.
    let sl: Rc<dyn av_iface::CursorInterface> = ::av_lib::sl_cursor::Cursor::new_with(&EngineString::new(), |_, _| {});
    *e.cursors[2].borrow_mut() = Some(sl.clone());
    e.cursor_instances[2].set(EDITOR_CURSOR_INSTANCE + 2);
    set_editor_cursor(&e, 2);
    let on = e.win().cursor_ref().expect("window cursor");
    assert_eq!(on.id, EDITOR_CURSOR_INSTANCE + 2);
    assert!(Rc::ptr_eq(&on, &cm.get_cursor(EDITOR_CURSOR_INSTANCE + 2).unwrap()));
    // Again: the same cursor (added once).
    assert!(Rc::ptr_eq(&win_cursor(&*sl, EDITOR_CURSOR_INSTANCE + 2).unwrap(), &on));
    // A cursor of the cursor manager (WmCursor) is its own av_win cursor, whatever the instance.
    let gz = cm.add_cursor(77);
    let wmc: Rc<dyn av_iface::CursorInterface> = ::av_lib::view_input_control::WmCursor::of(&gz);
    assert!(Rc::ptr_eq(&win_cursor(&*wmc, 5).unwrap(), &gz));
    // A slot that did not load: SetCursor(NULL), and UpdateCursor puts the default cursor 1.
    set_editor_cursor(&e, 4);
    assert_eq!(e.win().cursor_ref().map(|c| c.id), Some(1));
    av_win::services::clear_all();
    // No WM: no window cursor.
    assert!(win_cursor(&*sl, 1).is_none());
}

#[test]
fn view3d_win_is_the_sl_global() {
    let w: WinRef = av_win::mgr::new_window();
    ctx().set_view3d_win(Some(w.clone()));
    assert!(Rc::ptr_eq(&view3d_win(), &w));
    ctx().set_view3d_win(None);
    assert!(std::panic::catch_unwind(view3d_win).is_err(), "a null SL::spView3DWin panics");
}

// Installed as a hook whose signature returns `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the lookup callback must return an Option")]
fn found_with_df() -> Option<FoundLotExemplarSegment> {
    Some(FoundLotExemplarSegment {
        segment: Rc::new(FakeSeg),
        directory_files: Some(Rc::new(FakeDf { dir: "/lots".into(), hit: None })),
    })
}
// Installed as a hook whose signature returns `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the lookup callback must return an Option")]
fn found_without_df() -> Option<FoundLotExemplarSegment> {
    Some(FoundLotExemplarSegment { segment: Rc::new(FakeSeg), directory_files: None })
}

#[test]
fn identity_info_for_a_key() {
    let key = ResourceKey { type_id: LOT_EXEMPLAR_TYPE, group_id: LOT_EXEMPLAR_GROUP, instance_id: 0x1234 };
    let mut info = LotConfigurationIdentityInfo::default();
    // No SL::spRM: false.
    assert!(!WinLotConfigurationEditor::get_identity_info_for_lot_configuration_exemplar_key(&key, &mut info));
    let rm: Rc<dyn av_iface::iface::PersistResourceManagerInterface> = ::avenue::res::ResourceManager::new();
    ::avenue::sl::update(|g| g.rm = Some(rm.clone()));
    // The game's lookup: FindDBSegment finds nothing (empty manager): false.
    assert!(!WinLotConfigurationEditor::get_identity_info_for_lot_configuration_exemplar_key(&key, &mut info));
    // The segment is not a PersistDBSegmentDirectoryFiles: false, info untouched.
    assert!(!WinLotConfigurationEditor::identity_info_for_exemplar_key_in(&key, &mut info, |_| found_without_df()));
    assert!(info.key.is_none() && info.segment.is_none());
    // It is: path, key, ID, segment and directory files.
    assert!(WinLotConfigurationEditor::identity_info_for_exemplar_key_in(&key, &mut info, |_| found_with_df()));
    assert_eq!(info.path, "/lots/lot_00001234.SC4Desc");
    assert_eq!(info.key, Some(key));
    assert_eq!(info.id, 0x1234);
    assert!(info.segment.is_some() && info.directory_files.is_some());
    assert!(info.segment.as_ref().unwrap().as_persist_db_segment().is_none());
    ::avenue::sl::update(|g| g.rm = None);
}

thread_local! {
    static DIR: RefCell<String> = const { RefCell::new(String::new()) };
}
// Installed as a hook whose signature returns `Option`.
#[allow(clippy::unnecessary_wraps, reason = "passed as the Option-returning lookup callback")]
fn segments_for_dir() -> Option<Vec<FoundLotExemplarSegment>> {
    let dir = DIR.with(|d| d.borrow().clone());
    Some(vec![
        // Not a directory-files segment: skipped.
        FoundLotExemplarSegment { segment: Rc::new(FakeSeg), directory_files: None },
        // Another directory: skipped.
        FoundLotExemplarSegment {
            segment: Rc::new(FakeSeg),
            directory_files: Some(Rc::new(FakeDf { dir: "/elsewhere/".into(), hit: Some(1) })),
        },
        // The same directory in other case (both lowercased): the key of the file.
        FoundLotExemplarSegment {
            segment: Rc::new(FakeSeg),
            directory_files: Some(Rc::new(FakeDf { dir: dir.to_uppercase(), hit: Some(0xbeef) })),
        },
    ])
}

#[test]
fn identity_info_for_a_path() {
    let d =
        std::env::temp_dir().join(format!("avenue-f11-lce-{}", std::process::id())).to_str().unwrap().to_lowercase();
    std::fs::create_dir_all(&d).unwrap();
    let dir = format!("{d}/");
    DIR.with(|x| *x.borrow_mut() = dir.clone());
    let path = EngineString::from_str(&format!("{dir}lot_a.SC4Desc"));
    let mut info = LotConfigurationIdentityInfo::default();
    // No SL::spRM: no segment list, false.
    assert!(!WinLotConfigurationEditor::get_identity_info_for_lot_configuration_exemplar_path(&path, &mut info));
    assert!(WinLotConfigurationEditor::identity_info_for_exemplar_path_in(&path, &mut info, segments_for_dir));
    assert_eq!(info.id, 0xbeef);
    assert_eq!(info.key.map(|k| k.instance_id), Some(0xbeef));
    assert_eq!(info.path, path.as_str());
    assert!(info.segment.is_some() && info.directory_files.is_some());
    // A directory that does not exist: false before the segments.
    let mut info = LotConfigurationIdentityInfo::default();
    let gone = EngineString::from_str("/no/such/dir/avenue-f11/lot_a.SC4Desc");
    assert!(!WinLotConfigurationEditor::identity_info_for_exemplar_path_in(&gone, &mut info, segments_for_dir));
    assert!(info.key.is_none());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn lce_file_browser_sends_through_its_send_msg() {
    use av_win::controls::file_browser::{WinFileBrowser, control};
    let target: WinRef = av_win::mgr::new_window();
    let lce: WinRef = new_lce_file_browser();
    let plain: WinRef = WinFileBrowser::new();
    // Cancel button: ends the dialog with result 0 and swallows the message (returns true).
    // The plain browser has no window manager to deliver messages, so sending it through the window message path returns false.
    let mut cancel = Message::new(3, 0, u64::from(control::CANCEL_BUTTON), 0);
    assert!(lce.send_msg(&target, &mut cancel));
    assert!(!plain.send_msg(&target, &mut cancel.clone()));
    // OK (0xbaa55d58) with no file selected: swallowed, the dialog goes on.
    let mut ok = Message::new(3, 0, u64::from(control::OK_BUTTON), 0);
    assert!(lce.send_msg(&target, &mut ok));
    // Any other message goes through the window message path, which returns false for the plain browser.
    let mut other = Message::new(3, 0, 0x1234, 0);
    assert!(!lce.send_msg(&target, &mut other));
}

#[test]
fn no_port_segment_answers_the_directory_files_qi() {
    let packed: av_iface::iface::SegmentRef = ::avenue::res::PackedFileSegment::new();
    let multi: av_iface::iface::SegmentRef = ::avenue::res::DirectoryFilesSegment::new();
    assert!(!directory_files_qi(&packed));
    assert!(!directory_files_qi(&multi));
}
