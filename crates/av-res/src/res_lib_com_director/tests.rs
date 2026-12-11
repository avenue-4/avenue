use super::*;
use persist::iface::PersistResourceManagerInterface;

/// The CLSIDs registered by the constructor's `AddCls` calls, as signed integers, and `COM_nSCRes_cFileParserCLSID`.
const DECOMP_CLSIDS: [i32; 25] = [
    1161046451,
    87304648,
    623812831,
    439783128,
    -2026250303,
    -2017243430,
    -905137905,
    119445275,
    -388128749,
    1730058021,
    1730058026,
    1225654695,
    -954296529,
    1193187123,
    1193187127,
    -954296516,
    -954296512,
    -2028038332,
    -1489272336,
    1731420805,
    -1484489366,
    1203985148,
    168406086,
    1773596700,
    1559840154,
];

#[test]
fn res_lib_class_table_matches_the_ctor() {
    let got: Vec<u32> = CLASS_TABLE.iter().map(|(c, _)| *c).collect();
    let want: Vec<u32> = DECOMP_CLSIDS.iter().map(|&c| c.cast_unsigned()).collect();
    assert_eq!(got, want);
    // The director ID returned by `GetDirectorID` is -2063715692.
    assert_eq!(DIRECTOR_ID, (-2063715692i32).cast_unsigned());
    // Constantes do `PreAppInit` e do `OnStart`.
    assert_eq!(
        [SERVICE_PERSIST_RESOURCE_MANAGER, IID_IGZ_PERSIST_RESOURCE_MANAGER, TYPE_EXEMPLAR, TYPE_EXEMPLAR_COHORT],
        [90935406, 1701547772, 1697917002, 87304289]
    );
    assert_eq!([CLSID_SC_EXEMPLAR_CACHE, IID_IGZ_SYSTEM_SERVICE], [623812831, 679458455]);
}

#[test]
fn res_lib_ctor_registers_every_clsid() {
    let d = ResourceLibCOMDirector::new();
    let mut seen = Vec::new();
    d.base.enum_class_objects(&mut |c, _| seen.push(c));
    seen.sort_unstable();
    let mut want: Vec<u32> = DECOMP_CLSIDS.iter().map(|&c| c.cast_unsigned()).collect();
    want.sort_unstable();
    assert_eq!(seen, want);
    assert_eq!(d.get_director_id(), 0x84fe3294);
    // Fábricas de recurso: o QI da fábrica de recursos persistente.
    assert!(d.base.get_class_object(CLSID_S3D_RES_SPRITE_ANIM_FACTORY, 1).is_some());
    assert!(d.base.get_class_object(CLSID_SC_RES_EXEMPLAR_FACTORY, 0x1234).is_none());
}

use av_iface::ExemplarCacheInterface;
use av_testkit::World;

/// `PreAppInit` returns false without a framework or without the resource manager service. With it, it returns true; the two `RegisterObjectFactory` results are ignored.
#[test]
fn res_lib_pre_app_init_branches() {
    assert!(av_iface::prelude::ctx().try_fw().is_none());
    let d = ResourceLibCOMDirector::new();
    assert!(!d.pre_app_init(), "RZGetFramework() null");
    {
        let _w = World::builder().build();
        assert!(!d.pre_app_init(), "no cIGZPersistResourceManager service");
    }
    let rm: Rc<dyn PersistResourceManagerInterface> = persist::PersistResourceManagerImpl::new();
    let _w =
        World::builder().service::<dyn PersistResourceManagerInterface>(SERVICE_PERSIST_RESOURCE_MANAGER, rm).build();
    assert!(d.pre_app_init());
}

/// `OnStart` has COM create the cache class, asked for `SystemServiceInterface`, and the framework registers it as a system service. `GetSystemService` for `cISCExemplarCache` then finds it. The director is added as a framework hook; a second `AddHook` of it is refused. Without the class, only the hook is added.
#[test]
fn res_lib_on_start_adds_the_cache_service_and_the_hook() {
    let w = World::builder().classes(crate::CLASSES).build();
    let d = ResourceLibCOMDirector::new();
    assert!(d.on_start());
    let ctx = av_iface::prelude::ctx();
    assert!(ctx.service::<dyn ExemplarCacheInterface>(crate::exemplar_cache::SERVICE_SC_EXEMPLAR_CACHE).is_some());
    let fw = ctx.fw();
    assert!(fw.get_system_service(crate::exemplar_cache::SERVICE_SC_EXEMPLAR_CACHE).is_some());
    let me: Rc<dyn av_base::FrameWorkHooks> = d.clone();
    assert!(!fw.add_hook(me), "OnStart already added the director");
    drop(w);

    let _w = World::builder().build();
    let d = ResourceLibCOMDirector::new();
    assert!(d.on_start());
    assert!(
        av_iface::prelude::ctx()
            .service::<dyn ExemplarCacheInterface>(crate::exemplar_cache::SERVICE_SC_EXEMPLAR_CACHE)
            .is_none()
    );
}

thread_local! {
    static ON_START_LOG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static ON_START_DIRECTOR: std::cell::RefCell<Option<Rc<dyn av_base::FrameWorkHooks>>> = const { std::cell::RefCell::new(None) };
}

/// COM()->GetClassObject(0x252ea0df, ...) as `OnStart`'s first call: logs what the framework
/// holds at that moment (the cache service and the director hook) and makes the real cache.
fn logging_create_cache() -> Rc<dyn Object> {
    let fw = av_iface::prelude::ctx().fw();
    let service = fw.get_system_service(crate::exemplar_cache::SERVICE_SC_EXEMPLAR_CACHE).is_some();
    let me = ON_START_DIRECTOR.with(|m| m.borrow().clone().expect("director"));
    // remove_hook answers false (and changes nothing) while the hook is not registered
    let hook = fw.remove_hook(&me);
    ON_START_LOG.with(|l| l.borrow_mut().push(format!("GetClassObject service={service} hook={hook}")));
    ResourceLibCOMDirector::create_sc_exemplar_cache()
}

/// `OnStart` makes its calls in this order:
/// 1. Asks COM for the cache class object, when the framework has no cache service yet and the director is not yet a hook.
/// 2. Registers that object as a system service and releases its own reference.
/// 3. Adds the director as a framework hook.
///    The creation is logged by a test class standing in for the CLSID. The other two steps are checked against the framework's state before and after the call, since the hook is only added at the end and is absent at creation.
#[test]
fn res_lib_on_start_calls_get_class_object_then_add_system_service_then_add_hook() {
    static LOGGING_CLASS: [framework::class_registry::ComClass; 1] =
        [framework::class_registry::ComClass::new(CLSID_SC_EXEMPLAR_CACHE, logging_create_cache)];
    let _w = World::builder().classes(&LOGGING_CLASS).build();
    let d = ResourceLibCOMDirector::new();
    let me: Rc<dyn av_base::FrameWorkHooks> = d.clone();
    ON_START_DIRECTOR.with(|m| *m.borrow_mut() = Some(me.clone()));
    ON_START_LOG.with(|l| l.borrow_mut().clear());
    assert!(d.on_start());
    let fw = av_iface::prelude::ctx().fw();
    ON_START_LOG.with(|l| {
        l.borrow_mut().push(format!(
            "after service={} hook={}",
            fw.get_system_service(crate::exemplar_cache::SERVICE_SC_EXEMPLAR_CACHE).is_some(),
            !fw.add_hook(me.clone())
        ));
    });
    let log = ON_START_LOG.with(|l| l.borrow().clone());
    assert_eq!(log, ["GetClassObject service=false hook=false", "after service=true hook=true"],);
    ON_START_DIRECTOR.with(|m| *m.borrow_mut() = None);
}

/// Standard type entry views answer `cISCValueEditView` (113639291) with their embedded subobject. So the class-object lookup in `GetValueEditor` for the view CLSID yields an editor for every standard view. `SetPropertyID` and `GetPropertyID` reach the editor's property-ID field, and `AsWin` returns the view's own window.
#[test]
fn standard_entry_views_answer_the_value_edit_view() {
    use av_iface::ValueEditView;
    let d = ResourceLibCOMDirector::new();
    for clsid in [
        CLSID_SC_STRING_ENTRY_VIEW,
        CLSID_SC_SINT64_TEXT_ENTRY_VIEW,
        CLSID_SC_UINT32_TEXT_ENTRY_VIEW,
        CLSID_SC_SINT32_TEXT_ENTRY_VIEW,
        CLSID_SC_SINT8_TEXT_ENTRY_VIEW,
        CLSID_SC_UINT8_TEXT_ENTRY_VIEW,
        CLSID_SC_FLOAT32_TEXT_ENTRY_VIEW,
        CLSID_SC_BOOL_TEXT_ENTRY_VIEW,
        CLSID_SC_UINT32_SPINNER_ENTRY_VIEW,
        CLSID_SC_UINT32_COMBO_BOX_ENTRY_VIEW,
        CLSID_SC_UINT8_COMBO_BOX_ENTRY_VIEW,
        CLSID_SC16_COLUMN_GRID_ENTRY_VIEW,
    ] {
        let obj = d.base.get_class_object_rc(clsid, 0x06c5_ff7b).unwrap_or_else(|| panic!("{clsid:08x}"));
        let v = framework::object::RoleLookup::role::<dyn ValueEditView>(&obj).unwrap_or_else(|| panic!("{clsid:08x}"));
        v.set_property_id(0x2a);
        let mut id = 0;
        v.get_property_id(&mut id);
        assert_eq!(id, 0x2a, "{clsid:08x}");
        assert!(v.as_igz_win().is_some(), "{clsid:08x}");
    }
}
