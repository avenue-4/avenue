//! The buttons the app adds to the classic region panel (Avenue-only): where they go, how they are built and kept
//! up to date, how a click reaches the app, and the dialog that lists a region's backups.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::utility::{SID_UI_SCRIPT_SERVICE, UIScriptService};
use av_iface::prelude::ctx;

use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::list_box::{self, WinListBoxInterface};
use av_win::win::{WinInterface, WinRef};

use super::*;
use crate::region_dialogs::{DialogWinProc, ID_CANCEL, ID_OK, ID_OPTION_A, RestoreBackupDialog};

const CONVERT: u32 = 0x4a76_0001;
const RESTORE: u32 = 0x4a76_0002;

fn setup() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
    av_win::services::wcm().unwrap().set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(font));
}

fn button(id: u32, caption: &str, width: i32, shown: bool) -> RegionPanelButton {
    RegionPanelButton { id, caption: caption.to_owned(), tip: format!("{caption}|What it does."), width, shown }
}

/// The retail region panel (script 0xaa920991, panel 0x09ebee45) with its Delete Region button.
fn retail_panel() -> WinRef {
    let script = format!(
        "<LEGACY clsid=GZWinGen iid=IGZWinGen id={REGION_PANEL_ID:#010x} area=(198,4,976,208) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n\
         <LEGACY clsid=GZWinBtn iid=IGZWinBtn id=0x2a5b0002 area=(194,123,284,178) winflag_visible=yes winflag_enabled=yes>\n</CHILDREN>\n"
    );
    crate::mods_screen::windows_from_script(&script, None).remove(0)
}

fn area(w: &WinRef) -> [i32; 4] {
    let a = w.get_area();
    [a.left, a.top, a.right, a.bottom]
}

/// The buttons stand in one row above the panel's boxes (whose frame starts 95 pixels down), the last right-aligned
/// with the right-hand box (its right edge at 725), 8 pixels apart, as high as a retail push button.
#[test]
fn the_buttons_line_up_above_the_panels_boxes_from_the_right() {
    assert_eq!(region_panel_button_areas(&[150]), [[575, 62, 725, 92]]);
    assert_eq!(region_panel_button_areas(&[184, 144]), [[389, 62, 573, 92], [581, 62, 725, 92]]);
    assert_eq!(region_panel_button_areas(&[]), Vec::<[i32; 4]>::new());
}

/// A shown button is the retail push button (its skin, its caption, the region buttons' two-part tooltip) and tells
/// the region screen when clicked; a hidden one is hidden. Syncing again adds nothing, and when one button goes the
/// other moves to the right edge.
#[test]
fn the_panel_holds_exactly_the_buttons_the_app_shows() {
    setup();
    let panel = retail_panel();
    let notify = retail_panel();
    let buttons = [button(CONVERT, "Convert to Mega City", 184, true), button(RESTORE, "Restore Backup", 144, true)];
    sync_region_panel_buttons(&panel, &buttons, &notify);
    sync_region_panel_buttons(&panel, &buttons, &notify);

    let convert = panel.get_child_window_from_id(CONVERT).expect("convert button");
    let restore = panel.get_child_window_from_id(RESTORE).expect("restore button");
    assert_eq!(panel.win().children().iter().filter(|c| c.get_id() == CONVERT).count(), 1, "built once");
    assert_eq!((area(&convert), area(&restore)), ([389, 62, 573, 92], [581, 62, 725, 92]));
    assert_eq!(convert.win().caption_string(), "Convert to Mega City");
    let b = btn::as_btn(&*restore).expect("a WinBtn");
    assert_eq!(b.get_tip_text(), "Restore Backup|What it does.");
    assert!(convert.is_visible() && restore.is_visible());
    let target = restore.get_notification_target().expect("a notification target");
    assert_eq!(target.win().handle(), notify.win().handle(), "clicks go to the region screen");

    let buttons = [button(CONVERT, "Convert to Mega City", 184, false), button(RESTORE, "Restore Backup", 144, true)];
    sync_region_panel_buttons(&panel, &buttons, &notify);
    assert!(!convert.is_visible(), "a button the app hides is hidden");
    assert!(restore.is_visible());
    assert_eq!(area(&restore), [581, 62, 725, 92]);

    let buttons = [button(CONVERT, "Convert to Mega City", 184, true), button(RESTORE, "Restore Backup", 144, false)];
    sync_region_panel_buttons(&panel, &buttons, &notify);
    assert!(convert.is_visible() && !restore.is_visible());
    assert_eq!(area(&convert), [541, 62, 725, 92], "the shown one takes the right edge");
    av_win::services::clear_all();
}

/// The app's side for the tests: its buttons, and the clicks it got.
#[derive(Default)]
struct Extras {
    pressed: RefCell<Vec<u32>>,
    ticks: RefCell<u32>,
}

impl RegionPanelExtras for Extras {
    fn buttons(&self) -> Vec<RegionPanelButton> {
        vec![button(CONVERT, "Convert to Mega City", 184, true)]
    }
    fn press(&self, _screen: &Rc<WinRegionScreen>, id: u32) -> bool {
        let ours = id == CONVERT;
        if ours {
            self.pressed.borrow_mut().push(id);
        }
        ours
    }
    fn tick(&self, _screen: &Rc<WinRegionScreen>) {
        *self.ticks.borrow_mut() += 1;
    }
}

/// A click on one of the app's buttons arrives as the retail region buttons' command with the button's id, and the
/// screen hands it to the app; the app takes only its own buttons' ids. Without the app
/// registered the screen ignores the id, as the original does. The screen answers every region command as handled
/// (the original's `OnCommand` returns true), so what reached the app is what is checked.
#[test]
fn a_click_on_an_app_button_reaches_the_app() {
    let screen = WinRegionScreen::new();
    WinInterface::on_command(&*screen, REGION_COMMAND, u64::from(CONVERT));
    let extras = Rc::new(Extras::default());
    set_region_panel_extras(Some(extras.clone()));
    assert!(extras.pressed.borrow().is_empty(), "the click before the app registered went nowhere");
    WinInterface::on_command(&*screen, REGION_COMMAND, u64::from(CONVERT));
    WinInterface::on_command(&*screen, REGION_COMMAND, u64::from(RESTORE));
    assert_eq!(*extras.pressed.borrow(), [CONVERT], "the app got its own button's click, once");
    set_region_panel_extras(None);
}

/// The restore dialog is the Load Region dialog's window: its list (0x1000) and its two buttons. The list holds one
/// line per backup in the order given (newest first, not sorted as the region names are), the first picked; the
/// header and the OK button read the restore's own words. OK ends with the picked line's index, Cancel with -1.
#[test]
fn the_restore_dialog_lists_the_backups_and_answers_the_one_picked() {
    setup();
    let script = "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x4a5ba0e7 area=(171,103,501,291) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n\
         <LEGACY clsid=GZWinText iid=IGZWinText area=(14,6,306,34) caption=\"Load Region\" winflag_visible=yes winflag_enabled=yes>\n\
         <LEGACY clsid=GZWinListBox iid=IGZWinListBox id=0x00001000 area=(10,34,320,148) winflag_visible=yes winflag_enabled=yes>\n\
         <LEGACY clsid=GZWinBtn iid=IGZWinBtn id=0x8a5b9959 area=(9,150,154,180) caption=\"Load Region\" winflag_visible=yes winflag_enabled=yes>\n\
         <LEGACY clsid=GZWinBtn iid=IGZWinBtn id=0xca5b9966 area=(177,150,322,180) caption=\"Cancel\" winflag_visible=yes winflag_enabled=yes>\n\
         </CHILDREN>\n";
    let window = crate::mods_screen::windows_from_script(script, None).remove(0);
    let lines = vec!["2026-12-05 08:00:00 - 16 tiles".to_owned(), "2026-12-01 10:15:00 - 9 tiles".to_owned()];
    let dialog = RestoreBackupDialog {
        lines: lines.clone(),
        title: "Restore Backup".to_owned(),
        accept: "Restore".to_owned(),
        ..RestoreBackupDialog::default()
    };
    dialog.base.window.replace(Some(window.clone()));
    dialog.on_attach();

    let list = window.get_child_window_from_id_recursive(ID_OPTION_A).expect("the list");
    let lb = list_box::as_list_box(&*list).expect("a list box");
    let shown: Vec<String> = (0..2).filter_map(|i| lb.get_string_from_index(i)).collect();
    assert_eq!(shown, lines);
    assert_eq!(lb.get_selection_id(), 0, "the newest is picked");
    let ok = window.get_child_window_from_id_recursive(ID_OK).expect("OK");
    assert_eq!(ok.win().caption_string(), "Restore");
    let cancel = window.get_child_window_from_id_recursive(ID_CANCEL).expect("Cancel");
    assert_eq!(cancel.win().caption_string(), "Cancel");
    let header = window.win().children().iter().find(|c| c.get_id() == 0).cloned().expect("the header");
    assert_eq!(header.win().caption_string(), "Restore Backup");

    lb.set_selection_by_id(1, false);
    assert_eq!(dialog.picked(), Some(1));
    av_win::services::clear_all();
}

/// The retail region command and the parameters of the buttons that change which region is open or what is in it.
const REGION_COMMAND: u32 = 678_582_774;
const NEW_REGION: u64 = 710_606_848;
const LOAD_REGION: u64 = 710_606_849;
const DELETE_REGION: u64 = 710_606_850;
const PLAY_CITY: u64 = 0x4a56_0000;
const ABANDON_CITY: u64 = 0x4a56_0003;

/// The app's side, holding the region (a conversion or a restore running) or not.
#[derive(Default)]
struct Holder {
    held: Cell<bool>,
}

impl RegionPanelExtras for Holder {
    fn buttons(&self) -> Vec<RegionPanelButton> {
        Vec::new()
    }
    fn press(&self, _screen: &Rc<WinRegionScreen>, _id: u32) -> bool {
        false
    }
    fn tick(&self, _screen: &Rc<WinRegionScreen>) {}
    fn holds_the_region(&self) -> bool {
        self.held.get()
    }
}

/// The UI scripts: records each dialog asked for and builds none, so a question asked is answered "no".
#[derive(Default)]
struct Dialogs {
    asked: RefCell<Vec<u32>>,
}

impl UIScriptService for Dialogs {
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
    ) -> Option<Rc<dyn WinInterface>> {
        self.asked.borrow_mut().push(key.instance_id);
        None
    }
    fn create_window_from_script_iid(
        &self,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
        _: u32,
        _: *mut *mut std::ffi::c_void,
    ) -> bool {
        unreachable!("create_window_from_script_iid")
    }
}

/// A region screen with the app's [`Holder`] registered and the dialogs recorded.
fn held_screen() -> (Rc<WinRegionScreen>, Rc<Holder>, Rc<Dialogs>) {
    setup();
    let dialogs = Rc::new(Dialogs::default());
    ctx().add_service_face::<dyn UIScriptService>(SID_UI_SCRIPT_SERVICE, dialogs.clone());
    let holder = Rc::new(Holder::default());
    set_region_panel_extras(Some(holder.clone()));
    (WinRegionScreen::new(), holder, dialogs)
}

fn release_held_screen() {
    set_region_panel_extras(None);
    ctx().clear_services();
    av_win::services::clear_all();
}

/// Behaviour (Avenue-only): while the app holds the region (a mega city conversion or a restore is running), the
/// retail New, Load and Delete Region buttons and the city's Play and Abandon buttons do nothing: no question is
/// asked and no city is launched. With the region free the same buttons ask their questions as the original does.
/// Why: the job puts its copy in the region's place when it ends; a city played, a region deleted or another region
/// opened meanwhile would be lost or overwritten.
#[test]
fn the_retail_region_buttons_wait_while_the_app_holds_the_region() {
    let (screen, holder, dialogs) = held_screen();
    holder.held.set(true);
    for param in [NEW_REGION, LOAD_REGION, DELETE_REGION, ABANDON_CITY, PLAY_CITY] {
        assert!(WinInterface::on_command(&*screen, REGION_COMMAND, param), "{param:#x}");
    }
    assert_eq!(*dialogs.asked.borrow(), Vec::<u32>::new(), "no question while the region is held");

    holder.held.set(false);
    for param in [DELETE_REGION, ABANDON_CITY] {
        assert!(WinInterface::on_command(&*screen, REGION_COMMAND, param));
    }
    assert_eq!(dialogs.asked.borrow().len(), 2, "the free region asks Delete's and Abandon's questions");
    release_held_screen();
}

/// Behaviour (Avenue-only): a double click on the picked city's tile, which the original answers by entering the
/// city, does nothing while the app holds the region. Why: the double click reaches the screen even with the HUD up
/// (the map is not a HUD element), and entering a city during a conversion or a restore loses what is played there.
#[test]
fn a_double_click_on_the_picked_city_waits_while_the_app_holds_the_region() {
    let (screen, holder, dialogs) = held_screen();
    holder.held.set(true);
    let view = crate::win_region_view::WinRegionView::new();
    screen.region_view.replace(Some(view.clone()));
    let image = graphic::buffer::PixelBuffer::new();
    assert!(image.init(64, 64, graphic::color_type::BufferColorType::new(9, 32)));
    let mut tile = new_region_view_city();
    tile.y = 64.0;
    tile.image = wrap_gbuf(Some(&(image as Rc<dyn BufferInterface>)));
    tile.spans = vec![0, u32::MAX];
    let tile = Rc::new(tile);
    view.cities.borrow_mut().push(tile.clone());
    view.selected_city.replace(Some(tile.clone()));
    assert!(view.get_city_at_point(10, 10).is_some_and(|hit| Rc::ptr_eq(&hit, &tile)), "the press is on the tile");
    screen.put_signpost_active(true);
    screen.timers[1].borrow_mut().restart();

    assert!(WinInterface::on_mouse_down_l(&*screen, 10, 10, 0));
    assert!(screen.signpost_active(), "still picked, not entered");
    assert!(dialogs.asked.borrow().is_empty());
    release_held_screen();
}
