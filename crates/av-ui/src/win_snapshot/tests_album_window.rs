//! B0008: `CreateSnapshotAlbumWindow` builds the album from the retail UI script {0, 0x96a006b0, 0x4a8cc5ea} in `SimCity_1.dat`, makes the album the window's winproc (via `SetWinProc`) and runs `on_init`.
use super::*;
use av_iface::prelude::ctx;
use av_win::win::WinRef;
use std::io::BufReader;

use ::av_networks::fakes::FakeRenderPropertiesInterface;

/// The retail `SimCity_1.dat` as the UIScriptService's resources.
struct Dat(std::path::PathBuf, persist::DBPF);

impl script::ui::service::ScriptResources for Dat {
    fn exists(&self, key: &persist::ResourceKey) -> bool {
        self.1.get_entry(key).is_some()
    }
    fn load(&self, key: &persist::ResourceKey) -> Option<Vec<u8>> {
        let e = self.1.get_entry(key)?;
        let mut r = BufReader::new(std::fs::File::open(&self.0).ok()?);
        self.1.read_entry(&mut r, e).ok()
    }
}

/// The `CreateWindowFromScript` service: the script crate's interpreter over real `Window` windows, as `avenue::sl::sc4_create_window_from_script_opt` runs it (null parent allowed).
struct RealScript(Rc<Dat>);

impl ::av_lib::utility::UIScriptService for RealScript {
    fn create_window_from_script(
        &self,
        key: &av_iface::PersistResourceKey,
        parent: Option<&Rc<dyn WinInterface>>,
        id: u32,
    ) -> Option<Rc<dyn WinInterface>> {
        let mut host = av_win::script_host::WinScriptHost::new();
        let parent_id = parent.map(|p| host.adopt(p.clone()));
        let mut svc = script::ui::UIScriptService::new();
        svc.init();
        let k = persist::ResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        let w = svc.create_window_from_script(&mut host, &*self.0, &k, parent_id, id)?;
        host.window(w).cloned()
    }
    fn create_window_from_script_iid(
        &self,
        _: &av_iface::PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
        _: u32,
        _: *mut *mut std::ffi::c_void,
    ) -> bool {
        unreachable!("CreateSnapshotAlbumWindow uses the three-argument form")
    }
}

/// `cSLBuffer::Load`'s `SL::spRM` with no pictures (the album buffers stay null).
struct NoPictures;
impl ::av_lib::sl_buffer::SLBufferResourceManager for NoPictures {
    fn test_for_key(&self, _: &mut av_iface::PersistResourceKey) -> bool {
        false
    }
    fn get_resource(
        &self,
        _: &av_iface::PersistResourceKey,
        _: u32,
        _: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        _: u32,
    ) -> bool {
        false
    }
    fn get_private_resource(
        &self,
        _: &av_iface::PersistResourceKey,
        _: u32,
        _: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        _: u32,
    ) -> bool {
        false
    }
}

fn install() -> Option<WinRef> {
    let path = framework::install_dir::game_data_dir().unwrap_or_default().join("SimCity_1.dat");
    let Ok(f) = std::fs::File::open(&path) else {
        eprintln!("skipped: needs the Steam install of SimCity 4 Deluxe ({})", path.display());
        return None;
    };
    let dbpf = persist::DBPF::read(&mut BufReader::new(f)).expect("SimCity_1.dat");
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
    av_win::services::wcm().unwrap().set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(font));
    ctx().add_service_face::<dyn ::av_lib::utility::UIScriptService>(
        ::av_lib::utility::SID_UI_SCRIPT_SERVICE,
        Rc::new(RealScript(Rc::new(Dat(path, dbpf)))),
    );
    ctx().set_sp_rm_buffer(Some(Rc::new(NoPictures)));
    ctx().set_render_properties(Some(
        FakeRenderPropertiesInterface::new("rp") as Rc<dyn av_iface::RenderPropertiesInterface>
    ));
    // No exemplar is found, so the time stays at time(0).
    ctx().set_rm(Some(Rc::new(av_iface::sl::FnResourceManager {
        get_resource: Some(Box::new(|_, _| None)),
        ..Default::default()
    })));
    wm.get_main_window()
}

fn uninstall() {
    ctx().remove_service(::av_lib::utility::SID_UI_SCRIPT_SERVICE);
    ctx().set_sp_rm_buffer(None);
    ctx().set_render_properties(None);
    ctx().set_rm(None);
}

/// Behaviour: `CreateSnapshotAlbumWindow` gets window 0xa8cd3ee from the real script, fills the
/// parent (640 x 480 without one), centres the two frames, makes the album the window's winproc
/// (`SetWinProc`, which sends attach and relayout to it) and runs `on_init`. The eight buttons and
/// the list notify the album window, the list/text members are the script's controls, the image
/// view sits in frame 0xa8cd3ff with the areas of 0xa8cd400/0xa8cd401 as its rects, and a further
/// field is set.
/// Why: before B0008 every path through it panicked (todo! in `SetWinProc` and `on_init`).
#[test]
fn b0008_create_snapshot_album_window_from_the_real_script() {
    let Some(_main) = install() else { return };
    let base = std::env::temp_dir().join(format!("sc4_b0008_{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let proc_ = SnapshotAlbumWinProc::new();
    proc_.album.borrow_mut().base_path = EngineString::from_str(&format!("{}/", base.display()));
    let w = proc_.album.borrow_mut().create_snapshot_album_window();
    assert_eq!(w.get_id(), ALBUM_WINDOW_ID);
    // (0, 0, W, H) of the parent the script service gave it, 640 x 480 without one.
    let (pw, ph) = w.get_parent_win().map_or((640, 480), |p| (p.get_w(), p.get_h()));
    assert_eq!((w.get_l(), w.get_t(), w.get_w(), w.get_h()), (0, 0, pw, ph));
    for id in [FRAME_SIZE_IN_ID, FRAME_SIZE_OUT_ID] {
        let f = w.get_child_window_from_id_recursive(id).unwrap();
        assert_eq!((f.get_l(), f.get_t()), ((pw - f.get_w()) >> 1, (ph - f.get_h()) >> 1), "{id:#x} centred");
    }

    // SetWinProc: the window holds this album as its procedure.
    let held = av_win::controls::r#gen::as_win_gen(&*w).unwrap().get_win_proc().expect("winproc");
    let mine: Rc<dyn av_win::win::WinProcInterface> = proc_.clone();
    assert!(Rc::ptr_eq(&held, &mine));
    assert!(
        held.query_interface(IID_IGZWINPROC) && held.query_interface(IID_IGZUNKNOWN) && !held.query_interface(0x1234)
    );

    let a = proc_.album.borrow();
    assert!(Rc::ptr_eq(a.win.as_ref().unwrap(), &w));
    assert!(a.initialized, "on_init ran (+0xc)");
    for id in ALBUM_NOTIFYING_CHILDREN {
        let c = w.get_child_window_from_id_recursive(id).unwrap();
        let t = c.get_notification_target().unwrap_or_else(|| panic!("{id:#x} has no target"));
        assert!(Rc::ptr_eq(&t, &w), "{id:#x} notifies the album window");
    }
    let id_of = |x: &dyn WinInterface| x.get_id();
    assert_eq!(id_of(a.album_list.as_ref().unwrap().as_igzwin()), ALBUM_LIST_ID);
    assert_eq!(id_of(a.title_edit.as_deref().unwrap()), ALBUM_TITLE_EDIT_ID);
    assert_eq!(id_of(a.description_edit.as_deref().unwrap()), ALBUM_DESCRIPTION_EDIT_ID);
    assert_eq!(id_of(a.count_text.as_deref().unwrap()), ALBUM_COUNT_TEXT_ID);
    assert_eq!(id_of(&**a.size_in_button.as_ref().unwrap()), BUTTON_SIZE_IN_ID);
    let extra = a.bmp_view.clone().expect("the image view (+0x38)");
    let frame = w.get_child_window_from_id_recursive(FRAME_SIZE_OUT_ID).unwrap();
    let parent = extra.view.get_parent_win().expect("the view joined a frame");
    assert!(Rc::ptr_eq(&parent, &frame));
    let r = |id| {
        let r = w.get_child_window_from_id_recursive(id).unwrap().get_area();
        [r.left, r.top, r.right, r.bottom]
    };
    assert_eq!(extra.st.borrow().rect_small, r(ALBUM_VIEW_RECT_SMALL_ID));
    assert_eq!(extra.st.borrow().rect_large, r(ALBUM_VIEW_RECT_BIG_ID));
    assert_eq!(extra.st.borrow().should_fit_image_at_size_in, true, "SetShouldFitImageAtSizeIn(true)");
    assert_eq!(extra.st.borrow().size_in, true, "SetSizeInOut(false) then (true)");
    assert!(WinInterface::get_flag(&*extra.view, ALBUM_VIEW_FLAG));
    assert!(a.album_dirs.is_empty(), "an empty album directory");
    drop(a);

    // The window's messages reach the album: the size limits (0xa2bf8ad2) are its own.
    let rects = Rc::new(av_win::controls::r#gen::WinProcRects {
        p1: Rc::new(std::cell::Cell::new(framework::math::Rect { left: 0, top: 0, right: 0, bottom: 0 })),
        p2: Rc::new(std::cell::Cell::new(framework::math::Rect { left: 0, top: 0, right: 0, bottom: 0 })),
    });
    let obj = av_win::message::WinPayload::Rects(rects.clone());
    assert!(held.do_win_msg(&*w, av_win::controls::r#gen::msg_type::GET_SIZE_LIMITS, 0, 0, 0, Some(&obj)));
    assert_eq!(rects.p1.get(), framework::math::Rect { left: 100, top: 100, right: 1000, bottom: 1000 });

    let _ = std::fs::remove_dir_all(&base);
    uninstall();
}
