//! The Graphic-module interfaces `Window` draws through, with one method per
//! slot of the original interfaces, so every original call maps to
//! one method (the offset of every method is in its doc comment).
//!
//! `Window` never owns pixels: windows get a DrawContextInterface from the buffer they
//! draw to (`buffer->the interface lookup (-1422914773)->GetContext()`), fonts draw
//! onto buffers, private buffers come from the draw system.
//!
//! These are `Window`'s own traits on purpose: the Graphic crate (`crates/graphic`)
//! is being written in parallel, and its draw context is not there yet. The
//! binding is one adapter per trait (see `adapters` and the crate docs); the
//! call sequences `Window` makes are the original ones either way.

use std::any::Any;
use std::rc::Rc;

pub use framework::math::Rect;

use crate::types::Point;

/// Colour type values used when creating buffers. Type 1 is "native", resolved by `DeterminePixelFormat`.
pub mod color_type {
    /// "Use the screen format" (resolved through the graphic system).
    pub const NATIVE: u32 = 1;
    /// 8 bits per pixel (alpha masks, fonts).
    pub const BYTE8: u32 = 2;
    /// X1R5G5B5
    pub const RGB555: u32 = 4;
    /// R5G6B5
    pub const RGB565: u32 = 5;
    /// A1R5G5B5
    pub const ARGB1555: u32 = 6;
    /// A4R4G4B4
    pub const ARGB4444: u32 = 7;
    /// X8R8G8B8
    pub const XRGB8888: u32 = 8;
    /// A8R8G8B8
    pub const ARGB8888: u32 = 9;
}

/// Lock flag bits used when locking a buffer.
pub mod lock_flags {
    /// `is_point_transparent`: Lock(2048) / Unlock(2048) (read).
    pub const READ: u32 = 0x800;
    /// `fill_private_buffer_with_transparent_color`: Lock(32769).
    pub const WRITE_DISCARD: u32 = 0x8001;
    /// `PlotPresent` (no draw context): Lock(32784).
    pub const WRITE_BLT: u32 = 0x8010;
}

pub trait BufferInterface: Any {
    /// Initializes the buffer with a width, a height and a colour type (`init`).
    fn init(&self, width: u32, height: u32, color_type: u32) -> bool;
    fn shutdown(&self) -> bool;
    fn uninitialize(&self) -> bool;
    /// Locks the buffer with the given lock flags (`lock`).
    fn lock(&self, flags: u32) -> bool;
    /// Unlocks the buffer with the given lock flags (`unlock`).
    fn unlock(&self, flags: u32) -> bool;
    fn is_locked(&self) -> bool;
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// Returns the buffer area as (0, 0, w, h) (`get_buffer_area`).
    fn get_buffer_area(&self) -> Rect;
    fn get_color_type(&self) -> u32;
    fn get_bits_per_pixel(&self) -> u32;
    fn get_bytes_per_pixel(&self) -> u32;
    /// Fills a rectangle with a colour, limited by an optional clip rectangle (`fill`).
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool;
    /// Fills the whole buffer with a colour, limited by an optional clip rectangle (`fill_all`).
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool;
    fn get_pixel(&self, x: u32, y: u32) -> u32;
    fn set_pixel(&self, x: u32, y: u32, value: u32);
    /// Sets the colour treated as transparent (`set_transparency`).
    fn set_transparency(&self, color: u32);
    fn get_transparency(&self) -> bool;
    /// Reports whether the pixel at x, y is transparent (`is_pixel_transparent`).
    fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
    /// Gets the transparent colour (`get_transparent_color`). Returns false when there is none.
    fn get_transparent_color(&self) -> Option<u32>;
    fn remove_transparency(&self);
    /// Draws a line from x1, y1 to x2, y2 with a colour and thickness (`draw_line`).
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool;
    /// Copies a source rectangle of the source buffer into a destination rectangle,
    /// limited by an optional clip rectangle (`blt`).
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool;
    /// Converts red, green and blue values to a native colour value
    /// (`convert_rgb_value_to_native`).
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
    /// Converts a native colour value to red, green and blue (`convert_native_value_to_rgb`).
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8);
    /// Converts red, green, blue and alpha values to a native colour value
    /// (`convert_rgba_value_to_native`).
    fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32;
    /// Converts a native colour value to red, green, blue and alpha
    /// (`convert_native_value_to_rgba`).
    fn convert_native_value_to_rgba(&self, value: u32) -> (u8, u8, u8, u8);
    fn is_ready(&self) -> bool;

    /// Returns the draw context that renders into this buffer,
    /// if it has one.
    fn draw_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        None
    }
    /// Returns the draw context for this buffer, for use around a blit.
    /// The plot-present step brackets its blit with `lock_context` and `unlock_context`.
    fn lock_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.draw_context()
    }
    fn unlock_context(&self) {}
    /// Sets the shade colour, which the buffer is modulated with when blitted (fades).
    /// Returns false when the buffer does not support this.
    fn set_shade_color(&self, _r: u8, _g: u8, _b: u8, _a: u8) -> bool {
        false
    }
    fn get_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        None
    }
    /// The Graphic buffer behind this one, when it is Graphic's own (`GBuf`): what
    /// the html document's `DrawBltStretch` call takes when both buffers are Graphic's.
    #[cfg(feature = "graphic")]
    fn graphic_buffer(&self) -> Option<Rc<dyn graphic::BufferInterface>> {
        None
    }
}
framework::interface_id!(dyn BufferInterface = crate::controls::dnd::IID_IGZBUFFER);

/// Drawing operation kinds for the draw and no-transform draw calls.
pub mod drawing_op {
    pub const POINT: u32 = 0;
    pub const LINE: u32 = 1;
    pub const CUBIC_BEZIER: u32 = 2;
    pub const FILL_RECT: u32 = 3;
    pub const DRAW_ELLIPSE: u32 = 4;
    pub const FILL_ELLIPSE: u32 = 5;
    pub const FILL_TRI: u32 = 6;
    pub const FILL_QUAD: u32 = 7;
    pub const FILL_POLYGON: u32 = 8;
}

/// The drawing state lives in the context (current transform = offset + clip,
/// a state stack for colour/alpha/modulate/antialiasing/thickness). Methods
/// take `&self`; implementations keep their state in cells.
pub trait DrawContextInterface: Any {
    /// Saves the offset and clip rectangle (`push_transform`).
    fn push_transform(&self);
    /// Resets the clip rectangle to the canvas area (`clip_reset`); makes no engine call.
    fn clip_reset(&self);
    /// Intersects with the rectangle offset by the current origin (`clip`).
    fn clip(&self, rect: &Rect);
    /// Intersects with the rectangle as is (`clip_absolute`).
    fn clip_absolute(&self, rect: &Rect);
    /// Adds the point to the origin (`offset`).
    fn offset(&self, p: Point);
    /// Sets the origin to the point (`offset_absolute`).
    fn offset_absolute(&self, p: Point);
    fn pop_transform(&self);
    fn push_state(&self);
    fn pop_state(&self);
    fn get_canvas_area(&self) -> Rect;
    fn get_clip_rect(&self) -> Rect;
    fn get_origin(&self) -> Point;
    fn get_transform_stack_depth(&self) -> u32;
    fn is_target_attached(&self) -> bool;
    fn set_target(&self, target: Option<Rc<dyn BufferInterface>>) -> bool;
    fn reset_to_default_state(&self);
    /// Native colour, `0xFFFFFFFF` = none/white.
    fn set_color(&self, color: u32);
    /// Sets entry `index` of the 4-colour table (0xAARRGGBB); `set_color(color)` is index 0.
    fn set_color2(&self, index: u32, color: u32);
    fn set_alpha_blend(&self, mode: i32);
    fn set_blt_modulate(&self, on: bool);
    fn set_antialiasing(&self, on: bool);
    fn set_line_thickness(&self, thickness: f32);
    fn clear_gradient(&self);
    /// Rows are the colour at the origin and its x and y derivatives (columns the channels);
    /// `None` turns the gradient off.
    fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32);
    fn clear_blt(&self);
    fn set_blt(&self, source: Option<Rc<dyn BufferInterface>>, ox: f32, oy: f32, sx: f32, sy: f32);
    fn clear_blt_tiling(&self);
    fn set_blt_tiling(&self, rect: &Rect);
    fn clear(&self);
    fn point(&self, x: i32, y: i32);
    fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32);
    fn fill(&self, rect: &Rect);
    fn ellipse(&self, l: i32, t: i32, r: i32, b: i32);
    fn fill_ellipse(&self, l: i32, t: i32, r: i32, b: i32);
    fn blt(&self, src: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect);
    fn blt_tiled(&self, src: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect, ox: i32, oy: i32);
    fn flush(&self);
    fn is_suspended(&self) -> bool;
    fn suspend(&self);
    fn resume(&self);
    fn draw(&self, op: u32, coords: &[f32]);
    fn draw_no_transform(&self, op: u32, coords: &[f32]);

    /// The Graphic draw context this one is (the game's draw context), for the calls the
    /// `Window` trait copy lacks (Lock).
    #[cfg(feature = "graphic")]
    fn graphic_context(&self) -> Option<Rc<dyn graphic::draw::DrawContextInterface>> {
        None
    }
}

/// Word-wrap modes used when measuring words to fit a width.
pub mod word_wrap {
    pub const NONE: u32 = 0;
}

/// The font interface. Text is passed as bytes in the font's code page, like the original
/// `(const void*, unsigned int len)`.
pub trait FontInterface: Any {
    fn get_name(&self) -> String;
    fn get_style(&self) -> u32;
    fn get_style_bit(&self, bit: i32) -> bool;
    fn set_style(&self, bit: i32, on: bool);
    fn get_size(&self) -> u32;
    fn set_size(&self, size: u32);
    fn get_font_color(&self) -> u32;
    fn get_font_background_color(&self) -> u32;
    fn set_font_color(&self, fg: u32, bg: u32);
    fn get_antialiasing(&self) -> i32;
    /// Sets the antialiasing mode.
    fn set_antialiasing(&self, mode: i32);
    /// Gets the code page as an integer.
    fn get_code_page(&self) -> i32;
    /// Gets the height of one line of text.
    fn get_line_height(&self) -> i32;
    /// Returns the width of the given text.
    fn char_width(&self, text: &[u8]) -> i32;
    /// Returns the height of the given text.
    fn char_height(&self, text: &[u8]) -> i32;
    /// Gets the size above the baseline.
    fn get_size_above_baseline(&self) -> i32;
    /// Gets the size below the baseline.
    fn get_size_below_baseline(&self) -> i32;
    /// Returns the advance width of the given text.
    fn get_advance_width(&self, text: &[u8]) -> i32;
    /// Returns how many words fit within the given width, using the word wrap mode.
    /// The fitted width is written to the output.
    fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32, mode: u32) -> u32;
    /// Returns how many characters fit within the given width.
    /// The fitted width is written to the output.
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32) -> u32;
    /// Returns the number of lines the text takes up at the given width.
    fn calculate_number_of_lines(&self, text: &[u8], width: u32) -> u32;
    /// Returns the width of the text when wrapped to the given width.
    fn calculate_width_of_lines(&self, text: &[u8], width: u32) -> u32;
    /// Calculates the area the text occupies and writes it to the rectangle.
    fn calculate_text_area(&self, text: &[u8], rect: &mut Rect, a: bool, b: bool) -> bool;
    /// Calculates the area the text occupies, using three integer options.
    fn calculate_text_area_ex(&self, text: &[u8], rect: &mut Rect, a: i32, b: i32, c: i32) -> bool;
    /// Calculates the area the text occupies.
    fn text_area(&self, text: &[u8], rect: &mut Rect) -> bool;
    /// Returns the width of the string.
    fn get_string_width(&self, text: &[u8]) -> i32;
    /// Returns the visible width of the string, writing it to the output.
    fn get_string_visible_width(&self, text: &[u8], out: &mut u32) -> i32;
    /// Formats the text with an ellipsis to fit the rectangle, writing the result to out.
    fn format_for_ellipsis(&self, out: &mut Vec<u8>, input: &[u8], rect: &Rect, keep_tail: bool) -> bool;
    /// Draws one line of text into the target at x and y, with the given text, length, color,
    /// and flags.
    /// `Window` passes its buffer-to-draw-to as the target.
    #[allow(clippy::too_many_arguments)]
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
    ) -> bool;
    /// Draws a paragraph of text into the target within the given rectangle, using the given text,
    /// length, an integer value, color, and flags.
    #[allow(clippy::too_many_arguments)]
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
    ) -> bool;
    /// Draws a paragraph of caller-owned text. The font first rewrites "2003 Electronic Arts" in `text` to "2014 Electronic Arts", with or without a target, and only then checks the target and draws.
    /// The default applies that rewrite with [`draw_text_paragraph_patch_bytes`] and draws the result. The graphic binding passes the text to the font's in-place call so layout sees the rewritten notice.
    #[allow(clippy::too_many_arguments)]
    fn draw_text_paragraph_in_place(
        &self,
        target: Option<&Rc<dyn BufferInterface>>,
        rect: &Rect,
        text: &mut [u8],
        align: i32,
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        draw_text_paragraph_patch_bytes(text);
        match target {
            Some(t) => self.draw_text_paragraph(t, rect, text, align, color, flags, clip, out_end),
            None => false,
        }
    }
    /// Locks the target surface for font use. The ticker brackets each line draw with this and draws only if it returns true.
    fn lock_surface_for_font_use(&self, _target: &Rc<dyn BufferInterface>) -> bool {
        true
    }
    /// Unlocks the target surface for font use. Returns true.
    fn unlock_surface_for_font_use(&self, _target: &Rc<dyn BufferInterface>) -> bool {
        true
    }
    /// The Graphic font behind this one, when it is Graphic's own (`GFont`), that the font release frees. None for any other font.
    #[cfg(feature = "graphic")]
    fn graphic_font(&self) -> Option<Rc<graphic::font::Font>> {
        None
    }
}
framework::interface_id!(dyn FontInterface = crate::controls::r#gen::IID_IGZFONT);

/// The slots of GraphicSystemInterface (`GS()`, IID 7546940) `Window` calls.
pub trait GraphicSystemInterface {
    /// Creates an uninitialised buffer.
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// `active_draw_buffer`: the buffer the screen is composed in.
    fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// Colour type of the screen buffer. The title bar's fallback button strip is created with it. The default is the "native" type 1.
    fn get_screen_color_type(&self) -> u32 {
        color_type::NATIVE
    }
    /// Shows or hides the cursor.
    fn show_cursor(&self, show: bool) -> bool;
    /// Converts an RGB color to the native color value.
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
    /// Converts a native color value to RGB.
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8);
}
framework::interface_id!(dyn GraphicSystemInterface = crate::ids::IID_IGZGRAPHICSYSTEM);

/// The slot of DrawSystemInterface (service -349264949, IID 1261347763) `Window` calls.
pub trait DrawSystemInterface {
    /// Creates a private buffer of the given width, height and colour type.
    fn create_private_buffer(&self, width: i32, height: i32, color_type: u32) -> Option<Rc<dyn BufferInterface>>;
}
framework::interface_id!(dyn DrawSystemInterface = crate::ids::IID_IGZDRAWSYSTEM);

/// The slots of FontSysInterface (service 543635808, IID 6764896) the control
/// manager uses to load the system fonts.
pub trait FontSysInterface {
    /// Acquires a font by name, size, style, code page, and flag.
    fn font_acquire(
        &self,
        name: &str,
        size: i32,
        style: u32,
        code_page: i32,
        share: bool,
    ) -> Option<Rc<dyn FontInterface>>;
    /// Acquires a font by its numeric id, with the given size and style.
    fn font_acquire_by_id(&self, id: i32, size: u32, a: i32, style: u32, share: bool) -> Option<Rc<dyn FontInterface>>;
    /// Releases a font.
    fn font_release(&self, font: &Rc<dyn FontInterface>) -> bool;
}
framework::interface_id!(dyn FontSysInterface = crate::ids::IID_IGZFONTSYS);

/// The first step of drawing a paragraph, before its length, font and target checks: the first "2003 Electronic Arts" in the text buffer is rewritten in place to "2014 Electronic Arts". Callers that pass their own string storage, such as a text caption's buffer, keep the patched text. Returns true when it rewrote something.
pub fn draw_text_paragraph_patch(text: &mut String) -> bool {
    const OLD: &str = "2003 Electronic Arts";
    // strstr stops at the first NUL.
    let end = text.as_bytes().iter().position(|&c| c == 0).unwrap_or(text.len());
    match text[..end].find(OLD) {
        Some(p) => {
            text.replace_range(p..p + OLD.len(), "2014 Electronic Arts");
            true
        }
        None => false,
    }
}

/// [`draw_text_paragraph_patch`] on raw bytes (strstr up to the first 0
/// byte; the notice and its replacement have the same length).
pub fn draw_text_paragraph_patch_bytes(text: &mut [u8]) -> bool {
    const OLD: &[u8] = b"2003 Electronic Arts";
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    match text[..end].windows(OLD.len()).position(|w| w == OLD) {
        Some(p) => {
            text[p..p + OLD.len()].copy_from_slice(b"2014 Electronic Arts");
            true
        }
        None => false,
    }
}
