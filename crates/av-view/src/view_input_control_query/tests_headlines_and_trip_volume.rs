use super::*;

fn route_mask_with_button_on(id: u32) -> u32 {
    use av_win::controls::btn::WinBtnInterface as _;
    use av_win::win::WinInterface as _;
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().expect("main window");
    let root = av_win::controls::r#gen::WinGen::new();
    let root_ref: av_win::win::WinRef = root.clone();
    assert!(main.child_add(&root_ref));
    let b = av_win::controls::btn::WinBtn::new();
    b.set_id(id);
    b.toggle_on();
    let bw: av_win::win::WinRef = b;
    assert!(root.child_add(&bw));
    route_buttons_21a(&*root).1
}

/// Button 0x4bb91326 controls bit 0x8 of the route filter mask.
#[test]
fn route_buttons_21a_button_0x4bb91326_controls_bit_8() {
    assert_ne!(route_mask_with_button_on(0x4bb9_1326) & 0x8, 0);
    assert_eq!(route_mask_with_button_on(0x4bb8_1126) & 0x8, 0);
}

/// Button 0x6bb91318 controls bit 0x10 of the route filter mask.
#[test]
fn route_buttons_21a_button_0x6bb91318_controls_bit_16() {
    assert_ne!(route_mask_with_button_on(0x6bb9_1318) & 0x10, 0);
    assert_eq!(route_mask_with_button_on(0x6bb8_1118) & 0x10, 0);
}

/// Button 0x2bb9131f controls bit 0x20 of the route filter mask.
#[test]
fn route_buttons_21a_button_0x2bb9131f_controls_bit_32() {
    assert_ne!(route_mask_with_button_on(0x2bb9_131f) & 0x20, 0);
    assert_eq!(route_mask_with_button_on(0x2bb8_1c1f) & 0x20, 0);
}

/// Button 0x4c081783 controls bit 0x100 of the route filter mask.
#[test]
fn route_buttons_21a_button_0x4c081783_controls_bit_256() {
    assert_ne!(route_mask_with_button_on(0x4c08_1783) & 0x100, 0);
    assert_eq!(route_mask_with_button_on(0x4c08_2083) & 0x100, 0);
}
