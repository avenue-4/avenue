use super::*;
use av_win::win::Window;

fn win_with_id(id: u32) -> WinRef {
    let w: WinRef = Rc::new(Window::new());
    Window::attach(&w);
    w.set_id(id);
    w
}

/// Messages for another window, another type, or another p1 are not handled (returns false), and the window manager is not queried.
#[test]
fn other_windows_and_messages_pass_through() {
    let app = Application::new("SimCity 4");
    let ok = win_with_id(WIN_ID);
    let other = win_with_id(0x1234);
    av_win::services::set_wm(None);
    assert!(!app.do_win_filter_message(Some(&other), &Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, BUTTON_END, 0)));
    assert!(!app.do_win_filter_message(Some(&ok), &Message::new(4, NOTIFY_ACTIVATED, BUTTON_END, 0)));
    assert!(!app.do_win_filter_message(Some(&ok), &Message::new(MSG_COMMAND, 1, BUTTON_END, 0)));
}

/// p2 32 posts the end of the modal and answers true; any p2 but 32/48 answers true.
#[test]
fn end_button_and_other_buttons_are_handled() {
    let app = Application::new("SimCity 4");
    let ok = win_with_id(WIN_ID);
    let wm = av_win::mgr::WindowManager::new();
    av_win::services::set_wm(Some(wm));
    assert!(app.do_win_filter_message(Some(&ok), &Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, BUTTON_END, 0)));
    assert!(app.do_win_filter_message(Some(&ok), &Message::new(MSG_COMMAND, NOTIFY_ACTIVATED, 7, 0)));
    av_win::services::set_wm(None);
}

/// Literals: "Settings" (size byte 16, 8315736636167316819) and the 26-byte string "Terrain Load/Save Location"; the IID is -961646459.
#[test]
fn literals_from_decomp() {
    assert_eq!(&8315736636167316819u64.to_le_bytes(), INI_SECTION.as_bytes());
    assert_eq!(INI_KEY.len(), 26);
    assert_eq!(IID_IGZWIN_MESSAGE_FILTER.cast_signed(), -961646459);
    assert_eq!(WIN_ID, 668927422);
}

/// The ini round trip of the browser's directory and the 511-byte cut of the strcpy.
#[test]
fn ini_location_and_spec_path() {
    let dir = std::env::temp_dir().join(format!("wr5_hf_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ini = dir.join("SimCity 4.ini").to_string_lossy().into_owned();
    let _ = std::fs::remove_file(&ini);
    assert_eq!(read_terrain_location(&ini), "");
    write_terrain_location(&ini, "/maps/");
    assert_eq!(read_terrain_location(&ini), "/maps/");
    write_terrain_location(&ini, "/other/");
    assert_eq!(read_terrain_location(&ini), "/other/");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(terrain_path_for_spec("/a.png"), "/a.png");
    assert_eq!(terrain_path_for_spec(&"x".repeat(511)).len(), 511);
    assert_eq!(terrain_path_for_spec(&"x".repeat(512)).len(), 511);
    assert_eq!(terrain_path_for_spec(&"x".repeat(600)).len(), 511);
}

/// The interface lookup (0xc6ae7085) answers the filter face.
#[test]
fn query_interface_gives_the_filter() {
    use framework::object::RoleLookup as _;
    let app = Application::new("SimCity 4");
    assert_eq!(IID_IGZWIN_MESSAGE_FILTER, av_win::controls::dnd::IID_IGZWINMESSAGEFILTER);
    assert!(app.role::<dyn WinMessageFilter>().is_some(), "the filter IID");
}
