//! The Mods screen (see docs/ARCHITECTURE.md, "Mods"; docs/MODDING.md).
//! A modal dialog opened by the "Mods" button added to the Play Options dialog, laid out like the game's option dialogs: a list of mods under "Mod / On / Trust" column headers and 1-pixel rules (each row: name, version and state over a one-line description, its On and Trust checkboxes and Options button on the same line), a footer with the folder, paging and notices; and each mod's settings page generated from its settings schema as a label / control form.
//! It is drawn from a generated UI script ([`layout::script`]) by the game's UI script service, so it uses the game's own controls; what each control does is in [`model`], which has no window and is tested on its own.
//! The screen works on the `av_mods` runtime the app installs at boot (`av_mods::site::install`); without one, or with no mod discovered ([`has_mods`]), the Play Options dialog has no Mods button.
//! Mod windows are dropped.

pub mod layout;
pub mod model;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::r#gen as wgen;
use av_win::controls::{btn, line_input, text};
use av_win::message::{msg, vk};
use av_win::win::{WinMessageFilter, WinProcInterface};
use av_win::{Message, WinInterface, WinRef};

use crate::game_preferences::MSG_CONTROL_NOTIFY;
use framework::cast::*;
use model::{Action, Outcome, ScreenModel};

/// The window message type of a control notification.
const MSG_TYPE_CONTROL: u32 = 3;
/// End of a modal loop.
const MSG_END_MODAL: u32 = 15;
/// The wheel delta of one notch; a wheel event carries lines multiplied by this value.
const WHEEL_NOTCH: i32 = 100;

/// The rows one wheel turn of `delta` moves (positive delta: away from the user, so up): one per notch, at
/// least one for any non-zero turn (a trackpad's fraction of a notch still moves).
fn wheel_rows(delta: i32) -> i32 {
    if delta == 0 { 0 } else { -(delta / WHEEL_NOTCH).abs().max(1) * delta.signum() }
}

/// The scroll a key does on the screen: Up / Down one row, Page Up / Page Down one screen, Home / End to an
/// end; other keys none.
fn key_action(key: u32) -> Option<Action> {
    Some(match key {
        vk::UP => Action::Scroll(-1),
        vk::DOWN => Action::Scroll(1),
        vk::PRIOR => Action::ScrollPage(-1),
        vk::NEXT => Action::ScrollPage(1),
        vk::HOME => Action::Scroll(i32::MIN),
        vk::END => Action::Scroll(i32::MAX),
        _ => return None,
    })
}

/// This exists only in Avenue: the wheel over any window of the screen's content. The window manager sends a
/// wheel message to
/// the deepest window under the cursor only, and the buttons, checkboxes and the panel ignore it, so each
/// content window forwards it to the screen through this filter.
struct WheelToScreen(Weak<ModsScreenWinProc>);

impl WinMessageFilter for WheelToScreen {
    fn do_message(&self, _win: Option<&WinRef>, m: &mut Message) -> bool {
        if m.msg_type != msg::MOUSE_WHEEL {
            return false;
        }
        if let Some(screen) = self.0.upgrade() {
            screen.wheel(m.wheel_delta());
        }
        true
    }
}

/// The screen's root window ID.
pub const ROOT: u32 = layout::BASE | 0xfff;

/// Whether the mod system booted with at least one mod discovered (whatever its state): the
/// Play Options dialog shows the Mods button only then, so with no mod present it is the
/// original's.
pub fn has_mods() -> bool {
    av_mods::site::with_mods(|m| !m.rows().is_empty()).unwrap_or(false)
}

/// The windows a UI script creates, top-level ones first in script order (`parent`: the window
/// they go under; `None`: the window manager's main window). Built through the game's UI script
/// service, as `CreateWindowFromScript` does for a resource.
pub fn windows_from_script(text: &str, parent: Option<&WinRef>) -> Vec<WinRef> {
    let mut host = av_win::script_host::WinScriptHost::new();
    let parent_id = parent.map(|p| host.adopt(p.clone()));
    let mut svc = script::ui::UIScriptService::new();
    svc.init();
    svc.set_legacy_parent(parent_id);
    let Some(mut set) = svc.execute_script_string(&mut host, text) else { return Vec::new() };
    let out = set.windows().flatten().filter_map(|w| host.window(w).cloned()).collect();
    set.set_own_controls(false);
    set.release(&mut host);
    out
}

/// The fonts of the texts, buttons and line inputs a script made, and `notify` as the buttons' target.
/// A text that names a font style gets it from its own init (`SystemFont(style)`); one that names none, and every line input, gets the default system font; the buttons get the retail push buttons' `GenButton` ([`layout::font::BUTTON`]) when the app registered it.
pub fn apply_fonts(windows: &[WinRef], notify: &WinRef) {
    let wcm = av_win::services::wcm();
    let font = wcm.as_ref().and_then(|w| w.system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT));
    let button_font =
        wcm.as_ref().and_then(|w| w.system_font(layout::font::BUTTON.cast_signed())).or_else(|| font.clone());
    for w in windows {
        if let Some(b) = btn::as_btn(&**w) {
            use av_win::controls::btn::WinBtnInterface;
            // SetFont lays the button out again (autosize to the caption): the script's area stays.
            let a = w.get_area();
            b.set_font(button_font.clone());
            w.set_area(a.left, a.top, a.right, a.bottom);
            w.set_notification_target(Some(notify));
        } else if let Some(t) = text::as_text(&**w) {
            use av_win::controls::text::WinTextInterface;
            let styled = t
                .get_font_style()
                .is_some_and(|s| wcm.as_ref().is_some_and(|w| w.system_font(s.cast_signed()).is_some()));
            if !styled {
                t.set_font(font.clone());
            }
        } else if let Some(l) = line_input::as_line_input(&**w) {
            use av_win::controls::line_input::WinLineInputInterface;
            l.set_font(font.clone());
        }
    }
}

fn destroy(w: &WinRef) {
    if let Some(wm) = w.get_window_manager() {
        wm.destroy_window(w);
    }
}

/// The skin hook's resource: a UI skin mod's own Mods frame ([`ModsScreenWinProc::show_retail`]).
pub const SKIN_INSTANCE: u32 = 0x6d6f_0001;
/// The window ID of the skin frame's root in its script.
pub const SKIN_WIN_ID: u32 = 0x6d6f_0002;

/// The lowest window that contains every window of `ws` (itself included), if they share one.
fn common_ancestor(ws: &[&WinRef]) -> Option<WinRef> {
    let chain = |w: &WinRef| {
        let mut v = vec![w.clone()];
        while let Some(p) = v.last().and_then(|l| l.get_parent_win()) {
            v.push(p);
        }
        v
    };
    let first = chain(ws.first()?);
    first.into_iter().skip(1).find(|c| ws.iter().all(|w| chain(w).iter().any(|a| a.win().handle() == c.win().handle())))
}

/// The retail frame's content area and the height down to its Accept / Cancel row.
type RetailLayout = (i32, i32, i32, i32, i32);

/// The Mods screen's window procedure (on its `WinGen` root).
pub struct ModsScreenWinProc {
    me: Weak<Self>,
    model: RefCell<ScreenModel>,
    root: RefCell<Option<WinRef>>,
    content: RefCell<Option<WinRef>>,
    /// Content replaced while one of its buttons was notifying: destroyed at the next redraw.
    retired: RefCell<Vec<WinRef>>,
    /// The content area (x, y, width, height, in the dialog box's coordinates) when the root is the retail
    /// Graphic Options frame ([`Self::show_retail`]), and the height down to the bottom of its Accept / Cancel row
    /// (a settings page takes that row for its own buttons); `None` for the generated fallback panel.
    retail: Cell<Option<RetailLayout>>,
    /// The retail frame's Accept and Cancel: shown on the list, hidden on a settings page.
    frame_buttons: RefCell<Vec<WinRef>>,
    /// The retail frame's title text: it shows the view's title ("Mods", or the settings page's).
    title: RefCell<Option<WinRef>>,
    /// The retail frame's dialog box (inside the root): the parent of the content panel.
    dialog: RefCell<Option<WinRef>>,
}

impl ModsScreenWinProc {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| ModsScreenWinProc {
            me: me.clone(),
            model: RefCell::new(ScreenModel::new()),
            root: RefCell::new(None),
            content: RefCell::new(None),
            retired: RefCell::new(Vec::new()),
            retail: Cell::new(None),
            frame_buttons: RefCell::new(Vec::new()),
            title: RefCell::new(None),
            dialog: RefCell::new(None),
        })
    }

    /// What to draw now; an empty list without a session.
    fn view(&self) -> model::View {
        av_mods::site::with_mods(|m| self.model.borrow().view(m))
            .unwrap_or_else(|| ScreenModel::new().view(&av_mods::Mods::none()))
    }

    /// Creates the dialog (centred on the main window) and draws the list. False when the UI
    /// script service could not build it.
    pub fn show(&self) -> bool {
        if self.show_retail() {
            return true;
        }
        let view = self.view();
        let h = layout::height(&view);
        let (mw, mh) =
            av_win::services::wm().and_then(|wm| wm.get_main_window()).map_or((800, 600), |m| (m.get_w(), m.get_h()));
        let (x, y) = (((mw - layout::WIDTH) / 2).max(0), ((mh - h) / 2).max(0));
        let root_script = format!(
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id={ROOT:#010x} area=({x},{y},{},{}) fillcolor=(214,222,232) winflag_visible=yes winflag_enabled=yes>",
            x + layout::WIDTH,
            y + h
        );
        let Some(root) = windows_from_script(&root_script, None).into_iter().next() else { return false };
        let Some(g) = wgen::as_win_gen(&*root) else {
            destroy(&root);
            return false;
        };
        g.set_win_proc(self.me.upgrade().map(|me| me as Rc<dyn WinProcInterface>));
        *self.root.borrow_mut() = Some(root);
        self.redraw();
        true
    }

    /// The dialog in the game's own style, using the window of the Graphic Options dialog, so the frame, the title bar, the fonts and the Accept and Cancel buttons are the game's.
    /// Its option controls and labels are hidden, its title says "Mods", and the list of mods ([`layout::script_sized`]) is drawn into the area between the title and the buttons. False when the resource is not there (no game data): [`Self::show`] then draws the generated panel.
    fn show_retail(&self) -> bool {
        use crate::video_preferences::{ID_CANCEL, ID_OK, SCRIPT_GROUP, VIDEO_WINDOW_INFO};
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        // This exists only in Avenue: a UI skin mod may replace the whole Mods frame by shipping this script
        // (group SCRIPT_GROUP, instance 0x6d6f0001, window 0x6d6f0002; it needs the same Accept/Cancel IDs and a
        // title text as VIDEO_WINDOW_INFO). Without it the retail Graphic Options frame is used.
        let mut root = None;
        for (instance, win_id) in [(SKIN_INSTANCE, SKIN_WIN_ID), (VIDEO_WINDOW_INFO.1, VIDEO_WINDOW_INFO.2)] {
            let key = av_iface::PersistResourceKey { type_id: 0, group_id: SCRIPT_GROUP, instance_id: instance };
            if let Some(w) = ::av_lib::utility::create_window_from_script_key(&key, None, win_id, &svc) {
                if w.get_child_window_from_id_recursive(ID_OK).is_some()
                    && w.get_child_window_from_id_recursive(ID_CANCEL).is_some()
                {
                    root = Some(w);
                    break;
                }
                destroy(&w);
            }
        }
        let Some(root) = root else { return false };
        self.attach_retail(root)
    }

    /// Fits the Mods content into a Graphic Options-shaped frame (`root`: Accept, Cancel and a title inside a
    /// dialog box); false (the frame destroyed) when it has no room for the list.
    fn attach_retail(&self, root: WinRef) -> bool {
        use crate::video_preferences::{ID_CANCEL, ID_OK};
        let (Some(g), Some(ok), Some(cancel)) = (
            wgen::as_win_gen(&*root),
            root.get_child_window_from_id_recursive(ID_OK),
            root.get_child_window_from_id_recursive(ID_CANCEL),
        ) else {
            destroy(&root);
            return false;
        };
        if let Some(p) = root.get_parent_win() {
            root.set_w(p.get_w());
            root.set_h(p.get_h());
        }
        // Every descendant, to hide what belongs to the video options.
        fn all(w: &WinRef, out: &mut Vec<WinRef>) {
            for c in w.win().children().iter() {
                out.push(c.clone());
                all(c, out);
            }
        }
        let mut every = Vec::new();
        all(&root, &mut every);
        let (ok_a, cancel_a) = (ok.get_area_absolute(), cancel.get_area_absolute());
        let mut right = ok_a.right.max(cancel_a.right);
        let mut title: Option<WinRef> = None;
        for w in &every {
            if btn::as_btn(&**w).is_some() {
                let id = w.get_id();
                if id != ID_OK && id != ID_CANCEL {
                    right = right.max(w.get_area_absolute().right);
                    w.set_flag(av_win::flags::VISIBLE, false);
                }
            } else if text::as_text(&**w).is_some() {
                // The title is the topmost text of the frame; the other texts are the option labels.
                let top = w.get_area_absolute().top;
                if title.as_ref().is_none_or(|t| top < t.get_area_absolute().top) {
                    title = Some(w.clone());
                }
            }
        }
        for w in &every {
            if text::as_text(&**w).is_some() && title.as_ref().is_none_or(|t| t.win().handle() != w.win().handle()) {
                w.set_flag(av_win::flags::VISIBLE, false);
            }
        }
        let content_top = title.as_ref().map_or(ok_a.top - 200, |t| t.get_area_absolute().bottom + 4);
        // Hide horizontal divider lines inside the Graphic Options body (thin controls between the title and OK).
        for w in &every {
            let a = w.get_area_absolute();
            if a.bottom - a.top <= 4 && a.top >= content_top && a.bottom <= ok_a.top {
                w.set_flag(av_win::flags::VISIBLE, false);
            }
        }
        // The content goes into the dialog box itself (the lowest ancestor of Accept, Cancel and the title), not
        // the full-screen root: the box is what is centred and dragged, so the list moves with it.
        let dialog = common_ancestor(&[&ok, &cancel].into_iter().chain(title.as_ref()).collect::<Vec<_>>())
            .filter(|d| d.win().handle() != root.win().handle())
            .unwrap_or_else(|| root.clone());
        let origin = dialog.get_area_absolute();
        let (x, y) = (ok_a.left - origin.left, content_top - origin.top);
        let (w, h) = (right - ok_a.left, (ok_a.top - 6) - content_top);
        let full_h = ok_a.bottom.max(cancel_a.bottom) - content_top;
        if w < 200 || h < 120 {
            destroy(&root);
            return false;
        }
        for b in [&ok, &cancel] {
            b.set_notification_target(Some(&root));
        }
        g.set_win_proc(self.me.upgrade().map(|me| me as Rc<dyn WinProcInterface>));
        // The wheel anywhere over the frame (its dialog box, panels and buttons) scrolls the screen.
        let wheel: Rc<dyn WinMessageFilter> = Rc::new(WheelToScreen(self.me.clone()));
        for w in &every {
            w.add_message_filter(wheel.clone());
        }
        self.retail.set(Some((x, y, w, h, full_h)));
        *self.frame_buttons.borrow_mut() = vec![ok.clone(), cancel.clone()];
        *self.dialog.borrow_mut() = Some(dialog);
        *self.title.borrow_mut() = title;
        *self.root.borrow_mut() = Some(root);
        self.redraw();
        true
    }

    /// Runs the dialog modally (the game paused, as the other option dialogs do).
    pub fn do_modal(&self) {
        let _pause = ::av_lib::utility::GameAutoPause::new(false, false, true, true);
        let Some(root) = self.root.borrow().clone() else { return };
        let Some(wm) = av_win::services::wm() else { return };
        let focus = wm.get_focus();
        wm.set_focus(Some(&root));
        wm.do_modal_win(&root);
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
    }

    /// Draws the model's view into a new content panel; the old one is hidden now and destroyed
    /// at the next redraw (its button may still be notifying).
    fn redraw(&self) {
        for w in self.retired.borrow_mut().drain(..) {
            destroy(&w);
        }
        let Some(root) = self.root.borrow().clone() else { return };
        if let Some(old) = self.content.borrow_mut().take() {
            old.set_flag(av_win::flags::VISIBLE, false);
            self.retired.borrow_mut().push(old);
        }
        let mut view = self.view();
        // The rows a settings page shows depend on the panel's height and the notices: the model clamps its
        // scroll to them, then the view is taken again.
        if view.is_settings {
            let fit = match self.retail.get() {
                Some((.., full_h)) => layout::settings_rows_fit(&view, full_h, false),
                None => layout::settings_rows_fit(&view, layout::height(&view), true),
            };
            self.model.borrow_mut().set_visible_rows(fit);
            view = self.view();
        }
        if let Some(t) = self.title.borrow().as_ref() {
            t.set_caption(&view.title);
        }
        let created = if let Some((x, y, w, h, full_h)) = self.retail.get() {
            // The frame keeps its size; the list goes into its content area above the frame's Accept and Cancel.
            // A settings page applies each edit at once, so those two mean nothing there: they are hidden and
            // the page draws "Back to Mods" and "Reset Defaults" on their row.
            let h = if view.is_settings { full_h } else { h };
            for b in self.frame_buttons.borrow().iter() {
                b.set_flag(av_win::flags::VISIBLE, !view.is_settings);
            }
            let parent = self.dialog.borrow().clone().unwrap_or_else(|| root.clone());
            let created = windows_from_script(&layout::script_sized(&view, w, h), Some(&parent));
            if let Some(panel) = created.first() {
                panel.set_area(x, y, x + w, y + h);
            }
            created
        } else {
            let h = layout::height(&view);
            root.set_size(layout::WIDTH, h);
            // A taller view (a settings page after the list) is moved up so it stays on the main window.
            let mh = av_win::services::wm().and_then(|wm| wm.get_main_window()).map_or(600, |m| m.get_h());
            let a = root.get_area();
            if a.top + h > mh {
                let top = (mh - h).max(0);
                root.set_area(a.left, top, a.left + layout::WIDTH, top + h);
            }
            windows_from_script(&layout::script(&view), Some(&root))
        };
        apply_fonts(&created, &root);
        let wheel: Rc<dyn WinMessageFilter> = Rc::new(WheelToScreen(self.me.clone()));
        for w in &created {
            w.add_message_filter(wheel.clone());
        }
        if let Some(panel) = created.first() {
            for (cid, on) in layout::checkbox_states(&view) {
                av_win::controls::utils::set_button_toggle_state(&**panel, cid, on);
            }
        }
        *self.content.borrow_mut() = created.into_iter().next();
    }

    fn text_of(&self, cid: u32) -> Option<String> {
        let content = self.content.borrow().clone()?;
        let w = content.get_child_window_from_id_recursive(cid)?;
        let l = line_input::as_line_input(&*w)?;
        use av_win::controls::line_input::WinLineInputInterface;
        let mut bytes = Vec::new();
        l.get_text(&mut bytes);
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn act(&self, action: Action) {
        // The session lends the world and takes the commands a `settings_changed` queued, as a site does.
        let outcome =
            av_mods::site::with_session(|mods, world, out| self.model.borrow_mut().apply(mods, world, out, action))
                .unwrap_or(Outcome::Close);
        match outcome {
            Outcome::Redraw => self.redraw(),
            Outcome::Close => self.close(),
        }
    }

    /// A wheel turn of `delta` over the screen: the settings page scrolls by rows, the list pages.
    pub fn wheel(&self, delta: i32) {
        let rows = wheel_rows(delta);
        if rows != 0 && self.root.borrow().is_some() {
            self.act(Action::Scroll(rows));
        }
    }

    /// A key on the screen: true when it scrolled ([`key_action`]).
    fn key(&self, key: u32) -> bool {
        let Some(action) = key_action(key) else { return false };
        self.act(action);
        true
    }

    /// Ends the modal loop and destroys the dialog .
    pub fn close(&self) {
        let Some(root) = self.root.borrow_mut().take() else { return };
        if let Some(wm) = root.get_window_manager() {
            if root.get_flag(av_win::flags::MODAL) {
                wm.win_msg_post(MSG_END_MODAL, root.win().handle(), 1);
            }
            wm.destroy_window(&root);
        }
        self.content.borrow_mut().take();
        self.title.borrow_mut().take();
        self.dialog.borrow_mut().take();
        self.frame_buttons.borrow_mut().clear();
        self.retired.borrow_mut().clear();
    }
}

fn is_control_click(win: &dyn WinInterface, msg: &Message) -> Option<u32> {
    (win.is_visible() && msg.msg_type == MSG_TYPE_CONTROL && msg.p1 == MSG_CONTROL_NOTIFY)
        .then_some(msg.p2.trunc::<u32>())
}

impl WinProcInterface for ModsScreenWinProc {
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let Some(root) = self.root.borrow().clone() else { return false };
        if root.win().handle() != win.win().handle() {
            return false;
        }
        match msg.msg_type {
            msg::MOUSE_WHEEL => {
                self.wheel(msg.wheel_delta());
                return true;
            }
            // The key straight to the root (it has the focus), or bubbling up after the focused control left it.
            msg::KEY_DOWN => return self.key(msg.p1.trunc::<u32>()),
            msg::KEY_FILTER_POST => {
                let inner = msg.envelope_inner().map(|m| {
                    let m = m.borrow();
                    (m.msg_type, m.p1)
                });
                return match inner {
                    Some((msg::KEY_DOWN, key)) => self.key(key.trunc::<u32>()),
                    _ => false,
                };
            }
            _ => {}
        }
        let Some(cid) = is_control_click(win, msg) else { return false };
        // The retail frame's own buttons (Graphic Options' Accept and Cancel). On a settings page (where they are
        // hidden; a key may still press them) both go back to the list: the edits are already saved.
        let on_settings = matches!(self.model.borrow().page, model::Page::Settings(_));
        let action = match cid {
            crate::video_preferences::ID_OK | crate::video_preferences::ID_CANCEL
                if self.retail.get().is_some() && on_settings =>
            {
                Some(Action::Back)
            }
            crate::video_preferences::ID_OK if self.retail.get().is_some() => Some(Action::Accept),
            crate::video_preferences::ID_CANCEL if self.retail.get().is_some() => Some(Action::Close),
            _ => layout::action_for(cid, |t| self.text_of(t)),
        };
        if let Some(action) = action {
            self.act(action);
        }
        true
    }
}

/// The Mods button's action: the screen, modally. False without a mod session or when the dialog
/// could not be built.
pub fn open_modal() -> bool {
    if av_mods::site::with_mods(|_| ()).is_none() {
        return false;
    }
    let screen = ModsScreenWinProc::new();
    if !screen.show() {
        return false;
    }
    screen.do_modal();
    screen.close();
    true
}

#[cfg(test)]
mod tests;
