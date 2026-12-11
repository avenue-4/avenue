//! Sets up the window control manager and font set against the game's data: `Window` on the graphics draw path uses the game's fonts; `SimCity_1.dat` supplies FontStyle.ini (keys `{0, 0x4a87bfe8, 0x2a87bffc}`), the system bitmaps of group `0x46a006b0`, and the cursors; English/SimCityLocale.dat supplies the default texts.

use std::cell::RefCell;
use std::rc::Rc;

use avenue::app::ctrl_font;
use avenue::iface::{PersistResourceManagerInterface, SegmentRef};
use avenue::sl;

mod common;

fn game_data() -> Option<std::path::PathBuf> {
    common::game_data_dir()
}

fn game_rm(gd: &std::path::Path) -> Option<Rc<dyn PersistResourceManagerInterface>> {
    let rm = avenue::res::ResourceManager::new();
    for p in [gd.join("SimCity_1.dat"), gd.join("English/SimCityLocale.dat")] {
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
fn setup_win_ctrl_mgr_game_data() {
    let Some(gd) = game_data() else { return };
    let Some(rm) = game_rm(&gd) else { return };
    sl::clear();
    av_iface::prelude::ctx().clear_services();
    let (wm, _gs) = av_win::graphic_bind::setup(1024, 768).expect("Graphic draw system");
    let ui = Rc::new(RefCell::new(script::ui::UIScriptService::new()));
    av_iface::prelude::ctx().add_service_face_any(
        avenue::ids::SID_UI_SCRIPT_SERVICE,
        avenue::ids::IID_IGZUISCRIPTSERVICE,
        ui.clone(),
    );
    let app = avenue::app::Application::new("SimCity 4");
    sl::update(|g| {
        g.rm = Some(rm.clone());
        g.render_properties = Some(avenue::render_properties::RenderProperties::new());
    });
    sl::install_gzwin_resource_hooks();
    // SL::spRM as SL::OnAppInit1 sets it (sl.rs): cSLCursor::Load reads it.
    let prm = avenue::res::persist_rm_of(&rm).expect("the persist manager behind the app's face");
    av_iface::services::ctx().set_rm(Some(prm as Rc<dyn av_iface::PersistResourceManagerInterface>));
    // Also the graphics system handle, used when cursors are loaded and their buffers are created.
    let gs = graphic::simgl::graphic_system::GraphicSystemImpl::new();
    av_iface::services::ctx().set_gs(Some(gs as Rc<dyn av_iface::sl::GraphicSystemInterface>));
    app.setup_win_ctrl_mgr();
    let wcm = av_win::services::wcm().expect("RZ::WCM()");

    // The 19 default color settings.
    for (id, r, g, b) in ctrl_font::DEFAULT_COLORS {
        assert_eq!(wcm.default_color_rgb(id.cast_signed()), (r, g, b), "colour 0x{id:08x}");
    }
    // "Arta" 20 (style 2) on 0x28963c70; FontStyle.ini has no style with that ID.
    let f = wcm.system_font(0x28963c70).expect("Arta 20");
    assert_eq!((f.get_size(), f.get_style() & 2), (20, 2));
    // FontStyle.ini's "Default = "Arta", "13", "italic|aa=bg|linespacing=2|
    // xscale=0.95|xadvancescale=0.99", 0x68963c4c" replaces the Arta 12 that
    // SetupWinCtrlMgr put there first; its name is the font mapping.
    let d = wcm.system_font(0x68963c4c).expect("Default");
    assert_eq!((d.get_size(), d.get_style() & 2), (13, 2));
    assert_eq!(wcm.get_font_mapping(0x68963c4c).as_deref(), Some("Default"));
    // ButtonLabel (0x68963c54) and CheckBoxLabel (0xc8963c5c) are styles too;
    // 0xa2cae9df has none and keeps the Arta 12.
    assert_eq!(wcm.get_font_mapping(0xc8963c5c_u32.cast_signed()).as_deref(), Some("CheckBoxLabel"));
    let a12 = wcm.system_font(0xa2cae9df_u32.cast_signed()).expect("Arta 12");
    assert_eq!((a12.get_size(), a12.get_style() & 2), (12, 2));
    // "RegionLabel = "StocletITC TT", "15", "bold|aa=bg|...", 0xaa8cdfb8".
    let rl = wcm.system_font(0xaa8cdfb8_u32.cast_signed()).expect("RegionLabel");
    assert_eq!((rl.get_size(), rl.get_style() & 1), (15, 1));
    assert_eq!(wcm.get_font_mapping_id("RegionLabel"), 0xaa8cdfb8_u32.cast_signed());
    // The vocabulary pushed on the UI script interpreter knows the names.
    let t = ui.borrow_mut().script_interpreter().get_local_translation("RegionLabel");
    assert!(t.is_some(), "RegionLabel in the font style vocabulary");
    // cSLBuffer images: the first key of the table (0x46a006a2) goes to two IDs.
    assert!(
        wcm.system_bmp(0xa8963eb8_u32.cast_signed()).is_some()
            && wcm.system_bmp(0xe8963ef1_u32.cast_signed()).is_some()
    );
    // The last default text, the ellipsis built inline (E2 80 A6).
    assert_eq!(wcm.default_text(ctrl_font::ELLIPSIS_TEXT_ID.cast_signed()).as_deref(), Some("\u{2026}"));
    // The cursor filter: instances 1, 3, 15..18 and the listed IDs apply only with custom cursors; the group for `kCursorType` 1 is 1.
    let k = |i: u32, g: u32| persist::ResourceKey { type_id: ctrl_font::TYPE_CURSOR, group_id: g, instance_id: i };
    assert!(!ctrl_font::cursor_wanted(&k(3, 1), false, 1) && ctrl_font::cursor_wanted(&k(3, 1), true, 1));
    assert!(ctrl_font::cursor_wanted(&k(2, 1), false, 1) && !ctrl_font::cursor_wanted(&k(2, 4), false, 1));
    assert!(!ctrl_font::cursor_wanted(&k(0x88024b02, 1), false, 1));
    // SimCity_1.dat's cursors of group 1 include 3 and 0xeb72fef4; custom
    // cursors are on without the switch, so both are added.
    let cm = wm.get_cursor_manager().expect("cursor manager");
    assert!(cm.get_cursor(3).is_some() && cm.get_cursor(0xeb72fef4).is_some(), "group 1 cursors added");
    // Each one is a cursor loaded from its .cur record and registered under its instance. It is a named Mac cursor, so SetCursor shows the game's own cursor rather than an empty one.
    for id in [3, 0xeb72fef4] {
        let c = cm.get_cursor(id).unwrap();
        let obj = c.object.as_ref().and_then(framework::object::RoleLookup::role::<dyn av_iface::CursorInterface>);
        let obj = obj.unwrap_or_else(|| panic!("cursor 0x{id:x}: the manager holds the loaded cIGZCursor"));
        assert!(obj.is_loaded() && obj.system_has_cursor_support(), "cursor 0x{id:x} loaded as a named cursor");
    }
    // The command-line switches.
    let args = |v: &[&str]| v.iter().map(std::string::ToString::to_string).collect::<Vec<_>>();
    assert!(!ctrl_font::custom_cursors_from_command_line(&args(&["x", "-CustomCursors:Off"])));
    assert_eq!(ctrl_font::cursor_type_from_command_line(&args(&["x", "-cursors:color256"])), Some(3));
    assert_eq!(ctrl_font::cursor_type_from_command_line(&args(&["x", "-cursors:fullColor"])), None);
    av_iface::services::ctx().set_rm(None);
    av_iface::services::ctx().set_gs(None);
    sl::clear();
    av_iface::prelude::ctx().clear_services();
}
