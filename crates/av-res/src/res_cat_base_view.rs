//! A window with three colours of its own (black, navy and white, set by `init`) that forwards key presses to its notification target and paints its area with colour 0 before the base window's paint.

use std::cell::Cell;
use std::rc::Rc;

use ::av_lib::sl_buffer::SLBuffer;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::text::query_text;
use av_win::draw::FontInterface;
use av_win::message::Message;
use av_win::win::{self, WinInterface, Window};
use framework::cast::*;

/// Font ID of the system font used for labels when no font is given.
pub const LABEL_FONT_ID: i32 = -929678244;

pub struct ResCatBaseView {
    pub win: Window,
    /// Fill color set to black: (0, 0, 0).
    pub text_color: Cell<u32>,
    /// Fill color set to navy: (0, 0, 128).
    pub navy_color: Cell<u32>,
    /// Fill color set to white: (255, 255, 255).
    pub white_color: Cell<u32>,
}

impl ResCatBaseView {
    /// Constructs the base window with default state; the three colours stay at zero until `init` sets them.
    pub fn new_data() -> ResCatBaseView {
        ResCatBaseView {
            win: Window::default(),
            text_color: Cell::new(0),
            navy_color: Cell::new(0),
            white_color: Cell::new(0),
        }
    }

    pub fn new() -> Rc<ResCatBaseView> {
        win::finish_new(Self::new_data())
    }

    /// Creates a text label at the given position. Returns `None` if the text component cannot be created.
    /// Disables text flags 2 and 4, then sets the font to the given one or to the system label font when none is given, and sets the text colour to black.
    /// Sets the caption, shrinks the window to fit the text, sets flag `0x1_0000`, adds the label as a child and moves it to (x, y).
    /// Returns the window handle. The text component's own reference is released, leaving the parent's reference.
    pub fn create_label(
        &self,
        x: i32,
        y: i32,
        text: &str,
        font: Option<Rc<dyn FontInterface>>,
    ) -> Option<av_win::WinRef> {
        let w = av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_TEXT, av_win::ids::IID_IGZWINTEXT)?.as_win()?;
        {
            let t = query_text(&*w).expect("cIGZWinText");
            t.set_win_text_flag(2, false);
            t.set_win_text_flag(4, false);
            let font = match font {
                Some(f) => Some(f),
                None => av_win::services::wcm()
                    .expect("RZ::WCM() (the original dereferences it)")
                    .system_font(LABEL_FONT_ID),
            };
            t.set_font(font);
            t.set_text_color_native(self.text_color.get());
            t.as_igz_win().set_caption(text);
            t.fit_window_to_text(false, false);
            t.as_igz_win().set_flag(0x1_0000, true);
        }
        self.child_add(&w);
        w.win_move_to(x, y);
        Some(w)
    }

    /// Creates a button at the given position with the given tip text. If an image is given, a buffer is built from its group and instance ids (the 3rd and 4th arguments) and the button uses that buffer's area as its size. Without an image, the button has no image and is 26x16.
    /// Sets button flags 0x100 on and 0x200 and 0x400 off, sets the tip text, adds the button as a child and moves it to (x, y).
    /// Panics if the button cannot be created.
    pub fn create_button(
        &self,
        x: i32,
        y: i32,
        instance: u32,
        group: u32,
        id: u32,
        tip: &str,
    ) -> Option<av_win::WinRef> {
        let image = SLBuffer::from_ids(0, group, instance, 1, false);
        let wcm = av_win::services::wcm().expect("RZ::WCM() (the original dereferences it)");
        let b = match image.buffer.clone() {
            None => {
                let b = wcm
                    .create_button_style(2, id, "", None, None, 0)
                    .expect("CreateButton (the original dereferences it)");
                b.set_size(26, 16);
                b
            }
            Some(buf) => {
                // The cSLBuffer holds a graphic::BufferInterface and the WCM asks for the av_win's one: the
                // bridge `av_win::graphic_bind::GBuf` (the same object), as in cSCResourceCatalogView.
                let area = buf.get_buffer_area();
                let image: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(buf));
                wcm.create_button_style(2, id, "", Some(image), Some(&area), 0)
                    .expect("CreateButton (the original dereferences it)")
            }
        };
        {
            let btn = as_btn(&*b).expect("cIGZWinBtn");
            btn.set_btn_flag(0x100, true);
            btn.set_btn_flag(0x200, false);
            btn.set_btn_flag(0x400, false);
            btn.set_tip_text(tip);
        }
        self.child_add(&b);
        b.win_move_to(x, y);
        Some(b)
    }
}

// No extra cleanup of its own; the base window's drop logic runs.

impl WinInterface for ResCatBaseView {
    av_win::impl_win_plumbing!(win);

    // The interface lookup and the reference count and `Shutdown` forward to the base window's implementations, so the trait defaults are used.

    /// Initialises the window once. Returns true straight away if it is already initialised.
    /// Sets the colours to black, navy (0,0,128) and white, and the background fill to (224,224,224). Clears flag 0x800 and sets flag `0x1_0000`.
    /// Creates one flat rectangle covering the whole area, filled with the background and outlined in black with 16-bit colour. It uses size mode 0 and outline flags 15, and is added as a child. If the rectangle cannot be created, returns true without doing anything else.
    /// Does not call the base window's `init`. Returns true.
    fn init(&self) -> bool {
        if av_win::controls::value_support::get_init_flag(self) {
            return true;
        }
        self.text_color.set(self.make_fill_color(0, 0, 0));
        self.navy_color.set(self.make_fill_color(0, 0, 128));
        self.white_color.set(self.make_fill_color(255, 255, 255));
        let back = self.make_fill_color(224, 224, 224);
        let outline = self.make_fill_color(0, 0, 0).trunc::<u16>();
        self.set_fill_color_native(back);
        self.set_flag(0x800, false);
        self.set_flag(0x1_0000, true);
        let Some(obj) =
            av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_FLAT_RECT, av_win::ids::IID_IGZWINFLATRECT)
        else {
            return true;
        };
        let w = obj.as_win().expect("AsIGZWin of cGZWinFlatRect");
        w.set_area(0, 0, self.get_w(), self.get_h());
        w.set_fill_color_native(back);
        w.set_flag(0x800, false);
        {
            let fr = av_win::controls::flat_rect::as_flat_rect(&*w).expect("cIGZWinFlatRect");
            fr.set_outline_color_native(u32::from(outline));
            fr.set_size_mode(0);
            fr.set_outline_flags(15);
        }
        self.child_add(&w);
        true
    }

    /// Sends a key-down message (code 5) with the key and flags to the notification target. Returns false if the target is missing or no longer valid, since the window manager rejects the message in that case.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        match self.win.notification_target() {
            Some(t) => self.send_msg5(&t, 5, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// Same as `gz_on_key_down`, but sends a key-up message (code 6).
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        match self.win.notification_target() {
            Some(t) => {
                let mut m = Message::new(6, u64::from(key), u64::from(flags), 0);
                self.send_msg(&t, &mut m)
            }
            None => false,
        }
    }

    /// Locks the paint buffer. If the lock succeeds, fills the draw area with colour 0 and unlocks the buffer.
    /// Then paints the base window and returns true.
    fn on_paint(&self) -> bool {
        // The original calls through bufferToDrawTo without a null test.
        let buf = self.win.buffer_to_draw_to_ref().expect("cSCResCatBaseView::GZPaint: bufferToDrawTo is null");
        if buf.lock(0x8001) {
            let area = self.win.area_to_draw_to();
            buf.fill(0, &area, None);
            buf.unlock(0x8001);
        }
        true
    }
}
