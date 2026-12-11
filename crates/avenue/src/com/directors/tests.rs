use super::*;

fn add(fw: &Framework, d: COMDllDirector) {
    fw.com().root_director_mut().add_director(d);
}

fn clsids(f: fn(&Framework, Add) -> bool) -> Vec<u32> {
    let fw = Framework::new();
    let mut d = None;
    thread_local!(static GOT: std::cell::RefCell<Option<COMDllDirector>> = const { std::cell::RefCell::new(None) });
    fn grab(_: &Framework, d: COMDllDirector) {
        GOT.with(|g| *g.borrow_mut() = Some(d));
    }
    assert!(f(&fw, grab));
    GOT.with(|g| d = g.borrow_mut().take());
    let mut v = Vec::new();
    d.expect("AddDirector").enum_class_objects(&mut |c, _| v.push(c));
    v.sort_unstable();
    v
}

fn signed(v: &[i32]) -> Vec<u32> {
    let mut v: Vec<u32> = v.iter().map(|&c| c.cast_unsigned()).collect();
    v.sort_unstable();
    v
}

/// The CLSIDs of each constructor, as signed integers.
#[test]
fn director_tables_match_the_ctors() {
    assert_eq!(
        clsids(gzresman),
        signed(&[
            171098330,
            152012313,
            141380233,
            -1602630117,
            1701547821,
            4419252,
            1701547815,
            44964223,
            1122243010,
            -1155969928,
            1527783019,
            -1156578457,
            990556852,
            56201379,
            174317452,
        ])
    );
    assert_eq!(clsids(gzresource_w32), signed(&[1701698608, 582605379, 678074536, -932616297]));
    assert_eq!(clsids(gimex), signed(&[-1560300077, 707881986, -902730667]));
    assert_eq!(clsids(gzscript), signed(&[-1171359405, -1171359404]));
    assert_eq!(clsids(gzuiscript), signed(&[-97164549, 1513440661, -96140734, 1200430703]));
}

/// The resource manager the framework gets from its COM class (`CreateResourceManager`, the path `AddSystemServices` takes) also answers GetSystemService(0x056b906e, the persist resource manager interface) for typed callers. The HTML hook's `Init` asks for it, and without it every `sc4://` document and image failed (B0371, the News window's background).
#[test]
fn com_resource_manager_answers_the_typed_service() {
    av_iface::prelude::ctx().clear_services();
    let fw = Framework::new();
    assert!(gzresman(&fw, add));
    let rm = fw
        .com_ref()
        .get_class_object_rc(CLSID_GZPERSISTRESOURCEMANAGER, IID_IGZPERSISTRESOURCEMANAGER)
        .expect("RM class");
    let svc = crate::com::com_service(&rm).and_then(|c| c.take_service()).expect("RM service");
    assert_eq!(svc.service_id(), SID_RESOURCE_MANAGER);
    let typed = ::av_iface::services::ctx()
        .service::<dyn persist::iface::PersistResourceManagerInterface>(SID_RESOURCE_MANAGER);
    assert!(typed.is_some(), "cSC4UIHTMLHook::Init finds the resource manager");
    av_iface::prelude::ctx().clear_services();
}

/// The root with the directors: the ported classes answer `GetClassObject`; the ones without a port of not.
#[test]
fn root_gives_ported_classes() {
    let fw = Framework::new();
    assert!(gzresman(&fw, add));
    assert!(gzuiscript(&fw, add));
    // PersistResourceKeyList (PersistResourceKeyListInterface) and DBSegmentPackedFile (1).
    assert!(fw.com_ref().get_class_object(0x656b8f2d, 1).is_some());
    assert!(fw.com_ref().get_class_object(0x086d4a89, 1).is_some());
    // The RM: a ComService with the IIDs that its interface answers for.
    let rm = fw.com_ref().get_class_object_rc(CLSID_GZPERSISTRESOURCEMANAGER, IID_IGZPERSISTRESOURCEMANAGER);
    assert!(rm.is_some_and(|o| crate::com::com_service(&o).is_some()));
    // Ficha Q3: DBSerialRecordAsFile (0x0a32c0da, DBSerialRecordAsFileInterface 0x8a32c0ac),
    // FastCompression3 (0x035990a3, 1) and PersistDBSegmentMultiPackedFiles (0x090f8619).
    assert!(fw.com_ref().get_class_object(0x0a32c0da, 0x8a32c0ac).is_some());
    assert!(fw.com_ref().get_class_object(0x035990a3, 1).is_some());
    // The token resource factory and the DB segment directory files class are implemented here. The factory answers Object; the segment answers its three IIDs and nothing else.
    assert!(fw.com_ref().get_class_object(0x02ae197f, 1).is_some());
    assert!(fw.com_ref().get_class_object(0x02ae197f, 0x12345678).is_none());
    for iid in [1, 0x656b8f0c, 0x856c8cf7] {
        assert!(fw.com_ref().get_class_object(0xa079ce1b, iid).is_some(), "{iid:#x}");
    }
    assert!(fw.com_ref().get_class_object(0xa079ce1b, 0x12345678).is_none());
    // OnStart registers the UI script service with the framework under ID 0x5a356e15.
    assert!(fw.get_system_service(0x5a356e15).is_some());
    // ScriptTerp/UIScript: the IIDs of each interface lookup (sc4skel), and nothing outside them.
    assert!(gzscript(&fw, add));
    for (clsid, iid) in
        [(0xba2e7953, 0x5a2c1570), (0xba2e7954, 0x1a2bdebb), (0x5a354595, 0x1a35608a), (0xfa450242, 0x9a4527cb)]
    {
        let o = fw.com_ref().get_class_object_rc(clsid, iid).expect("classe portada");
        assert!(o.by_id(iid).is_some());
        assert!(fw.com_ref().get_class_object(clsid, 0x12345678).is_none());
    }
    av_iface::prelude::ctx().clear_services();
}

/// `OnStart` of the resource library director, run through the real framework: the exemplar cache (0x2533df21) becomes a service of av_base and a face of `rz`.
#[test]
fn reslib_on_start_adds_the_cache_service() {
    let fw = Framework::new();
    assert!(register_resource_lib(&fw, add));
    assert!(fw.get_system_service(0x2533df21).is_some());
    assert!(
        av_iface::prelude::ctx()
            .service_any::<dyn ExemplarCacheInterface>(0x2533df21, IID_ISC_EXEMPLAR_CACHE)
            .is_some()
    );
    assert!(fw.com_ref().get_class_object(reslib::CLSID_SC_RES_KEY_TABLE, 1).is_some());
    av_iface::prelude::ctx().clear_services();
}
