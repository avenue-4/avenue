//! The `Window` objects of the audio preferences window proc as the slot objects (`ComObj`) the
//! dialog calls (`av_audio::audio_preferences`): the script window, its `WinInterface` face, the buttons,
//! sliders and the song grid, the window manager and the location saver, the string table, the slot
//! buffer images and the property lookup over a property holder.
//!
//! Structural differences from the original game:
//! - One adapter type (`WinObj`) per `Window` window and face. The port's windows are a single
//!   `Rc<dyn WinInterface>`, so every face shares the same window; `AsWin` hands out one cached
//!   `WinInterface` face per adapter, so the dialog's pointer comparisons (`DoWinProcMessage`) hold.
//! - The pointers passed as integers (the button image of the slot buffer, the focus window of
//!   `DoModalWin`) are handles: the image is kept in a table keyed by the buffer's address, the
//!   focus window is its `Window` handle (`WindowManager::window_from_handle`).
//! - `SetWinProc(this)` reaches the dialog through `av_audio::audio_preferences::me_win_proc()`,
//!   because `VArg::Me` carries no reference; the win proc `Window` calls is
//!   [`AudioPrefsWinProcBridge`].

use framework::collections::HashMap;
use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

use av_audio::audio_preferences::{AudioPreferencesWinProc, ComObj, VArg, VRet};
use av_win::controls::btn::WinBtnInterface;
use av_win::controls::grid::WinGridInterface;
use av_win::controls::{btn, r#gen as wgen, grid, slider};
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef, WindowManager};
use framework::cast::*;

/// WinBtnInterface (`GetChildAs` `0x8810`).
pub const IID_IGZWINBTN: u32 = 0x8810;
/// WinSliderInterface (`InitDialog`, 0x21325207).
pub const IID_IGZWINSLIDER: u32 = 0x2132_5207;
/// WinGridInterface (`InitDialog`, 0xdaa6b9be).
pub const IID_IGZWINGRID: u32 = 0xdaa6_b9be;
/// WinGenInterface (`ShowDialog`, 0x5386d516).
pub const IID_IGZWINGEN: u32 = 0x5386_d516;
/// WinInterface (0x22ba0121, _`EnableWindow`).
pub const IID_IGZWIN: u32 = 0x22ba_0121;

fn int(args: &[VArg], i: usize) -> u64 {
    match args.get(i) {
        Some(VArg::I(v)) => *v,
        _ => 0,
    }
}

/// The interface of a [`WinObj`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// WinInterface (the Window subobject).
    Win,
    /// The script window.
    Gen,
    /// WinBtnInterface.
    Btn,
    /// WinSliderInterface.
    Slider,
    /// WinGridInterface.
    Grid,
}

/// A `Window` window seen through one of its interfaces (see the module doc).
pub struct WinObj {
    pub win: WinRef,
    pub face: Face,
    me: Weak<WinObj>,
    as_win: OnceCell<Rc<WinObj>>,
}

impl WinObj {
    pub fn new(win: WinRef, face: Face) -> Rc<WinObj> {
        Rc::new_cyclic(|me| WinObj { win, face, me: me.clone(), as_win: OnceCell::new() })
    }

    /// `AsWin()`: the cached WinInterface face (itself for [`Face::Win`]).
    pub fn as_igz_win(&self) -> Rc<WinObj> {
        if self.face == Face::Win {
            return self.me.upgrade().expect("WinObj alive");
        }
        self.as_win.get_or_init(|| WinObj::new(self.win.clone(), Face::Win)).clone()
    }

    /// The face of `win` that answers `iid` (`GetChildAs` and the interface lookup of the original).
    pub fn for_iid(win: WinRef, iid: u32) -> Rc<WinObj> {
        let face = match iid {
            IID_IGZWINBTN => Face::Btn,
            IID_IGZWINSLIDER => Face::Slider,
            IID_IGZWINGRID => Face::Grid,
            IID_IGZWINGEN => Face::Gen,
            _ => Face::Win,
        };
        WinObj::new(win, face)
    }
}

/// The window behind a slot object the dialog passes back (`None` for a null pointer).
pub fn win_of(o: Option<&Rc<dyn ComObj>>) -> Option<WinRef> {
    let o = o?;
    Some(o.window().unwrap_or_else(|| panic!("not a GZWin slot object")))
}

fn obj_arg(args: &[VArg], i: usize) -> Option<WinRef> {
    match args.get(i) {
        Some(VArg::Obj(o)) => win_of(o.as_ref()),
        _ => None,
    }
}

thread_local! {
    /// The images cSLBuffer +8 handed out, by the buffer's address (see the module doc).
    static IMAGES: RefCell<HashMap<u64, Rc<dyn av_win::draw::BufferInterface>>> = RefCell::new(HashMap::default());
}

/// Returns the image as the integer passed to `SetBuffer` for the buffer built from `(key, 1, 0)`; returns 0 when the image did not load.
pub fn sl_buffer_image(ty: u32, group: u32, instance: u32) -> u64 {
    let Some(b) = crate::sl::sl_buffer_load(ty, group, instance) else { return 0 };
    let h = Rc::as_ptr(&b).cast::<()>() as usize as u64;
    IMAGES.with(|m| m.borrow_mut().insert(h, b));
    h
}

/// The image of a [`sl_buffer_image`] handle (`None` for 0).
pub fn image_of(h: u64) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    if h == 0 {
        return None;
    }
    Some(
        IMAGES
            .with(|m| m.borrow().get(&h).cloned())
            .unwrap_or_else(|| panic!("cIGZBuffer {h:#x}: not an image of cSLBuffer")),
    )
}

/// `new WinBtn()` (640 bytes, `0x10_027f`... ctor) as its WinBtnInterface face.
pub fn new_win_btn() -> Rc<dyn ComObj> {
    WinObj::new(btn::WinBtn::new(), Face::Btn)
}

impl WinObj {
    fn btn(&self) -> &dyn WinBtnInterface {
        btn::as_btn(&*self.win).expect("cIGZWinBtn")
    }
    fn slider(&self) -> &dyn slider::WinSliderInterface {
        slider::as_slider(&*self.win).expect("cIGZWinSlider")
    }
    fn grid(&self) -> Rc<dyn WinGridInterface> {
        grid::query_grid(&*self.win).expect("cIGZWinGrid")
    }

    fn win_slot(&self, off: u16, args: &[VArg], r: &mut VRet) {
        let w = &self.win;
        match off {
            // GetWindowManager()
            0x30 => r.obj = w.get_window_manager().map(|m| Rc::new(WinMgrObj(m)) as Rc<dyn ComObj>),
            // GetChildAsRecursive(id, iid, void**)
            0x128 => {
                let iid = int(args, 1).trunc::<u32>();
                let c = w.get_child_as_recursive(int(args, 0).trunc::<u32>(), iid);
                r.i = u64::from(c.is_some());
                r.obj = c.map(|c| WinObj::for_iid(c, iid) as Rc<dyn ComObj>);
            }
            // GetFlag(tWinFlag)
            0x218 => r.i = u64::from(w.get_flag(int(args, 0).trunc::<u32>())),
            // SetFlag(tWinFlag, bool)
            0x220 => r.i = u64::from(w.set_flag(int(args, 0).trunc::<u32>(), int(args, 1).trunc::<u8>() != 0)),
            // IsVisible()
            0x238 => r.i = u64::from(w.is_visible()),
            // SetNotificationTarget(WinInterface*)
            0x2b0 => w.set_notification_target(obj_arg(args, 0).as_ref()),
            // SetFillColor(u8, u8, u8)
            0x338 => w.set_fill_color_rgb3(
                int(args, 0).trunc::<u8>(),
                int(args, 1).trunc::<u8>(),
                int(args, 2).trunc::<u8>(),
            ),
            _ => unreachable!("cIGZWin +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
    }

    fn gen_slot(&self, off: u16, args: &[VArg], r: &mut VRet) {
        match off {
            0x18 => r.obj = Some(self.as_igz_win()),
            // SetWinProc(WinProcInterface*): the dialog passes itself.
            0x38 => {
                let p = match args.first() {
                    Some(VArg::Me) => {
                        let wp =
                            av_audio::audio_preferences::me_win_proc().expect("SetWinProc(this) outside the dialog");
                        Some(Rc::new(AudioPrefsWinProcBridge(Rc::downgrade(&wp))) as Rc<dyn WinProcInterface>)
                    }
                    _ => None,
                };
                let g = wgen::as_win_gen(&*self.win).expect("cIGZWinGen");
                r.i = u64::from(g.set_win_proc(p));
            }
            _ => unreachable!("cIGZWinGen +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
    }

    fn btn_slot(&self, off: u16, args: &[VArg], r: &mut VRet) {
        let b = self.btn();
        match off {
            0x18 => r.obj = Some(self.as_igz_win()),
            0x28 => r.i = u64::from(b.set_btn_flag(int(args, 0).trunc::<u32>(), int(args, 1).trunc::<u8>() != 0)),
            0x48 => r.i = u64::from(b.set_checked(int(args, 0).trunc::<u8>() != 0)),
            0x50 => r.i = u64::from(b.is_checked()),
            // SetStyle(int, BufferInterface*, IntRect const*): the dialog passes null image and rect.
            0x60 => r.i = u64::from(b.set_style(int(args, 0).trunc::<i32>(), image_of(int(args, 1)), None)),
            0x88 => r.i = u64::from(b.set_buffer(image_of(int(args, 0)))),
            0x168 => r.i = u64::from(b.set_sound_id(int(args, 0).trunc::<i32>(), int(args, 1).trunc::<u32>())),
            0x178 => b.iface_set_id(int(args, 0).trunc::<u32>()),
            _ => unreachable!("cIGZWinBtn +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
    }

    fn slider_slot(&self, off: u16, args: &[VArg], r: &mut VRet) {
        let s = self.slider();
        match off {
            0x18 => r.obj = Some(self.as_igz_win()),
            0x20 => r.i = u64::from(s.get_value().cast_unsigned()),
            0x28 => r.i = u64::from(s.set_value(int(args, 0).trunc::<i32>())),
            0x30 => s.set_minimum_value(int(args, 0).trunc::<i32>()),
            0x40 => s.set_maximum_value(int(args, 0).trunc::<i32>()),
            _ => unreachable!("cIGZWinSlider +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
    }

    fn grid_slot(&self, off: u16, args: &[VArg], r: &mut VRet) {
        let g = self.grid();
        let i = |n: usize| int(args, n).trunc::<i32>();
        match off {
            0x28 => r.obj = Some(self.as_igz_win()),
            0x50 => g.set_grid_flag(int(args, 0).trunc::<u32>()),
            0x60 => g.clear_grid_flag(int(args, 0).trunc::<u32>()),
            0x88 => r.i = u64::from(g.set_default_font_color(int(args, 0).trunc::<u32>(), i(1))),
            0x138 => r.i = u64::from(g.set_selection_rules(i(0), i(1))),
            0x140 => r.i = u64::from(g.get_selection_count().cast_unsigned()),
            // GetSelection(CellCoordinates*, int& n): n is 1 on entry (l44); `words` is the cell.
            0x150 => {
                let mut v = Vec::new();
                let mut n = 1;
                g.get_selection_array(Some(&mut v), &mut n);
                r.i = u64::from(n.cast_unsigned());
                if let Some(c) = v.first() {
                    r.words = vec![c.col.cast_unsigned(), c.row.cast_unsigned()];
                }
            }
            0x170 => r.i = u64::from(g.clear_selection()),
            0x208 => r.i = u64::from(g.set_column_width(i(0), i(1), i(2))),
            0x310 => r.i = u64::from(g.clear_all_cells()),
            0x328 => r.i = u64::from(g.delete_rows(i(0), i(1), i(2))),
            // SetCellTextValue(col, row, char const*, len, mode, bool)
            0x380 => {
                let text = match args.get(2) {
                    Some(VArg::Str(s)) => Some(s.clone()),
                    _ => None,
                };
                r.i = u64::from(g.set_cell_text_value(
                    i(0),
                    i(1),
                    text.as_deref().map(str::as_bytes),
                    int(args, 3).trunc::<u32>(),
                    i(4),
                    int(args, 5).trunc::<u8>() != 0,
                ));
            }
            // SetCellWindow(col, row, WinInterface*, bool, bool, int)
            0x3a0 => {
                let w = obj_arg(args, 2);
                r.i = u64::from(g.set_cell_window(
                    i(0),
                    i(1),
                    w.as_ref(),
                    int(args, 3).trunc::<u8>() != 0,
                    int(args, 4).trunc::<u8>() != 0,
                    i(5),
                ));
            }
            _ => unreachable!("cIGZWinGrid +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
    }
}

impl ComObj for WinObj {
    fn window(&self) -> Option<WinRef> {
        Some(self.win.clone())
    }
    fn as_igz_win_face(&self) -> Option<Rc<dyn ComObj>> {
        Some(self.as_igz_win() as Rc<dyn ComObj>)
    }
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        let mut r = VRet::default();
        if off == 0x8 || off == 0x10 {
            r.i = 1;
            return r;
        }
        match self.face {
            Face::Win => self.win_slot(off, args, &mut r),
            Face::Gen => self.gen_slot(off, args, &mut r),
            Face::Btn => self.btn_slot(off, args, &mut r),
            Face::Slider => self.slider_slot(off, args, &mut r),
            Face::Grid => self.grid_slot(off, args, &mut r),
        }
        r
    }
}

/// The window manager as a slot object: what `EndDialog` and `DoModalWin` call (posting a message,
/// destroying a window, getting and setting the focus, checking that a window is valid, and running a
/// modal window).
pub struct WinMgrObj(pub Rc<WindowManager>);

impl ComObj for WinMgrObj {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        let m = &self.0;
        let mut r = VRet::default();
        let handle = |w: Option<WinRef>| m.window_from_handle(int(args, 0)).or(w);
        match off {
            0x8 | 0x10 => r.i = 1,
            // WinMsgPost(type, WinInterface*, param)
            0x48 => {
                let w = obj_arg(args, 1);
                r.i = u64::from(m.win_msg_post(
                    int(args, 0).trunc::<u32>(),
                    av_win::win::handle_of(w.as_ref()),
                    int(args, 2),
                ));
            }
            0xb8 => {
                if let Some(w) = obj_arg(args, 0) {
                    r.i = u64::from(m.destroy_window(&w));
                }
            }
            // IsWindowValid(WinInterface*): the focus window as its handle.
            0xc0 => r.i = u64::from(int(args, 0) != 0 && m.is_window_valid(handle(None).as_ref())),
            0x120 => r.i = av_win::win::handle_of(m.get_focus().as_ref()),
            0x128 => r.i = av_win::win::handle_of(m.set_focus(handle(None).as_ref()).as_ref()),
            0x148 => {
                let w = obj_arg(args, 0).expect("DoModalWin(null)");
                r.i = u64::from(m.do_modal_win(&w));
            }
            _ => unreachable!("cIGZWinMgr +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
        r
    }
}

/// The location saver as a slot object: `SaveWindowLocation` and `RestoreWindowLocation`.
pub struct WinLocationSaverObj(pub Rc<dyn av_iface::ISLWinLocationSaver>);

impl ComObj for WinLocationSaverObj {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        let mut r = VRet::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x28 => r.i = u64::from(self.0.save_window_location(obj_arg(args, 0).as_ref())),
            0x48 => {
                r.i = u64::from(
                    self.0.restore_window_location(obj_arg(args, 0).as_ref(), int(args, 1).trunc::<u8>() != 0),
                );
            }
            _ => unreachable!("cISLWinLocationSaver +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
        r
    }
}

/// The graphics system, used as this dialog's slot object; RGB-to-native colour conversion goes through `ConvertRGBValueToNative(r, g, b)`.
pub struct GsObj(pub Rc<dyn av_win::draw::GraphicSystemInterface>);

impl ComObj for GsObj {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        let mut r = VRet::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x118 => {
                r.i = u64::from(self.0.convert_rgb_value_to_native(
                    int(args, 0).trunc::<u8>(),
                    int(args, 1).trunc::<u8>(),
                    int(args, 2).trunc::<u8>(),
                ));
            }
            _ => unreachable!("RZ::GS() +{off:#x}: not called by cSC4AudioPreferencesWinProc"),
        }
        r
    }
}

/// Reads a u32 property from the holder. Looks up the property by id and returns false if it is absent. Otherwise it fetches the property's value and reads it as a u32 with `GetValUint32`, returning that result.
pub fn get_property_value_u32(holder: &dyn ComObj, id: u32, out: &mut u32) -> bool {
    let Some(prop) = holder.vcall(0x28, &[VArg::I(u64::from(id))]).obj else { return false };
    let var = prop.vcall(0x30, &[]).obj.expect("GetPropertyValue: the original dereferences it unchecked");
    let r = var.vcall(0xc0, &[VArg::Out]);
    if let Some(&v) = r.words.first() {
        *out = v;
    }
    r.b()
}

/// Creates a window from a script through the service and returns it as the requested `iid` interface.
/// Returns `None` if the service does not create the window or the window does not support `iid`.
pub fn create_window_from_script(
    ty: u32,
    group: u32,
    instance: u32,
    parent: Option<&Rc<dyn ComObj>>,
    id: u32,
    iid: u32,
) -> Option<Rc<dyn ComObj>> {
    let key = av_iface::PersistResourceKey { type_id: ty, group_id: group, instance_id: instance };
    let parent = win_of(parent);
    let w = crate::sl::create_window_from_script_opt(&key, parent.as_ref(), id)?;
    w.query_interface(iid).then(|| WinObj::for_iid(w, iid) as Rc<dyn ComObj>)
}

/// The audio preferences window proc as the window proc `Window` calls (`DoWinProcMessage`): the
/// window goes back as the dialog's own `WinInterface` face (`f8->AsWin()` or `f10->AsWin()`) when
/// it is one of them, so its pointer comparisons see the same object.
pub struct AudioPrefsWinProcBridge(pub Weak<AudioPreferencesWinProc>);

impl AudioPrefsWinProcBridge {
    fn face_of(o: Option<&Rc<dyn ComObj>>, win: &dyn WinInterface) -> Option<Rc<dyn ComObj>> {
        let o = o?;
        let w = o.window()?;
        if !av_win::win::same(&w, win) {
            return None;
        }
        o.as_igz_win_face()
    }
}

impl WinProcInterface for AudioPrefsWinProcBridge {
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let Some(wp) = self.0.upgrade() else { return false };
        let f8 = wp.script_window.borrow().clone();
        let f10 = wp.music_list_grid.borrow().clone();
        let face = Self::face_of(f8.as_ref(), win).or_else(|| Self::face_of(f10.as_ref(), win));
        let Some(face) = face else { return false };
        wp.do_win_proc_message(&face, msg)
    }
}

#[cfg(test)]
mod tests;
