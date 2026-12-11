use super::*;

#[derive(Clone)]
struct W {
    id: u32,
    iids: Vec<u32>,
    caption: String,
    own: bool,
    kids: Vec<W>,
}
impl SpyWindow for W {
    fn id(&self) -> u32 {
        self.id
    }
    fn caption(&self) -> String {
        self.caption.clone()
    }
    fn supports_interface(&self, iid: u32) -> bool {
        self.iids.contains(&iid)
    }
    fn has_property(&self, p: u32) -> bool {
        self.own && p == SPY_OWN_WINDOW_PROPERTY
    }
    fn children(&self) -> Vec<Self> {
        self.kids.clone()
    }
    fn same_window(&self, o: &Self) -> bool {
        self.id == o.id
    }
}

#[test]
fn hotkey() {
    assert!(is_spy_hotkey(26, 5, 0x13, 1));
    assert!(is_spy_hotkey(26, 5, 0x03, 3));
    assert!(!is_spy_hotkey(26, 5, 0x13, 2));
    assert!(!is_spy_hotkey(26, 4, 0x13, 1));
    assert!(!is_spy_hotkey(25, 5, 0x13, 1));
    assert!(!is_spy_hotkey(26, 5, u64::from(b'S'), 1));
    // 64-bit compares: high bits are not ignored.
    assert!(!is_spy_hotkey(26, 5, 0x1_0000_0013, 1));
    assert!(!is_spy_hotkey(26, 0x1_0000_0005, 0x13, 1));
    assert!(is_spy_hotkey(26, 5, 0x13, 0x81));
}

#[test]
fn interface_lookup_uses_list_order() {
    assert_eq!(interface_name(|iid| iid == 1401345302 || iid == 556588063), "Gen");
    assert_eq!(interface_name(|iid| iid == (-1054021101i32).cast_unsigned()), "BMP");
    assert_eq!(interface_name(|_| false), "unknown");
}

#[test]
fn formats() {
    assert_eq!(
        format_tree_line(0x4AAB9145, "Text", "a very long caption here"),
        "4aab9145 [Text] \"a very long capt\""
    );
    assert_eq!(format_status_line(SpyStatus::Keyboard, None), "Keyboard: none");
    assert_eq!(format_status_line(SpyStatus::Capture, None), "Capture: none");
    assert_eq!(format_status_line(SpyStatus::Mouse, None), "", "no \"Mouse: none\" in the original");
    assert_eq!(
        format_status_line(SpyStatus::Mouse, Some((0x10, 7, "Btn", "OK"))),
        "Mouse: 0x10 (ID:00000007) [Btn] \"OK\""
    );
}

#[test]
fn tree_skips_spy_windows() {
    let leaf = W { id: 3, iids: vec![34832], caption: "OK".into(), own: false, kids: vec![] };
    let spy =
        W { id: SPY_WINDOW_ID, iids: vec![1401345302], caption: "GZSpy++".into(), own: true, kids: vec![leaf.clone()] };
    let root = W { id: 1, iids: vec![], caption: "main".into(), own: false, kids: vec![spy, leaf] };
    let t = build_window_tree(&root, None).unwrap();
    assert_eq!(t.label, "00000001 [unknown] \"main\"");
    assert_eq!(t.children.len(), 1);
    assert_eq!(t.children[0].label, "00000003 [Btn] \"OK\"");
}
