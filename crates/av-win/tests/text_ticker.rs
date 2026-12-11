//! Tests for the text ticker: defaults, the queue, scrolling over time driven by `rz::set_clock`, spans and clicks, key forwarding, the UI script properties, the timer, and `GetCharLength`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::com;
use av_win::controls::text::PARAM_SCRIPT_FONT;
use av_win::controls::text_ticker::{self, Timer, WinTextTicker, WinTextTickerInterface, prop};
use av_win::ctrl_mgr::WinCtrlMgrInterface;
use av_win::draw::{BufferInterface, FontInterface};
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::rz::{self, MessageTarget};
use av_win::script_props::ScriptParam;
use av_win::services;
use av_win::testing;
use av_win::win::{WinInterface, WinRef};
use common::*;
use framework::VariantValue;

struct Clock(Rc<Cell<u32>>);

impl Clock {
    fn install(start: u32) -> Clock {
        let c = Rc::new(Cell::new(start));
        let c2 = c.clone();
        rz::set_clock(Some(Rc::new(move || c2.get())));
        Clock(c)
    }
    fn set(&self, ms: u32) {
        self.0.set(ms);
    }
    fn add(&self, ms: u32) {
        self.0.set(self.0.get() + ms);
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        rz::set_clock(None);
    }
}

fn setup() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

fn wcm() -> Rc<dyn WinCtrlMgrInterface> {
    services::wcm().unwrap()
}

/// A ticker at (10, 20, 110, 40) under `parent` with a 6 x 10 font; Init
/// shrinks it to the font height (10).
fn add_ticker(parent: &WinRef, font: &Rc<RecFont>) -> Rc<WinTextTicker> {
    let t = text_ticker::new_text_ticker();
    t.set_font(Some(font.clone() as Rc<dyn FontInterface>));
    t.set_area(10, 20, 110, 40);
    assert!(parent.child_add(&as_ref(&t)));
    t
}

/// One `DoDraw` through `Paint`: the clock moves past `frequency`.
fn step(t: &WinTextTicker, clock: &Clock) {
    clock.add(t.get_frequency() + 1);
    assert!(t.on_paint());
}

fn mem(t: &WinTextTicker) -> Rc<dyn BufferInterface> {
    t.buffer().expect("buffer")
}

#[test]
fn defaults_and_registration() {
    let _ = setup();
    let t = text_ticker::new_text_ticker();
    // movabsq $0x3200000002, 0x1e8
    assert_eq!((t.get_speed(), t.get_frequency()), (2, 50));
    assert_eq!(text_ticker::IID_IGZWINTEXTTICKER, 53414716);
    assert!(t.query_interface(53414716));
    assert!(t.query_interface(ids::IID_IGZWIN));
    assert!(!t.query_interface(ids::IID_IGZWINTEXT));
    assert!(text_ticker::as_text_ticker(t.as_win()).is_some());
    // The ctor asks GS() for its buffer (uninitialised: 0 x 0).
    assert_eq!(mem(&t).width(), 0);
    assert_eq!(t.timer().get_units(), 4);
    assert!(t.current().is_none() && t.cursor().is_none() && t.pending() == 0);
    // SetCaption is a no-op.
    t.set_caption("ignored");
    assert_eq!(t.get_caption(), "");
    // No font: AddMessage refuses.
    assert_eq!(t.add_message("x", 0, 0, 0, None), 0);
    assert_eq!(text_ticker::CLSID_GZWIN_TEXT_TICKER, (-483456207i32).cast_unsigned());
    let w = com::create_window((-483456207i32).cast_unsigned()).expect("registered");
    assert!(text_ticker::as_text_ticker(&*w).is_some());
}

#[test]
fn queue_add_remove_clear() {
    let _ = setup();
    let t = text_ticker::new_text_ticker();
    let font = RecFont::new(6, 10);
    t.set_font(Some(font.clone() as Rc<dyn FontInterface>));
    let posted = Message::new(777, 1, 2, 3);
    assert_eq!(t.add_message("one", 0xFF0000, 0x00FF00, 1, Some(&posted)), 1);
    assert_eq!(t.add_message_with_callback("two", 5, 6, 0, Some(Rc::new(|_| {}))), 2);
    let q = t.queued();
    assert_eq!(q.iter().map(|m| m.id).collect::<Vec<_>>(), vec![1, 2]);
    // TickerMessage ctor: span (0xFFFE, 0xFFFF), colour/background/flags,
    // the message copied, the ticker font kept.
    let m = &q[0];
    assert_eq!((m.left.get(), m.right.get()), (0xFFFE, 0xFFFF));
    assert_eq!((m.color, m.bg_color, m.flags), (0xFF0000, 0x00FF00, 1));
    assert_eq!(m.message, posted);
    assert!(m.callback.is_none());
    assert!(Rc::ptr_eq(m.font.as_ref().unwrap(), &(font.clone() as Rc<dyn FontInterface>)));
    assert_eq!(q[1].message.msg_type, 0);
    assert!(q[1].callback.is_some());
    // RemoveMessage looks at the queue only.
    assert!(t.remove_message(1));
    assert!(!t.remove_message(1));
    assert_eq!(t.queued().len(), 1);
    assert!(t.clear_queue());
    assert!(t.queued().is_empty() && t.spans().is_empty());
    // IDs keep counting.
    assert_eq!(t.add_message("three", 0, 0, 0, None), 3);
}

#[test]
fn init_sizes_the_buffer_and_paints_it() {
    let (_wm, main) = setup();
    let _clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = text_ticker::new_text_ticker();
    t.set_font(Some(font.clone() as Rc<dyn FontInterface>));
    t.set_fill_color_rgb(0x0000FF);
    t.set_area(10, 20, 110, 40);
    assert!(main.child_add(&as_ref(&t)));
    // SetH(CharHeight) before the buffer Init (area to draw to 100 x 10).
    assert_eq!(t.get_area(), av_win::draw::Rect::new(10, 20, 110, 30));
    let b = mem(&t);
    assert_eq!((b.width(), b.height()), (100, 10));
    // Transparent colour: WCM DefaultColor(144064364) (0: not a default).
    assert_eq!(b.get_transparent_color(), Some(0));
    // Filled with GetFillColor().
    let mb = &b;
    assert_eq!(mb.get_pixel(0, 0), 0x0000FF);
    assert_eq!(mb.get_pixel(99, 9), 0x0000FF);
    assert_eq!(t.code_page(), 8);
    assert!(t.get_flag(av_win::flags::INITIALIZED));
    // Paint without a due step: just the Blt of the buffer and an invalidate.
    let _ = take_dc_log(t.as_win());
    t.on_paint();
    assert_eq!(take_dc_log(t.as_win()), vec!["Blt(0,0,100,10 -> 0,0,100,10)"]);
    assert!(t.win.is_invalid());
}

#[test]
fn the_buffer_scrolls_by_speed_each_step() {
    let (_wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    t.set_fill_color_rgb(0x0000FF);
    let b = mem(&t);
    b.set_pixel(50, 5, 0x123456);
    b.set_pixel(1, 5, 0x654321);
    // Not due yet (elapsed == frequency is not enough).
    clock.add(50);
    t.on_paint();
    assert_eq!(b.get_pixel(50, 5), 0x123456);
    clock.add(1);
    t.on_paint();
    let mb = &b;
    assert_eq!(mb.get_pixel(48, 5), 0x123456);
    // Columns W - speed .. W get the fill colour (GetFillColor() native).
    assert_eq!(mb.get_pixel(98, 5), 0x0000FF);
    assert_eq!(mb.get_pixel(99, 0), 0x0000FF);
    // The leftmost pixels scroll out.
    assert_ne!(mb.get_pixel(0, 5), 0x654321);
    // The step restarted the timer: 50 ms later nothing moves.
    clock.add(50);
    t.on_paint();
    assert_eq!(mb.get_pixel(48, 5), 0x123456);
    // Speed 4.
    t.set_speed(4);
    clock.add(1);
    t.on_paint();
    assert_eq!(mb.get_pixel(44, 5), 0x123456);
}

#[test]
fn a_message_is_typed_in_character_by_character() {
    let (_wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    assert_eq!(t.add_message("AB", 0xFF0000, 0, 0, None), 1);
    font.take();
    // Step 1: no spans → advanceMessage → GetNextMessage → AddMessageInternal:
    // span (W + 20, W + width + 20) = (120, 132); pending -20 (the gap).
    step(&t, &clock);
    let ab = t.current().expect("current");
    assert_eq!(ab.id, 1);
    assert!(t.queued().is_empty());
    assert_eq!(t.spans().len(), 1);
    assert_eq!((ab.left.get(), ab.right.get()), (120, 132));
    assert_eq!((t.pending(), t.cursor()), (-20, Some(0)));
    assert!(font.draws().is_empty());
    // Steps 2..11 only scroll (pending -18 … 0); the span follows.
    for _ in 2..=11 {
        step(&t, &clock);
    }
    assert_eq!(t.pending(), 0);
    assert_eq!((ab.left.get(), ab.right.get()), (100, 112));
    assert!(font.draws().is_empty());
    // Step 12: pending 2 → 'A' at W - 2; its advance (6) is not covered yet.
    font.take();
    step(&t, &clock);
    assert_eq!(
        font.take(),
        vec![
            "LockSurfaceForFontUse",
            "DrawTextLine(98,0,\"A\",0xff0000,0x0,false)",
            "UnlockSurfaceForFontUse",
            "GetAdvanceWidth(\"A\")"
        ]
    );
    assert_eq!((t.pending(), t.cursor()), (2, Some(0)));
    // Steps 13, 14: drawn again 2 px further left; at pending 6 the cursor moves.
    step(&t, &clock);
    step(&t, &clock);
    assert_eq!(
        font.draws(),
        vec!["DrawTextLine(96,0,\"A\",0xff0000,0x0,false)", "DrawTextLine(94,0,\"A\",0xff0000,0x0,false)"]
    );
    assert_eq!((t.pending(), t.cursor()), (0, Some(1)));
    // The span's left edge is where 'A' landed.
    assert_eq!((ab.left.get(), ab.right.get()), (94, 106));
    font.take();
    for _ in 15..=17 {
        step(&t, &clock);
    }
    assert_eq!(
        font.draws(),
        vec![
            "DrawTextLine(98,0,\"B\",0xff0000,0x0,false)",
            "DrawTextLine(96,0,\"B\",0xff0000,0x0,false)",
            "DrawTextLine(94,0,\"B\",0xff0000,0x0,false)",
        ]
    );
    assert_eq!((t.pending(), t.cursor()), (0, Some(2)));
    // Step 18: past the text with an empty queue → advanceMessage makes the
    // same (newest) span current again from its start.
    font.take();
    step(&t, &clock);
    assert!(Rc::ptr_eq(&t.current().unwrap(), &ab));
    assert_eq!((t.pending(), t.cursor()), (-20, Some(0)));
    assert_eq!((ab.left.get(), ab.right.get()), (120, 132));
    assert!(font.draws().is_empty());
}

#[test]
fn background_underline_and_font_lock() {
    let (_wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    // Background 0x00FF00 (not the transparent colour 0) and underline.
    t.add_message("A", 0xFF0000, 0x00FF00, text_ticker::MESSAGE_FLAG_UNDERLINE, None);
    for _ in 1..=12 {
        step(&t, &clock);
    }
    // Step 12 (pending 2): the background over the last 2 columns, then the
    // underline on the last row in the text colour.
    let mb = mem(&t);
    assert_eq!(mb.get_pixel(98, 0), 0x00FF00);
    assert_eq!(mb.get_pixel(98, 9), 0xFF0000);
    assert_eq!(mb.get_pixel(99, 9), 0xFF0000);
    // A refused LockSurfaceForFontUse skips DrawTextLine but the cursor
    // still advances by the ticker font.
    font.lock_result.set(false);
    font.take();
    step(&t, &clock);
    step(&t, &clock);
    assert_eq!(
        font.take(),
        vec!["LockSurfaceForFontUse", "GetAdvanceWidth(\"A\")", "LockSurfaceForFontUse", "GetAdvanceWidth(\"A\")"]
    );
    assert_eq!(t.cursor(), Some(1));
}

#[test]
fn spans_scroll_out_and_the_current_one_hands_over() {
    let (_wm, main) = setup();
    let clock = Clock::install(1000);
    let font6 = RecFont::new(6, 10);
    let t = add_ticker(&main, &font6);
    t.add_message("AB", 1, 0, 0, None);
    t.add_message("Z", 2, 0, 0, None);
    step(&t, &clock);
    let ab = t.current().unwrap();
    assert_eq!(ab.id, 1);
    // A ticker font with a 60 px advance: 'A' takes 30 steps while the span
    // (measured with the message's 6 px font) keeps scrolling.
    let font60 = RecFont::new(60, 10);
    t.set_font(Some(font60 as Rc<dyn FontInterface>));
    let mut steps = 1;
    while t.spans().iter().any(|m| Rc::ptr_eq(m, &ab)) {
        step(&t, &clock);
        steps += 1;
        assert!(steps < 200);
    }
    // right 132 - 2 per step: below 0 at step 68; it was current, so
    // advanceMessage pulled "Z" in (its span was not shifted in that step:
    // the walk had already taken AB's next, the list end).
    assert_eq!(steps, 68);
    let z = t.current().unwrap();
    assert_eq!(z.id, 2);
    assert_eq!(t.spans().len(), 1);
    assert_eq!((z.left.get(), z.right.get()), (120, 126));
    assert_eq!(t.pending(), -20);
}

#[test]
fn clicks_run_the_callback_and_post_the_message() {
    let (wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    let hits: Rc<RefCell<Vec<u32>>> = Rc::new(RefCell::new(Vec::new()));
    let h2 = hits.clone();
    t.add_message_with_callback("C", 0, 0, 0, Some(Rc::new(move |id| h2.borrow_mut().push(id))));
    t.add_message("D", 0, 0, 0, Some(&Message::new(777, 11, 22, 33)));
    // C is typed by step 14; step 15 hands over to D.
    for _ in 1..=15 {
        step(&t, &clock);
    }
    let spans = t.spans();
    assert_eq!(
        spans.iter().map(|m| (m.id, m.left.get(), m.right.get())).collect::<Vec<_>>(),
        vec![(1, 92, 98), (2, 120, 126)]
    );
    // A target for the posted message.
    struct Target(RefCell<Vec<Message>>);
    impl MessageTarget for Target {
        fn do_message(&self, m: &mut Message) -> bool {
            self.0.borrow_mut().push(m.clone());
            true
        }
    }
    let target = Rc::new(Target(RefCell::new(Vec::new())));
    let ms = services::ms().unwrap();
    let tr: Rc<dyn MessageTarget> = target.clone();
    ms.add_notification(&tr, 777);
    // Window x 95 is inside C's span (screen = 10 + x).
    let mut m = mouse(msg::MOUSE_DOWN_L, 10 + 95, 25);
    assert!(wm.process_mouse_message(&mut m));
    assert_eq!(hits.borrow().as_slice(), [1]);
    assert_eq!(ms.pending(), 0);
    // D: no callback, its message is posted (MessagePost, delivered on tick).
    assert!(t.on_mouse_down_l(121, 0, 0));
    assert_eq!(ms.pending(), 1);
    ms.on_tick();
    assert_eq!(target.0.borrow().as_slice(), [Message::new(777, 11, 22, 33)]);
    // Spans are half open: right edge misses; outside nothing happens.
    assert!(t.on_mouse_down_l(98, 0, 0));
    assert!(t.on_mouse_down_l(10, 0, 0));
    assert_eq!(hits.borrow().len(), 1);
    assert_eq!(ms.pending(), 0);
}

#[test]
fn keys_go_to_the_notification_target() {
    let (_wm, main) = setup();
    let log = log();
    let parent = Rec::new("p", &log);
    parent.set_area(0, 0, 300, 300);
    assert!(main.child_add(&as_ref(&parent)));
    let font = RecFont::new(6, 10);
    let t = add_ticker(&as_ref(&parent), &font);
    let mut k = Message::key(msg::KEY_DOWN, 13, 0x2, 1);
    assert!(t.do_message(&mut k));
    let mut k = Message::key(msg::KEY_UP, 13, 0, 1);
    assert!(t.do_message(&mut k));
    assert_eq!(log.borrow().as_slice(), ["p:keydown(13,0x2)", "p:keyup(13,0x0)"]);
    let lone = text_ticker::new_text_ticker();
    assert!(!lone.on_key_down(13, 0));
}

fn p(id: u32, v: VariantValue) -> ScriptParam {
    (id, Some(v))
}

#[test]
fn interpret_properties_reads_messages_in_order() {
    let (_wm, main) = setup();
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    let f1234: Rc<dyn FontInterface> = RecFont::new(8, 12);
    wcm().set_system_font(1234, Some(f1234.clone()));
    let w: WinRef = t.clone();
    let params = vec![
        p(prop::SPEED, VariantValue::Uint32(4)),
        p(prop::FREQUENCY, VariantValue::Uint32(10)),
        p(prop::FONT, VariantValue::Uint32(1234)),
        p(prop::FORE_COLOR, VariantValue::String("(255,0,0)".into())),
        p(prop::MESSAGE, VariantValue::String("one".into())),
        p(prop::BKG_COLOR, VariantValue::String("(0,255,0)".into())),
        p(prop::MESSAGE, VariantValue::String("two".into())),
        // An unchecked sscanf: the missing blue keeps the last parsed value.
        p(prop::FORE_COLOR, VariantValue::String("(1,2".into())),
        p(prop::MESSAGE, VariantValue::String("three".into())),
        (prop::MESSAGE, None),
    ];
    // The post pass does nothing.
    text_ticker::interpret_properties(&w, &params, false);
    assert_eq!(t.get_speed(), 2);
    text_ticker::interpret_properties(&w, &params, true);
    assert_eq!((t.get_speed(), t.get_frequency()), (4, 10));
    assert!(matches!(*t.get_param(PARAM_SCRIPT_FONT).unwrap().borrow(), VariantValue::Uint32(1234)));
    let q = t.queued();
    let got: Vec<(String, u32, u32, u32)> =
        q.iter().map(|m| (String::from_utf8(m.text.clone()).unwrap(), m.color, m.bg_color, m.flags)).collect();
    assert_eq!(
        got,
        vec![
            ("one".to_string(), 0xFF0000, 0, 0),
            ("two".to_string(), 0xFF0000, 0x00FF00, 0),
            ("three".to_string(), 0x010200, 0x00FF00, 0),
        ]
    );
    assert!(Rc::ptr_eq(q[0].font.as_ref().unwrap(), &f1234));
    // There is no font property. The font is the system font, looked up with `GetFontMappingID("main9")`, and the lookup is case-sensitive.
    let f42: Rc<dyn FontInterface> = RecFont::new(4, 4);
    wcm().set_font_mapping(41, Some("Main9"));
    wcm().set_font_mapping(42, Some("main9"));
    wcm().set_system_font(42, Some(f42.clone()));
    text_ticker::interpret_properties(&w, &[p(prop::MESSAGE, VariantValue::String("m".into()))], true);
    let q = t.queued();
    assert!(Rc::ptr_eq(q.last().unwrap().font.as_ref().unwrap(), &f42));
    // A default colour pair for each call: 0xFFFFFFFF / 0.
    assert_eq!((q.last().unwrap().color, q.last().unwrap().bg_color), (0xFFFF_FFFF, 0));
    // A font name only lands in the window param.
    text_ticker::interpret_properties(
        &w,
        &[p(prop::FONT, VariantValue::String("Arial".into())), p(prop::MESSAGE, VariantValue::String("n".into()))],
        true,
    );
    assert!(Rc::ptr_eq(t.queued().last().unwrap().font.as_ref().unwrap(), &f42));
    assert!(matches!(&*t.get_param(PARAM_SCRIPT_FONT).unwrap().borrow(), VariantValue::String(s) if s == "Arial"));
}

#[test]
fn shutdown_releases_and_empty_lists_do_not_crash() {
    let (_wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    // Nothing queued: the original would read the list head as a message
    // in DoDraw; the port stops.
    step(&t, &clock);
    assert!(t.current().is_none() && t.cursor().is_none());
    t.add_message("x", 0, 0, 0, None);
    step(&t, &clock);
    assert_eq!(t.spans().len(), 1);
    assert!(t.shutdown());
    assert!(t.spans().is_empty() && t.queued().is_empty());
    assert!(t.buffer().is_none());
    assert_eq!(t.add_message("y", 0, 0, 0, None), 0);
    assert!(!t.get_flag(av_win::flags::INITIALIZED));
    // No buffer: Paint still invalidates, DoDraw does nothing.
    step(&t, &clock);
}

#[test]
fn timer_units_and_running_state() {
    let clock = Clock::install(1000);
    let t = Timer::new(4);
    assert!(!t.is_timer_running());
    assert_eq!(t.get_elapsed_time(), 0);
    t.restart();
    clock.set(1500);
    assert_eq!(t.get_elapsed_time(), 500);
    t.stop();
    clock.set(2000);
    assert_eq!(t.get_elapsed_time(), 500);
    t.start();
    clock.set(2100);
    assert_eq!(t.get_elapsed_time(), 600);
    t.set_units(3);
    assert_eq!(t.get_elapsed_time(), 0);
    t.restart();
    clock.set(2102);
    assert_eq!(t.get_elapsed_time(), 2000);
    t.set_units(5);
    t.restart();
    clock.set(5600);
    assert_eq!(t.get_elapsed_time(), 3);
    t.set_units(6);
    t.restart();
    clock.set(5600 + 125_000);
    assert_eq!(t.get_elapsed_time(), 2);
    t.set_units(7);
    t.restart();
    clock.add(10);
    assert_eq!(t.get_elapsed_time(), 0);
    // A start tick of 0 reads as "not running" (SDL_GetTicks() == 0).
    clock.set(0);
    let z = Timer::new(4);
    z.restart();
    clock.set(100);
    assert!(!z.is_timer_running());
    assert_eq!(z.get_elapsed_time(), 0);
}

#[test]
fn char_lengths_per_code_page() {
    use text_ticker::get_char_length as len;
    // UTF-8 (the Mac framework code page 8, and -2).
    assert_eq!(len("é".as_bytes(), 2, 8), 2);
    assert_eq!(len("€".as_bytes(), 3, 8), 3);
    assert_eq!(len("𝄞".as_bytes(), 4, 8), 4);
    assert_eq!(len(&[0xF8, 0x80], 2, 8), 5);
    assert_eq!(len(&[0xFC, 0x80], 2, 8), 6);
    assert_eq!(len(&[0xFE, 0x80], 2, 8), 1);
    assert_eq!(len(&[0xC3, b'a'], 2, 8), 1);
    assert_eq!(len(&[0x80, 0x80], 2, 8), 1);
    assert_eq!(len(&[0xC3], 1, 8), 1);
    assert_eq!(len("é".as_bytes(), 2, -2), 2);
    assert_eq!(len(b"a", 0, 8), 0);
    // Single-byte code pages 0 and 16; -1 is the system code page (0).
    assert_eq!(len("é".as_bytes(), 2, 0), 1);
    assert_eq!(len("é".as_bytes(), 2, 16), 1);
    assert_eq!(len("é".as_bytes(), 2, -1), 1);
    // DBCS lead bytes.
    assert_eq!(len(&[0x81, 0x40], 2, 932), 2);
    assert_eq!(len(&[0xA0, 0x40], 2, 932), 1);
    assert_eq!(len(&[0xE0, 0x40], 2, 932), 2);
    assert_eq!(len(&[0xA1, 0xA1], 2, 936), 2);
    assert_eq!(len(&[0xA0, 0xA1], 2, 936), 1);
    assert_eq!(len(&[0xB0, 0xA1], 2, 949), 2);
    assert_eq!(len(&[0xC9, 0xA1], 2, 949), 1);
    assert_eq!(len(&[0x81, 0x40], 2, 950), 2);
    assert_eq!(len(&[0xFF, 0x40], 2, 950), 1);
    assert_eq!(len(&[0x81, 0x40], 2, 1252), 1);
}

#[test]
fn utf8_characters_are_drawn_whole() {
    let (_wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    t.add_message("é", 0x1, 0, 0, None);
    for _ in 1..=12 {
        step(&t, &clock);
    }
    assert_eq!(font.draws(), vec!["DrawTextLine(98,0,\"é\",0x1,0x0,false)"]);
}

#[test]
fn the_tick_and_plot_loop_drives_the_ticker() {
    let (wm, main) = setup();
    let clock = Clock::install(1000);
    let font = RecFont::new(6, 10);
    let t = add_ticker(&main, &font);
    t.add_message("A", 0x7, 0, 0, None);
    // A frame every 10 ms (OnTick polls the timers, Plot paints): Paint
    // runs every frame, a step only when more than 50 ms passed since the
    // last one, i.e. every 6th frame; the first character comes with step 12.
    let mut frames = 0;
    while font.draws().is_empty() {
        clock.add(10);
        wm.on_tick(10);
        wm.plot();
        frames += 1;
        assert!(frames < 1000);
    }
    assert_eq!(frames, 12 * 6);
    assert_eq!(font.draws(), vec!["DrawTextLine(98,0,\"A\",0x7,0x0,false)"]);
    assert!(t.win.is_invalid());
}
