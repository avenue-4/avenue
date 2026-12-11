//! A radial popup: up to 8 labelled items around the press point (more are stacked above/below the top and bottom ones), a title in the middle and an optional background bitmap. `Popup()` lays it out around the point, takes the capture and runs the window manager's modal loop on itself (`popup_event_loop`); a selection, ESC or `EndPopup` posts the `EndModal` that ends it.
//! Notifications go to the notification target as `SendMsg(target, 3, code, p2, 0)`, i.e. `OnCommand(code, p2)` with `p2` = the menu (its handle here) unless noted:
//! - `PIE_NOTIFY_MOUSE_MOVE`: sent at the end of every tracked mouse move.
//! - `PIE_NOTIFY_SELECTION_CHANGED`: sent by every `set_selection`.
//! - `PIE_NOTIFY_ITEM_SELECTED` / `PIE_NOTIFY_CANCELLED`: `set_selection(..., true)` with an item / with none; ESC sends CANCELLED with `p2 = 27`.
//! - `PIE_NOTIFY_CHARACTER`: `OnCharacter`, `p2` = the char.
//! - `PIE_NOTIFY_KEY_DOWN`: `OnKeyDown` for keys other than ESC, `p2` = the key.
//!   Order for a press-drag-release selection of item k (popup started with the cursor in the centre): `popup` → `MOUSE_MOVE` (from `begin_popup_window`), `SELECTION_CHANGED` (from `popup_begin`); move onto k → `SELECTION_CHANGED`, `MOUSE_MOVE`; release → `MOUSE_MOVE`, `SELECTION_CHANGED`, `ITEM_SELECTED`.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::*;
use crate::ids;
use crate::message::{msg, vk};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// Registered with the COM director; the class factory returns the pie-menu interface, from which every IID below can be queried.
pub const CLSID_GZWIN_PIE_MENU: u32 = ids::CLSID_GZWIN_PIE_MENU;
/// Querying `IID_IGZWINPIEMENU` returns the pie-menu face; any other IID falls through to the base window's interfaces.
pub const IID_IGZWINPIEMENU: u32 = ids::IID_IGZWINPIEMENU;

/// `OnMouseMove` (end): `SendMsg(target, 3, 0x1AAD67D4, this, 0)`.
pub const PIE_NOTIFY_MOUSE_MOVE: u32 = 0x1AAD_67D4;
/// `SetSelection`: `0x1AAD67D5` every time.
pub const PIE_NOTIFY_SELECTION_CHANGED: u32 = 0x1AAD_67D5;
/// SetSelection(sel, true) with a selection.
pub const PIE_NOTIFY_ITEM_SELECTED: u32 = 0x1AAD_67D6;
/// SetSelection(-1, true); OnKeyDown(ESC) with p2 = 27.
pub const PIE_NOTIFY_CANCELLED: u32 = 0x1AAD_67D7;
/// `OnCharacter`, p2 = the character (sign-extended to 32 bits).
pub const PIE_NOTIFY_CHARACTER: u32 = 0x1AAD_67D8;
/// `OnKeyDown` (not ESC), p2 = the key.
pub const PIE_NOTIFY_KEY_DOWN: u32 = 0x1AAD_67D9;

/// Layout: number of directions by item count (`d_100a23a70`), 8 above 8 items.
pub const DIRECTION_TABLE: [i32; 9] = [1, 2, 2, 4, 4, 8, 8, 8, 8];
pub const MAX_DIRECTIONS: i32 = 8;
/// Constructor defaults: spoke radius 8, abbreviated mode on, max radius 0 (no limit), auto cancel off, and three further defaults of 1, 40 and 20.
pub const DEFAULT_SPOKE_RADIUS: u32 = 8;
pub const DEFAULT_ABBREVIATED: u32 = 1;
pub const DEFAULT_END_MODE: i32 = 1;
pub const DEFAULT_RADIUS: i32 = 40;
pub const DEFAULT_DIAGONAL_RADIUS: i32 = 20;
/// Layout: inactive radius without a background bitmap.
pub const DEFAULT_INACTIVE_RADIUS: i32 = 8;
/// Layout: labels measured with the font are grown by 3 on each side; the title uses the rectangle adjustment (-3, -3, 3, 3).
pub const LABEL_PADDING: i32 = 3;
/// Layout: 4 pixels of border around everything (`4 - min`, `max + 8 - min`).
pub const POPUP_BORDER: i32 = 4;
/// Init: `WCM()->SystemFont(0x68963C4C)` when no font is set.
pub const SYSTEM_FONT_PIE: i32 = 0x6896_3C4C;
/// Init: `WCM()->SystemBMP(0xA8963EE8)` replaces a background that is
/// already set (the test is `!= 0` in the original).
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_wrap)]
pub const SYSTEM_BMP_PIE_BACKGROUND: i32 = 0xA896_3EE8u32 as i32;
/// Init: default colours through `MakeFillColor`.
pub const DEFAULT_LOWLIGHT_RGB: (u8, u8, u8) = (185, 185, 208);
pub const DEFAULT_HIGHLIGHT_RGB: (u8, u8, u8) = (0, 255, 255);
pub const DEFAULT_SELECTED_RGB: (u8, u8, u8) = (255, 255, 255);
pub const DEFAULT_FILL_RGB: (u8, u8, u8) = (118, 118, 118);
/// `DrawFramedLabel`: SetFontColor(colour, 0x8000000) and `DrawTextLine`(…,
/// 0x8000000, 0x8000000, 0, 0).
pub const FONT_COLOR_DEFAULT: u32 = 0x800_0000;
/// `DrawFramedLabel`: text offset inside the frame before the owner draw
/// adjusts it.
pub const LABEL_TEXT_OFFSET: i32 = 3;
/// Angles: PI/4 per direction (0x3F490FDB), 2PI (0x40C90FDB), PI
/// (0x40490FDB) and 3PI (0x4116CBE4) for stacked items.
pub const ANGLE_STEP: f32 = std::f32::consts::FRAC_PI_4;
pub const TWO_PI: f32 = std::f32::consts::TAU;
pub const ANGLE_BELOW: f32 = std::f32::consts::PI;
pub const ANGLE_ABOVE: f32 = 9.424_778_f32;

// ---------------------------------------------------------------------------
// _PieMenuItem
// ---------------------------------------------------------------------------

/// `WinPieMenu::`_`PieMenuItem` (0x48 bytes).
#[derive(Clone)]
pub struct PieMenuItem {
    /// The label, as a string.
    pub text: String,
    /// The button, stored as a window reference with an added reference count.
    pub button: Option<WinRef>,
    pub enabled: bool,
    /// Direction, in radians.
    pub angle: f32,
    /// Label rectangle in window coordinates, after Layout.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PieMenuItem {
    /// _PieMenuItem(const StringInterface&, WinBtnInterface*): enabled, zero geometry.
    pub fn new(text: &str, button: Option<&WinRef>) -> PieMenuItem {
        PieMenuItem {
            text: text.to_string(),
            button: button.cloned(),
            enabled: true,
            angle: 0.0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// WinPieMenuOwnerDraw
// ---------------------------------------------------------------------------

/// `WinPieMenuOwnerDraw` has no implementation in the original game, so the names are
/// descriptive. The slots and arguments match the calls in layout, painting and framed
/// label drawing. The `menu` argument is the menu interface.
#[allow(clippy::too_many_arguments)]
pub trait WinPieMenuOwnerDraw {
    /// Size of item `index`, measured during layout; true means `rect` is valid.
    fn measure_item(&self, menu: &WinPieMenu, index: u32, item: &PieMenuItem, rect: &mut Rect) -> bool;
    /// Size of the title, measured during layout; true means `rect` is valid.
    fn measure_title(&self, menu: &WinPieMenu, title: &str, rect: &mut Rect) -> bool;
    /// Draws item `index`; true skips the default frame.
    /// The original passes the title string here, not the item's.
    fn draw_item(
        &self,
        menu: &WinPieMenu,
        index: u32,
        title: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u32,
        fill: u32,
    ) -> bool;
    /// Text offset of an item, used when drawing its framed label (index >= 0).
    fn item_text_offset(&self, menu: &WinPieMenu, index: i32, item: &PieMenuItem, dx: &mut i32, dy: &mut i32);
    /// Called after an item was drawn.
    fn post_draw_item(
        &self,
        menu: &WinPieMenu,
        index: u32,
        title: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u32,
        fill: u32,
    );
    /// Draws the title; true skips the default frame.
    fn draw_title(&self, menu: &WinPieMenu, title: &str, x: i32, y: i32, w: i32, h: i32, color: u32, fill: u32)
    -> bool;
    /// Text offset of the title, used when drawing its framed label.
    /// The original passes `&items[index]` (a pointer before the vector); there is no item to pass
    /// here.
    fn title_text_offset(&self, menu: &WinPieMenu, dx: &mut i32, dy: &mut i32);
    /// Called after the title was drawn.
    fn post_draw_title(&self, menu: &WinPieMenu, title: &str, x: i32, y: i32, w: i32, h: i32, color: u32, fill: u32);
}

// ---------------------------------------------------------------------------
// WinPieMenuInterface
// ---------------------------------------------------------------------------

/// `WinPieMenuInterface` (IID 447564362), the menu interface; its methods follow the standard
/// query and reference-count methods.
pub trait WinPieMenuInterface {
    fn as_igzwin(&self) -> Option<WinRef>;
    /// `pi()` returns 3.1415927f.
    fn pi(&self) -> f32;
    fn clear(&self);
    fn insert_string(&self, text: &str, button: Option<&WinRef>) -> bool;
    fn set_selection(&self, sel: i32, notify: bool) -> bool;
    fn get_selection(&self) -> i32;
    fn layout(&self) -> bool;
    fn re_layout(&self) -> bool;
    fn get_item_count(&self) -> i32;
    /// Takes x and y in window coordinates.
    fn calc_item(&self, x: i32, y: i32) -> i32;
    fn enable_item(&self, index: i32, enabled: bool);
    /// Returns `distance`.
    fn get_distance(&self) -> f32;
    /// Returns `direction`.
    fn get_direction(&self) -> f32;
    fn get_inactive_radius(&self) -> i32;
    fn set_inactive_radius(&self, r: i32);
    /// Returns `current`.
    fn get_current_item(&self) -> i32;
    fn get_max_radius(&self) -> i32;
    fn set_max_radius(&self, r: i32);
    fn get_auto_cancel(&self) -> i32;
    fn set_auto_cancel(&self, v: i32);
    fn get_popped_up(&self) -> bool;
    fn get_popup_x(&self) -> i32;
    fn get_popup_y(&self) -> i32;
    fn get_popup_down_x(&self) -> i32;
    fn get_popup_down_y(&self) -> i32;
    fn get_popup_center_x(&self) -> i32;
    fn get_popup_center_y(&self) -> i32;
    fn get_cur_item_center_x(&self) -> i32;
    fn get_cur_item_center_y(&self) -> i32;
    fn set_title(&self, title: &str);
    fn get_title(&self) -> String;
    fn set_popup_background_buffer(&self, buf: Option<Rc<dyn BufferInterface>>);
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn get_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn set_lowlight_color(&self, c: u32);
    fn set_highlight_color(&self, c: u32);
    fn set_selected_color(&self, c: u32);
    fn set_lowlight_color_rgb(&self, r: u8, g: u8, b: u8);
    fn set_highlight_color_rgb(&self, r: u8, g: u8, b: u8);
    fn set_selected_color_rgb(&self, r: u8, g: u8, b: u8);
    fn set_first_direction(&self, d: u32);
    fn set_spoke_radius(&self, r: u32);
    fn set_abbreviated(&self, v: u32);
    /// Sets the menu area from its left, top, right and bottom edges.
    fn set_menu_area(&self, l: i32, t: i32, r: i32, b: i32);
    fn popup(&self, x: i32, y: i32, click_mode: i32, end_mode: i32) -> i32;
    fn popup_begin(&self, x: i32, y: i32, click_mode: i32, end_mode: i32) -> bool;
    fn popup_event_loop(&self) -> i32;
    fn popup_end(&self);
    fn begin_popup_window(&self, x: i32, y: i32, click_mode: i32, end_mode: i32);
    fn end_popup_window(&self);
    fn set_radii(&self, radius: i32, diagonal_radius: i32);
    fn end_popup(&self);
    fn end_popup_code(&self, code: i32);
    fn set_owner_draw(&self, od: Option<Rc<dyn WinPieMenuOwnerDraw>>) -> bool;
}
framework::interface_id!(dyn WinPieMenuInterface = IID_IGZWINPIEMENU);

// ---------------------------------------------------------------------------
// WinPieMenu
// ---------------------------------------------------------------------------

/// WinPieMenu (0x240 bytes).
pub struct WinPieMenu {
    st: RefCell<WinPieMenuState>,
    win: Window,
    /// The font, if set.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The background bitmap.
    background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The title string.
    title: RefCell<String>,
    // An int the constructor zeroes and nothing reads.
    /// Optional owner-draw handler, `WinPieMenuOwnerDraw`.
    owner_draw: RefCell<Option<Rc<dyn WinPieMenuOwnerDraw>>>,
    /// A list of `PieMenuItem`.
    items: RefCell<Vec<PieMenuItem>>,
}

/// Plain-data state of [`WinPieMenu`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinPieMenuState {
    /// The index of the current item (-1 = none).
    current: i32,
    /// The item colours (native).
    lowlight_color: u32,
    highlight_color: u32,
    selected_color: u32,
    /// Background position, then its size.
    bg_x: i32,
    bg_y: i32,
    bg_w: i32,
    bg_h: i32,
    /// Title position, then its size.
    title_x: i32,
    title_y: i32,
    title_w: i32,
    title_h: i32,
    /// The press point (parent coordinates).
    popup_down_x: i32,
    popup_down_y: i32,
    /// The centre inside the popup.
    popup_center_x: i32,
    popup_center_y: i32,
    /// The popup origin (parent coordinates).
    popup_x: i32,
    popup_y: i32,
    /// The popup size.
    popup_w: i32,
    popup_h: i32,
    popped_up: bool,
    /// Whether mouse tracking is on. It is turned on by `begin_popup_window`
    /// and cleared by `end_popup`.
    tracking: bool,
    /// Selection behaviour: the next release (or, abbreviated, press) selects;
    /// the third argument of `popup`, set by the first press or by a release inside
    /// the inactive radius.
    click_mode: bool,
    /// Whether the popup was moved to fit the parent: tracking then reads the cursor position
    /// instead of the message coordinates
    repositioned: bool,
    /// Paints the current item with the selected colour (else the highlight colour); Popup's third
    /// argument, cleared by press/release
    show_selected: bool,
    /// Number of directions
    direction_count: i32,
    first_direction: u32,
    inactive_radius: i32,
    /// Distance of the last `CalcItem` point from the press point
    distance: f32,
    /// Its direction (atan2f(dx, -dy))
    direction: f32,
    spoke_radius: u32,
    abbreviated: u32,
    /// Compared as unsigned.
    max_radius: i32,
    auto_cancel: i32,
    /// Popup's fourth argument: non-zero ends the popup on a selection; negative skips closing the
    /// popup window when the popup ends
    end_mode: i32,
    radius: i32,
    diagonal_radius: i32,
    /// Set while the popup's event loop is running; ending the popup posts an end-modal message.
    in_event_loop: bool,
}

impl WinPieMenuState {
    /// Values a freshly constructed `WinPieMenu` starts with.
    fn new() -> Self {
        Self {
            current: -1,
            lowlight_color: 0,
            highlight_color: 0,
            selected_color: 0,
            bg_x: 0,
            bg_y: 0,
            bg_w: 0,
            bg_h: 0,
            title_x: 0,
            title_y: 0,
            title_w: 0,
            title_h: 0,
            popup_down_x: 0,
            popup_down_y: 0,
            popup_center_x: 0,
            popup_center_y: 0,
            popup_x: 0,
            popup_y: 0,
            popup_w: 0,
            popup_h: 0,
            popped_up: false,
            tracking: false,
            click_mode: false,
            repositioned: false,
            show_selected: false,
            direction_count: 0,
            first_direction: 0,
            inactive_radius: 0,
            distance: 0.0,
            direction: 0.0,
            spoke_radius: DEFAULT_SPOKE_RADIUS,
            abbreviated: DEFAULT_ABBREVIATED,
            max_radius: 0,
            auto_cancel: 0,
            end_mode: DEFAULT_END_MODE,
            radius: DEFAULT_RADIUS,
            diagonal_radius: DEFAULT_DIAGONAL_RADIUS,
            in_event_loop: false,
        }
    }
}

impl WinPieMenu {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinPieMenuState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinPieMenuState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

framework::concrete_slot!(WinPieMenu);

impl WinPieMenu {
    /// Creates a pie menu with the default settings.
    pub fn new() -> Rc<WinPieMenu> {
        let menu = Self::new_attached();
        Self::publish_concrete(&menu);
        menu
    }

    fn new_attached() -> Rc<WinPieMenu> {
        win::finish_new(WinPieMenu {
            win: Window::new(),
            st: RefCell::new(WinPieMenuState::new()),
            font: RefCell::new(None),
            background: RefCell::new(None),
            title: RefCell::new(String::new()),
            owner_draw: RefCell::new(None),
            items: RefCell::new(Vec::new()),
        })
    }

    /// The items (copies).
    pub fn items(&self) -> Vec<PieMenuItem> {
        self.items.borrow().clone()
    }
    pub fn item(&self, i: usize) -> Option<PieMenuItem> {
        self.items.borrow().get(i).cloned()
    }
    /// (lowlight, highlight, selected), native.
    pub fn colors(&self) -> (u32, u32, u32) {
        (self.rd(|s| s.lowlight_color), self.rd(|s| s.highlight_color), self.rd(|s| s.selected_color))
    }
    pub fn background(&self) -> Option<Rc<dyn BufferInterface>> {
        self.background.borrow().clone()
    }
    /// Background rectangle as (x, y, w, h).
    pub fn background_rect(&self) -> (i32, i32, i32, i32) {
        (self.rd(|s| s.bg_x), self.rd(|s| s.bg_y), self.rd(|s| s.bg_w), self.rd(|s| s.bg_h))
    }
    /// Title rectangle as (x, y, w, h).
    pub fn title_rect(&self) -> (i32, i32, i32, i32) {
        (self.rd(|s| s.title_x), self.rd(|s| s.title_y), self.rd(|s| s.title_w), self.rd(|s| s.title_h))
    }
    pub fn popup_size(&self) -> (i32, i32) {
        (self.rd(|s| s.popup_w), self.rd(|s| s.popup_h))
    }
    pub fn direction_count(&self) -> i32 {
        self.rd(|s| s.direction_count)
    }
    pub fn first_direction(&self) -> u32 {
        self.rd(|s| s.first_direction)
    }
    pub fn spoke_radius(&self) -> u32 {
        self.rd(|s| s.spoke_radius)
    }
    pub fn abbreviated(&self) -> u32 {
        self.rd(|s| s.abbreviated)
    }
    pub fn radii(&self) -> (i32, i32) {
        (self.rd(|s| s.radius), self.rd(|s| s.diagonal_radius))
    }
    pub fn end_mode(&self) -> i32 {
        self.rd(|s| s.end_mode)
    }
    pub fn is_tracking(&self) -> bool {
        self.rd(|s| s.tracking)
    }
    pub fn is_click_mode(&self) -> bool {
        self.rd(|s| s.click_mode)
    }
    pub fn is_repositioned(&self) -> bool {
        self.rd(|s| s.repositioned)
    }
    pub fn shows_selected(&self) -> bool {
        self.rd(|s| s.show_selected)
    }
    pub fn in_event_loop(&self) -> bool {
        self.rd(|s| s.in_event_loop)
    }
    pub fn owner_draw(&self) -> Option<Rc<dyn WinPieMenuOwnerDraw>> {
        self.owner_draw.borrow().clone()
    }

    fn handle(&self) -> u64 {
        self.win.handle()
    }

    /// `SendMsg(notificationTarget, 3, code, p2, 0)` when there is a target.
    fn notify(&self, code: u32, p2: u64) {
        if let Some(nt) = self.win.notification_target() {
            self.send_msg5(&nt, msg::COMMAND, u64::from(code), p2, 0);
        }
    }

    fn item_count(&self) -> i32 {
        self.items.borrow().len().trunc::<i32>()
    }

    /// Draws the label frame (colour, x, y, w, h): `set_color`, the inner fill (inset 2) and two
    /// rings of edge strips that round the corners (inset 1 then 3 along the edges, one pixel out
    /// each ring). Coordinates are offset by the origin of the area to draw to. The return value is
    /// whatever the last call returned.
    pub fn draw_label_frame(&self, color: u32, x: i32, y: i32, w: i32, h: i32) -> u32 {
        let Some(dc) = self.win.draw_context_ref() else { return 0 };
        dc.set_color(color);
        let atd = self.get_area_to_draw_to();
        let (ox, oy) = (atd.left, atd.top);
        dc.fill(&Rect::new(ox + x + 2, oy + y + 2, ox + (x + w) - 2, oy + (y + h) - 2));
        let mut k = 0i32;
        let mut h1 = h - 1;
        let mut h2 = h - 2;
        let mut w1 = w - 1;
        let mut w2 = w - 2;
        loop {
            let d = if k == 0 {
                1
            } else if k == -1 {
                3
            } else {
                0
            };
            let l = x + 2 + d;
            let r = x + w - 2 - d;
            // top edge
            dc.fill(&Rect::new(ox + l, oy + y + k + 1, ox + r, oy + y + k + 2));
            // bottom edge
            dc.fill(&Rect::new(ox + l, oy + y + h2, ox + r, oy + y + h1));
            let t = y + 2 + d;
            let b = y + h - 2 - d;
            // left edge
            dc.fill(&Rect::new(ox + x + k + 1, oy + t, ox + x + k + 2, oy + b));
            // right edge
            dc.fill(&Rect::new(ox + x + w2, oy + t, ox + x + w1, oy + b));
            k -= 1;
            h1 += 1;
            h2 += 1;
            w1 += 1;
            w2 += 1;
            if k == -2 {
                break;
            }
        }
        0
    }

    /// Draws a framed label (text, index, len, font, colour, frameColour, x, y, w, h): the frame in
    /// `frame_color`, then the text at (3, 3) (owner draw may move it) in `color`, restoring the
    /// font colour.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_framed_label(
        &self,
        text: &[u8],
        index: i32,
        font: Option<&Rc<dyn FontInterface>>,
        color: u32,
        frame_color: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) {
        self.draw_label_frame(frame_color, x, y, w, h);
        // The original calls the font without a null check.
        let Some(font) = font else { return };
        let old = font.get_font_color();
        font.set_font_color(color, FONT_COLOR_DEFAULT);
        let mut dx = LABEL_TEXT_OFFSET;
        let mut dy = LABEL_TEXT_OFFSET;
        let od = self.owner_draw.borrow().clone();
        if let Some(od) = od {
            if index >= 0 {
                let item = self.items.borrow().get(index.wrap::<usize>()).cloned();
                if let Some(item) = item {
                    od.item_text_offset(self, index, &item, &mut dx, &mut dy);
                }
            } else {
                od.title_text_offset(self, &mut dx, &mut dy);
            }
        }
        let atd = self.get_area_to_draw_to();
        if let Some(target) = self.get_buffer_to_draw_to() {
            font.draw_text_line(
                &target,
                x + dx + atd.left,
                y + dy + atd.top,
                text,
                FONT_COLOR_DEFAULT,
                FONT_COLOR_DEFAULT,
                None,
                None,
            );
        }
        font.set_font_color(old, FONT_COLOR_DEFAULT);
    }
}

impl WinPieMenuInterface for WinPieMenu {
    /// Returns this menu as a window reference.
    fn as_igzwin(&self) -> Option<WinRef> {
        self.win.this()
    }

    fn pi(&self) -> f32 {
        std::f32::consts::PI
    }

    /// Removes all items and clears the selection.
    fn clear(&self) {
        let old = std::mem::take(&mut *self.items.borrow_mut());
        drop(old);
        self.upd(|s| s.current = -1);
    }

    /// Appends an enabled item.
    fn insert_string(&self, text: &str, button: Option<&WinRef>) -> bool {
        self.items.borrow_mut().push(PieMenuItem::new(text, button));
        true
    }

    /// Clamps an index other than -1 into the item range and stores it, then notifies `PIE_NOTIFY_SELECTION_CHANGED`.
    /// With `notify` it sends `PIE_NOTIFY_ITEM_SELECTED` or `PIE_NOTIFY_CANCELLED`, and when the end mode is non-zero also calls `EndPopup()`; without `notify` it invalidates the window.
    fn set_selection(&self, sel: i32, notify: bool) -> bool {
        let mut sel = sel;
        if sel != -1 {
            let n = self.item_count();
            if sel < 0 || n <= sel {
                let clamped = if sel >= 0 { sel } else { 0 };
                sel = if clamped < n { clamped } else { n - 1 };
            }
        }
        if sel != self.rd(|s| s.current) {
            self.upd(|s| s.current = sel);
        }
        self.notify(PIE_NOTIFY_SELECTION_CHANGED, self.handle());
        if !notify {
            self.invalidate_self();
            return true;
        }
        if self.win.notification_target().is_some() {
            if self.rd(|s| s.current) == -1 {
                self.notify(PIE_NOTIFY_CANCELLED, self.handle());
            } else {
                self.notify(PIE_NOTIFY_ITEM_SELECTED, self.handle());
            }
        }
        if self.rd(|s| s.end_mode) != 0 {
            self.end_popup();
        }
        true
    }

    fn get_selection(&self) -> i32 {
        self.rd(|s| s.current)
    }

    /// Computes the item layout.
    fn layout(&self) -> bool {
        WinInterface::init(self);
        self.upd(|s| s.bg_w = 0);
        self.upd(|s| s.bg_h = 0);
        let bg = self.background.borrow().clone();
        let (bw, bh) = match bg.as_ref() {
            Some(b) => {
                {
                    let v = b.width().cast_signed();
                    self.upd(|s| s.bg_w = v);
                };
                let h = b.height().cast_signed();
                self.upd(|s| s.bg_h = h);
                (self.rd(|s| s.bg_w), h)
            }
            None => (0, 0),
        };
        let bx = -(bw / 2);
        self.upd(|s| s.bg_x = bx);
        let by = -(bh / 2);
        self.upd(|s| s.bg_y = by);
        if self.rd(|s| s.inactive_radius) == 0 {
            let r = if bg.is_some() {
                let m = if bw < bh { bh } else { bw };
                let v = m / 2;
                if v > 0 { v } else { 1 }
            } else {
                DEFAULT_INACTIVE_RADIUS
            };
            self.upd(|s| s.inactive_radius = r);
        }
        let spoke = self.rd(|s| s.spoke_radius).cast_signed();
        let mut min_x = bx - spoke;
        let mut max_x = bw + bx + spoke;
        let mut min_y = by - spoke;
        let mut max_y = bh + by + spoke;

        // l72: the rect every measurement uses (never reset in between).
        let mut l72 = Rect::default();
        let title = self.title.borrow().clone();
        let od = self.owner_draw.borrow().clone();
        let font = self.font.borrow().clone();
        let measured = od.as_ref().is_some_and(|od| od.measure_title(self, &title, &mut l72));
        if !measured {
            // The original calls the font without a null check.
            if let Some(f) = font.as_ref() {
                f.text_area(title.as_bytes(), &mut l72);
            }
            l72 = Rect::new(
                l72.left - LABEL_PADDING,
                l72.top - LABEL_PADDING,
                l72.right + LABEL_PADDING,
                l72.bottom + LABEL_PADDING,
            );
        }
        let tw = l72.right - l72.left;
        let th = l72.bottom - l72.top;
        self.upd(|s| s.title_w = tw);
        self.upd(|s| s.title_h = th);
        let tx = -(tw / 2);
        let tx2 = tw - tw / 2;
        self.upd(|s| s.title_x = tx);
        let ty = -(th / 2);
        let ty2 = th - th / 2;
        self.upd(|s| s.title_y = ty);
        if tx <= min_x {
            min_x = tx;
        }
        if ty <= min_y {
            min_y = ty;
        }
        if tx2 >= max_x {
            max_x = tx2;
        }
        if ty2 >= max_y {
            max_y = ty2;
        }
        let count = self.items.borrow().len();
        let dirs = if count <= 8 { DIRECTION_TABLE[count] } else { MAX_DIRECTIONS };
        self.upd(|s| s.direction_count = dirs);
        if count != 0 {
            let r1 = self.rd(|s| s.radius);
            let r2 = self.rd(|s| s.diagonal_radius);
            let mut i: usize = 0;
            loop {
                let item = match self.items.borrow().get(i) {
                    Some(it) => it.clone(),
                    None => break,
                };
                if let Some(btn) = item.button.as_ref() {
                    l72.left = 0;
                    l72.top = 0;
                    l72.right = btn.get_w();
                    l72.bottom = btn.get_h();
                } else {
                    let measured =
                        od.as_ref().is_some_and(|od| od.measure_item(self, i.trunc::<u32>(), &item, &mut l72));
                    if !measured {
                        if let Some(f) = font.as_ref() {
                            f.text_area(item.text.as_bytes(), &mut l72);
                        }
                        l72.left -= LABEL_PADDING;
                        l72.right += LABEL_PADDING;
                        l72.top -= LABEL_PADDING;
                        l72.bottom += LABEL_PADDING;
                    }
                }
                let iw = l72.right - l72.left;
                let ih = l72.bottom - l72.top;
                let (x, y, angle);
                let iu = i.trunc::<u32>();
                if iu < dirs.cast_unsigned() {
                    let step = match dirs {
                        8 => iu,
                        4 => iu << 1,
                        2 => iu.wrapping_mul(4),
                        _ => 0,
                    };
                    let d = step.wrapping_add(self.rd(|s| s.first_direction));
                    let mut a = (2 - (d & 7).cast_signed()).to_f32_lossy() * ANGLE_STEP;
                    while 0.0 > a {
                        a += TWO_PI;
                    }
                    angle = a;
                    match ((d & 7) as u8).wrapping_sub(1) {
                        0 => {
                            x = r2;
                            y = -(r2 + ih);
                        }
                        1 => {
                            x = r1;
                            y = -(ih / 2);
                        }
                        2 => {
                            x = r2;
                            y = r2;
                        }
                        3 => {
                            x = -(iw / 2);
                            y = r1;
                        }
                        4 => {
                            x = -(r2 + iw);
                            y = r2;
                        }
                        5 => {
                            x = -(r1 + iw);
                            y = -(ih / 2);
                        }
                        6 => {
                            x = -r2 - iw;
                            y = -r2 - ih;
                        }
                        _ => {
                            x = -(iw / 2);
                            y = -(r1 + ih);
                        }
                    }
                } else {
                    // Items past the directions stack above (even) / below
                    // (odd): the first ones are placed against the item at
                    // index firstDirection & 7 / (firstDirection + 4) & 7,
                    // later ones against the item two before.
                    let k = iu.wrapping_sub(dirs.cast_unsigned());
                    let fd = self.rd(|s| s.first_direction);
                    if k & 1 == 0 {
                        let idx = if k == 0 { (fd & 7).cast_signed() } else { i.trunc::<i32>() - 2 };
                        let ref_y = self.items.borrow().get(idx.wrap::<usize>()).map_or(0, |it| it.y);
                        y = ref_y - ih;
                        angle = ANGLE_ABOVE;
                    } else {
                        let idx = if k == 1 { (fd.wrapping_add(4) & 7).cast_signed() } else { i.trunc::<i32>() - 2 };
                        let (ry, rh) = self.items.borrow().get(idx.wrap::<usize>()).map_or((0, 0), |it| (it.y, it.h));
                        y = rh + ry;
                        angle = ANGLE_BELOW;
                    }
                    x = -(iw / 2);
                }
                if let Some(it) = self.items.borrow_mut().get_mut(i) {
                    it.x = x;
                    it.y = y;
                    it.w = iw;
                    it.h = ih;
                    it.angle = angle;
                }
                if x <= min_x {
                    min_x = x;
                }
                if y <= min_y {
                    min_y = y;
                }
                if x + iw >= max_x {
                    max_x = x + iw;
                }
                if y + ih >= max_y {
                    max_y = y + ih;
                }
                i += 1;
                if self.items.borrow().len() <= i {
                    break;
                }
            }
        }
        let cx = POPUP_BORDER - min_x;
        self.upd(|s| s.popup_center_x = cx);
        let cy = POPUP_BORDER - min_y;
        self.upd(|s| s.popup_center_y = cy);
        {
            let v = max_x + 2 * POPUP_BORDER - min_x;
            self.upd(|s| s.popup_w = v);
        };
        {
            let v = max_y + 2 * POPUP_BORDER - min_y;
            self.upd(|s| s.popup_h = v);
        };
        {
            let v = self.rd(|s| s.bg_x) + cx;
            self.upd(|s| s.bg_x = v);
        };
        {
            let v = self.rd(|s| s.bg_y) + cy;
            self.upd(|s| s.bg_y = v);
        };
        {
            let v = self.rd(|s| s.title_x) + cx;
            self.upd(|s| s.title_x = v);
        };
        {
            let v = self.rd(|s| s.title_y) + cy;
            self.upd(|s| s.title_y = v);
        };
        let n = self.items.borrow().len();
        for i in 0..n {
            let (ox, oy) = (self.rd(|s| s.popup_center_x), self.rd(|s| s.popup_center_y));
            if let Some(it) = self.items.borrow_mut().get_mut(i) {
                it.x += ox;
                it.y += oy;
            }
        }
        self.invalidate_self();
        true
    }

    /// Lays out the items, then positions the window so its centre is at the press point.
    fn re_layout(&self) -> bool {
        let r = self.layout();
        let x = self.rd(|s| s.popup_down_x) - self.rd(|s| s.popup_center_x);
        self.upd(|s| s.popup_x = x);
        let y = self.rd(|s| s.popup_down_y) - self.rd(|s| s.popup_center_y);
        self.upd(|s| s.popup_y = y);
        self.set_area(x, y, self.rd(|s| s.popup_w) + x, self.rd(|s| s.popup_h) + y);
        r
    }

    fn get_item_count(&self) -> i32 {
        self.item_count()
    }

    /// Stores the distance and direction of (x, y) from the press point. An enabled item whose rectangle contains the point wins; otherwise the direction selects the sector.
    /// No item is chosen inside the inactive radius or beyond a non-zero max radius, and a disabled item yields -1.
    fn calc_item(&self, x: i32, y: i32) -> i32 {
        let count = self.item_count();
        if count == 0 {
            return -1;
        }
        let dx = self.rd(|s| s.popup_x).wrapping_add(x).wrapping_sub(self.rd(|s| s.popup_down_x));
        let dy = self.rd(|s| s.popup_y).wrapping_add(y).wrapping_sub(self.rd(|s| s.popup_down_y));
        let dist = (dx.wrapping_mul(dx).wrapping_add(dy.wrapping_mul(dy)).to_f32_lossy()).sqrt();
        self.upd(|s| s.distance = dist);
        if 1.0 > dist {
            return -1;
        }
        // Angle is atan2f((float)dx, (float)-dy) in single precision: 0 straight up, clockwise positive.
        let angle = framework::x86_libm::atan2f(dx.to_f32_lossy(), dy.wrapping_neg().to_f32_lossy());
        self.upd(|s| s.direction = angle);
        {
            let items = self.items.borrow();
            for (i, it) in items.iter().enumerate().take(count.max(0).wrap::<usize>()) {
                if it.enabled && it.x <= x && it.x + it.w > x && it.y <= y && it.y + it.h > y {
                    return i.trunc::<i32>();
                }
            }
        }
        if self.rd(|s| s.inactive_radius).to_f32_lossy() >= dist {
            self.upd(|s| s.direction = 0.0);
            return -1;
        }
        let max_r = self.rd(|s| s.max_radius).cast_unsigned();
        if max_r != 0 && dist > max_r.to_f32_lossy() {
            return -1;
        }
        let spokes = self.rd(|s| s.direction_count).to_f32_lossy();
        let scale = spokes / TWO_PI;
        let mut v = (angle + self.rd(|s| s.first_direction).cast_signed().to_f32_lossy() * -ANGLE_STEP) * scale + 0.5;
        while v >= spokes {
            v -= spokes;
        }
        while 0.0 > v {
            v += spokes;
        }
        let idx = v.trunc_sat::<i32>();
        if idx == -1 || idx >= count {
            return -1;
        }
        let enabled = self.items.borrow().get(idx.wrap::<usize>()).is_some_and(|it| it.enabled);
        if enabled { idx } else { -1 }
    }

    /// Enables or disables the item at `index`; out-of-range indices are ignored.
    fn enable_item(&self, index: i32, enabled: bool) {
        if index < 0 || self.item_count() <= index {
            return;
        }
        if let Some(it) = self.items.borrow_mut().get_mut(index.wrap::<usize>()) {
            it.enabled = enabled;
        }
    }

    fn get_distance(&self) -> f32 {
        self.rd(|s| s.distance)
    }
    fn get_direction(&self) -> f32 {
        self.rd(|s| s.direction)
    }
    fn get_inactive_radius(&self) -> i32 {
        self.rd(|s| s.inactive_radius)
    }
    fn set_inactive_radius(&self, r: i32) {
        self.upd(|s| s.inactive_radius = r);
    }
    fn get_current_item(&self) -> i32 {
        self.rd(|s| s.current)
    }
    fn get_max_radius(&self) -> i32 {
        self.rd(|s| s.max_radius)
    }
    fn set_max_radius(&self, r: i32) {
        self.upd(|s| s.max_radius = r);
    }
    fn get_auto_cancel(&self) -> i32 {
        self.rd(|s| s.auto_cancel)
    }
    fn set_auto_cancel(&self, v: i32) {
        self.upd(|s| s.auto_cancel = v);
    }
    fn get_popped_up(&self) -> bool {
        self.rd(|s| s.popped_up)
    }
    fn get_popup_x(&self) -> i32 {
        self.rd(|s| s.popup_x)
    }
    fn get_popup_y(&self) -> i32 {
        self.rd(|s| s.popup_y)
    }
    fn get_popup_down_x(&self) -> i32 {
        self.rd(|s| s.popup_down_x)
    }
    fn get_popup_down_y(&self) -> i32 {
        self.rd(|s| s.popup_down_y)
    }
    fn get_popup_center_x(&self) -> i32 {
        self.rd(|s| s.popup_center_x)
    }
    fn get_popup_center_y(&self) -> i32 {
        self.rd(|s| s.popup_center_y)
    }

    /// Horizontal centre of the current item (x + w / 2); 0 without items or selection.
    /// A selection beyond the item list also gives 0 rather than reading out of bounds.
    fn get_cur_item_center_x(&self) -> i32 {
        let cur = self.rd(|s| s.current);
        let items = self.items.borrow();
        if items.is_empty() || cur < 0 {
            return 0;
        }
        items.get(cur.wrap::<usize>()).map_or(0, |it| it.w / 2 + it.x)
    }

    /// Vertical centre of the current item (y + h / 2).
    fn get_cur_item_center_y(&self) -> i32 {
        let cur = self.rd(|s| s.current);
        let items = self.items.borrow();
        if items.is_empty() || cur < 0 {
            return 0;
        }
        items.get(cur.wrap::<usize>()).map_or(0, |it| it.h / 2 + it.y)
    }

    /// Stores the title text.
    fn set_title(&self, title: &str) {
        *self.title.borrow_mut() = title.to_string();
    }

    /// Returns a copy of the title.
    fn get_title(&self) -> String {
        self.title.borrow().clone()
    }

    fn set_popup_background_buffer(&self, buf: Option<Rc<dyn BufferInterface>>) {
        let same = match (&*self.background.borrow(), &buf) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.background.borrow_mut(), buf);
        drop(old);
    }

    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
    }

    fn get_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }

    fn set_lowlight_color(&self, c: u32) {
        self.upd(|s| s.lowlight_color = c);
    }
    fn set_highlight_color(&self, c: u32) {
        self.upd(|s| s.highlight_color = c);
    }
    fn set_selected_color(&self, c: u32) {
        self.upd(|s| s.selected_color = c);
    }
    fn set_lowlight_color_rgb(&self, r: u8, g: u8, b: u8) {
        let c = self.make_fill_color(r, g, b);
        self.upd(|s| s.lowlight_color = c);
    }
    fn set_highlight_color_rgb(&self, r: u8, g: u8, b: u8) {
        let c = self.make_fill_color(r, g, b);
        self.upd(|s| s.highlight_color = c);
    }
    fn set_selected_color_rgb(&self, r: u8, g: u8, b: u8) {
        let c = self.make_fill_color(r, g, b);
        self.upd(|s| s.selected_color = c);
    }
    fn set_first_direction(&self, d: u32) {
        self.upd(|s| s.first_direction = d);
    }
    fn set_spoke_radius(&self, r: u32) {
        self.upd(|s| s.spoke_radius = r);
    }
    fn set_abbreviated(&self, v: u32) {
        self.upd(|s| s.abbreviated = v);
    }
    fn set_menu_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.set_area(l, t, r, b);
    }

    /// Shows the menu at the point: begins the popup, runs the modal event loop, then ends the popup.
    /// Returns the event loop's result, the code passed to `EndPopup`.
    fn popup(&self, x: i32, y: i32, click_mode: i32, end_mode: i32) -> i32 {
        self.popup_begin(x, y, click_mode, end_mode);
        let r = self.popup_event_loop();
        self.popup_end();
        r
    }

    /// Takes the mouse capture from whichever window holds it, begins the popup window, then sets the current selection without notifying.
    fn popup_begin(&self, x: i32, y: i32, click_mode: i32, end_mode: i32) -> bool {
        self.upd(|s| s.in_event_loop = false);
        if let Some(wm) = self.win.wm() {
            if let Some(cap) = wm.get_capture() {
                wm.release_capture(Some(&cap));
            }
            if let Some(me) = self.win.this() {
                wm.set_capture(Some(&me));
            }
        }
        self.begin_popup_window(x, y, click_mode, end_mode);
        self.set_selection(self.rd(|s| s.current), false)
    }

    /// Runs the window manager's modal loop on this menu; the code from `EndPopup`'s `EndModal` is the result.
    fn popup_event_loop(&self) -> i32 {
        self.upd(|s| s.in_event_loop = true);
        match (self.win.wm(), self.win.this()) {
            (Some(wm), Some(me)) => wm.do_modal_win(&me).cast_signed(),
            _ => ids::MODAL_FAILED.cast_signed(),
        }
    }

    /// Ends the popup window, unless the end mode is negative.
    fn popup_end(&self) {
        if self.rd(|s| s.end_mode) < 0 {
            return;
        }
        self.end_popup_window();
    }

    /// Lays out the menu around (x, y) in the parent, shows it, and moves it inside the parent; if it had to move, the press point moves with it and `repositioned` is set.
    /// Adds the item buttons to the parent, clears the selection and tracks the cursor position.
    fn begin_popup_window(&self, x: i32, y: i32, click_mode: i32, end_mode: i32) {
        self.upd(|s| s.popped_up = true);
        self.upd(|s| s.tracking = true);
        self.upd(|s| s.popup_down_x = x);
        self.upd(|s| s.popup_down_y = y);
        {
            let v = click_mode != 0;
            self.upd(|s| s.click_mode = v);
        };
        self.upd(|s| s.end_mode = end_mode);
        self.upd(|s| s.repositioned = false);
        {
            let v = click_mode != 0;
            self.upd(|s| s.show_selected = v);
        };
        self.layout();
        self.set_flag(VISIBLE, true);
        // The original calls the parent without a null check; without one
        // the bounds are 0 here.
        let parent = self.get_parent_win();
        let pw = parent.as_ref().map_or(0, |p| p.get_w());
        let ph = parent.as_ref().map_or(0, |p| p.get_h());
        let cx = self.rd(|s| s.popup_center_x);
        let cy = self.rd(|s| s.popup_center_y);
        let mut px = self.rd(|s| s.popup_down_x) - cx;
        self.upd(|s| s.popup_x = px);
        let mut py = self.rd(|s| s.popup_down_y) - cy;
        self.upd(|s| s.popup_y = py);
        if px < 0 {
            px = 0;
            self.upd(|s| s.popup_x = px);
            self.upd(|s| s.repositioned = true);
        } else if self.rd(|s| s.popup_w) + px >= pw {
            px = pw - self.rd(|s| s.popup_w);
            self.upd(|s| s.popup_x = px);
            self.upd(|s| s.repositioned = true);
        }
        let h = self.rd(|s| s.popup_h);
        let mut moved = false;
        if py < 0 {
            py = 0;
            self.upd(|s| s.popup_y = py);
            self.upd(|s| s.repositioned = true);
            moved = true;
        } else if h + py >= ph {
            py = ph - h;
            self.upd(|s| s.popup_y = py);
            self.upd(|s| s.repositioned = true);
            moved = true;
        } else if self.rd(|s| s.repositioned) {
            moved = true;
        }
        if moved {
            {
                let v = cx + px;
                self.upd(|s| s.popup_down_x = v);
            };
            {
                let v = cy + py;
                self.upd(|s| s.popup_down_y = v);
            };
        }
        self.set_area(px, py, self.rd(|s| s.popup_w) + px, h + py);
        let n = self.items.borrow().len();
        let mut i = 0usize;
        while i < n {
            let item = self.items.borrow().get(i).cloned();
            if let Some(item) = item
                && let Some(btn) = item.button.as_ref()
            {
                let bx = item.x + self.rd(|s| s.popup_x);
                let by = item.y + self.rd(|s| s.popup_y);
                let r = btn.get_w() + bx;
                let b = btn.get_h() + by;
                btn.set_area(bx, by, r, b);
                btn.set_flag(ENABLED, item.enabled);
                if let Some(p) = parent.as_ref() {
                    p.child_add(btn);
                }
            }
            i += 1;
        }
        self.upd(|s| s.current = -1);
        let (mut mx, mut my) = self.win.wm().map_or((0, 0), |m| m.get_cursor_screen_position());
        mx -= self.rd(|s| s.popup_x);
        my -= self.rd(|s| s.popup_y);
        self.on_mouse_move(mx, my, 0);
    }

    /// Removes the item buttons from the parent; the window stays visible and keeps the capture.
    fn end_popup_window(&self) {
        let parent = self.get_parent_win();
        let buttons: Vec<WinRef> = self.items.borrow().iter().filter_map(|it| it.button.clone()).collect();
        for b in buttons {
            if let Some(p) = parent.as_ref() {
                p.child_remove(&b);
            }
        }
        self.upd(|s| s.popped_up = false);
    }

    fn set_radii(&self, radius: i32, diagonal_radius: i32) {
        self.upd(|s| s.radius = radius);
        self.upd(|s| s.diagonal_radius = diagonal_radius);
    }

    /// Ends the popup with the current item as the result.
    fn end_popup(&self) {
        self.end_popup_code(self.rd(|s| s.current));
    }

    /// Inside the modal loop, posts an `EndModal` message carrying the code and clears two state flags; otherwise ends the popup directly.
    fn end_popup_code(&self, code: i32) {
        if !self.rd(|s| s.in_event_loop) {
            self.popup_end();
            return;
        }
        if let Some(wm) = self.win.wm() {
            wm.win_msg_post(msg::END_MODAL, self.handle(), i64::from(code).cast_unsigned());
        }
        self.upd(|s| s.popped_up = false);
        self.upd(|s| s.tracking = false);
    }

    fn set_owner_draw(&self, od: Option<Rc<dyn WinPieMenuOwnerDraw>>) -> bool {
        let old = std::mem::replace(&mut *self.owner_draw.borrow_mut(), od);
        drop(old);
        true
    }
}

/// The class itself as a face keyed by its CLSID (the C pattern (3) of docs/ARCHITECTURE.md
/// "Type-safe seams"; a port-only face, the original's interface lookup does not answer a CLSID),
/// for the callers that keep the `Rc` of the concrete object.
impl framework::object::InterfaceId for WinPieMenu {
    const IID: u32 = crate::ids::CLSID_GZWIN_PIE_MENU;
}
framework::role_slot!(WinPieMenu);

impl WinInterface for WinPieMenu {
    // Interfaces are checked in this order: the pie-menu face first, then the base window's.
    crate::win_interface_ids! { WinPieMenu { dyn WinPieMenuInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::PieMenu(self))
    }
    crate::impl_win_plumbing!(win);

    /// On first initialisation, sets flag 0, uses the system font if none is set, applies the default colours, and uses the system background bitmap in place of a background already set; then initialises the base window.
    fn init(&self) -> bool {
        if !self.get_flag(INITIALIZED) {
            let wcm = services::wcm();
            self.set_flag(0, true);
            if self.font.borrow().is_none()
                && let Some(w) = wcm.as_ref()
            {
                let f = w.system_font(SYSTEM_FONT_PIE);
                WinPieMenuInterface::set_font(self, f);
            }
            if self.rd(|s| s.lowlight_color) == 0 {
                let (r, g, b) = DEFAULT_LOWLIGHT_RGB;
                let c = self.make_fill_color(r, g, b);
                self.upd(|s| s.lowlight_color = c);
            }
            if self.rd(|s| s.highlight_color) == 0 {
                let (r, g, b) = DEFAULT_HIGHLIGHT_RGB;
                let c = self.make_fill_color(r, g, b);
                self.upd(|s| s.highlight_color = c);
            }
            if self.rd(|s| s.selected_color) == 0 {
                let (r, g, b) = DEFAULT_SELECTED_RGB;
                let c = self.make_fill_color(r, g, b);
                self.upd(|s| s.selected_color = c);
            }
            if self.get_fill_color_rgb() == 0 {
                let (r, g, b) = DEFAULT_FILL_RGB;
                let c = self.make_fill_color(r, g, b);
                self.set_fill_color_native(c);
            }
            if self.background.borrow().is_some() {
                // The original reads the control manager without a null
                // check here.
                if let Some(w) = wcm.as_ref() {
                    let b = w.system_bmp(SYSTEM_BMP_PIE_BACKGROUND);
                    let same = match (&*self.background.borrow(), &b) {
                        (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                        (None, None) => true,
                        _ => false,
                    };
                    if !same {
                        let old = std::mem::replace(&mut *self.background.borrow_mut(), b);
                        drop(old);
                    }
                }
            }
        }
        base::init(self)
    }

    /// Releases the background and font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        let b = self.background.borrow_mut().take();
        drop(b);
        let f = self.font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }

    /// Sets the area using the base window's behaviour.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(self, l, t, r, b);
    }

    /// Paints the background bitmap, then the title (via owner draw, or a framed label in the selected colour), then each enabled item without a button (via owner draw, or framed labels: the current one highlighted or selected, the others lowlighted).
    /// Finally invalidates every item button.
    fn on_paint(&self) -> bool {
        let atd = self.get_area_to_draw_to();
        let bg = self.background.borrow().clone();
        if let Some(bg) = bg {
            let (x, y) = (self.rd(|s| s.bg_x), self.rd(|s| s.bg_y));
            let r = self.rd(|s| s.bg_w) + x;
            let b = self.rd(|s| s.bg_h) + y;
            let src = bg.get_buffer_area();
            let dst = Rect::new(x + atd.left, y + atd.top, r + atd.left, b + atd.top);
            if let Some(dc) = self.win.draw_context_ref() {
                dc.blt(&bg, &src, &dst);
            }
        }
        let title = self.title.borrow().clone();
        let (tx, ty, tw, th) = self.title_rect();
        let od = self.owner_draw.borrow().clone();
        let drawn = match od.as_ref() {
            Some(od) => {
                let fill = self.get_fill_color_native();
                od.draw_title(self, &title, tx, ty, tw, th, self.rd(|s| s.selected_color), fill)
            }
            None => false,
        };
        if !drawn && !title.is_empty() {
            let font = self.font.borrow().clone();
            let frame = self.get_fill_color_rgb();
            self.draw_framed_label(
                title.as_bytes(),
                -1,
                font.as_ref(),
                self.rd(|s| s.selected_color),
                frame,
                tx,
                ty,
                tw,
                th,
            );
        }
        let od = self.owner_draw.borrow().clone();
        if let Some(od) = od.as_ref() {
            let fill = self.get_fill_color_native();
            od.post_draw_title(self, &title, tx, ty, tw, th, self.rd(|s| s.selected_color), fill);
        }
        let mut i = 0usize;
        while i < self.items.borrow().len() {
            let item = self.items.borrow()[i].clone();
            if item.button.is_none() && item.enabled {
                let color = if i as u64 == u64::from(self.rd(|s| s.current).cast_unsigned()) {
                    if self.rd(|s| s.show_selected) {
                        self.rd(|s| s.selected_color)
                    } else {
                        self.rd(|s| s.highlight_color)
                    }
                } else {
                    self.rd(|s| s.lowlight_color)
                };
                let od = self.owner_draw.borrow().clone();
                let drawn = match od.as_ref() {
                    Some(od) => {
                        let fill = self.get_fill_color_native();
                        od.draw_item(self, i.trunc::<u32>(), &title, item.x, item.y, item.w, item.h, color, fill)
                    }
                    None => false,
                };
                if !drawn {
                    let it = self.items.borrow().get(i).cloned().unwrap_or_else(|| item.clone());
                    let font = self.font.borrow().clone();
                    let frame = self.get_fill_color_rgb();
                    self.draw_framed_label(
                        it.text.as_bytes(),
                        i.trunc::<i32>(),
                        font.as_ref(),
                        color,
                        frame,
                        it.x,
                        it.y,
                        it.w,
                        it.h,
                    );
                }
                let od = self.owner_draw.borrow().clone();
                if let Some(od) = od.as_ref() {
                    let it = self.items.borrow().get(i).cloned().unwrap_or(item);
                    let fill = self.get_fill_color_native();
                    od.post_draw_item(self, i.trunc::<u32>(), &title, it.x, it.y, it.w, it.h, color, fill);
                }
            }
            i += 1;
        }
        let buttons: Vec<WinRef> = self.items.borrow().iter().filter_map(|it| it.button.clone()).collect();
        for b in buttons {
            b.invalidate_self();
        }
        true
    }

    /// Sends the character notification, then passes the character to the base window's handler.
    fn on_character(&self, ch: i8) -> bool {
        self.notify(PIE_NOTIFY_CHARACTER, u64::from(i32::from(ch).cast_unsigned()));
        false
    }

    /// ESC clears the selection, sends `PIE_NOTIFY_CANCELLED` with key code 27 as its parameter and ends the popup, returning true.
    /// Other keys send `PIE_NOTIFY_KEY_DOWN` and return false.
    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        if key != vk::ESCAPE {
            self.notify(PIE_NOTIFY_KEY_DOWN, u64::from(key));
            return false;
        }
        self.upd(|s| s.current = -1);
        self.notify(PIE_NOTIFY_CANCELLED, u64::from(vk::ESCAPE));
        self.end_popup();
        true
    }

    /// In click mode with abbreviated mode on, a press acts as a release; otherwise it tracks the mouse and turns click mode on.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        self.upd(|s| s.show_selected = false);
        if self.rd(|s| s.click_mode) && self.rd(|s| s.abbreviated) != 0 {
            self.on_mouse_up_l(x, y, flags);
            return true;
        }
        self.on_mouse_move(x, y, flags);
        self.upd(|s| s.click_mode = true);
        true
    }

    /// Tracks the mouse, then, while tracking, selects in click mode or after a drag out of the inactive radius (unless the popup was repositioned).
    /// A release that does neither turns click mode on.
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        self.upd(|s| s.show_selected = false);
        self.on_mouse_move(x, y, flags);
        if self.rd(|s| s.tracking) {
            if self.rd(|s| s.click_mode)
                || (!self.rd(|s| s.repositioned)
                    && self.rd(|s| s.distance) > self.rd(|s| s.inactive_radius).to_f32_lossy())
            {
                self.set_selection(self.rd(|s| s.current), true);
            } else {
                self.upd(|s| s.click_mode = true);
            }
        }
        self.upd(|s| s.repositioned = false);
        true
    }

    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }

    fn on_mouse_up_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }

    /// While tracking, works out which item lies under the pointer, using the cursor position relative to the popup origin once it has been repositioned.
    /// A changed item is applied via `set_selection(item, false)`.
    /// The menu cancels automatically when the pointer moves beyond the maximum radius.
    /// Finally, a `MOUSE_MOVE` notification is sent.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !self.rd(|s| s.tracking) {
            return true;
        }
        let (mut x, mut y) = (x, y);
        if self.rd(|s| s.repositioned) {
            let (cx, cy) = self.win.wm().map_or((0, 0), |m| m.get_cursor_screen_position());
            x = cx - self.rd(|s| s.popup_x);
            y = cy - self.rd(|s| s.popup_y);
        }
        let old = self.rd(|s| s.current);
        let new = self.calc_item(x, y);
        self.upd(|s| s.current = new);
        if new != old {
            self.set_selection(new, false);
        }
        let max_r = self.rd(|s| s.max_radius).cast_unsigned();
        if self.rd(|s| s.auto_cancel) != 0
            && max_r != 0
            && self.rd(|s| s.current) == -1
            && self.rd(|s| s.distance) > max_r.to_f32_lossy()
        {
            self.set_selection(-1, true);
        }
        self.notify(PIE_NOTIFY_MOUSE_MOVE, self.handle());
        true
    }
}

/// The pie menu behind a window.
pub fn as_pie_menu(w: &dyn WinInterface) -> Option<&WinPieMenu> {
    crate::win_class_as!(w, PieMenu)
}

/// The pie menu behind a window reference, as an `Rc`.
pub fn pie_menu_rc(w: &WinRef) -> Option<Rc<WinPieMenu>> {
    WinPieMenu::concrete(w)
}

/// Creates a new pie menu and returns it; the menu object serves as its own interface here.
// The class factory table takes functions returning `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_pie_menu() -> Option<WinObject> {
    Some(WinObject::Win(WinPieMenu::new()))
}

/// WinCOMDirector: AddCls(-2033480920, `CreateWinPieMenu`).
pub fn register() {
    com::add_cls(CLSID_GZWIN_PIE_MENU, create_pie_menu);
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinPieMenuState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WinPieMenuState::new();
        assert_eq!(s.current, -1);
        assert_eq!(s.lowlight_color, 0);
        assert_eq!(s.highlight_color, 0);
        assert_eq!(s.selected_color, 0);
        assert_eq!(s.bg_x, 0);
        assert_eq!(s.bg_y, 0);
        assert_eq!(s.bg_w, 0);
        assert_eq!(s.bg_h, 0);
        assert_eq!(s.title_x, 0);
        assert_eq!(s.title_y, 0);
        assert_eq!(s.title_w, 0);
        assert_eq!(s.title_h, 0);
        assert_eq!(s.popup_down_x, 0);
        assert_eq!(s.popup_down_y, 0);
        assert_eq!(s.popup_center_x, 0);
        assert_eq!(s.popup_center_y, 0);
        assert_eq!(s.popup_x, 0);
        assert_eq!(s.popup_y, 0);
        assert_eq!(s.popup_w, 0);
        assert_eq!(s.popup_h, 0);
        assert_eq!(s.popped_up, false);
        assert_eq!(s.tracking, false);
        assert_eq!(s.click_mode, false);
        assert_eq!(s.repositioned, false);
        assert_eq!(s.show_selected, false);
        assert_eq!(s.direction_count, 0);
        assert_eq!(s.first_direction, 0);
        assert_eq!(s.inactive_radius, 0);
        assert_eq!(s.distance, 0.0);
        assert_eq!(s.direction, 0.0);
        assert_eq!(s.max_radius, 0);
        assert_eq!(s.auto_cancel, 0);
        assert_eq!(s.in_event_loop, false);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let cell = RefCell::new(WinPieMenuState::new());
        {
            let v = cell.borrow().current.clone();
            cell.borrow_mut().current = v;
        }
        {
            let v = cell.borrow().lowlight_color.clone();
            cell.borrow_mut().lowlight_color = v;
        }
        {
            let v = cell.borrow().highlight_color.clone();
            cell.borrow_mut().highlight_color = v;
        }
        {
            let v = cell.borrow().selected_color.clone();
            cell.borrow_mut().selected_color = v;
        }
        {
            let v = cell.borrow().bg_x.clone();
            cell.borrow_mut().bg_x = v;
        }
        {
            let v = cell.borrow().bg_y.clone();
            cell.borrow_mut().bg_y = v;
        }
        {
            let v = cell.borrow().bg_w.clone();
            cell.borrow_mut().bg_w = v;
        }
        {
            let v = cell.borrow().bg_h.clone();
            cell.borrow_mut().bg_h = v;
        }
        {
            let v = cell.borrow().title_x.clone();
            cell.borrow_mut().title_x = v;
        }
        {
            let v = cell.borrow().title_y.clone();
            cell.borrow_mut().title_y = v;
        }
        {
            let v = cell.borrow().title_w.clone();
            cell.borrow_mut().title_w = v;
        }
        {
            let v = cell.borrow().title_h.clone();
            cell.borrow_mut().title_h = v;
        }
        {
            let v = cell.borrow().popup_down_x.clone();
            cell.borrow_mut().popup_down_x = v;
        }
        {
            let v = cell.borrow().popup_down_y.clone();
            cell.borrow_mut().popup_down_y = v;
        }
        {
            let v = cell.borrow().popup_center_x.clone();
            cell.borrow_mut().popup_center_x = v;
        }
        {
            let v = cell.borrow().popup_center_y.clone();
            cell.borrow_mut().popup_center_y = v;
        }
        {
            let v = cell.borrow().popup_x.clone();
            cell.borrow_mut().popup_x = v;
        }
        {
            let v = cell.borrow().popup_y.clone();
            cell.borrow_mut().popup_y = v;
        }
        {
            let v = cell.borrow().popup_w.clone();
            cell.borrow_mut().popup_w = v;
        }
        {
            let v = cell.borrow().popup_h.clone();
            cell.borrow_mut().popup_h = v;
        }
        {
            let v = cell.borrow().popped_up.clone();
            cell.borrow_mut().popped_up = v;
        }
        {
            let v = cell.borrow().tracking.clone();
            cell.borrow_mut().tracking = v;
        }
        {
            let v = cell.borrow().click_mode.clone();
            cell.borrow_mut().click_mode = v;
        }
        {
            let v = cell.borrow().repositioned.clone();
            cell.borrow_mut().repositioned = v;
        }
        {
            let v = cell.borrow().show_selected.clone();
            cell.borrow_mut().show_selected = v;
        }
        {
            let v = cell.borrow().direction_count.clone();
            cell.borrow_mut().direction_count = v;
        }
        {
            let v = cell.borrow().first_direction.clone();
            cell.borrow_mut().first_direction = v;
        }
        {
            let v = cell.borrow().inactive_radius.clone();
            cell.borrow_mut().inactive_radius = v;
        }
        {
            let v = cell.borrow().distance.clone();
            cell.borrow_mut().distance = v;
        }
        {
            let v = cell.borrow().direction.clone();
            cell.borrow_mut().direction = v;
        }
        {
            let v = cell.borrow().spoke_radius.clone();
            cell.borrow_mut().spoke_radius = v;
        }
        {
            let v = cell.borrow().abbreviated.clone();
            cell.borrow_mut().abbreviated = v;
        }
        {
            let v = cell.borrow().max_radius.clone();
            cell.borrow_mut().max_radius = v;
        }
        {
            let v = cell.borrow().auto_cancel.clone();
            cell.borrow_mut().auto_cancel = v;
        }
        {
            let v = cell.borrow().end_mode.clone();
            cell.borrow_mut().end_mode = v;
        }
        {
            let v = cell.borrow().radius.clone();
            cell.borrow_mut().radius = v;
        }
        {
            let v = cell.borrow().diagonal_radius.clone();
            cell.borrow_mut().diagonal_radius = v;
        }
        {
            let v = cell.borrow().in_event_loop.clone();
            cell.borrow_mut().in_event_loop = v;
        }
        let _shared = (cell.borrow(), cell.borrow());
    }
}
