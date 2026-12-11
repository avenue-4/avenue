//! Scripted text widget used by the region screen layout.
//! It only overrides paint. Unlike the base text widget, it draws through the buffer it is given and truncates a caption that does not fit, ending it with the controls manager's ellipsis text.
//! The destructor does nothing.

use std::rc::Rc;

use av_win::Message;
use av_win::controls::text::{WinTextData, WinTextInterface, text_flag};
use av_win::draw::lock_flags;
use av_win::draw_support::draw_rectangle_outline_buffer;
use av_win::win::{self, WinInterface, Window};
use av_win::{WinRef, services};
use framework::cast::*;
use framework::math::Rect;

pub const CLSID_WINTEXT: u32 = 0xaa7cecfd;

/// Default-text id of the ellipsis string, looked up from the controls manager.
pub const TEXT_ELLIPSIS: i32 = 0x5377be31;
/// Fallback ellipsis used when no controls manager text is available, the same fallback the title bar caption uses.
pub const DEFAULT_ELLIPSIS: &str = "...";

/// Lock flags for the two lock calls in paint: 0x8001 for the fill, 0x8008 for the outline.
const LOCK_FILL: u32 = lock_flags::WRITE_DISCARD;
const LOCK_OUTLINE: u32 = 0x8008;
/// Font colour given to `DrawTextParagraph` when the window has its own font colours (flag `0x1000_0000` set): 0x8000000.
const FONT_OWN_COLOR: u32 = 0x0800_0000;

/// WinText.
pub struct WinText {
    pub win: Window,
    pub text: WinTextData,
}

impl WinText {
    /// Creates the default state for the text widget.
    pub fn new_data() -> WinText {
        let win = Window::new();
        let text = WinTextData::new(&win);
        WinText { win, text }
    }

    /// `new WinText()`.
    pub fn new() -> Rc<WinText> {
        win::finish_new(Self::new_data())
    }

    /// Draws a line of text from `bytes`. The font may rewrite the 2003 copyright notice in the storage it is handed, so the changed buffer is returned.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        font: &Rc<dyn av_win::draw::FontInterface>,
        buffer: &Rc<dyn av_win::draw::BufferInterface>,
        rect: &Rect,
        bytes: &mut [u8],
        align: i32,
        c0: u32,
        c1: u32,
    ) {
        font.draw_text_paragraph_in_place(Some(buffer), rect, bytes, align, c0, c1, None, None);
    }
}

impl WinInterface for WinText {
    av_win::win_interface_ids! { WinText { dyn WinTextInterface } }
    fn as_text_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinTextInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        WinTextData::query_interface(iid)
    }
    framework::delegate! { to self.text, hooks self;
        fn do_message(&self, m: &mut Message) -> bool;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32);
        fn set_caption(&self, caption: &str);
        fn set_fill_color_native(&self, native: u32);
        fn on_key_down(&self, key: u32, flags: u32) -> bool;
        fn on_key_up(&self, key: u32, flags: u32) -> bool;
    }

    /// Paints the text window.
    ///
    /// 1. No buffer to draw to: returns true, nothing drawn.
    /// 2. Flag 4 (opaque): Lock(0x8001); when it succeeds, fills the area to draw to with the fill colour and Unlock(0x8001).
    /// 3. With a font and a caption: the ellipsis is default text 0x5377be31; both colours are 0x8000000 when flag `0x1000_0000` is set, else the packed RGB colours converted to native.
    ///    - Flag 2 (wrap) off: a copy of the caption goes through the font's `FormatForEllipsis` (text, ellipsis, text rect, 0), then `DrawTextParagraph` draws it in the text rect moved by the area to draw to's left/top.
    ///    - Wrap on: lines come from `CalculateWordsToFitInWidth` (mode 2) over `(r - l) - 2 * hgutter`, at most `(b - t) / line height` of them. When the last allowed line did not take the whole text, it is cut with `CalculateCharsToFitInWidth` to the width left by the ellipsis (measured with `GetStringWidth`) and the ellipsis is appended (a line with no room for it is skipped). The block is placed by the alignment (0,3,6 top, 1,4,7 centred, others bottom) and each line is drawn in a rectangle that moves down by the line height.
    /// 4. Flag 8 (outline): Lock(0x8008), draws a 1-wide rectangle outline around the area to draw to in the outline colour, Unlock(0x8008).
    fn on_paint(&self) -> bool {
        let w = self.win();
        let Some(buffer) = w.buffer_to_draw_to_ref() else { return true };
        let t = &self.text;
        let flags = t.win_text_flags();
        let atd = w.area_to_draw_to();
        if flags & text_flag::OPAQUE != 0 && buffer.lock(LOCK_FILL) {
            buffer.fill(self.get_fill_color_native(), &atd, None);
            buffer.unlock(LOCK_FILL);
        }
        let caption = w.caption_string();
        if let Some(font) = t.font()
            && !caption.is_empty()
        {
            let ellipsis = services::wcm()
                .and_then(|m| m.default_text(TEXT_ELLIPSIS))
                .unwrap_or_else(|| DEFAULT_ELLIPSIS.to_string());
            let (c0, c1) = if flags & text_flag::FONT_COLORS == 0 {
                let colors = t.text_colors();
                (self.convert_packed_rgb_to_native(colors[0]), self.convert_packed_rgb_to_native(colors[1]))
            } else {
                (FONT_OWN_COLOR, FONT_OWN_COLOR)
            };
            let align = t.paragraph_align();
            if flags & text_flag::WRAP == 0 {
                let tr = t.text_rect();
                let mut bytes = caption.clone().into_bytes();
                font.format_for_ellipsis(&mut bytes, ellipsis.as_bytes(), &tr, false);
                let rect = Rect::new(
                    tr.left.wrapping_add(atd.left),
                    tr.top.wrapping_add(atd.top),
                    tr.right.wrapping_add(atd.left),
                    tr.bottom.wrapping_add(atd.top),
                );
                Self::draw(&font, &buffer, &rect, &mut bytes, align, c0, c1);
            } else {
                let area = self.get_area();
                let (gh, gv) = t.get_gutters();
                let (gh, gv) = (i32::from(gh), i32::from(gv));
                let lh = font.get_line_height();
                // idivl: a zero line height traps in the original.
                let mut nlines = (area.bottom.wrapping_sub(area.top)).checked_div(lh).unwrap_or(0);
                let mut bytes = caption.clone().into_bytes();
                let end = bytes.len();
                // (offset, length) of each line; `cut` = the last line
                // allowed did not take the rest (l136.f48).
                let mut lines: Vec<(usize, usize)> = Vec::new();
                let mut cut = false;
                if nlines > 0 && end != 0 {
                    let width = area.right.wrapping_sub(area.left).wrapping_sub(gh * 2);
                    let mut cur = 0usize;
                    loop {
                        let remaining = end - cur;
                        let mut used = 0u32;
                        let n =
                            font.calculate_words_to_fit_in_width(&bytes[cur..end], width.cast_unsigned(), &mut used, 2)
                                as usize;
                        cut = true;
                        if n == 0 {
                            break;
                        }
                        lines.push((cur, n));
                        if nlines == 1 && n < remaining {
                            break;
                        }
                        cut = false;
                        if nlines < 2 {
                            break;
                        }
                        cur += n;
                        nlines -= 1;
                        if cur == end {
                            break;
                        }
                    }
                }
                let mut free = area
                    .bottom
                    .wrapping_sub(area.top)
                    .wrapping_sub(gv * 2)
                    .wrapping_sub((lines.len().trunc::<i32>()).wrapping_mul(lh));
                match t.get_alignment() {
                    0 | 3 | 6 => free = 0,
                    1 | 4 | 7 => free >>= 1,
                    _ => {}
                }
                let top = free.wrapping_add(gv).wrapping_add(atd.top);
                let mut rect =
                    Rect::new(atd.left.wrapping_add(gh), top, atd.right.wrapping_sub(gh), top.wrapping_add(lh));
                for (i, &(off, len)) in lines.iter().enumerate() {
                    if cut && i == lines.len() - 1 {
                        let ew = font.get_string_width(ellipsis.as_bytes());
                        let avail = rect.right.wrapping_sub(rect.left).wrapping_sub(ew);
                        if avail >= 0 {
                            let mut used = 0u32;
                            let n = (font.calculate_chars_to_fit_in_width(
                                &bytes[off..off + len],
                                avail.cast_unsigned(),
                                &mut used,
                            ) as usize)
                                .min(len);
                            let mut tmp = bytes[off..off + n].to_vec();
                            tmp.extend_from_slice(ellipsis.as_bytes());
                            Self::draw(&font, &buffer, &rect, &mut tmp, align, c0, c1);
                        }
                    } else {
                        Self::draw(&font, &buffer, &rect, &mut bytes[off..off + len], align, c0, c1);
                    }
                    rect.top = rect.top.wrapping_add(lh);
                    rect.bottom = rect.bottom.wrapping_add(lh);
                }
                // The lines point into the caption's own storage in the
                // original, so the font's notice rewrite lands in it.
                if bytes != caption.as_bytes()
                    && let Ok(s) = String::from_utf8(bytes)
                {
                    win::base::set_caption(self.as_win(), &s);
                }
            }
        }
        if flags & text_flag::OUTLINE != 0 && buffer.lock(LOCK_OUTLINE) {
            draw_rectangle_outline_buffer(&*buffer, &atd, t.get_outline_use().1, 1);
            buffer.unlock(LOCK_OUTLINE);
        }
        true
    }
}

impl WinTextInterface for WinText {
    av_win::impl_text_plumbing!(text);
}

impl Drop for WinText {
    /// Nothing extra to tear down here; the base text widget's teardown runs afterwards.
    fn drop(&mut self) {
        let this: &WinText = self;
        this.text.destroy(this);
    }
}

/// `COM_CreateWinText`: the window, for av_win's class registry.
pub fn create() -> Option<WinRef> {
    let w: WinRef = WinText::new();
    Some(w)
}
