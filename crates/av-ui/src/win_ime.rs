//! Candidate list window for the IME. The base window object sits at the start, and its vtable
//! pointers are replaced by this type's. Two fill colors, `even_row_font_color` and
//! `white_fill_color`, are set by `MakeFillColor` in Init and zeroed in the constructor.
//! Pending: `SetupWindow` is not yet implemented. It would override a method of the candidate-list
//! interface, and the window layer calls the base `setup_window` directly.

use std::cell::Cell;
use std::rc::Rc;

use ::av_lib::sl_buffer::SLBuffer;
use av_win::controls::r#gen::{self as wgen, WinGen, WinGenInterface};
use av_win::controls::ime::candidate_list::WinIMECandidateListData;
use av_win::controls::ime::candidate_list::base as ime_base;
use av_win::controls::ime::{WinGridOps, WinIMECandidateList, WinIMECandidateListInterface};
use av_win::draw::BufferInterface;
use av_win::graphic_bind::GBuf;
use av_win::message::Message;
use av_win::rz::Cursor;
use av_win::win::{self, WinInterface};

/// Window flag 4, set on the base window subobject during Init.
pub const INIT_WIN_FLAG: u32 = 0x4;
/// Background buffer, loaded with type 0x856ddbac, group 0x46a006b0, instance 0x144161c0, color type 1 and flag false.
pub const BACKGROUND_KEY: (u32, u32, u32) = (0x856d_dbac, 0x46a0_06b0, 0x1441_61c0);
/// Sets the background bitmap with blit type 2.
pub const BACKGROUND_BLT_TYPE: u32 = 2;
/// Init makes these flag calls on the grid, in order: `ClearFlag` and `SetFlag` pairs.
pub const GRID_FLAG_CALLS: [(u32, bool); 9] = [
    (0x2, false),
    (0x4, false),
    (0x200, false),
    (0x20, false),
    (0x40, false),
    (0x100, false),
    (0x1000, true),
    (0x1, false),
    (0x8_0000, true),
];
/// Font color for the odd-numbered grid rows: `0x4000_0000`.
pub const ODD_ROW_FONT_COLOR: u32 = 0x4000_0000;

pub struct StyledIMECandidateList {
    /// The base candidate-list window object (a `WinIMECandidateList`).
    pub base: WinIMECandidateList,
    /// The font color for the even-numbered rows, set to `MakeFillColor(48, 62, 89)` in Init.
    pub even_row_font_color: Cell<u32>,
    /// A white fill color, set to `MakeFillColor(255, 255, 255)` in Init; nobody reads it here.
    pub white_fill_color: Cell<u32>,
}

impl StyledIMECandidateList {
    /// Constructs the base candidate-list window, then zeroes the two color fields. No vtable pointers are set up here.
    pub fn new() -> Self {
        Self {
            base: WinIMECandidateList::new_data(),
            even_row_font_color: Cell::new(0),
            white_fill_color: Cell::new(0),
        }
    }

    /// `new StyledIMECandidateList()` as a window; the class answers
    /// `as_ime_candidate_list` through `ime_candidate_list_face`.
    pub fn new_win() -> Rc<Self> {
        win::finish_new(Self::new())
    }

    /// Initializes the candidate list. Runs the base initialization first and ignores its result.
    /// Sets flag 4 on the window. Sets the background from a buffer loaded with type 0x856ddbac, group
    /// 0x46a006b0 and instance 0x144161c0, via `SetBackgroundBitmap` with blit type 2.
    /// On the grid, with no null check: calls `ActLikeAListbox(4, 1, true)`, applies the flags from
    /// [`GRID_FLAG_CALLS`], and calls `SetCellGutters(4, 4, 4, 8)`. Sets `even_row_font_color` to
    /// `MakeFillColor(48, 62, 89)` and `white_fill_color` to `MakeFillColor(255, 255, 255)`. Sets the
    /// default font color of rows 0..5 alternately to `even_row_font_color` and 0x40000000. The
    /// background buffer is released at the end. Always returns true.
    pub fn init_with(&self, c: &dyn IMECandidateListInitCalls) -> bool {
        c.base_init();
        c.set_flag(INIT_WIN_FLAG, true);
        let (t, g, i) = BACKGROUND_KEY;
        let bg = c.load_buffer(t, g, i, 1, false);
        c.set_background_bitmap_typed(BACKGROUND_BLT_TYPE, bg.buffer());
        let grid = || c.grid().expect("cSC4WinIMECandidateList::Init: grid +0x1f8 null (the original does not test)");
        grid().act_like_a_listbox(4, 1, true);
        for (f, on) in GRID_FLAG_CALLS {
            if on {
                grid().set_grid_flag(f);
            } else {
                grid().clear_grid_flag(f);
            }
        }
        grid().set_cell_gutters(4, 4, 4, 8);
        self.even_row_font_color.set(c.make_fill_color(48, 62, 89));
        self.white_fill_color.set(c.make_fill_color(255, 255, 255));
        for row in 0..6 {
            let color = if row % 2 == 0 { self.even_row_font_color.get() } else { ODD_ROW_FONT_COLOR };
            grid().set_default_font_color(color, row);
        }
        drop(bg);
        true
    }
}

/// The local buffer used in Init, whose destructor runs when it leaves scope.
pub trait InitBuffer {
    /// The buffer, as an `BufferInterface` interface.
    fn buffer(&self) -> Option<Rc<dyn BufferInterface>>;
}

impl InitBuffer for SLBuffer {
    fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.clone().map(|g| Rc::new(GBuf(g)) as Rc<dyn BufferInterface>)
    }
}

/// The external calls Init makes, abstracted behind this trait so tests can record them and check them against the expected sequence.
pub trait IMECandidateListInitCalls {
    /// Runs the base candidate-list initialization.
    fn base_init(&self) -> bool;
    /// Sets or clears a window flag on the window base subobject.
    fn set_flag(&self, window_flag: u32, on: bool);
    /// Loads a buffer from type, group, instance, color type and flag.
    fn load_buffer(
        &self,
        type_id: u32,
        group_id: u32,
        instance_id: u32,
        color_type: u32,
        is_private: bool,
    ) -> Box<dyn InitBuffer>;
    /// Sets the window background bitmap from a blit type and an optional buffer.
    fn set_background_bitmap_typed(&self, t: u32, b: Option<Rc<dyn BufferInterface>>);
    /// The grid window.
    fn grid(&self) -> Option<Rc<dyn WinGridOps>>;
    /// Builds a fill color from 8-bit red, green and blue components.
    fn make_fill_color(&self, r: u8, g: u8, b: u8) -> u32;
}

impl IMECandidateListInitCalls for StyledIMECandidateList {
    fn base_init(&self) -> bool {
        ime_base::init(self)
    }
    fn set_flag(&self, window_flag: u32, on: bool) {
        WinInterface::set_flag(self, window_flag, on);
    }
    fn load_buffer(
        &self,
        type_id: u32,
        group_id: u32,
        instance_id: u32,
        color_type: u32,
        is_private: bool,
    ) -> Box<dyn InitBuffer> {
        Box::new(SLBuffer::from_ids(type_id, group_id, instance_id, color_type, is_private))
    }
    fn set_background_bitmap_typed(&self, t: u32, b: Option<Rc<dyn BufferInterface>>) {
        WinGenInterface::set_background_bitmap_typed(self, t, b);
    }
    fn grid(&self) -> Option<Rc<dyn WinGridOps>> {
        self.base.ime.grid()
    }
    fn make_fill_color(&self, r: u8, g: u8, b: u8) -> u32 {
        WinInterface::make_fill_color(self, r, g, b)
    }
}

impl Default for StyledIMECandidateList {
    fn default() -> Self {
        Self::new()
    }
}

/// The overrides of WinIMECandidateList (av_win `candidate_list.rs`), with the class's Init.
impl WinInterface for StyledIMECandidateList {
    av_win::impl_win_plumbing!(base.r#gen.win);

    /// Interface query.
    fn query_interface(&self, iid: u32) -> bool {
        ime_base::query_interface(iid)
    }
    /// The WinIMECandidateListInterface subobject of the derived class (what `as_ime_candidate_list`
    /// returns for 717507219).
    fn ime_candidate_list_face(&self) -> Option<&dyn av_win::controls::ime::WinIMECandidateListInterface> {
        Some(self)
    }
    /// Message handling.
    fn do_message(&self, m: &mut Message) -> bool {
        ime_base::do_message(self, m)
    }
    /// Initialization (see [`Self::init_with`]).
    fn init(&self) -> bool {
        self.init_with(self)
    }
    /// Shutdown.
    fn shutdown(&self) -> bool {
        ime_base::shutdown(self)
    }
    /// Sets the window area.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        wgen::base::set_area(self, l, t, r, b);
    }
    /// Hit test for a point in screen coordinates.
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    /// Sets the caption.
    fn set_caption(&self, caption: &str) {
        wgen::base::set_caption(self, caption);
    }
    /// Sets the cursor.
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        wgen::base::set_cursor(self, cursor, update)
    }
    /// Paint.
    fn on_paint(&self) -> bool {
        wgen::base::on_paint(self)
    }
    /// Hit test for a point in window coordinates.
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_window_coordinates(self, x, y)
    }
    /// Key-down handler.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_down(self, key, flags)
    }
    /// Key-up handler.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_up(self, key, flags)
    }
    /// Left mouse button down handler.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_down_l(self, x, y, flags)
    }
    /// Left mouse button up handler.
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_up_l(self, x, y, flags)
    }
    /// Mouse move handler.
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_move(self, x, y, flags)
    }
    /// Command handler.
    fn on_command(&self, code: u32, p: u64) -> bool {
        wgen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for StyledIMECandidateList {
    fn win_gen(&self) -> &WinGen {
        &self.base.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

impl WinIMECandidateListInterface for StyledIMECandidateList {
    fn ime_candidate_list(&self) -> &WinIMECandidateListData {
        &self.base.ime
    }
    fn as_ime_candidate_list_dyn(&self) -> &dyn WinIMECandidateListInterface {
        self
    }
}

/// Destructor: restores the vtables and runs the base candidate-list destructor. The base is dropped along with the field.
impl Drop for StyledIMECandidateList {
    fn drop(&mut self) {}
}

/// The class itself as a face keyed by its CLSID `0x2ac4_5173` (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only, the original's interface lookup does not
/// answer a CLSID), for the contract tests that read the StyledIMECandidateList state the layout made.
impl framework::object::InterfaceId for StyledIMECandidateList {
    const IID: u32 = 0x2ac4_5173;
}
framework::role_slot!(StyledIMECandidateList);
