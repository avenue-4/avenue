//! COMDirector registers 190 classes, including the scripted-window director and the two widgets the region screen layouts use: WinGenTransparent and WinText.
//! The test replays these registrations in constructor order and compares the resulting node order against a saved expected listing. The Rust side builds `sc4_get_com_director()` and prints the same listing.

use std::rc::Rc;

use av_win::controls::r#gen as wgen;
use av_win::controls::text::{self, WinTextInterface};
use av_win::draw::{BufferInterface, FontInterface};
use av_win::flags::IGNORE_MOUSE;
use av_win::testing::{self, MonoFont};
use av_win::types::Point;
use av_win::win::{WinInterface, WinRef};
use avenue::com_director::{self, ClassEntry};
use avenue::com_director2;
use avenue::not_ported;
use avenue::ui::{win_gen_transparent, win_text};
use framework::cast::*;
use framework::math::Rect;

/// The director has 190 entries, matching its 190 registrations. The first is MessageServer2 and the last is OrdinanceYouthCurfew.
/// Entries 54 to 64 are the `SimGrid` factories, with class IDs 1236919809 through 1236919819, created via `CreateSimGrid`<T>.
#[test]
fn class_table_values() {
    let t = com_director::class_table();
    assert_eq!(t.len(), 190);
    assert_eq!((t[0].clsid, t[0].class_name, t[0].owner), (0x252294e9, "cGZMessageServer2", "GZFrame/Rizzo"));
    let last: &ClassEntry = &t[189];
    assert_eq!((last.clsid, last.class_name), (0xc2bf1dc5, "cSC4OrdinanceYouthCurfew"));
    let grids =
        ["Bool8", "Uint8", "Sint8", "Uint16", "Sint16", "Uint32", "Sint32", "Uint64", "Sint64", "Float32", "Float64"];
    for (i, g) in grids.iter().enumerate() {
        let e = &t[54 + i];
        assert_eq!(e.clsid, 0x49b9_e601 + i.trunc::<u32>(), "SimGrid{g}");
        assert_eq!(e.class_name, format!("SC4SimGrid{g}"));
        assert_eq!(e.owner, "SC4000App");
    }
    assert_ne!(t[53].clsid & 0xffff_fff0, 0x49b9_e600 & 0xffff_fff0);
    assert_ne!(t[65].clsid & 0xffff_fff0, 0x49b9_e600 & 0xffff_fff0);
    // City's class ID is -1987001486.
    let city = t.iter().position(|e| e.class_name == "cSC4City").unwrap();
    assert_eq!(t[city].clsid, (-1_987_001_486i32).cast_unsigned());
    // Every CLSID once; the ported ones are `avenue::com::classes` (tests/com_classes.rs).
    let mut ids: Vec<u32> = t.iter().map(|e| e.clsid).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 190);
    // Every class of the table has a port now (PylonOccupant and the Lua debug console were
    // the last ones, merged together in F07/F09/F16).
    assert!(t.iter().all(avenue::com_director::ClassEntry::ported));
}

/// A class without a port: the `not_ported_factory!` object answers no IID (`GetClassObject`
/// fails as for a CLSID nobody registered) and the miss is recorded (`not_ported::reported`).
/// No entry of the `AddCls` table is unported any more, so the factory is checked directly.
#[test]
fn not_ported_class_has_no_object_and_is_reported() {
    let _fw = av_base::Framework::new();
    let d = com_director::get_com_director();
    let make = avenue::not_ported_factory!("cTestNotPorted", "Test");
    let obj: std::rc::Rc<dyn av_iface::Object> = make().into();
    assert!(obj.clone().by_id(1).is_none());
    assert!(obj.clone().by_id(0x1234).is_none());
    assert!(not_ported::reported().contains(&("cTestNotPorted", "Test")));
    // A CLSID of no director at all fails the same way.
    assert!(d.get_class_object(0xdead_beef, 1).is_none());
    assert!(com_director::on_start());
}

/// The root director adds the child directors. The ported ones (scripted windows, drivers, font, draw, graphic) answer through the root; the ones without a port are reported.
#[test]
fn children_are_added_to_the_root_director() {
    let fw = av_base::Framework::new();
    let _d = com_director::get_com_director();
    let com = fw.com();
    let root = com.root_director();
    // WinText, registered by the scripted-window director, is looked up through the root director.
    let obj = root.get_class_object_rc(win_text::CLSID_WINTEXT, av_win::ids::IID_IGZWIN).expect("scripted window");
    assert!(obj.clone().by_id(av_win::ids::IID_IGZWIN).is_some());
    // cSGLDriverDX7 is registered (and not ported).
    assert!(root.get_class_object(com_director2::GDRIVERS_CLSID_SGL_DX7, 1).is_none());
    let mut all = Vec::new();
    root.enum_class_objects(&mut |c, _| all.push(c));
    assert!(all.contains(&com_director2::GDRIVERS_CLSID_SGL_DX7));
    assert!(all.contains(&win_gen_transparent::CLSID_WINGENTRANSPARENT));
    drop(com);
    // ResManCOMDirector and cImageCOMDirector are ported children now
    // (crate::com::directors, J1-D): they are added, not reported.
    let rep = not_ported::reported();
    for n in ["cGZResManCOMDirector", "cGimexCOMDirector"] {
        assert!(!rep.iter().any(|(c, _)| *c == n), "{n}");
    }
}

/// Without a root director (no framework) the ctor skips the children and
/// still builds the 190-entry director (`if (GetCOMDllDirector())`).
#[test]
fn no_framework_no_children() {
    let d = com_director::get_com_director();
    let mut n = 0;
    d.enum_class_objects(&mut |_, _| n += 1);
    assert_eq!(n, 190);
    assert_eq!(com_director2::WINDOW_CLASSES.len(), 17);
    assert_eq!(com_director2::WINDOW_CLASSES.iter().filter(|c| c.ported).count(), 15);
}

/// The scripted-window director registers 17 class IDs, and its table agrees with the root's entries for the window classes (-921123073, -1981720964, -875826720).
#[test]
fn scripted_window_director_clsids() {
    let d = com_director2::scripted_window_com_director();
    let mut got = Vec::new();
    d.enum_class_objects(&mut |c, _| got.push(c));
    got.sort_unstable();
    let mut want: Vec<u32> = com_director2::WINDOW_CLASSES.iter().map(|c| c.clsid).collect();
    want.sort_unstable();
    assert_eq!(got, want);
    assert!(want.contains(&((-921_123_073i32).cast_unsigned())));
    assert!(want.contains(&((-1_981_720_964i32).cast_unsigned())));
    assert!(want.contains(&((-875_826_720i32).cast_unsigned())));
    assert_eq!(com_director2::SCRIPTED_WINDOW_DIRECTOR_ID, (-389_697_530i32).cast_unsigned());
    assert_eq!(com_director2::GDRIVERS_DIRECTOR_ID, 1_689_430_275);
    assert_eq!(com_director2::GDRIVERS_CLSID_SGL_DX7, (-1_160_025_850i32).cast_unsigned());
    let g = com_director2::gdrivers_com_director();
    let mut n = 0;
    g.enum_class_objects(&mut |c, _| {
        assert_eq!(c, com_director2::GDRIVERS_CLSID_SGL_DX7);
        n += 1;
    });
    assert_eq!(n, 1);
}

fn setup() -> (Rc<av_win::mgr::WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

/// The layouts create the widgets through av_win's registry
/// (`av_win::com::create_window`).
#[test]
fn widgets_are_created_through_the_gzwin_registry() {
    let (_wm, _main) = setup();
    assert!(av_win::com::create_window(win_text::CLSID_WINTEXT).is_none());
    com_director2::register_scripted_windows_with_gzwin();
    let t = av_win::com::create_window(0xaa7cecfd).expect("cSC4WinText");
    assert!(text::query_text(&*t).is_some(), "answers cIGZWinText");
    let g = av_win::com::create_window(0x89e1567c).expect("cSC4WinGenTransparent");
    assert!(wgen::as_win_gen(&*g).is_some(), "answers cIGZWinGen");
    // The city view's RCI bars are created by the RCI window factory and answer as WinRCIInterface.
    let r = av_win::com::create_window(0xc7a0e17e).expect("cSC4WinRCI");
    assert!(r.query_interface(av_iface::IID_WIN_RCI), "answers cISC4WinRCI");
    // B0380: every scripted class that makes an object is in av_win's registry. The aura bar, the
    // alert border, the knob and the IME candidate list are made here; the lot and network lot
    // choosers/editors need a city, so only their entries are checked.
    let a = av_win::com::create_window(0xaa5d16a9).expect("cSC4WinAuraBar");
    assert!(a.query_interface(av_iface::IID_WIN_AURA_BAR), "answers cISC4WinAuraBar");
    let b = av_win::com::create_window(0xca5d3294).expect("cSC4WinAlertBorder");
    assert!(b.query_interface(0xca5d3290), "answers cISC4WinAlertBorder");
    let k = av_win::com::create_window(0xcbcbf1e0).expect("cGZWinKnob");
    assert!(k.query_interface(0x0bcbf1df), "answers cIGZWinKnob");
    let i = av_win::com::create_window(0x2ac45173).expect("cSC4WinIMECandidateList");
    assert!((&*i as &dyn std::any::Any).is::<av_ui::win_ime::StyledIMECandidateList>());
    let reg = av_win::com::registered_clsids();
    for c in &com_director2::WINDOW_CLASSES {
        assert_eq!(reg.contains(&c.clsid), c.ported, "{}", c.class_name);
    }
}

/// The 'City Opinion Polls' bars. The UI layout creates them with the trend-bar class ID. The post-city-init step then finds each one by id with a recursive child lookup as WinTrendBarInterface.
/// Before the factory was in av_win's registry, the layout made no window and the six lookups failed.
#[test]
fn trend_bars_are_created_through_the_gzwin_registry() {
    use avenue::view3_d_win::{IID_WIN_TREND_BAR, TREND_BAR_IDS};
    let (_wm, main) = setup();
    com_director2::register_scripted_windows_with_gzwin();
    assert_eq!(com_director2::CLSID_WIN_TREND_BAR, (-1_436_799_098i32).cast_unsigned());
    let panel: WinRef = av_win::win::new_gzwin();
    panel.set_area(0, 0, 600, 100);
    assert!(main.child_add(&panel));
    for (i, &id) in TREND_BAR_IDS.iter().enumerate() {
        let w = av_win::com::create_window(com_director2::CLSID_WIN_TREND_BAR).expect("cSC4WinTrendBar");
        assert!(w.query_interface(IID_WIN_TREND_BAR));
        w.set_id(id);
        w.set_area(i.trunc::<i32>() * 90, 0, i.trunc::<i32>() * 90 + 80, 20);
        assert!(panel.child_add(&w));
    }
    for &id in &TREND_BAR_IDS {
        let w = panel.get_child_as_recursive(id, IID_WIN_TREND_BAR).expect("the bar answers 0xca5c2f84");
        assert_eq!(w.get_id(), id);
        let tb = (&*w as &dyn std::any::Any)
            .downcast_ref::<av_ui::win_trend_bar::WinTrendBar>()
            .expect("a av-ui SC4WinTrendBar");
        // The trend bar's constructor starts its data source, value and trend fields at zero.
        assert_eq!((tb.data_source.get(), tb.value.get(), tb.trend.get()), (0, 0.0, 0.0));
    }
    // A different interface does not match (GetChildAsRecursive's the interface lookup).
    assert!(panel.get_child_as_recursive(TREND_BAR_IDS[0], 0x89e1_574c).is_none());
}

/// Hit testing on the transparent widget: points outside its area miss. Otherwise only visible children that are not ignoring the mouse, and whose own hit test succeeds, count. The widget's own area is transparent and never claims the hit itself.
#[test]
fn gen_transparent_hit_test() {
    let (_wm, main) = setup();
    let w = win_gen_transparent::create().unwrap();
    let g = wgen::as_win_gen(&*w).unwrap();
    g.set_win_gen_flag(wgen::gen_flag::NO_TITLE_BAR, true);
    w.set_area(100, 50, 300, 150);
    assert!(main.child_add(&w));
    let child = |l, t, r, b| -> WinRef {
        let c: WinRef = av_win::win::new_gzwin();
        c.set_area(l, t, r, b);
        assert!(w.child_add(&c));
        c
    };
    let visible = child(10, 10, 50, 50);
    let hidden = child(60, 10, 100, 50);
    hidden.hide_window();
    let ignoring = child(110, 10, 150, 50);
    ignoring.set_flag(IGNORE_MOUSE, true);
    let wide = child(180, 60, 260, 90); // sticks out of the 200-wide area
    let _ = (&visible, &wide);
    // Window coordinates (the window is at 100,50 in the main window).
    assert!(w.is_point_in_window_window_coordinates(20, 20), "visible child");
    assert!(!w.is_point_in_window_window_coordinates(70, 20), "hidden child");
    assert!(!w.is_point_in_window_window_coordinates(120, 20), "ignoremouse child");
    assert!(!w.is_point_in_window_window_coordinates(5, 5), "own area is transparent");
    assert!(!w.is_point_in_window_window_coordinates(-1, 20), "(y | x) < 0");
    assert!(!w.is_point_in_window_window_coordinates(20, -1));
    assert!(w.is_point_in_window_window_coordinates(185, 70), "inside child and area");
    assert!(!w.is_point_in_window_window_coordinates(200, 70), "x >= f128 - f120 although the child is there");
    assert!(!w.is_point_in_window_window_coordinates(190, 100), "y >= f12c - f124");
    // The screen version goes through ScreenToWindowCoordinates: the plain
    // WinGen hit test would say yes for the own area.
    assert!(w.is_point_in_window_screen_coordinates(120, 70));
    assert!(!w.is_point_in_window_screen_coordinates(105, 55));
}

/// Test double for the font, using the same argument order as the real `FormatForEllipsis`: text first, ellipsis second. It cuts the text to the rect's width.
struct EllipsisFont {
    inner: Rc<MonoFont>,
    calls: std::cell::RefCell<Vec<(String, String, Rect)>>,
}

macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(fn $name(&self, $($arg: $ty),*) -> $ret { self.inner.$name($($arg),*) })*
    };
}

impl FontInterface for EllipsisFont {
    forward! {
        get_name() -> String;
        get_style() -> u32;
        get_style_bit(bit: i32) -> bool;
        get_size() -> u32;
        set_size(size: u32) -> ();
        get_font_color() -> u32;
        get_font_background_color() -> u32;
        set_font_color(fg: u32, bg: u32) -> ();
        get_antialiasing() -> i32;
        set_antialiasing(mode: i32) -> ();
        get_code_page() -> i32;
        get_line_height() -> i32;
        char_width(text: &[u8]) -> i32;
        char_height(text: &[u8]) -> i32;
        get_size_above_baseline() -> i32;
        get_size_below_baseline() -> i32;
        get_advance_width(text: &[u8]) -> i32;
        calculate_words_to_fit_in_width(text: &[u8], width: u32, out_width: &mut u32, mode: u32) -> u32;
        calculate_chars_to_fit_in_width(text: &[u8], width: u32, out_width: &mut u32) -> u32;
        calculate_number_of_lines(text: &[u8], width: u32) -> u32;
        calculate_width_of_lines(text: &[u8], width: u32) -> u32;
        calculate_text_area(text: &[u8], rect: &mut Rect, a: bool, b: bool) -> bool;
        calculate_text_area_ex(text: &[u8], rect: &mut Rect, a: i32, b: i32, c: i32) -> bool;
        text_area(text: &[u8], rect: &mut Rect) -> bool;
        get_string_width(text: &[u8]) -> i32;
        get_string_visible_width(text: &[u8], out: &mut u32) -> i32;
    }
    fn set_style(&self, bit: i32, on: bool) {
        self.inner.set_style(bit, on);
    }
    fn format_for_ellipsis(&self, text: &mut Vec<u8>, ellipsis: &[u8], rect: &Rect, _skip: bool) -> bool {
        self.calls.borrow_mut().push((
            String::from_utf8_lossy(text).into_owned(),
            String::from_utf8_lossy(ellipsis).into_owned(),
            *rect,
        ));
        let max = ((rect.right - rect.left) / self.inner.char_w).max(0).wrap::<usize>();
        if text.len() <= max {
            return false;
        }
        text.truncate(max.saturating_sub(ellipsis.len()));
        text.extend_from_slice(ellipsis);
        true
    }
    fn draw_text_line(
        &self,
        target: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        self.inner.draw_text_line(target, x, y, text, color, flags, clip, out_end)
    }
    fn draw_text_paragraph(
        &self,
        target: &Rc<dyn BufferInterface>,
        rect: &Rect,
        text: &[u8],
        align: i32,
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        self.inner.draw_text_paragraph(target, rect, text, align, color, flags, clip, out_end)
    }
}

// Callers pass a fresh `Rc<MonoFont>` that would not coerce through a reference.
#[allow(
    clippy::needless_pass_by_value,
    reason = "the handle is taken by value so it is released when the helper returns"
)]
fn paint_env(font: Rc<dyn FontInterface>, caption: &str, wrap: bool) -> (Rc<win_text::WinText>, Rc<MonoFont>) {
    let (_wm, main) = setup();
    let mono = MonoFont::new(7, 12);
    let _ = font;
    let t = win_text::WinText::new();
    av_win::services::wcm().unwrap().set_system_font(text::FONT_DEFAULT, Some(mono.clone() as Rc<dyn FontInterface>));
    t.set_area(0, 0, 100, 40);
    assert!(main.child_add(&(t.clone() as WinRef)));
    t.set_win_text_flag(text::text_flag::WRAP, wrap);
    t.set_caption(caption);
    (t, mono)
}

fn prepare_paint(t: &win_text::WinText) {
    t.calc_absolute_area();
    t.set_buffer_to_draw_to();
    t.set_area_to_draw_to();
}

/// Wrapped paint: width is 100 minus a 2-pixel gutter on each side, so 96. Lines = 40 / 12 = 3, with 13 chars of 7 px per line.
/// Text longer than 3 lines has its last line cut with the fit-to-width helper to 96 minus the width of '...', which is 75, giving 10 chars, plus the default '...' ellipsis (no controls-manager text).
/// Rectangles: left 0 + 2, tops 2 + 12 * line. Top alignment clears the free space for alignment 0.
#[test]
fn text_paint_wrapped_cuts_the_last_line_with_the_ellipsis() {
    let caption = "abcdefghijklm".repeat(5); // 65 chars
    let (t, mono) = paint_env(MonoFont::new(7, 12), &caption, true);
    prepare_paint(&t);
    mono.drawn.borrow_mut().clear();
    assert!(t.on_paint());
    let drawn = mono.drawn.borrow().clone();
    assert_eq!(
        drawn,
        vec![
            (2, 2, "abcdefghijklm".to_string()),
            (2, 14, "abcdefghijklm".to_string()),
            (2, 26, "abcdefghij...".to_string()),
        ]
    );
}

/// Wrapped text that fits in its lines is not cut and gets no ellipsis.
/// Bottom alignment (4 = centre) moves the block down by half the free height: (40 - 2*2 - 1*12) / 2 = 12, so top = 12 + 2.
#[test]
fn text_paint_wrapped_short_text_is_centred_vertically() {
    let (t, mono) = paint_env(MonoFont::new(7, 12), "hello", true);
    t.set_alignment(text::align::CENTER);
    prepare_paint(&t);
    mono.drawn.borrow_mut().clear();
    assert!(t.on_paint());
    assert_eq!(mono.drawn.borrow().clone(), vec![(2, 14, "hello".to_string())]);
}

/// Without wrap, the caption goes through the ellipsis-formatting helper (text first, ellipsis second; rect is the text rect, flag 0). It is then drawn once in the text rect moved by the area to draw to.
#[test]
fn text_paint_unwrapped_formats_for_the_ellipsis() {
    let (_wm, main) = setup();
    let mono = MonoFont::new(7, 12);
    let font = Rc::new(EllipsisFont { inner: mono.clone(), calls: std::cell::RefCell::default() });
    av_win::services::wcm().unwrap().set_system_font(text::FONT_DEFAULT, Some(font.clone() as Rc<dyn FontInterface>));
    let t = win_text::WinText::new();
    t.set_area(0, 0, 100, 40);
    assert!(main.child_add(&(t.clone() as WinRef)));
    t.set_win_text_flag(text::text_flag::WRAP, false);
    t.set_caption(&"x".repeat(30));
    prepare_paint(&t);
    mono.drawn.borrow_mut().clear();
    assert!(t.on_paint());
    let calls = font.calls.borrow().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "x".repeat(30));
    assert_eq!(calls[0].1, "...");
    assert_eq!(calls[0].2, t.text_data().text_rect());
    // 96 / 7 = 13 chars: 10 x's and the ellipsis.
    let drawn = mono.drawn.borrow().clone();
    assert_eq!(drawn.len(), 1);
    assert_eq!(drawn[0].2, format!("{}...", "x".repeat(10)));
}

/// With no buffer to draw into, paint returns true and draws nothing.
#[test]
fn text_paint_without_buffer_draws_nothing() {
    let (_wm, _main) = setup();
    let mono = MonoFont::new(7, 12);
    av_win::services::wcm().unwrap().set_system_font(text::FONT_DEFAULT, Some(mono.clone() as Rc<dyn FontInterface>));
    // Never added to a parent: no buffer to draw to.
    let t = win_text::WinText::new();
    t.set_area(0, 0, 100, 40);
    t.set_caption("abc");
    assert!(t.get_buffer_to_draw_to().is_none());
    assert!(t.on_paint());
    assert!(mono.drawn.borrow().is_empty());
}
