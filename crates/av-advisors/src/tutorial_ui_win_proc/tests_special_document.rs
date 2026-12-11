use super::*;
use std::fmt::Write;

/// Logs each call as a line: `find <id>`, `flag <flag> <on>`, `href <text>`.
struct LogWins(RefCell<String>);
impl SpecialDocWindows for LogWins {
    type W = ();
    fn find_child(&self, id: u32) -> Option<()> {
        writeln!(self.0.borrow_mut(), "find {id:x}").unwrap();
        Some(())
    }
    fn set_flag(&self, (): &(), flag_bit: u32, on: bool) {
        writeln!(self.0.borrow_mut(), "flag {flag_bit:x} {:x}", u8::from(on)).unwrap();
    }
    fn set_href(&self, (): &(), href: &[u8]) {
        writeln!(self.0.borrow_mut(), "href {}", String::from_utf8_lossy(href)).unwrap();
    }
}

/// `href`: strips one leading and one trailing quote, so `""` sets nothing and `"""` sets `"`; without a window nothing happens.
#[test]
fn href_strips_quotes() {
    let w = LogWins(RefCell::new(String::new()));
    process_special_document(b"<!-- legacy href=\"a\" id=4 href=\"Sc4://X\" href=\"\" href=\"\"\" -->", &w);
    assert_eq!(w.0.into_inner(), "find 4\nhref sc4://x\nhref \"\n");
}

/// `FilterLeftMouseClick`'s decision: message kinds outside mask `0x2002e` pass through; mode `-1` stores "inside"; mode `0` reports that stored result; mode `1` clears it and moves an outside click to `(r - 1, b - 1)`.
#[test]
fn filter_left_mouse_click_decision() {
    let p = Cell::new(0u8);
    let (mut x, mut z) = (100, 200);
    let task = Some((5, [10, 20, 30, 40]));
    assert!(filter_left_mouse_click_decide(&p, Some((1, 1)), Some((4, [10, 20, 30, 40])), &mut x, &mut z, -1));
    assert_eq!(p.get(), 0);
    assert!(!filter_left_mouse_click_decide(&p, Some((1, 1)), task, &mut x, &mut z, -1));
    assert_eq!(p.get(), 0);
    assert!(filter_left_mouse_click_decide(&p, Some((15, 25)), task, &mut x, &mut z, -1));
    assert_eq!(p.get(), 1);
    assert!(!filter_left_mouse_click_decide(&p, Some((31, 25)), task, &mut x, &mut z, 0));
    assert!(filter_left_mouse_click_decide(&p, Some((31, 25)), Some((3, [10, 20, 30, 40])), &mut x, &mut z, 0));
    assert!(filter_left_mouse_click_decide(&p, Some((31, 25)), task, &mut x, &mut z, 1));
    assert_eq!((p.get(), x, z), (0, 29, 39));
    assert!(filter_left_mouse_click_decide(&p, None, task, &mut x, &mut z, 0));
}

/// The panel a front end shows in place of the panel window: its buttons are the push buttons of the panel script's
/// layout, left to right, and the instruction texts' directives hide, disable and link them as they do the panel's
/// windows.
#[test]
fn a_hosted_panel_follows_the_texts_directives() {
    use av_win::question::{Item, ItemKind, Layout};
    let item =
        |kind, id, caption: &str, left| Item { kind, id, caption: caption.into(), area: [left, 270, left + 200, 300] };
    let layout = Layout {
        caption: String::new(),
        default_keys: false,
        items: vec![
            item(ItemKind::Button, EXIT_BUTTON_ID, "Exit Tutorial", 265),
            item(ItemKind::Text, 7, "Not a button", 0),
            item(ItemKind::Button, 0xca8d_8595, "Continue ", 9),
        ],
    };
    let panel = RefCell::new(HostedPanel::from_layout(&layout));
    // Each of the game's instruction texts carries a single directive comment, as here.
    let text = b"<p>Hi</p><!-- legacy id=0xca8d8595 winflag_visible=no winflag_enabled=no \
                 href=\"sc4://action/next_tutorial\" -->";
    process_special_document(text, &panel);
    let button = |id, label: &str, visible, enabled, href: &str| PanelButton {
        id,
        label: label.into(),
        visible,
        enabled,
        href: href.into(),
    };
    assert_eq!(
        panel.into_inner().buttons,
        [
            button(0xca8d_8595, "Continue", false, false, NEXT_TUTORIAL_URL),
            button(EXIT_BUTTON_ID, "Exit Tutorial", true, true, ""),
        ]
    );
}

/// A text with two directive comments applies both and ends: each comment's `-->` is searched from its own `<!--`, so
/// the second comment is not read against the first one's end again and again.
#[test]
fn two_directive_comments_both_apply_and_end() {
    /// Logs like `LogWins`, but gives up after a few lookups so a parser that never ends fails instead of hanging.
    struct Capped(LogWins, Cell<u32>);
    impl SpecialDocWindows for Capped {
        type W = ();
        fn find_child(&self, id: u32) -> Option<()> {
            self.1.set(self.1.get() + 1);
            assert!(self.1.get() <= 8, "the directive parser keeps reading the same comment");
            self.0.find_child(id)
        }
        fn set_flag(&self, w: &(), flag: u32, on: bool) {
            self.0.set_flag(w, flag, on);
        }
        fn set_href(&self, w: &(), href: &[u8]) {
            self.0.set_href(w, href);
        }
    }
    let w = Capped(LogWins(RefCell::new(String::new())), Cell::new(0));
    process_special_document(
        b"<!-- legacy id=4 winflag_visible=no -->Text<!-- legacy id=5 winflag_enabled=yes -->",
        &w,
    );
    let log = w.0.0.into_inner();
    assert!(log.starts_with("find 4\nflag "), "{log}");
    assert!(log.contains("find 5\nflag "), "{log}");
    assert_eq!(log.matches("find 5").count(), 1, "{log}");
}
