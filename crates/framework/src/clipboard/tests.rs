use super::*;

#[test]
fn test_clipboard_data() {
    let data = ClipboardData::new(42, vec![1, 2, 3]);
    assert_eq!(data.data_type(), 42);
    assert_eq!(data.data(), &[1, 2, 3]);
}

#[test]
fn test_clipboard_text() {
    let mut cb = Clipboard::new();
    cb.init();
    assert!(cb.set_clipboard_text("Hello SC4", false));
    assert_eq!(cb.get_clipboard_text(), Some("Hello SC4".to_string()));
}

#[test]
fn test_clipboard_set_clear() {
    let mut cb = Clipboard::new();
    cb.init();
    cb.set_data(ClipboardData::new(100, vec![0xAA]), false);
    cb.set_data(ClipboardData::new(200, vec![0xBB]), false);
    assert_eq!(cb.item_count(), 2);
    assert!(cb.is_data_type_available(100));

    cb.clear(Some(100));
    assert!(!cb.is_data_type_available(100));
    assert!(cb.is_data_type_available(200));

    cb.clear(None);
    assert_eq!(cb.item_count(), 0);
}

#[test]
fn test_clipboard_clear_first() {
    let mut cb = Clipboard::new();
    cb.init();
    cb.set_data(ClipboardData::new(100, vec![0xAA]), false);
    cb.set_data(ClipboardData::new(200, vec![0xBB]), false);
    assert_eq!(cb.item_count(), 2);

    cb.set_data(ClipboardData::new(300, vec![0xCC]), true);
    assert_eq!(cb.item_count(), 1);
    assert!(cb.is_data_type_available(300));
}

#[test]
fn test_clipboard_change_count() {
    let mut cb = Clipboard::new();
    cb.init();
    assert_eq!(cb.get_change_count(), 0);
    cb.set_clipboard_text("a", false);
    assert_eq!(cb.get_change_count(), 1);
    cb.clear(None);
    assert_eq!(cb.get_change_count(), 2);
}

#[test]
fn test_manager_init() {
    let mut mgr = ClipboardManager::new();
    mgr.init();
    assert_eq!(mgr.get_clipboard_count(), 1);
    assert!(mgr.get_clipboard(0).is_some());
}

#[test]
fn test_manager_add_remove() {
    let mut mgr = ClipboardManager::new();
    mgr.init();
    let with_id = |id: u32| {
        let mut cb = Clipboard::new();
        cb.set_id(id);
        cb
    };
    assert!(mgr.add_clipboard(with_id(5)));
    assert!(mgr.get_clipboard_mut(5).unwrap().set_clipboard_text("old", false));
    assert_eq!(mgr.get_clipboard(5).unwrap().item_count(), 1);
    // Adding a clipboard with an id that is already in use replaces the existing one, which is removed first.
    assert!(mgr.add_clipboard(with_id(5)));
    assert_eq!(mgr.get_clipboard_count(), 2);
    assert_eq!(mgr.get_clipboard(5).unwrap().item_count(), 0);

    assert!(mgr.remove_clipboard(5));
    assert_eq!(mgr.get_clipboard_count(), 1);
    assert!(!mgr.remove_clipboard(99));
}

#[test]
fn test_manager_shutdown_clears_all() {
    let mut mgr = ClipboardManager::new();
    mgr.init();
    for id in [1, 2] {
        let mut cb = Clipboard::new();
        cb.set_id(id);
        mgr.add_clipboard(cb);
    }
    mgr.shutdown();
    assert_eq!(mgr.get_clipboard_count(), 0);
}

#[test]
fn test_constants() {
    assert_eq!(CLIPBOARD_MANAGER_IID, 132907024);
    assert_eq!(CLIPBOARD_SERVICE_ID, 669777917);
    assert_eq!(CLIPBOARD_TEXT_TYPE, 1743519773);
}
