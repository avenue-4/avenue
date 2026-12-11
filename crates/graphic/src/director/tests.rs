use super::*;

#[test]
fn directors_create_by_original_ids() {
    let d = gzdraw_director();
    assert_eq!(d.director_id, 187607353);
    let obj = d.get_class_object(ids::CLSID_GZBUFFER, ids::IID_IGZBUFFER).expect("cGZBuffer");
    let b = com_object::<crate::buffer::PixelBuffer>(&obj).unwrap();
    assert!(crate::buffer::BufferInterface::init(b.as_ref(), 2, 2, crate::BufferColorType::of(crate::ct::RGB565)));
    assert!(d.get_class_object(ids::CLSID_GZBUFFER, 0xdead).is_none());

    let g = gzgraphic_director();
    assert_eq!(g.director_id, 611029370);
    assert_eq!(g.children[0].director_id, 1147900559);
    assert!(g.get_class_object(ids::CLSID_GZGRAPHICSYSTEM_PLATFORM, ids::IID_IGZGRAPHICSYSTEM2).is_some());
    assert!(g.get_class_object(ids::CLSID_GZALPHABLT, ids::IID_IGZUNKNOWN).is_some());

    assert_eq!(
        d.class_ids(),
        vec![
            182858254,
            (-1423006806i32).cast_unsigned(),
            (-1422914784i32).cast_unsigned(),
            (-1959635463i32).cast_unsigned(),
            (-999238875i32).cast_unsigned()
        ]
    );
    assert!(d.get_class_object(ids::CLSID_GZDRAWCONTEXT, crate::draw::ids::IID_IGZDRAWCONTEXT).is_some());
    assert!(d.get_class_object(ids::CLSID_GZDRAWSYSTEM, ids::IID_IGZDRAWSYSTEM).is_some());
    assert!(d.get_class_object(ids::CLSID_GZDRAWCONTEXTASBUFFER, ids::IID_IGZBUFFER).is_some());
    // Application: CreateInstance(-1959635463, FontRenderer).
    let obj = d
        .get_class_object(ids::CLSID_GZDRAWFONTRENDERER, crate::font::ids::IID_IGZFONTRENDERER)
        .expect("cGZDrawFontRenderer");
    let r = com_object::<DrawFontRenderer>(&obj).unwrap();
    assert_eq!(r.page_size(), (256, 256));
    assert!(d.get_class_object(ids::CLSID_GZDRAWFONTRENDERER, ids::IID_IGZBUFFER).is_none());

    let f = font_director();
    assert_eq!(f.director_id, 1520700371);
    assert_eq!(f.class_ids(), vec![543635808, 446956716, 147694347]);
    assert!(f.get_class_object(ids::CLSID_GZFONTSYS, crate::font::ids::IID_IGZFONTSYS).is_some());
    assert!(f.get_class_object(ids::CLSID_GZFONT, crate::font::ids::IID_IGZFONT).is_some());
    assert!(f.get_class_object(ids::CLSID_GZBUFFERFONTRENDERER, crate::font::ids::IID_IGZFONTRENDERER).is_some());
}

#[test]
fn on_start_adds_the_system_services() {
    services::clear();
    assert!(gzdraw_director_on_start(&gzdraw_director()));
    assert!(gzgraphic_director_on_start(&gzgraphic_director()));
    assert!(font_director_on_start(&font_director()));

    let _draw = services::get::<Rc<DrawSystemImpl>>(ids::SERVICE_GZDRAWSYSTEM).expect("draw system service");
    assert!(crate::draw::draw_system().is_some());
    let _gs = services::get::<Rc<GraphicSystemImpl>>(ids::SERVICE_GZGRAPHICSYSTEM).expect("graphic system service");
    assert!(services::graphic_system().is_some());
    let fonts = services::font_system().expect("font system service");
    // Created, looked up twice, released once: the framework's reference is the one left,
    // the services' `Rc`s.
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    assert_eq!(fonts.get_service_id(), 543635808);
    services::clear();
}

/// Registry census: the Win32 COM director registers the canvas class (ID `1147120571`) after the graphics system, so the component registry lists it and can create it. App startup then fetches the class object by that ID and interface ID `1722947489` and adds it as a system service.
#[test]
fn the_platform_director_registers_the_canvas() {
    let p = gzgraphic_platform_director();
    assert_eq!(p.class_ids(), vec![ids::CLSID_GZGRAPHICSYSTEM_PLATFORM, ids::CLSID_GZCANVAS_PLATFORM]);
    let obj =
        p.get_class_object(ids::CLSID_GZCANVAS_PLATFORM, crate::simgl::canvas::IID_IGZCANVAS).expect("cGZCanvasW32");
    assert!(com_object::<crate::simgl::canvas::WindowCanvas>(&obj).is_some());
    assert!(p.get_class_object(ids::CLSID_GZCANVAS_PLATFORM, ids::IID_IGZBUFFER).is_none());
}
