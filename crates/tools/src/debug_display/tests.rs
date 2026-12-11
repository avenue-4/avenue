use super::*;
use crate::rtd::{RealtimeDebugDisplay, text_source, value_source};

#[test]
fn static_init_metrics() {
    let mut m = RtdMetrics::default();
    assert_eq!((m.def_width_text, m.def_height_text, m.def_width_bar, m.def_height_bar), (384, 15, 384, 4));
    m.static_init(1024, 13);
    assert_eq!(m.def_width_text, 764);
    assert_eq!(m.def_width_bar, 764);
    assert_eq!(m.def_height_text, 13);
    assert_eq!(m.def_height_bar, 4);
    assert_eq!(m.fg_color, (8, 220, 154));
    // u16 wrap for tiny screens
    let mut m = RtdMetrics::default();
    m.static_init(100, 13);
    assert_eq!(m.def_width_text, 65376);
}

#[test]
fn bars_clamp_and_colour() {
    let s = bar_segments(&[10.7, 20.0, 500.0, 3.0], 100, 4);
    assert_eq!(s[0].rect, Rect::new(0, 0, 10, 4));
    assert_eq!(s[1].rect, Rect::new(10, 0, 30, 4));
    assert_eq!(s[2].rect, Rect::new(30, 0, 100, 4));
    assert_eq!(s[3].rect, Rect::new(100, 0, 100, 4));
    assert_eq!(s[0].color, (77, 164, 23));
    assert_eq!(s[2].color, (198, 32, 28));
    let neg = bar_segments(&[-5.0], 100, 4);
    assert_eq!(neg[0].rect, Rect::new(0, 0, -5, 4));
}

/// cvttss2si: NaN and out-of-range values become `INT_MIN`, which is below
/// the right edge, so the block runs off to the left instead of filling.
#[test]
fn bars_convert_like_cvttss2si() {
    assert_eq!(cvttss2si(-7.9), -7);
    assert_eq!(cvttss2si(f32::NAN), i32::MIN);
    assert_eq!(cvttss2si(3.0e9), i32::MIN);
    assert_eq!(cvttss2si(f32::INFINITY), i32::MIN);
    assert_eq!(cvttss2si(-2_147_483_648.0), i32::MIN);
    let s = bar_segments(&[10.0, f32::NAN, 5.0], 100, 4);
    assert_eq!(s[0].rect, Rect::new(0, 0, 10, 4));
    assert_eq!(s[1].rect, Rect::new(10, 0, i32::MIN + 10, 4));
    assert_eq!(s[2].rect, Rect::new(i32::MIN + 10, 0, i32::MIN + 15, 4));
    let big = bar_segments(&[3.0e9], 100, 4);
    assert_eq!(big[0].rect, Rect::new(0, 0, i32::MIN, 4), "not clamped to the right edge");
}

/// The factory leaves grow-upward on; `Application` turns it off.
#[test]
fn fresh_overlay_grows_upward() {
    let mut host = HeadlessHost::new(800, 12);
    let d = WinDebugDisplay::new();
    assert!(d.grow_upward && !d.visible);
    assert_eq!(d.max_text_width, 384);
    let mut d2 = WinDebugDisplay::new();
    d2.configure_like_app(800, &mut host);
    assert!(!d2.grow_upward);
}

#[test]
fn layout_stacks_rows_and_shrinks() {
    let rtd = RealtimeDebugDisplay::new();
    let mut host = HeadlessHost::new(1024, 13);
    let mut d = WinDebugDisplay::new();
    d.configure_like_app(1024, &mut host);
    assert_eq!(d.area, Rect::new(4, 4, 8, 8));
    assert_eq!(d.max_text_width, 1020);

    let fps = text_source("fps");
    let bars = value_source(&[1.0, 2.0]);
    let strip = value_source(&[1.0]);
    rtd.add_line(fps.clone());
    rtd.add_bar_graph(bars.clone(), 2);
    rtd.add_strip_meter(strip, 1);
    d.do_message(MSG_RTD_SHOW, true, &rtd.entries(), &mut host);
    assert!(d.visible && d.rows_visible && host.window_shown);
    // Text row uses the pre-init static height 15, then statics init (height 13).
    assert_eq!(d.children.len(), 2, "strip meters get no row");
    assert_eq!(d.children[0].area, Rect::new(0, 0, 1020, 15));
    assert_eq!(d.children[1].area, Rect::new(0, 15, 764, 19));
    assert_eq!(d.area, Rect::new(4, 4, 8, 4 + 19));

    // Remove the line: relayout while visible keeps it shown.
    rtd.remove_line(&fps);
    d.do_message(MSG_RTD_RELAYOUT, true, &rtd.entries(), &mut host);
    assert_eq!(d.children.len(), 1);
    assert_eq!(d.children[0].area, Rect::new(0, 0, 764, 4));
    assert_eq!(d.area, Rect::new(4, 4, 8, 8));
}

#[test]
fn relayout_while_rtd_hidden_hides() {
    let rtd = RealtimeDebugDisplay::new();
    let mut host = HeadlessHost::new(800, 12);
    let mut d = WinDebugDisplay::new();
    d.do_message(MSG_RTD_SHOW, false, &rtd.entries(), &mut host);
    assert!(d.visible);
    rtd.add_line(text_source("x"));
    d.do_message(MSG_RTD_RELAYOUT, rtd.is_visible(), &rtd.entries(), &mut host);
    assert!(!d.visible && !d.rows_visible && !host.window_shown);
    assert_eq!(d.children.len(), 1, "layout still ran");
}

#[test]
fn grow_upward_moves_top() {
    let rtd = RealtimeDebugDisplay::new();
    let mut host = HeadlessHost::new(800, 12);
    let mut d = WinDebugDisplay::new();
    d.set_area(Rect::new(0, 100, 10, 100), &mut host);
    d.set_grow_upward(true);
    rtd.add_bar_graph(value_source(&[1.0]), 1);
    d.self_set_area(&rtd.entries(), &mut host);
    assert_eq!(d.area, Rect::new(0, 96, 10, 100));
}

#[test]
fn keys() {
    let mut host = HeadlessHost::new(800, 12);
    host.window_shown = true;
    let mut d = WinDebugDisplay::new();
    d.visible = true;
    assert!(d.on_key_down(KEY_R, &mut host));
    assert!(d.show_rects);
    assert!(d.on_key_down(KEY_ESCAPE, &mut host));
    assert!(!host.window_shown);
    assert!(d.visible, "Esc only hides the window");
    assert!(!d.on_key_down(u32::from(b'X'), &mut host));
}

#[test]
fn unknown_messages_go_to_parent() {
    struct H(Vec<u32>);
    impl DebugDisplayHost for H {
        fn screen_width(&self) -> u32 {
            800
        }
        fn font_height(&self) -> i32 {
            12
        }
        fn forward_to_parent(&mut self, m: u32) -> bool {
            self.0.push(m);
            true
        }
    }
    let mut h = H(vec![]);
    let mut d = WinDebugDisplay::new();
    assert!(d.do_message(123, false, &[], &mut h));
    assert_eq!(h.0, vec![123]);
}

#[derive(Default)]
struct Paint {
    texts: Vec<String>,
    fills: Vec<(Rect, Rgb)>,
}
impl RtdRenderer for Paint {
    fn draw_text(&mut self, _c: &ChildWindow, text: &str, _fg: Rgb, _bg: Rgb) -> i32 {
        self.texts.push(text.to_string());
        text.len().trunc::<i32>() * 7
    }
    fn clear(&mut self, _c: &ChildWindow, _bg: Rgb) {}
    fn fill_rect(&mut self, _c: &ChildWindow, rect: Rect, color: Rgb) {
        self.fills.push((rect, color));
    }
    fn blit(&mut self, _c: &ChildWindow, _s: Rect, _d: Rect) {}
    fn outline(&mut self, _r: Rect) {}
}

#[test]
fn paint_text_grows_to_widest_and_bars_only_when_dirty() {
    let rtd = RealtimeDebugDisplay::new();
    let mut host = HeadlessHost::new(1024, 13);
    let mut d = WinDebugDisplay::new();
    d.configure_like_app(1024, &mut host);
    let line = text_source("abcdef");
    let vals = value_source(&[30.0]);
    rtd.add_line(line.clone());
    rtd.add_bar_graph(vals.clone(), 1);
    d.do_message(MSG_RTD_SHOW, true, &rtd.entries(), &mut host);
    let mut p = Paint::default();
    d.paint(&mut p, &mut host);
    assert_eq!(p.texts, vec!["abcdef"]);
    assert_eq!(d.children[0].text_width, 42);
    assert_eq!(p.fills, vec![(Rect::new(0, 0, 30, 4), (77, 164, 23))]);
    *line.write().unwrap() = "ab".into();
    vals.write().unwrap()[0] = 30.5;
    d.paint(&mut p, &mut host);
    assert_eq!(d.children[0].text_width, 42, "rows never shrink");
    assert_eq!(p.fills.len(), 1, "0.5 change is not dirty");
}
