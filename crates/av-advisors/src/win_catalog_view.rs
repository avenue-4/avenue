//! Vertical list of catalog item icons with a highlight under the mouse, click selection, scrolling, and a callout box that shows the name, price and description of the highlighted item.
//! Without a parent, scrolling skips the parent arrow update.
//! Painting omits two getter calls that have no effect on the output.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::Message;
use av_win::draw::FontInterface;
use av_win::rz::CallbackTimer;
use av_win::win::{WinInterface, WinRef, Window};
use framework::cast::*;
use framework::string::EngineString;

/// Scroll message type; data1 is the step.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_SCROLL: u32 = (-902437702i32) as u32;
/// Message type of the flash timer tick.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_FLASH_TICK: u32 = (-1437497436i32) as u32;
/// data1 of the message posted to the notification target on item click (message type 3).
pub const MSG_ITEM_CLICKED: u32 = 1238995924;
/// Default font style requested from the windowing manager during init.
pub const DEFAULT_TEXT_FONT_STYLE: u32 = 1754676300;
/// Sound of clicking an enabled item and of scrolling (PostEvent(1, 710685227, 0, 0, 0)).
pub const SOUND_CLICK: u32 = 710685227;
/// Sound of clicking outside an enabled item (PostEvent(1, -1436366379, 0, 0, 0)).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const SOUND_CLICK_DISABLED: u32 = (-1436366379i32) as u32;
/// Flags de Init: `SetFlag(0x1_0000`, false), SetFlag(4, true).
pub const INIT_FLAG_CLEAR: u32 = 0x1_0000;
pub const INIT_FLAG_SET: u32 = 4;

/// The interface lookup (WinTertiaryMenuFrameInterface, 0x8a25ce2c) on a window.
fn query_tertiary_frame(w: &Rc<dyn WinInterface>) -> Option<Rc<dyn WinTertiaryMenuFrameInterface>> {
    framework::concrete_slot::role_of::<dyn WinTertiaryMenuFrameInterface, _>(w)
}

/// Formats a cost as a money string using language utility 0; `set_highlighted_item` uses it for the item price shown in the callout.
fn make_money_string(cost: i64) -> EngineString {
    let mut out = EngineString::new();
    ::av_lib::utility::make_money_string_lm(cost, &mut out);
    out
}

/// This IID exists only in Avenue (the C pattern (3) of docs/ARCHITECTURE.md "Type-safe seams"):
/// the original's interface lookup for 0x49d98264 hands out `this`, the catalog view itself,
/// and its callers read the class's members (scroll position, item sizes); the typed port keeps
/// that IID for the catalog view interface and answers the concrete class under this one.
pub const IID_WIN_CATALOG_VIEW_CLASS: u32 = 0x49d9_8265;

impl framework::object::InterfaceId for WinCatalogView {
    const IID: u32 = IID_WIN_CATALOG_VIEW_CLASS;
}
framework::role_slot!(WinCatalogView);

/// `SL::spSS` slot 10 PostEvent(1, id, 0, 0, 0), when there is a sound system.
fn post_sound(id: u32) {
    if let Some(ss) = ::av_iface::prelude::ctx().try_ss() {
        ss.post_event_data(1, id, 0, 0, 0);
    }
}

/// WinCatalogView (sizeof 0x1e8).
pub struct WinCatalogView {
    me: Weak<WinCatalogView>,
    /// The base window, as a `Window`.
    pub win: Window,
    /// A list of catalog items.
    pub items: RefCell<Vec<Rc<dyn CatalogItemInterface>>>,
    pub item_count: Cell<i32>,
    /// The first visible item.
    pub scroll_position: Cell<i32>,
    /// The highlighted index (-1 for none).
    pub highlighted: Cell<i32>,
    /// The selected index.
    pub selected: Cell<i32>,
    /// Width, height, and the spacing between items.
    pub item_width: Cell<i32>,
    pub item_height: Cell<i32>,
    pub item_gap: Cell<i32>,
    /// The text font, as an `FontInterface`.
    pub text_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The callout box, as an `WinCalloutBoxInterface`.
    pub callout: RefCell<Option<Rc<dyn WinCalloutBoxInterface>>>,
    /// An `Object`, only released by Shutdown and the destructor; nothing in the original game
    /// writes it besides the constructor.
    pub unknown_1a0: RefCell<Option<Rc<dyn Object>>>,
    /// The callback timer, as `CallbackTimer`.
    pub flash_timer: CallbackTimer,
    /// Blinks remaining (bit 0 lights the item in `Paint`).
    pub flash_count: Cell<u32>,
    /// Index of the blinking item.
    pub flash_index: Cell<i32>,
}

framework::concrete_slot!(WinCatalogView);

impl WinCatalogView {
    /// Creates the view with an empty item list and count 0. Highlight is -1 and selection is 0.
    /// Font, callout and the trailing fields are cleared, and a new flash timer is created.
    /// The scroll position and trailing fields are zeroed explicitly.
    pub fn new() -> Rc<WinCatalogView> {
        let rc = {
            let rc = Rc::new_cyclic(|me| WinCatalogView {
                me: me.clone(),
                win: Window::new(),
                items: RefCell::new(Vec::new()),
                item_count: Cell::new(0),
                scroll_position: Cell::new(0),
                highlighted: Cell::new(-1),
                selected: Cell::new(0),
                item_width: Cell::new(0),
                item_height: Cell::new(0),
                item_gap: Cell::new(0),
                text_font: RefCell::new(None),
                callout: RefCell::new(None),
                unknown_1a0: RefCell::new(None),
                flash_timer: CallbackTimer::new(),
                flash_count: Cell::new(0),
                flash_index: Cell::new(0),
            });
            WinCatalogView::publish_concrete(&rc);
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn WinCatalogViewInterface>));
            rc
        };
        let dynrc: WinRef = rc.clone();
        Window::attach(&dynrc);
        rc
    }

    fn item_at(&self, i: i32) -> Rc<dyn CatalogItemInterface> {
        self.items.borrow()[i.wrap::<usize>()].clone()
    }

    fn index_of_id(&self, id: u32) -> Option<i32> {
        let items = self.items.borrow().clone();
        items.iter().position(|it| it.get_item_id().cast_unsigned() == id).map(framework::cast::IntCast::trunc::<i32>)
    }

    /// Whole items that fit in the height: `(H + gap) / (h + gap)` (idivl).
    pub fn visible_rows(&self) -> i32 {
        let a = self.win.get_area();
        let gap = self.item_gap.get();
        a.bottom.wrapping_sub(a.top).wrapping_add(gap) / gap.wrapping_add(self.item_height.get())
    }

    /// Flash timer callback: posts a flash-tick message to this window.
    pub fn catalog_flash_timer_callback(&self) {
        let me: Option<WinRef> = self.me.upgrade().map(|r| r as WinRef);
        self.post_msg5(me.as_ref(), MSG_FLASH_TICK, 0, 0, 0);
    }

    /// Scrolls by `delta` steps from the current position. Plays the click sound only if the position actually changed.
    pub fn change_scroll_pos(&self, delta: i32) {
        let old = self.scroll_position.get();
        self.set_scroll_position(delta.wrapping_add(old));
        if old != self.scroll_position.get() {
            post_sound(SOUND_CLICK);
        }
    }

    pub fn set_highlighted_item(&self, index: i32) {
        if self.highlighted.get() == index {
            return;
        }
        self.highlighted.set(index);
        self.invalidate_self_and_parents();
        let Some(callout) = self.callout.borrow().clone() else { return };
        if self.highlighted.get() < 0 {
            if let Some(w) = callout.as_igz_win() {
                w.hide_window();
            }
            return;
        }
        let item = self.item_at(self.highlighted.get());
        // Copy the constraint rect from the callout first, before anything else.
        let mut constraint = callout.get_constraint_rect();
        // Title: the name from `get_name`; with cost and font, " - " and
        // `make_money_string(cost)`.
        let mut title = EngineString::from_str(item.get_name().as_str());
        if item.get_cost() != 0 && self.text_font.borrow().is_some() {
            let money = make_money_string(i64::from(item.get_cost()));
            title.append(" - ");
            title.append(money.as_str());
        }
        let h = self.item_height.get();
        let mut x = self.item_width.get().wrapping_add(16);
        let mut y = self
            .highlighted
            .get()
            .wrapping_sub(self.scroll_position.get())
            .wrapping_mul(self.item_gap.get().wrapping_add(h))
            .wrapping_add(h / 2);
        self.window_to_screen_coordinates(&mut x, &mut y);
        constraint.left = x;
        callout.set_title(&title);
        callout.set_text(&item.get_description());
        callout.set_point_of_interest(&IntPoint { x, y });
        callout.set_avoidance_rect(&IntRect { left: 0, top: 0, right: 0, bottom: 0 });
        callout.set_constraint_rect(&constraint);
        if let Some(cw) = callout.as_igz_win() {
            cw.show_window();
        }
    }
}

impl Drop for WinCatalogView {
    /// Shuts the view down and releases the timer, the references it holds, and the item list.
    /// In Rust this is handled by `Drop` rather than a separate shutdown step.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

impl Object for WinCatalogView {
    // Exposes the standard window faces plus this view's own class face.
    // Reference counting uses the base window's defaults.
    // The message-target interface is not a face here; see the window face query on [`WinInterface`].
    framework::interfaces! { WinCatalogView {
        dyn WinCatalogViewInterface,
        dyn Object,
        dyn WinInterface,
        struct WinCatalogView,
    } }
}

impl WinCatalogViewInterface for WinCatalogView {
    /// Returns this view as a window handle.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.me.upgrade().map(|r| r as WinRef)
    }

    /// Appends an item and increments the count. Takes a reference to the item without checking that it is present.
    fn add_item(&self, catalog_item: Option<&Rc<dyn CatalogItemInterface>>) {
        let item = catalog_item.expect("cSC4WinCatalogView::AddItem(nullptr)").clone();
        self.items.borrow_mut().push(item);
        self.item_count.set(self.item_count.get().wrapping_add(1));
    }

    /// Returns no item: this lookup is a stub that always yields `None`.
    fn get_item(&self, _a0: i32) -> Option<Rc<dyn CatalogItemInterface>> {
        None
    }

    /// Returns the first item whose ID matches, or `None`.
    fn get_item_by_id(&self, item_id: i32) -> Option<Rc<dyn CatalogItemInterface>> {
        let items = self.items.borrow().clone();
        items.into_iter().find(|it| it.get_item_id() == item_id)
    }

    /// Returns the highlighted item, or `None` if the index is outside the item list.
    fn get_highlighted_item(&self) -> Option<Rc<dyn CatalogItemInterface>> {
        let i = self.highlighted.get();
        if i < 0 || i >= self.item_count.get() {
            return None;
        }
        Some(self.item_at(i))
    }

    /// Returns the selected item, or `None` if the index is outside the item list.
    fn get_selected_item(&self) -> Option<Rc<dyn CatalogItemInterface>> {
        let i = self.selected.get();
        if i < 0 || i >= self.item_count.get() {
            return None;
        }
        Some(self.item_at(i))
    }

    /// Returns the ID of the selected item, or 0 if there is none.
    fn get_selected_item_id(&self) -> i32 {
        let i = self.selected.get();
        if i < 0 || i >= self.item_count.get() {
            return 0;
        }
        self.item_at(i).get_item_id()
    }

    /// Selects the first item with the given ID within the item count. The selection becomes -1 if no item matches.
    fn set_selected_item_by_id(&self, item_id: u32) {
        let mut sel = -1;
        let mut i = 0i32;
        while i < self.item_count.get() {
            if self.item_at(i).get_item_id().cast_unsigned() == item_id {
                sel = i;
                break;
            }
            i += 1;
        }
        self.selected.set(sel);
    }

    /// Releases every item and empties the list, setting the count to 0. Highlight and selection are kept.
    fn clear(&self) {
        let old = std::mem::take(&mut *self.items.borrow_mut());
        drop(old);
        self.item_count.set(0);
    }

    /// Sets the item icon size: width, height and the gap between items.
    fn set_item_size(&self, icon_width: u32, icon_height: u32, item_gap: u32) {
        self.item_width.set(icon_width.cast_signed());
        self.item_height.set(icon_height.cast_signed());
        self.item_gap.set(item_gap.cast_signed());
    }

    /// Returns the preferred size for `n` items. Width is the item width. Height is (item height + gap) × n − gap, or 0 when there are no items. Computed in 32 bits.
    fn calc_preferred_size(&self, item_count: u32) -> IntPoint {
        let y = if item_count == 0 {
            0
        } else {
            let gap = self.item_gap.get().cast_unsigned();
            (self.item_height.get().cast_unsigned())
                .wrapping_add(gap)
                .wrapping_mul(item_count)
                .wrapping_sub(gap)
                .cast_signed()
        };
        IntPoint { x: self.item_width.get(), y }
    }

    /// Returns the number of items.
    fn get_item_count(&self) -> i32 {
        self.item_count.get()
    }

    /// Sets the text font style from the window manager's system font. If it changed, takes a reference to the new font and releases the old one.
    fn set_text_font_style(&self, style_id: u32) {
        let font = av_win::services::wcm().expect("RZ::WCM()").system_font(style_id.cast_signed());
        let same = match (&*self.text_font.borrow(), &font) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.text_font.borrow_mut(), font);
        drop(old);
    }

    /// Sets the scroll position, clamped to [0, item count − visible items]. Invalidates the view if the position changed.
    /// Updates the parent menu frame's scroll arrows: one is enabled when the requested position is above zero, the other when the position is below the maximum.
    fn set_scroll_position(&self, new_position: i32) {
        let visible = self.visible_rows();
        let max = self.item_count.get().wrapping_sub(visible);
        let clamped = if max > new_position { new_position } else { max };
        let pos = if clamped >= 0 { clamped } else { 0 };
        if self.scroll_position.get() != pos {
            self.scroll_position.set(pos);
            self.invalidate_self_and_parents();
        }
        let Some(parent) = self.get_parent_win() else { return };
        let Some(frame) = query_tertiary_frame(&parent) else { return };
        let rest = self.item_count.get().wrapping_sub(visible);
        frame.enable_scroll_arrow(clamped > 0, pos < rest);
    }

    /// Returns the current scroll position.
    fn get_scroll_position(&self) -> i32 {
        self.scroll_position.get()
    }

    /// Enables or disables every item except the one with the given ID. Returns whether that ID was found.
    fn set_enabled_all_items_except_item_with_id(&self, item_id: u32, enabled: bool) -> bool {
        let items = self.items.borrow().clone();
        let mut found = false;
        for it in &items {
            if it.get_item_id().cast_unsigned() == item_id {
                found = true;
            } else {
                it.set_enabled(enabled);
            }
        }
        found
    }

    /// Gets the screen position of the item with the given ID. X is the window width + 16. Y is the item's row offset from the scroll position, using item height + gap, plus half the item height. Converted from window to screen coordinates.
    fn get_item_position_by_id(&self, item_id: u32, out_x: &mut i32, out_y: &mut i32) -> bool {
        let Some(i) = self.index_of_id(item_id) else { return false };
        *out_x = self.item_width.get().wrapping_add(16);
        let h = self.item_height.get();
        *out_y = self
            .item_gap
            .get()
            .wrapping_add(h)
            .wrapping_mul(i.wrapping_sub(self.scroll_position.get()))
            .wrapping_add(h / 2);
        self.window_to_screen_coordinates(out_x, out_y);
        true
    }

    /// Scrolls the list so the item at this index is visible, comparing indices as unsigned values.
    fn make_item_visible(&self, item_id: u32) -> bool {
        let visible = self.visible_rows().cast_unsigned();
        let Some(i) = self.index_of_id(item_id) else { return false };
        let i = i.cast_unsigned();
        let scroll = self.scroll_position.get().cast_unsigned();
        if i < scroll {
            self.set_scroll_position(i.cast_signed());
            return true;
        }
        if i < scroll.wrapping_add(visible) {
            return true;
        }
        self.set_scroll_position((1u32.wrapping_sub(visible).wrapping_add(i)).cast_signed());
        true
    }

    /// Flashes the item with the given ID. ID -1 stops the timer, resets the index to 0, sets the count to `a1`, and returns false.
    /// When the item is found, stops the timer, sets the index and count, and starts periodic flash ticks with `a2` as the period, driving the flash callback.
    fn flash_item_by_id(&self, item_id: u32, flash_count: u32, period: u32) -> bool {
        if item_id == u32::MAX {
            if self.flash_timer.is_running() {
                self.flash_timer.stop();
            }
            self.flash_index.set(0);
            self.flash_count.set(flash_count);
            return false;
        }
        let Some(i) = self.index_of_id(item_id) else { return false };
        if self.flash_timer.is_running() {
            self.flash_timer.stop();
        }
        self.flash_index.set(i);
        self.flash_count.set(flash_count);
        let me = self.me.clone();
        self.flash_timer.set_callback_function(Some(Box::new(move || {
            if let Some(v) = me.upgrade() {
                v.catalog_flash_timer_callback();
            }
        })));
        self.flash_timer.start_periodic(period, None);
        true
    }

    /// Replaces the callout box: removes the old one from the children, then adds the new one as a child. References are swapped to match.
    fn set_callout_box(&self, callout_box: Option<&Rc<dyn WinCalloutBoxInterface>>) {
        let old = self.callout.borrow().clone();
        if let Some(w) = old.as_ref().and_then(|o| o.as_igz_win()) {
            self.child_delete(&w);
        }
        let same = match (&old, callout_box) {
            (None, None) => true,
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            _ => false,
        };
        if !same {
            *self.callout.borrow_mut() = callout_box.cloned();
            drop(old);
        }
        if self.callout.borrow().is_none() {
            return;
        }
        if let Some(w) = callout_box.and_then(|p| p.as_igz_win()) {
            self.child_add(&w);
        }
    }
}

impl WinInterface for WinCatalogView {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_CATALOG_VIEW || av_win::win::base::query_interface(iid)
    }

    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.set_flag(INIT_FLAG_CLEAR, false);
        self.set_flag(INIT_FLAG_SET, true);
        av_win::win::base::init(self);
        if self.text_font.borrow().is_none() {
            self.set_text_font_style(DEFAULT_TEXT_FONT_STYLE);
        }
        self.set_scroll_position(0);
        true
    }

    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        if self.flash_timer.is_running() {
            self.flash_timer.stop();
        }
        self.clear();
        let f = self.text_font.borrow_mut().take();
        drop(f);
        let c = self.callout.borrow().clone();
        if let Some(c) = c {
            if let Some(w) = c.as_igz_win() {
                self.child_delete(&w);
            }
            let c = self.callout.borrow_mut().take();
            drop(c);
        }
        let x = self.unknown_1a0.borrow_mut().take();
        drop(x);
        av_win::win::base::shutdown(self)
    }

    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type == MSG_SCROLL {
            self.change_scroll_pos(m.p1.trunc::<i32>());
            return true;
        }
        if m.msg_type != MSG_FLASH_TICK {
            return av_win::win::base::do_message(self, m);
        }
        if self.flash_count.get() != 0 {
            self.flash_count.set(self.flash_count.get() - 1);
            return true;
        }
        if self.flash_timer.is_running() {
            self.flash_timer.stop();
        }
        true
    }

    /// Paints each visible item icon into the window's drawing buffer, locking the buffer around the draw.
    /// Each icon has frames side by side, each one item-width wide: frame 0 is disabled, 1 normal, 2 selected, and 3 highlighted or blinking.
    fn on_paint(&self) -> bool {
        let mut y = self.win.get_area_to_draw_to().top;
        let visible = self.visible_rows().cast_unsigned();
        let mut n = 0u32;
        while n < visible {
            let i = self.scroll_position.get().wrapping_add(n.cast_signed());
            if i >= self.item_count.get() {
                return true;
            }
            let item = self.item_at(i);
            if let Some(icon) = item.get_icon() {
                let w = self.item_width.get();
                let sx = if !item.get_enabled() {
                    0
                } else if i == self.highlighted.get()
                    || (i == self.flash_index.get() && self.flash_count.get() & 1 != 0)
                {
                    w.wrapping_mul(3)
                } else {
                    w << u32::from(i == self.selected.get())
                };
                let h = self.item_height.get();
                let src = IntRect { left: sx, top: 0, right: sx.wrapping_add(w), bottom: h };
                let left = self.win.get_area_to_draw_to().left;
                let dst = IntRect { left, top: y, right: left.wrapping_add(w), bottom: h.wrapping_add(y) };
                let buf = self.get_buffer_to_draw_to().expect("bufferToDrawTo (+0xa0)");
                if buf.lock(0x8010) {
                    let src_buf = av_win::graphic_bind::GBuf(icon);
                    buf.blt(&src_buf, &src, &dst, None);
                    buf.unlock(0x8010);
                }
                y = y.wrapping_add(self.item_height.get()).wrapping_add(self.item_gap.get());
            }
            n += 1;
        }
        true
    }

    fn on_mouse_move(&self, _x: i32, y: i32, _flags: u32) -> bool {
        let gap = self.item_gap.get();
        let row = y.wrapping_sub(gap / 2) / self.item_height.get().wrapping_add(gap);
        let idx = if row < 0 {
            -1
        } else {
            let v = row.wrapping_add(self.scroll_position.get());
            if v >= self.item_count.get() { -1 } else { v }
        };
        self.set_highlighted_item(idx);
        true
    }

    fn on_mouse_exit(&self, _other: Option<&WinRef>) -> bool {
        self.set_highlighted_item(-1);
        true
    }

    /// On left mouse up: if the item is highlighted and enabled, posts an item-clicked message to the notification target with the item's type and ID, selects it and plays the click sound.
    /// Otherwise plays the refused-click sound.
    /// No upper-limit check is made on the index.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        let hl = self.highlighted.get();
        if hl >= 0 {
            let item = self.item_at(hl);
            if item.get_enabled() {
                let target = self.get_notification_target();
                let t = i64::from(item.get_item_type()).cast_unsigned();
                let id = i64::from(item.get_item_id()).cast_unsigned();
                self.post_msg5(target.as_ref(), 3, u64::from(MSG_ITEM_CLICKED), t, id);
                self.selected.set(self.highlighted.get());
                post_sound(SOUND_CLICK);
                return true;
            }
        }
        post_sound(SOUND_CLICK_DISABLED);
        true
    }

    /// Mouse wheel: scrolls by `delta / -300`, truncated toward zero, then handles the position as a mouse move.
    fn on_mouse_wheel(&self, x: i32, y: i32, flags: u32, delta: i32) -> bool {
        self.change_scroll_pos(delta / -300);
        self.on_mouse_move(x, y, flags)
    }
}

#[cfg(test)]
mod tests {

    /// A scroll message with ID `0xca35e4ba` changes `scroll_position` by `data1`.
    #[test]
    fn do_message_scrolls_on_original_msg_scroll_id() {
        let (_wm, _gs) = av_win::testing::setup(800, 600);
        let v = super::WinCatalogView::new();
        super::WinCatalogViewInterface::set_item_size(&*v, 32, 20, 4);
        v.item_count.set(10);
        super::WinInterface::set_area(&*v, 0, 0, 100, 100);
        let mut msg = super::Message::new(0xca35_e4ba, 2, 0, 0);
        assert!(super::WinInterface::do_message(&*v, &mut msg));
        assert_eq!(super::WinCatalogViewInterface::get_scroll_position(&*v), 2);
    }
}
