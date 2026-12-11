//! This exists only in Avenue: the buttons the app adds to the classic region panel (the panel of Create, Load and
//! Delete Region), such as converting the region into one mega city or restoring one of its backups.
//!
//! The buttons are the game's own push buttons, built from a UI script line like every retail control
//! ([`crate::mods_screen::layout::retail_button_script`]: the skin, `GenButton` font and click sound of the retail
//! dialogs' Accept and Cancel). They sit in the panel's free band above its right-hand boxes, right-aligned with
//! them. A click sends the region screen the same command a retail region button sends, with the button's id as its
//! parameter, and the screen hands it to the app ([`RegionPanelExtras::press`]).
//! With nothing registered the panel is the original's.

use std::cell::RefCell;
use std::rc::Rc;

use av_win::controls::btn::{self, WinBtnInterface};
use av_win::win::{WinInterface, WinRef};

use super::WinRegionScreen;

/// One button the app adds to the region panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionPanelButton {
    /// The button's window id, which is also the parameter of the command it sends to the region screen.
    pub id: u32,
    pub caption: String,
    /// The tooltip, written as the retail region buttons write theirs: a title, `|`, then a sentence.
    pub tip: String,
    /// The button's width in the panel; its height is the retail push button's.
    pub width: i32,
    /// Whether the button is shown now. A hidden button keeps its place for when it shows again.
    pub shown: bool,
}

/// What the app adds to the classic region screen.
pub trait RegionPanelExtras {
    /// Every button the app adds, left to right, each saying whether it is shown now.
    fn buttons(&self) -> Vec<RegionPanelButton>;
    /// A click on the button `id`. False when `id` is not one of the app's buttons.
    fn press(&self, screen: &Rc<WinRegionScreen>, id: u32) -> bool;
    /// Called on every paint of the region screen, so work the app started (a conversion, a restore) can finish.
    fn tick(&self, screen: &Rc<WinRegionScreen>);
    /// Whether work the app started holds the region now (a conversion or a restore that puts its copy in the
    /// region's place when it ends). Meanwhile the retail buttons that change which region is open or what is in it
    /// (New, Load and Delete Region, and a city's Play and Abandon, double click included) do nothing.
    fn holds_the_region(&self) -> bool {
        false
    }
}

thread_local! {
    static EXTRAS: RefCell<Option<Rc<dyn RegionPanelExtras>>> = const { RefCell::new(None) };
}

/// Registers what the app adds to the classic region screen; `None` takes it away.
pub fn set_region_panel_extras(extras: Option<Rc<dyn RegionPanelExtras>>) {
    EXTRAS.with_borrow_mut(|slot| *slot = extras);
}

/// What the app registered, if anything.
#[must_use]
pub fn region_panel_extras() -> Option<Rc<dyn RegionPanelExtras>> {
    EXTRAS.with_borrow(Clone::clone)
}

/// The region panel: the first of the region screen's panels.
pub const REGION_PANEL_ID: u32 = super::REGION_SCREEN_PANEL_IDS[0];
/// The right edge of the panel's right-hand box (Satellite View, Transportation Map), in the panel.
const BUTTONS_RIGHT: i32 = 725;
/// Just above the frame around the panel's boxes, in the panel.
const BUTTONS_BOTTOM: i32 = 92;
/// The retail push button's height (Accept and Cancel of the retail dialogs).
pub const BUTTON_H: i32 = 30;
const BUTTON_GAP: i32 = 8;
/// How many paints go by between two looks at which buttons are shown.
const REFRESH_PAINTS: u32 = 30;

/// Where the shown buttons of `widths` go in the region panel, as `[left, top, right, bottom]`: in one row above
/// the panel's boxes, in order, the last one right-aligned with the right-hand box.
#[must_use]
pub fn region_panel_button_areas(widths: &[i32]) -> Vec<[i32; 4]> {
    let mut right = BUTTONS_RIGHT;
    let mut areas = vec![[0; 4]; widths.len()];
    for (area, width) in areas.iter_mut().zip(widths).rev() {
        *area = [right - width, BUTTONS_BOTTOM - BUTTON_H, right, BUTTONS_BOTTOM];
        right -= width + BUTTON_GAP;
    }
    areas
}

/// Makes `panel` hold `buttons` as the app wants them: each shown one built (once) from the retail push button's
/// script line, captioned, tipped and placed by [`region_panel_button_areas`], sending its command to `notify`; each
/// hidden one hidden.
pub fn sync_region_panel_buttons(panel: &WinRef, buttons: &[RegionPanelButton], notify: &WinRef) {
    let shown: Vec<&RegionPanelButton> = buttons.iter().filter(|b| b.shown).collect();
    let widths: Vec<i32> = shown.iter().map(|b| b.width).collect();
    let areas = region_panel_button_areas(&widths);
    for button in buttons {
        let existing = panel.get_child_window_from_id(button.id);
        let Some(index) = shown.iter().position(|b| b.id == button.id) else {
            if let Some(w) = existing {
                w.hide_window();
            }
            continue;
        };
        let area = areas[index];
        let w = match existing {
            Some(w) => w,
            None => {
                let script = crate::mods_screen::layout::retail_button_script(button.id, area, &button.caption);
                let created = crate::mods_screen::windows_from_script(&script, Some(panel));
                crate::mods_screen::apply_fonts(&created, notify);
                let Some(w) = created.into_iter().next() else { continue };
                w
            }
        };
        let caption = crate::mods_screen::layout::caption(&button.caption);
        if w.win().caption_string() != caption {
            w.set_caption(&caption);
        }
        if let Some(b) = btn::as_btn(&*w)
            && b.get_tip_text() != button.tip
        {
            b.set_tip_text(&button.tip);
        }
        let now = w.get_area();
        if [now.left, now.top, now.right, now.bottom] != area {
            w.set_area(area[0], area[1], area[2], area[3]);
        }
        w.show_window();
    }
}

/// The retail region commands that change which region is open or what is in it: New, Load and Delete Region, and
/// the picked city's Play (the map's double click sends it too) and Abandon.
const REGION_CHANGING_COMMANDS: [u64; 5] = [710_606_848, 710_606_849, 710_606_850, 0x4a56_0000, 0x4a56_0003];

impl WinRegionScreen {
    /// Whether the retail region command `command_param` has to wait: it would change the region while the app holds
    /// it ([`RegionPanelExtras::holds_the_region`]).
    pub(super) fn region_command_waits(&self, command_param: u64) -> bool {
        REGION_CHANGING_COMMANDS.contains(&command_param)
            && region_panel_extras().is_some_and(|extras| extras.holds_the_region())
    }

    /// Lays the app's buttons out in the region panel (see [`sync_region_panel_buttons`]); nothing without a
    /// registered [`RegionPanelExtras`] or a region panel.
    pub fn sync_panel_extras(&self) {
        let Some(extras) = region_panel_extras() else { return };
        let (Some(panel), Some(me)) = (self.get_child_window_from_id_recursive(REGION_PANEL_ID), self.base.this())
        else {
            return;
        };
        sync_region_panel_buttons(&panel, &extras.buttons(), &me);
    }

    /// A region command the original does not know: the app's, when it is one of its buttons.
    pub(super) fn press_panel_extra(&self, command_param: u64) -> bool {
        let (Some(extras), Ok(id)) = (region_panel_extras(), u32::try_from(command_param)) else { return false };
        let Some(me) = self.base.this().and_then(|w| Self::concrete(&w)) else { return false };
        let pressed = extras.press(&me, id);
        if pressed {
            self.sync_panel_extras();
        }
        pressed
    }

    /// Every paint: the app's work goes on, and now and then the buttons are shown or hidden as the app says.
    pub(super) fn tick_panel_extras(&self) {
        let Some(extras) = region_panel_extras() else { return };
        let Some(me) = self.base.this().and_then(|w| Self::concrete(&w)) else { return };
        extras.tick(&me);
        let paints = PAINTS.with(|p| {
            let n = p.get().wrapping_add(1);
            p.set(n);
            n
        });
        if paints % REFRESH_PAINTS == 0 {
            self.sync_panel_extras();
        }
    }
}

thread_local! {
    /// Paints of region screens since the app's buttons were last looked at.
    static PAINTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}
