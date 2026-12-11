use super::*;

/// One recorded `font_acquire` call: name, size, style, code page and flag.
type FontRequest = (String, i32, u32, i32, bool);

struct FontSys(RefCell<Vec<FontRequest>>);
impl av_win::draw::FontSysInterface for FontSys {
    fn font_acquire(
        &self,
        name: &str,
        size: i32,
        style: u32,
        code_page: i32,
        create_if_missing: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        self.0.borrow_mut().push((name.to_string(), size, style, code_page, create_if_missing));
        None
    }
    fn font_acquire_by_id(
        &self,
        _id: i32,
        _size: u32,
        _a: i32,
        _style: u32,
        _flag: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        None
    }
    fn font_release(&self, _font: &Rc<dyn FontInterface>) -> bool {
        true
    }
}

/// A recorder initialised under the test window manager, with an outline already set
/// (`SL::spView3DWin` has no accessor yet).
fn built() -> (Rc<WinAnimationRecorder>, Rc<FontSys>, Rc<av_win::mgr::WindowManager>) {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let fs = Rc::new(FontSys(RefCell::new(Vec::new())));
    av_win::services::set_font_sys(Some(fs.clone()));
    let main = wm.get_main_window().unwrap();
    let o = WinResizableOutline::new();
    let ow: WinRef = o.clone();
    main.child_add(&ow);
    o.set_area(100, 100, 262, 222);
    // The port's Timer counts from the first tick: 0 reads as "stopped".
    while av_win::rz::ticks_ms() == 0 {}
    // The option group's Init (check_btn_font/check_label_font) fails without a WCM system
    // font, and then ChildAdd drops it, as in the original: give it one.
    av_win::services::wcm()
        .expect("RZ::WCM()")
        .set_system_font(av_win::controls::opt_grp::SYS_FONT_DEFAULT, Some(av_win::testing::MonoFont::new(6, 10)));
    let r = WinAnimationRecorder::new();
    *r.outline.borrow_mut() = Some(o);
    let rw: WinRef = r.clone();
    main.child_add(&rw);
    assert!(r.init());
    (r, fs, wm)
}

#[test]
fn r9_o0_30_ctor_defaults() {
    // Constructor defaults: the strings "Animation", "100" and "5"; numeric fields 1, 128, 134217728 (128 MiB), 3 and 1. The ini path stays empty without a global game service.
    let r = WinAnimationRecorder::new();
    assert_eq!(*r.name.borrow(), "Animation");
    assert_eq!(*r.rate.borrow(), "100");
    assert_eq!(*r.time.borrow(), "5");
    assert_eq!(r.delete_bitmaps(), 1);
    assert_eq!(r.max_frames(), 128);
    assert_eq!(r.max_buffer_bytes(), 134217728);
    assert_eq!(r.output_type(), 3);
    assert_eq!(r.recording_tick_driven(), 1);
    assert_eq!((r.run(), r.frame_count(), r.total_frames(), r.frames_remaining(), r.frame_base()), (0, 0, 0, 0, 0));
    assert!(!r.timer.is_timer_running());
    assert!(r.screen_capture.borrow().is_none());
}

#[test]
fn r9_o0_30_init_children() {
    let (r, fs, _wm) = built();
    // Requests the Arial MT font with the values 0, 10, 0 and 1.
    // (The outline's own Init asks for size 14 when it is added.)
    assert!(fs.0.borrow().contains(&("Arial MT".to_string(), 0, 10, 0, true)));
    assert_eq!(r.get_id(), 1791695601);
    assert!(r.get_flag(0x1_0000));
    let a = r.get_area();
    assert_eq!((a.left, a.top, a.right, a.bottom), (4, 4, 288, 103));
    // Children are linked at the front of the list, so `children()` returns them in reverse order of addition.
    let kids: Vec<WinRef> = r.win.children().iter().rev().cloned().collect();
    assert_eq!(kids.len(), 12);
    // The option group is given the area (53, 44, 278, 68) before being added. Its own init resizes it from font metrics when added, so only its origin comes from the recorder.
    let g = kids[11].get_area();
    assert_eq!((g.left, g.top), (53, 44));
    let areas: Vec<(i32, i32, i32, i32)> = kids[..11]
        .iter()
        .map(|k| {
            let a = k.get_area();
            (a.left, a.top, a.right, a.bottom)
        })
        .collect();
    assert_eq!(
        areas,
        vec![
            (3, 7, 54, 27),
            (3, 27, 53, 45),
            (105, 27, 152, 45),
            (3, 48, 52, 64),
            (3, 67, 100, 98),
            (57, 6, 183, 22),
            (57, 27, 103, 44),
            (146, 27, 183, 44),
            (96, 70, 152, 92),
            (159, 70, 215, 92),
            (222, 70, 278, 92),
        ]
    );
    let caps: Vec<String> = kids.iter().take(5).map(|k| k.get_caption()).collect();
    assert_eq!(caps, ["Name:", "Rate (ms):", "Time (s):", "Output:", "Status: Stopped.\nFrame count: 0"]);
    for k in kids.iter().take(5) {
        assert!(k.get_flag(0x200000));
    }
    let texts: Vec<String> = kids[5..8]
        .iter()
        .map(|k| av_win::controls::text_edit::query_text_edit(&**k).unwrap().get_text_string())
        .collect();
    assert_eq!(texts, ["Animation", "100", "5"]);
    let ids: Vec<(u32, String)> = kids[8..11].iter().map(|k| (k.get_id(), k.get_caption())).collect();
    assert_eq!(
        ids,
        [(0x80293a3, "Start".to_string()), (0x80293a4, "Close".to_string()), (0x80293a5, "Snap".to_string())]
    );
    assert!(kids[8].get_flag(2));
    assert!(!kids[10].get_flag(2));
    assert_eq!(as_opt_grp(&*kids[11]).unwrap().get_value(), 3);
    assert!(!r.get_flag(0x800));
    // Initialised: nothing more.
    assert!(r.init());
    assert_eq!(r.win.children().len(), 12);
}

fn set_edit(w: &RefCell<Option<WinRef>>, s: &str) {
    let w = w.borrow().clone().unwrap();
    av_win::controls::text_edit::query_text_edit(&*w).unwrap().set_text_string(s, false);
}

#[test]
fn r9_o0_30_start_stop() {
    let (r, _fs, _wm) = built();
    // No screen capture extension: (the MsgBox path is not run here.)
    *r.screen_capture.borrow_mut() = Some(Rc::new(NoCapture));
    r.put_recording_tick_driven(0); // the tick manager path (SL::ATM) is still todo! in av_lib
    set_edit(&r.name_edit, "My Anim!");
    set_edit(&r.rate_edit, "10");
    set_edit(&r.time_edit, "60");
    r.written_files.borrow_mut().push("x".into());
    assert!(r.start());
    assert_eq!(*r.animation_name.borrow(), "My Anim");
    assert_eq!((r.run(), r.frame_count()), (1, 0));
    // 1000.0 / 10 * 60 = 6000, capped at 128 when the field defaulting to 1 is not applied.
    assert_eq!((r.rate_ms(), r.time_seconds(), r.total_frames(), r.frames_remaining()), (10, 60.0, 128, 128));
    assert!(r.written_files.borrow().is_empty());
    let a = r.capture_area();
    assert_eq!((a.left, a.top, a.right, a.bottom), (101, 101, 261, 221));
    // 160 * 120 * 128 fits within the 134217728-byte budget, so 128 buffers are created.
    assert_eq!(r.bitmaps.borrow().len(), 128);
    assert!(r.timer.is_timer_running());
    assert_eq!(r.btn_start.borrow().as_ref().unwrap().get_caption(), "Stop");
    assert!(r.btn_200.borrow().as_ref().unwrap().get_flag(2));
    assert_eq!(r.status_text.borrow().as_ref().unwrap().get_caption(), "Status: Recording.\nFrame count: 0");
    assert!(r.outline_rc().get_flag(0x200000));
    assert!(!r.start(), "timer running");
    // Stop with no frames: no message box.
    assert!(r.stop());
    assert!(!r.timer.is_timer_running());
    assert!(r.bitmaps.borrow().is_empty());
    assert_eq!(r.btn_start.borrow().as_ref().unwrap().get_caption(), "Start");
    assert!(!r.btn_200.borrow().as_ref().unwrap().get_flag(2));
    assert!(!r.outline_rc().get_flag(0x200000));
    assert!(!r.stop(), "timer stopped");
}

#[test]
fn r9_o0_30_start_frames_and_memory_cap() {
    let (r, _fs, _wm) = built();
    *r.screen_capture.borrow_mut() = Some(Rc::new(NoCapture));
    r.put_recording_tick_driven(0);
    set_edit(&r.rate_edit, "100");
    set_edit(&r.time_edit, "5");
    // The budget is set to three frames of 160 * 120 plus 5 bytes. Since 160 * 120 * 50 exceeds it, the buffer count is the budget divided by one frame, which is 3.
    r.put_max_buffer_bytes(160 * 120 * 3 + 5);
    assert!(r.start());
    assert_eq!((r.total_frames(), r.frames_remaining()), (50, 50));
    assert_eq!(r.bitmaps.borrow().len(), 3);
    assert!(r.stop());
    // A budget below one frame yields no buffers, and the check still holds.
    r.put_max_buffer_bytes(100);
    assert!(r.create_internal_bitmaps());
    assert!(r.bitmaps.borrow().is_empty());
    // Without GS: false.
    av_win::services::set_gs(None);
    assert!(!r.create_internal_bitmaps());
}

#[test]
fn r9_o0_30_cvtt() {
    // cvttsd2si / cvttss2si: out of range is 0x80000000.
    assert_eq!(cvtt_f64(1e12), i32::MIN);
    assert_eq!(cvtt_f64(f64::NAN), i32::MIN);
    assert_eq!(cvtt_f64(-7.9), -7);
    assert_eq!(cvtt_f32(f32::INFINITY), i32::MIN);
    assert_eq!(cvtt_f32(1000.0f32 / 0.0), i32::MIN);
}
