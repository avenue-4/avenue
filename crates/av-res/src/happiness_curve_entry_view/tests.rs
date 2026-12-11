use super::*;

/// `pack_point`: arredonda com o truque do número mágico 1.5 * 2^23.
#[test]
fn pack_point_rounding() {
    assert_eq!(HappinessCurveEntryView::pack_point(3, 1.5), (3 << 16) | 0x96);
    assert_eq!(HappinessCurveEntryView::pack_point(-1, 0.0) >> 16, 0xffff);
}

/// `Init` asks the system font service for the line graph's symbol font.
#[test]
fn init_uses_system_font_0x68963c4c() {
    av_win::testing::setup(640, 480);
    let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
    let wcm = av_win::services::wcm().expect("RZ::WCM()");
    wcm.set_system_font(0x6896_3c4c, Some(font.clone()));
    wcm.set_system_font(0x6896_f04c, None);
    let v = HappinessCurveEntryView::new();
    v.set_area(0, 0, 400, 300);
    assert!(WinInterface::init(&*v));
    let gw = v.get_child_window_from_id(ID_GRAPH).expect("graph child");
    let lg = query_line_graph(&*gw).expect("cIGZLineGraph");
    let got = lg.line_graph().symbol_font.borrow().clone().expect("symbol font");
    assert!(Rc::ptr_eq(&got, &font));
}
