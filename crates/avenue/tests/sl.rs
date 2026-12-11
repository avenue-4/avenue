//! Tests the `Lib` glue in crates/avenue/src/sl.rs.
//! The app-init-1 hook runs on stubs: it must make the same `GetSystemService` lookups in the same order and end with the same globals set.
//! String loading uses the resource key sequence (group + language, then group) and replaces U+2022 with U+200B.
//! The game-data tests (skipped without the game) load the region name caption of layout 0xaa920991 and build its window tree.
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use avenue::iface::{PersistResourceManagerInterface, ResourceKey, SegmentRef};
use avenue::sl;

fn reset() {
    sl::clear();
    av_iface::prelude::ctx().clear_services();
}

/// `LM()` with the current language 1 (the port's manager never answers 0,
/// so the driver's language-0 case has no Rust counterpart).
fn lm_service() {
    av_iface::prelude::ctx().add_service_face_any(
        framework::language::LANGUAGE_SERVICE_ID,
        framework::language::LANGUAGE_MANAGER_IID,
        Rc::new(RefCell::new(framework::language::LanguageManager::new())),
    );
}

// ---- OnAppInit1 ----

struct NoMs2;
impl framework::message2::MessageServer2Interface for NoMs2 {
    fn message_send(&self, _: &framework::message2::MessageRef) -> bool {
        unimplemented!()
    }
    fn message_post(&self, _: &framework::message2::MessageRef, _: bool) -> bool {
        unimplemented!()
    }
    fn add_notification(&self, _: &framework::message2::TargetRef, _: u32) -> bool {
        unimplemented!()
    }
    fn remove_notification(&self, _: &framework::message2::TargetRef, _: u32) -> bool {
        unimplemented!()
    }
    fn general_message_post_to_target(
        &self,
        _: &framework::message2::MessageRef,
        _: &framework::message2::TargetRef,
    ) -> bool {
        unimplemented!()
    }
    fn cancel_general_message_posts_to_target(&self, _: &framework::message2::TargetRef) -> bool {
        unimplemented!()
    }
    fn on_tick(&self, _: u32) -> bool {
        unimplemented!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unimplemented!()
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {
        unimplemented!()
    }
}

/// `OnAppInit2` copies the app's window field into both globals. The windowed app type is not
/// ported yet (its constructor is still a todo), so only the null case is reachable: the app's
/// window is not there yet and both globals follow it.
#[test]
fn on_app_init2_follows_the_app_window() {
    reset();
    let _app = avenue::app::Application::new("SimCity 4");
    assert!(sl::on_app_init2());
    assert!(sl::win_app().is_none() && sl::with(|g| g.win_app_win.is_none()));
    reset();
}

// ---- the context's app scope (docs/CONTRACT-TESTS.md) ----

/// The create hook stores spSC4 and nothing else. The init-1 hook then fills the app globals from spSC4's getters and the framework's services, in a fixed order, and writes a service global only when the lookup found the service.
/// With the command server, the resource manager and the message server 2 registered (no graphic, sound, debug display, v1 message server or texture binding factory): spCCM, spCommandServer, spRenderProperties, spGF, spPreferences, spStringDetokenizer, spWinLocationSaver, spGlyphTextureManager, spLua, spGS (null: stored unconditionally), spRM, spFeatureManager, spMS2. spGS2 and spGDriver are not written when spGS is null; spRDD, spSS, spMS and spTextureBindingFactory are not written without their service.
/// Each store of the init-1 hook is guarded by `if (l != 0)` for spRM, spRDD, spSS, spMS, spMS2 and spTextureBindingFactory. spGS2 is obtained through spGS->the interface lookup only when spGS is not null, and spGDriver only when spGS2 is not null.
/// Why: the app's Init runs the init-1 hook before its own services' Init. A global written where it should keep its old value (or stay null) hands its readers another object.
#[test]
fn on_app_init1_writes_the_app_scope_in_the_original_order() {
    let create = av_testkit::original!("SL::OnAppCreate", "OnAppCreate stores spSC4 only");
    let fact = av_testkit::original!(
        "SL::OnAppInit1",
        "OnAppInit1 stores the app globals in this order, the services only when found"
    );
    on_app_init1_scope_with(false, create, fact);
}

struct NoSnd;
impl av_iface::sl::SndSysInterface for NoSnd {
    fn event_create(
        &self,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
    ) -> Option<Rc<dyn av_iface::sl::SndEventStd>> {
        None
    }
    fn do_event(&self, _: &Rc<dyn av_iface::sl::SndEventStd>) -> bool {
        false
    }
}

/// When the sound system and texture binding factory are registered, app init stores them in `spSS` and `spTextureBindingFactory`, as the same objects the services hold. The stores happen in this order: spRM, spFeatureManager, spSS, spMS2, spTextureBindingFactory, with the last two at the end of the function.
/// Each is stored only if its lookup returns a non-null value: `spSS` after the spRDD lookup, and `spTextureBindingFactory` as the final lookup.
/// Why: without this, readers of these slots (sound events in the view input control, the glyph texture manager) would get null, because the values were held only as `dyn Any` and never mirrored into these slots.
#[test]
fn on_app_init1_stores_the_sound_system_and_the_texture_binding_factory() {
    let create = av_testkit::original!("SL::OnAppCreate", "OnAppCreate stores spSC4 only");
    let fact = av_testkit::original!(
        "SL::OnAppInit1",
        "OnAppInit1 stores the app globals in this order, the services only when found"
    );
    on_app_init1_scope_with(true, create, fact);
}

fn on_app_init1_scope_with(with_ss_tbf: bool, create: av_testkit::Original, fact: av_testkit::Original) {
    use av_testkit::api::{SlFn, SlotSet};
    use avenue::ids::*;
    reset();
    let w = av_testkit::World::builder().build();
    let _app = avenue::app::Application::new("SimCity 4");
    let cmd = av_lib::command::CommandServerImpl::new(Rc::new(|| None));
    let cmd_face: Rc<dyn av_iface::sl::CommandServerInterface> = cmd.clone();
    // The app's resource manager (what Application registers under 0x056b906e): spRM is its
    // PersistResourceManagerInterface face.
    let rm = avenue::res::ResourceManager::new();
    let rm_dyn: Rc<dyn PersistResourceManagerInterface> = rm.clone();
    let ms2: Rc<dyn framework::message2::MessageServer2Interface> = Rc::new(NoMs2);
    av_iface::prelude::ctx().add_service_face_any(SID_COMMAND_SERVER, IID_IGZCOMMANDSERVER, cmd_face);
    av_iface::prelude::ctx().add_service_face_any(SID_RESOURCE_MANAGER, IID_IGZPERSISTRESOURCEMANAGER, rm_dyn);
    av_iface::prelude::ctx().add_service_face_any(SID_MESSAGE_SERVER2, IID_IGZMESSAGESERVER2, ms2);
    let snd: Rc<dyn av_iface::sl::SndSysInterface> = Rc::new(NoSnd);
    let tbf: Rc<dyn av_iface::TextureBindingFactoryInterface> = av_scene3d::com::TextureBindingFactoryCom::new();
    if with_ss_tbf {
        av_iface::prelude::ctx().add_service_face_any(SID_SOUND_SYSTEM, IID_IGZSNDSYS, snd.clone());
        av_iface::prelude::ctx().add_service_face_any(
            SID_TEXTURE_BINDING_FACTORY,
            IID_IS3DTEXTUREBINDINGFACTORY,
            tbf.clone(),
        );
    }
    assert!(sl::on_app_init1(), "{fact}");
    if with_ss_tbf {
        let got = ctx().ss();
        assert!(Rc::ptr_eq(&got, &snd), "{fact}");
        let got = ctx().texture_binding_factory();
        assert!(Rc::ptr_eq(&got, &tbf), "{fact}");
    }
    let sets = w.slot_sets();
    let by =
        |f: SlFn| -> Vec<&'static str> { sets.iter().filter(|s: &&SlotSet| s.by == Some(f)).map(|s| s.slot).collect() };
    assert_eq!(by(SlFn::AppCreate), ["spSC4"], "{create}");
    let mut want = vec![
        "spCCM",
        "spCommandServer",
        "spRenderProperties",
        "spGF",
        "spPreferences",
        "spStringDetokenizer",
        "spWinLocationSaver",
        "spGlyphTextureManager",
        "spLua",
        "spGS",
        "spRM",
        "spFeatureManager",
    ];
    if with_ss_tbf {
        want.extend(["spSS", "spMS2", "spTextureBindingFactory"]);
    } else {
        want.push("spMS2");
    }
    assert_eq!(by(SlFn::AppInit1), want, "{fact}");
    drop(w);
    reset();
}

// ---- real data ----

mod common;

fn game_data() -> Option<std::path::PathBuf> {
    common::game_data_dir().map(|d| d.join("SimCity_1.dat"))
}

/// spRM over `SimCity_1.dat` and English/SimCityLocale.dat (where the `LText`
/// captions live), the segments registered directly.
fn game_rm() -> Option<Rc<dyn PersistResourceManagerInterface>> {
    let path = game_data()?;
    let rm = avenue::res::ResourceManager::new();
    for p in [path.clone(), path.parent()?.join("English/SimCityLocale.dat")] {
        let seg: SegmentRef = avenue::res::PackedFileSegment::new();
        if !(seg.init() && seg.set_path(p.to_str()?) && seg.open(true, false)) {
            return None;
        }
        rm.register_db_segment(seg);
    }
    let rm: Rc<dyn PersistResourceManagerInterface> = rm;
    Some(rm)
}

#[test]
fn sl_string_game_data() {
    let Some(rm) = game_rm() else { return };
    reset();
    lm_service();
    sl::update(|g| g.rm = Some(rm));
    // The caption of the region name in layout 0xaa920991.
    let s = sl::sl_string(0x6a231eaa, 0x0a8b9b9a).expect("caption resource");
    assert!(!s.is_empty(), "empty caption");
    assert!(!s.contains('\u{2022}'));
    reset();
}

#[test]
fn create_window_from_script_game_data() {
    let Some(rm) = game_rm() else { return };
    reset();
    let (wm, _gs) = av_win::testing::setup(1024, 768);
    let main = wm.get_main_window().unwrap();
    let mut svc = script::ui::UIScriptService::new();
    svc.init();
    let svc = Rc::new(RefCell::new(svc));
    let rm_dyn = rm.clone();
    av_iface::prelude::ctx().add_service_face_any(
        avenue::ids::SID_UI_SCRIPT_SERVICE,
        avenue::ids::IID_IGZUISCRIPTSERVICE,
        svc,
    );
    av_iface::prelude::ctx().add_service_face_any(
        avenue::ids::SID_RESOURCE_MANAGER,
        avenue::ids::IID_IGZPERSISTRESOURCEMANAGER,
        rm_dyn,
    );
    sl::update(|g| g.rm = Some(rm));
    sl::install_gzwin_resource_hooks();
    // The hooks: a PNG of SimCity_1.dat as a buffer, an LText as a string.
    let b = av_win::script_props::load_buffer(0x6a386d26, 1).expect("png buffer");
    assert!(b.width() > 0 && b.height() > 0);
    assert!(av_win::script_props::load_string(0x6a231eaa, 0x0a8b9b9a).is_some_and(|s| !s.is_empty()));
    let key = ResourceKey { type_id: 0, group_id: 0x96a006b0, instance_id: 0x8aa9aa14 };
    let w = sl::create_window_from_script_key(&key, &main, 0xaaa9c9d9).expect("window");
    assert_eq!(w.get_id(), 0xaaa9c9d9);
    assert!(w.query_interface(av_win::ids::IID_IGZWINGEN));
    let texts = w.get_child_count() as usize;
    let kids = w.win().children();
    let n_text = kids.iter().filter(|c| c.query_interface(av_win::ids::IID_IGZWINTEXT)).count();
    assert_eq!((kids.len(), n_text, texts), (3, 3, 3), "1 GZWinGen with 3 GZWinText children");
    // The out-pointer overload: asking for an interface the window lacks fails.
    assert!(sl::create_window_from_script_iid(&key, &main, 0xaaa9c9d9, 0x1234_5678).is_none());
    // No UI script service: null.
    av_iface::prelude::ctx().remove_service(avenue::ids::SID_UI_SCRIPT_SERVICE);
    assert!(sl::create_window_from_script_key(&key, &main, 0xaaa9c9d9).is_none());
    av_win::script_props::set_buffer_loader(None);
    av_win::script_props::set_string_loader(None);
    av_win::script_props::set_script_resources(None);
    reset();
}

/// The `ScriptResources` of `install_gzwin_resource_hooks`: nothing loads
/// without a resource manager, the bundle string stays the default (none),
/// and removing the resources removes the lookups.
#[test]
fn script_resources_without_a_resource_manager() {
    reset();
    sl::install_gzwin_resource_hooks();
    assert!(av_win::script_props::load_buffer(0x6a386d26, 1).is_none());
    assert!(av_win::script_props::load_string(0x6a231eaa, 0x0a8b9b9a).is_none());
    assert!(av_win::script_props::bundle_localized_string("anything").is_none());
    av_win::script_props::set_script_resources(None);
    reset();
}
