//! Holds the shared look-and-feel tables (system fonts, bitmaps, default colours and texts, font name mappings, double-click time) and acts as the control factory (`WCM()`).
//! The control manager interface is IID 583199519; slot offsets below are relative to its vtable group.

use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::{BufferInterface, FontInterface, GraphicSystemInterface};
use crate::ids;
use crate::services;
use crate::win::WinRef;
use framework::cast::*;

/// CtrlCreator (QI -1561524609): game-registered control factories that
/// `CreateCtrl` tries before `CreateDefaultCtrl`.
pub trait CtrlCreator {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn create_ctrl(&self, ctrl_type: u32, iid: u32) -> Option<WinRef>;
}
framework::interface_id!(dyn CtrlCreator = IID_IGZCTRLCREATOR);

/// The interface lookup IID `RegisterCtrlCreator` checks.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZCTRLCREATOR: u32 = -1561524609i32 as u32;

/// SndMgrInterface (service 452484091, IID 989354935): the slots the control
/// manager forwards its sound settings to.
pub trait SndMgrInterface {
    fn set_system_snd_vol(&self, vol: i32);
    fn get_system_snd_vol(&self) -> i32;
    fn system_snd_id(&self, index: i32) -> u32;
    fn set_system_snd_id(&self, index: i32, id: u32);
}
framework::interface_id!(dyn SndMgrInterface = crate::ids::IID_IGZSNDMGR);

/// WinCtrlMgrInterface.
pub trait WinCtrlMgrInterface {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn system_font(&self, id: i32) -> Option<Rc<dyn FontInterface>>;
    /// Passing null erases the entry.
    fn set_system_font(&self, id: i32, font: Option<Rc<dyn FontInterface>>);
    fn system_bmp(&self, id: i32) -> Option<Rc<dyn BufferInterface>>;
    fn set_system_bmp(&self, id: i32, bmp: Option<Rc<dyn BufferInterface>>);
    fn create_button_style(
        &self,
        style: u32,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_toggle_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_radio_check(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_label(&self, id: u32, caption: &str) -> Option<WinRef>;
    fn create_opt_grp(&self, id: u32, caption: &str, rect: Option<&Rect>) -> Option<WinRef>;
    fn create_win_bmp(&self, id: u32, image: Option<Rc<dyn BufferInterface>>, transparent: bool) -> Option<WinRef>;
    fn create_slider(&self, id: u32, direction: i32, min: i32, max: i32, value: i32) -> Option<WinRef>;
    fn create_scrollbar(&self, id: u32, direction: i32, min: i32, max: i32, value: i32) -> Option<WinRef>;
    fn create_spinner(&self, id: u32, spinner_type: i32, min: i32, max: i32, step: i32, value: i32) -> Option<WinRef>;
    fn create_line_input(&self, id: u32, editable: bool) -> Option<WinRef>;
    fn create_fixed_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_fixed_toggle_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_check_box(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_radio_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn register_ctrl_creator(&self, c: Rc<dyn CtrlCreator>) -> bool;
    fn remove_ctrl_creator(&self, c: &Rc<dyn CtrlCreator>) -> bool;
    /// Registered creators are tried first, then the default control creation.
    fn create_ctrl(&self, ctrl_type: u32, iid: u32) -> Option<WinRef>;
    fn set_system_snd_vol(&self, vol: i32);
    fn get_system_snd_vol(&self) -> i32;
    fn system_snd_id(&self, index: i32) -> u32;
    fn set_system_snd_id(&self, index: i32, id: u32);
    /// Returns the colour converted to the native format by
    /// the graphic system; 0 when unknown or without a graphic system.
    fn default_color(&self, id: i32) -> u32;
    /// Takes a native colour value, converted back to RGB.
    fn set_default_color(&self, id: i32, native: u32);
    fn set_default_color_rgb(&self, id: i32, r: u8, g: u8, b: u8);
    /// Returns the colour as RGB, (0, 0, 0) when unknown.
    fn default_color_rgb(&self, id: i32) -> (u8, u8, u8);
    fn default_text(&self, id: i32) -> Option<String>;
    fn set_default_text(&self, id: i32, text: Option<&str>);
    fn get_font_mapping(&self, id: i32) -> Option<String>;
    /// Looks up a font mapping ID by name. The match is case-sensitive, and the lookup returns 0 when the name is absent.
    fn get_font_mapping_id(&self, name: &str) -> i32;
    fn set_font_mapping(&self, id: i32, name: Option<&str>);
    fn get_double_click_time_milliseconds(&self) -> u32;
    fn set_double_click_time_milliseconds(&self, ms: u32);
    fn create_default_ctrl(&self, ctrl_type: u32, iid: u32) -> Option<WinRef>;
}
framework::interface_id!(dyn WinCtrlMgrInterface = crate::ids::IID_IGZWINCTRLMGR);

/// The default colours registered at initialisation, in order.
pub const DEFAULT_COLORS: [(i32, u8, u8, u8); 22] = [
    (1754677117, 0, 0, 0),
    (680935365, 128, 0, 0),
    (-1466548350, 0, 128, 0),
    (1217806212, 128, 128, 64),
    (1754677130, 0, 0, 128),
    (-1466548340, 128, 0, 128),
    (1754677135, 0, 128, 128),
    (144064401, 128, 128, 128),
    (680935315, 192, 192, 192),
    (-392806507, 255, 0, 0),
    (680935320, 0, 255, 0),
    (-392806502, 255, 255, 0),
    (-929677406, 0, 0, 255),
    (144064421, 0, 255, 255),
    (680935336, 255, 255, 255),
    (-2003419221, 64, 64, 64),
    (-1466548307, 64, 64, 64),
    (144064431, 192, 192, 192),
    (-1466548302, 255, 255, 255),
    (-2003419212, 192, 192, 192),
    (144064441, 160, 160, 160),
    (680935356, 255, 255, 255),
];

/// Font and bitmap IDs the controls ask the control manager for.
pub mod sys {
    /// `CreateLabel` / WinText default font, `GenDlg`.
    pub const FONT_DEFAULT: i32 = 1754676300;
    /// `CreateButton` font.
    pub const FONT_BUTTON: i32 = 1754676308;
    pub const FONT_929678244: i32 = -929678244;
    pub const FONT_680934512: i32 = 680934512;
    pub const FONT_DIALOG: i32 = -929677613;
    /// `CreateButton` default image strip.
    pub const BMP_BUTTON: i32 = -392806671;
    pub const BMP_BUTTON_ALT1: i32 = -1466548493;
    pub const BMP_BUTTON_ALT2: i32 = -929677578;
    pub const BMP_1754677103: i32 = 1754677103;
    /// `CreateButton` font colour (192, 192, 192).
    pub const COLOR_BUTTON_FONT: i32 = 680935315;
}

/// The factory half of the control manager (`CreateButton` …
/// `CreateDefaultCtrl`). It builds controls through their own modules, so it
/// is installed by `crate::com` once the controls exist.
pub trait CtrlFactory {
    fn create_button_style(
        &self,
        mgr: &WinCtrlMgr,
        style: u32,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef>;
    fn create_label(&self, mgr: &WinCtrlMgr, id: u32, caption: &str) -> Option<WinRef>;
    fn create_opt_grp(&self, mgr: &WinCtrlMgr, id: u32, caption: &str, rect: Option<&Rect>) -> Option<WinRef>;
    fn create_win_bmp(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        image: Option<Rc<dyn BufferInterface>>,
        transparent: bool,
    ) -> Option<WinRef>;
    fn create_slider(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        direction: i32,
        min: i32,
        max: i32,
        value: i32,
    ) -> Option<WinRef>;
    fn create_scrollbar(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        direction: i32,
        min: i32,
        max: i32,
        value: i32,
    ) -> Option<WinRef>;
    fn create_spinner(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        spinner_type: i32,
        min: i32,
        max: i32,
        step: i32,
        value: i32,
    ) -> Option<WinRef>;
    fn create_line_input(&self, mgr: &WinCtrlMgr, id: u32, editable: bool) -> Option<WinRef>;
    fn create_default_ctrl(&self, mgr: &WinCtrlMgr, ctrl_type: u32, iid: u32) -> Option<WinRef>;
}

/// WinCtrlMgr
pub struct WinCtrlMgr {
    inited: Cell<bool>,
    /// The graphic system.
    gs: RefCell<Option<Rc<dyn GraphicSystemInterface>>>,
    /// The sound manager.
    snd: RefCell<Option<Rc<dyn SndMgrInterface>>>,
    /// Colour values, packed as `0x00RRGGBB`.
    colors: RefCell<HashMap<i32, u32>>,
    /// Font objects.
    fonts: RefCell<HashMap<i32, Rc<dyn FontInterface>>>,
    /// Bitmap buffers.
    bmps: RefCell<HashMap<i32, Rc<dyn BufferInterface>>>,
    /// Text strings.
    texts: RefCell<HashMap<i32, String>>,
    /// Mappings of font ids to font names.
    font_mappings: RefCell<Vec<(i32, String)>>,
    /// A list of control creators.
    creators: RefCell<Vec<Rc<dyn CtrlCreator>>>,
    /// default 750
    double_click_ms: Cell<u32>,
    factory: RefCell<Option<Rc<dyn CtrlFactory>>>,
    /// SystemService serviceID / isServiceRunning.
    rz_service_id: Cell<u32>,
    rz_service_running: Cell<bool>,
}

impl Default for WinCtrlMgr {
    fn default() -> Self {
        Self {
            inited: Cell::new(false),
            gs: RefCell::new(None),
            snd: RefCell::new(None),
            colors: RefCell::new(HashMap::default()),
            fonts: RefCell::new(HashMap::default()),
            bmps: RefCell::new(HashMap::default()),
            texts: RefCell::new(HashMap::default()),
            font_mappings: RefCell::new(Vec::new()),
            creators: RefCell::new(Vec::new()),
            double_click_ms: Cell::new(750),
            factory: RefCell::new(Some(Rc::new(crate::controls::factory::ControlFactory))),
            rz_service_id: Cell::new(ids::SERVICE_GZWIN_CTRL_MGR),
            rz_service_running: Cell::new(false),
        }
    }
}

thread_local! {
    static SND_MGR: RefCell<Option<Rc<dyn SndMgrInterface>>> = const { RefCell::new(None) };
}

/// GetSystemService(452484091, 989354935) for the control manager's Init.
pub fn set_snd_mgr_service(v: Option<Rc<dyn SndMgrInterface>>) {
    let _ = SND_MGR.try_with(|s| *s.borrow_mut() = v);
}

impl WinCtrlMgr {
    /// WinCtrlMgr ctor: SystemService(-1027413233, 0).
    pub fn new() -> Rc<WinCtrlMgr> {
        Rc::new(Self::default())
    }

    pub fn service_id(&self) -> u32 {
        ids::SERVICE_GZWIN_CTRL_MGR
    }

    pub fn set_factory(&self, f: Option<Rc<dyn CtrlFactory>>) {
        *self.factory.borrow_mut() = f;
    }

    fn factory(&self) -> Option<Rc<dyn CtrlFactory>> {
        self.factory.borrow().clone()
    }
}

/// Dropping the manager shuts it down, which shuts the registered control creators down.
impl Drop for WinCtrlMgr {
    fn drop(&mut self) {
        WinCtrlMgrInterface::shutdown(self);
    }
}

/// As the framework's system service, Init and Shutdown are this type's own, while `OnTick` and `OnIdle` come from the base service and both return true. Init does not add it to the tick list; start-up adds it with `AddSystemService`.
impl av_base::Service for WinCtrlMgr {
    fn service_id(&self) -> u32 {
        self.rz_service_id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.rz_service_id.set(id);
    }
    fn service_priority(&self) -> i32 {
        ids::PRIORITY_GZWIN_CTRL_MGR
    }
    fn service_tick_priority(&self) -> i32 {
        ids::TICK_PRIORITY_GZWIN_CTRL_MGR
    }
    fn is_service_running(&self) -> bool {
        self.rz_service_running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.rz_service_running.set(running);
    }
    fn init(&self) -> bool {
        WinCtrlMgrInterface::init(self)
    }
    fn shutdown(&self) -> bool {
        WinCtrlMgrInterface::shutdown(self)
    }
    fn on_tick(&self, _n: u32) -> bool {
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

impl WinCtrlMgrInterface for WinCtrlMgr {
    /// Init brings up the graphic system and sound manager, and registers the 22 default colours.
    fn init(&self) -> bool {
        if self.inited.get() {
            return true;
        }
        self.inited.set(true);
        *self.gs.borrow_mut() = services::gs();
        *self.snd.borrow_mut() = SND_MGR.try_with(|s| s.borrow().clone()).ok().flatten();
        for (id, r, g, b) in DEFAULT_COLORS {
            self.set_default_color_rgb(id, r, g, b);
        }
        true
    }

    /// Shutdown clears every table, removes the creators, and drops the services.
    fn shutdown(&self) -> bool {
        self.colors.borrow_mut().clear();
        let f = std::mem::take(&mut *self.fonts.borrow_mut());
        drop(f);
        let b = std::mem::take(&mut *self.bmps.borrow_mut());
        drop(b);
        self.texts.borrow_mut().clear();
        self.font_mappings.borrow_mut().clear();
        loop {
            let first = self.creators.borrow().first().cloned();
            match first {
                Some(c) => {
                    self.remove_ctrl_creator(&c);
                }
                None => break,
            }
        }
        *self.gs.borrow_mut() = None;
        *self.snd.borrow_mut() = None;
        self.inited.set(false);
        true
    }

    fn system_font(&self, id: i32) -> Option<Rc<dyn FontInterface>> {
        self.fonts.borrow().get(&id).cloned()
    }

    fn set_system_font(&self, id: i32, font: Option<Rc<dyn FontInterface>>) {
        let mut f = self.fonts.borrow_mut();
        f.remove(&id);
        if let Some(font) = font {
            f.insert(id, font);
        }
    }

    fn system_bmp(&self, id: i32) -> Option<Rc<dyn BufferInterface>> {
        self.bmps.borrow().get(&id).cloned()
    }

    fn set_system_bmp(&self, id: i32, bmp: Option<Rc<dyn BufferInterface>>) {
        let mut b = self.bmps.borrow_mut();
        b.remove(&id);
        if let Some(bmp) = bmp {
            b.insert(id, bmp);
        }
    }

    fn create_button_style(
        &self,
        style: u32,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.factory()?.create_button_style(self, style, id, caption, image, image_rect, key_equivalent)
    }

    fn create_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(2, id, caption, image, image_rect, key_equivalent)
    }

    fn create_toggle_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(3, id, caption, image, image_rect, key_equivalent)
    }

    fn create_radio_check(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(4, id, caption, image, image_rect, key_equivalent)
    }

    fn create_label(&self, id: u32, caption: &str) -> Option<WinRef> {
        self.factory()?.create_label(self, id, caption)
    }

    fn create_opt_grp(&self, id: u32, caption: &str, rect: Option<&Rect>) -> Option<WinRef> {
        self.factory()?.create_opt_grp(self, id, caption, rect)
    }

    fn create_win_bmp(&self, id: u32, image: Option<Rc<dyn BufferInterface>>, transparent: bool) -> Option<WinRef> {
        self.factory()?.create_win_bmp(self, id, image, transparent)
    }

    fn create_slider(&self, id: u32, direction: i32, min: i32, max: i32, value: i32) -> Option<WinRef> {
        self.factory()?.create_slider(self, id, direction, min, max, value)
    }

    fn create_scrollbar(&self, id: u32, direction: i32, min: i32, max: i32, value: i32) -> Option<WinRef> {
        self.factory()?.create_scrollbar(self, id, direction, min, max, value)
    }

    fn create_spinner(&self, id: u32, spinner_type: i32, min: i32, max: i32, step: i32, value: i32) -> Option<WinRef> {
        self.factory()?.create_spinner(self, id, spinner_type, min, max, step, value)
    }

    fn create_line_input(&self, id: u32, editable: bool) -> Option<WinRef> {
        self.factory()?.create_line_input(self, id, editable)
    }

    /// Creates a fixed button by calling `CreateButton` with kind 2.
    fn create_fixed_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(2, id, caption, image, image_rect, key_equivalent)
    }

    /// Creates a fixed toggle button by calling `CreateButton` with kind 3.
    fn create_fixed_toggle_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(3, id, caption, image, image_rect, key_equivalent)
    }

    /// Creates a check box by calling `CreateButton` with kind 4.
    fn create_check_box(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(4, id, caption, image, image_rect, key_equivalent)
    }

    /// Creates a radio button by calling `CreateButton` with kind 4.
    fn create_radio_button(
        &self,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        self.create_button_style(4, id, caption, image, image_rect, key_equivalent)
    }

    /// `RegisterCtrlCreator`: removes a previous registration, Init()s the
    /// creator and pushes it at the front.
    fn register_ctrl_creator(&self, c: Rc<dyn CtrlCreator>) -> bool {
        self.remove_ctrl_creator(&c);
        if !c.init() {
            return false;
        }
        self.creators.borrow_mut().insert(0, c);
        true
    }

    /// `RemoveCtrlCreator`: Shutdown(this) and unlink.
    fn remove_ctrl_creator(&self, c: &Rc<dyn CtrlCreator>) -> bool {
        let pos = self.creators.borrow().iter().position(|x| Rc::ptr_eq(x, c));
        let Some(pos) = pos else { return false };
        let x = self.creators.borrow_mut().remove(pos);
        x.shutdown();
        true
    }

    fn create_ctrl(&self, ctrl_type: u32, iid: u32) -> Option<WinRef> {
        let creators = self.creators.borrow().clone();
        for c in creators {
            if let Some(w) = c.create_ctrl(ctrl_type, iid) {
                return Some(w);
            }
        }
        self.create_default_ctrl(ctrl_type, iid)
    }

    fn set_system_snd_vol(&self, vol: i32) {
        if let Some(s) = self.snd.borrow().clone() {
            s.set_system_snd_vol(vol);
        }
    }

    fn get_system_snd_vol(&self) -> i32 {
        self.snd.borrow().clone().map_or(0, |s| s.get_system_snd_vol())
    }

    fn system_snd_id(&self, index: i32) -> u32 {
        self.snd.borrow().clone().map_or(0, |s| s.system_snd_id(index))
    }

    fn set_system_snd_id(&self, index: i32, id: u32) {
        if let Some(s) = self.snd.borrow().clone() {
            s.set_system_snd_id(index, id);
        }
    }

    fn default_color(&self, id: i32) -> u32 {
        let c = self.colors.borrow().get(&id).copied();
        let gs = self.gs.borrow().clone();
        match (c, gs) {
            (Some(c), Some(gs)) => {
                gs.convert_rgb_value_to_native((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>())
            }
            _ => 0,
        }
    }

    fn set_default_color(&self, id: i32, native: u32) {
        let (r, g, b) = match self.gs.borrow().clone() {
            Some(gs) => gs.convert_native_value_to_rgb(native),
            None => (0, 0, 0),
        };
        self.set_default_color_rgb(id, r, g, b);
    }

    fn set_default_color_rgb(&self, id: i32, r: u8, g: u8, b: u8) {
        self.colors.borrow_mut().insert(id, crate::types::pack_rgb(r, g, b));
    }

    fn default_color_rgb(&self, id: i32) -> (u8, u8, u8) {
        match self.colors.borrow().get(&id) {
            Some(&c) => crate::types::unpack_rgb(c),
            None => (0, 0, 0),
        }
    }

    fn default_text(&self, id: i32) -> Option<String> {
        self.texts.borrow().get(&id).cloned()
    }

    fn set_default_text(&self, id: i32, text: Option<&str>) {
        let mut t = self.texts.borrow_mut();
        t.remove(&id);
        if let Some(s) = text {
            t.insert(id, s.to_string());
        }
    }

    fn get_font_mapping(&self, id: i32) -> Option<String> {
        self.font_mappings.borrow().iter().find(|(i, _)| *i == id).map(|(_, s)| s.clone())
    }

    fn get_font_mapping_id(&self, name: &str) -> i32 {
        self.font_mappings
            .borrow()
            .iter()
            // Matching is case-sensitive.
            .find(|(_, s)| s == name)
            .map_or(0, |(i, _)| *i)
    }

    fn set_font_mapping(&self, id: i32, name: Option<&str>) {
        let mut m = self.font_mappings.borrow_mut();
        m.retain(|(i, _)| *i != id);
        if let Some(s) = name {
            m.insert(0, (id, s.to_string()));
        }
    }

    fn get_double_click_time_milliseconds(&self) -> u32 {
        self.double_click_ms.get()
    }

    fn set_double_click_time_milliseconds(&self, ms: u32) {
        self.double_click_ms.set(ms);
    }

    fn create_default_ctrl(&self, ctrl_type: u32, iid: u32) -> Option<WinRef> {
        self.factory()?.create_default_ctrl(self, ctrl_type, iid)
    }
}

/// Creates the control manager as the COM director's start-up does (class-object lookup, then `AddSystemService`), installs it as `WCM()`, and runs Init.
pub fn install() -> Rc<WinCtrlMgr> {
    let m = WinCtrlMgr::new();
    services::set_wcm(Some(m.clone()));
    m.init();
    m
}

/// Object of the control manager. The interface lookup: 583199519 → WinCtrlMgrInterface, else
/// SystemService's (SystemServiceInterface, 1). AddRef/Release: SystemService's, no last-release
/// action.
impl framework::Object for WinCtrlMgr {
    framework::interfaces! { WinCtrlMgr {
        dyn WinCtrlMgrInterface,
        // The system-service interface is answered with no typed face, since service slots here are `av_base::Service`, which has no IID type of its own.
        id crate::ids::IID_IGZSYSTEMSERVICE => |_o| None::<framework::DynObj>,
        dyn framework::Object,
    } }
}
