use super::*;
use crate::ids;
use crate::iface::ResourceKey;
use crate::res::ResourceManager;

fn game_data() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let g = format!(
        "{home}/Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData"
    );
    std::path::Path::new(&g).join("SimCity_1.dat").is_file().then_some(g)
}

/// Real data: `SetupResources` over the installed `GameData`. The layouts (type 0, group 0x96a006b0) and their decompressed sizes were measured in `SimCity_1.dat`; the factories are registered in order.
#[test]
fn setup_resources_over_game_data() {
    let Some(g) = game_data() else { return };
    let tmp = std::env::temp_dir().join(format!("avenue-res-reg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let app = Application::new("SimCity 4");
    *app.dirs.data.borrow_mut() = format!("{g}/");
    *app.dirs.plugin.borrow_mut() = format!("{g}/Plugins/");
    *app.dirs.user_data.borrow_mut() = format!("{}/", tmp.display());
    let rm = ResourceManager::new();
    av_iface::prelude::ctx().add_service_face_any::<dyn PersistResourceManagerInterface>(
        ids::SID_RESOURCE_MANAGER,
        ids::IID_IGZPERSISTRESOURCEMANAGER,
        rm.clone(),
    );
    crate::sl::update(|gl| gl.rm = Some(rm.clone()));

    assert!(app.setup_resources());
    assert!(rm.get_segment_count() > 2);
    // GetUserPluginDirectory was created (CreateDirectory when missing).
    assert!(tmp.join("Plugins").is_dir());
    for (inst, size) in [(0x8aa9aa14u32, 2352usize), (0xaa920991, 32996), (0xabc0ed33, 7600)] {
        let key = ResourceKey { type_id: 0, group_id: 0x96a006b0, instance_id: inst };
        assert!(rm.test_for_key(&key), "{inst:#x}");
        assert_eq!(rm.get_resource_data(&key).map(|d| d.len()), Some(size), "{inst:#x}");
    }
    // No COM is available here, so `RegisterObjectFactory(clsid, type, 0)` asks for the factory, gets `false` back, and no type is mapped.
    for (_clsid, type_id) in RESOURCE_FACTORIES {
        assert_eq!(rm.find_object_factory(type_id), None);
    }
    av_iface::prelude::ctx().clear_services();
    crate::sl::clear();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// With checkDb set, a file that is not a DBPF (`IsDatabaseFile` returns -1) registers nothing.
#[test]
fn non_dbpf_file_is_not_registered() {
    let rm = ResourceManager::new();
    av_iface::prelude::ctx().add_service_face_any::<dyn PersistResourceManagerInterface>(
        ids::SID_RESOURCE_MANAGER,
        ids::IID_IGZPERSISTRESOURCEMANAGER,
        rm.clone(),
    );
    let p = std::env::temp_dir().join(format!("avenue-res-reg-txt-{}.txt", std::process::id()));
    std::fs::write(&p, b"not a database file, just text long enough to scan").unwrap();
    assert!(setup_packed_file_segment(p.to_str().unwrap(), false, true).is_none());
    assert_eq!(rm.get_segment_count(), 0);
    av_iface::prelude::ctx().clear_services();
    let _ = std::fs::remove_file(&p);
}

/// The plugin walk's per-file step. With the fix, a non-plugin extension and a DBPF embedded after offset 0 are not registered, while a plugin file with "DBPF" at offset 0 is. Without the fix (the mod off), the `IsDatabaseFile(path, true)` header scan finds and registers the embedded one.
#[test]
fn plugin_file_step_follows_the_plugin_scan_rule() {
    use crate::res::tests_plugin_loading::{dbpf_bytes, embedded_dbpf_bytes, key, scratch_dir};
    let d = scratch_dir("reg");
    let (valid, embedded, txt) = (d.join("v.sc4desc"), d.join("e.sc4lot"), d.join("readme.txt"));
    std::fs::write(&valid, dbpf_bytes(&[key(1)])).unwrap();
    std::fs::write(&embedded, embedded_dbpf_bytes(&[key(2)])).unwrap();
    std::fs::write(&txt, dbpf_bytes(&[key(3)])).unwrap();
    let registered = |fix: bool, p: &std::path::Path| {
        let _g = crate::mod_world::rules::publish_for_test(framework::extension::rules::RuleSet {
            plugin_scan: if fix {
                framework::extension::rules::PluginScan::ExtensionAndMagic
            } else {
                framework::extension::rules::PluginScan::OpenEveryFile
            },
            ..framework::extension::rules::RuleSet::default()
        });
        let rm = ResourceManager::new();
        av_iface::prelude::ctx().add_service_face_any::<dyn PersistResourceManagerInterface>(
            ids::SID_RESOURCE_MANAGER,
            ids::IID_IGZPERSISTRESOURCEMANAGER,
            rm.clone(),
        );
        let got = setup_plugin_file_segment(p.to_str().unwrap()).is_some();
        assert_eq!(rm.get_segment_count(), u32::from(got));
        av_iface::prelude::ctx().clear_services();
        got
    };
    assert!(registered(true, &valid));
    assert!(!registered(true, &embedded));
    assert!(!registered(true, &txt));
    assert!(registered(false, &valid));
    assert!(registered(false, &embedded));
    assert!(registered(false, &txt));
    let _ = std::fs::remove_dir_all(&d);
}

fn registry() -> Rc<std::cell::RefCell<framework::registry::Registry>> {
    let reg = Rc::new(std::cell::RefCell::new(framework::registry::Registry::new()));
    av_iface::prelude::ctx().add_service_face_any(ids::SID_REGISTRY, ids::IID_IGZREGISTRY, reg.clone());
    reg
}

fn category(reg: &std::cell::RefCell<framework::registry::Registry>, cat: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    reg.borrow().enum_category(cat, Some(collect_entry), (&raw mut v).cast());
    v
}

/// `LoadRegistry`: if there is no Sys/Resources.ini, nothing happens. Otherwise, the two command line switches set the packed flags ("off"/"on", case-insensitive, others ignored), and the `DBSegments` / `DBSegmentDirectoryFiles` entries go through their callbacks to the registry.
#[test]
fn load_registry_reads_resources_ini() {
    let tmp = std::env::temp_dir().join(format!("avenue-load-registry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("Sys")).unwrap();
    let dir = format!("{}/", tmp.display());
    let reg = registry();
    let app = Application::new("SimCity 4");
    super::super::set_using_packed(true, true);
    let args = |a: &[&str]| a.iter().map(std::string::ToString::to_string).collect::<Vec<_>>();
    // no file: the switches are not even read
    assert!(app.load_registry_with(&dir, &args(&["X", "-packedexemplars:off"])));
    assert_eq!(super::super::using_packed(), (true, true));

    std::fs::write(
        tmp.join("Sys/Resources.ini"),
        "[DBSegments]\nBEGIN_GROUP=PACKED_TEXTURES\nSeg1 = 0x1;a.dat\nEND_GROUP=PACKED_TEXTURES\nSeg2=0x2;b.dat\n\
             [DBSegmentDirectoryFiles]\nDir1=c:\\x\n",
    )
    .unwrap();
    assert!(app.load_registry_with(&dir, &args(&["X", "-PackedExemplars:OFF", "-packedtextures:maybe"])));
    assert_eq!(super::super::using_packed(), (false, true));
    // Seg1 sits in the PACKED_TEXTURES group with packed textures on: not skipped.
    let segs = category(&reg, super::super::CATNAME_PERSIST_DB_SEGMENT);
    assert_eq!(segs, vec![("Seg1".into(), "0x1;a.dat".into()), ("Seg2".into(), "0x2;b.dat".into())]);
    let dirs = category(&reg, super::super::CATNAME_PERSIST_DB_SEGMENT_DIRECTORY_FILES);
    assert_eq!(dirs, vec![("Dir1".into(), "c:\\x".into())]);
    assert_eq!(super::super::db_segment_group_flags(), 0);
    assert!(app.load_registry_with(&dir, &args(&["X", "/packedexemplars:on", "-packedtextures:off"])));
    assert_eq!(super::super::using_packed(), (true, false));
    super::super::set_using_packed(true, true);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// `SplitToken`: returns the text before the delimiter and removes it along with the delimiter; if there is no delimiter, returns empty.
#[test]
fn split_token_rules() {
    let mut s = "1234;path;x".to_string();
    assert_eq!(split_token(&mut s, ";"), "1234");
    assert_eq!(s, "path;x");
    let mut s = "none".to_string();
    assert_eq!(split_token(&mut s, ";"), "");
    assert_eq!(s, "none");
}

/// `CreateDBSegmentCallback`: a CLSID that COM does not have returns false. The multi-packed segment class (0x090f8619) with `%DataDirectory%` opens the data directory's folder and passes the key's segment ID to the RM. A path that exists in neither the data nor the CD data directory leaves the RM unchanged.
#[test]
fn create_db_segment_callback_registers_the_segment() {
    let fw = av_base::Framework::new();
    assert!(crate::com::directors::gzresman(&fw, |fw, d| fw.com().root_director_mut().add_director(d)));
    let rm = crate::res::ResourceManager::new();
    let face: Rc<dyn PersistResourceManagerInterface> = rm.clone();
    av_iface::prelude::ctx().add_service_face_any(
        ids::SID_RESOURCE_MANAGER,
        ids::IID_IGZPERSISTRESOURCEMANAGER,
        face.clone(),
    );
    let tmp = std::env::temp_dir().join(format!("avenue-create-db-seg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("data/Plug")).unwrap();
    std::fs::create_dir_all(tmp.join("data/Empty")).unwrap();
    // A one-record DBPF 1.0 (index 7.0) so the multi-packed segment opens.
    let mut dbpf = Vec::new();
    dbpf.extend_from_slice(b"DBPF");
    for w in [1u32, 0, 0, 0, 0, 0, 0, 7, 1, 96, 20] {
        dbpf.extend_from_slice(&w.to_le_bytes());
    }
    dbpf.resize(96, 0);
    for w in [1u32, 2, 3, 120, 5] {
        dbpf.extend_from_slice(&w.to_le_bytes());
    }
    dbpf.resize(120, 0);
    dbpf.extend_from_slice(b"hello");
    std::fs::write(tmp.join("data/Plug/a.dat"), &dbpf).unwrap();
    let app = Application::new("SimCity 4");
    *app.dirs.data.borrow_mut() = format!("{}/data/", tmp.display());
    *app.dirs.cd_data.borrow_mut() = format!("{}/cd/", tmp.display());
    let data = &raw const *app as *mut std::ffi::c_void;
    let key = av_iface::EngineString::from_str("0x1234abcd");
    let before = face.get_segment_count();

    assert!(!Application::create_db_segment_callback(&key, &av_iface::EngineString::from_str("0x77777777;x"), data));
    assert_eq!(face.get_segment_count(), before);

    let v = av_iface::EngineString::from_str("090f8619;%DataDirectory%Plug");
    assert!(Application::create_db_segment_callback(&key, &v, data));
    assert_eq!(face.get_segment_count(), before + 1);
    let seg =
        persist::iface::PersistResourceManagerInterface::get_segment_by_index(&*rm.persist(), 0).expect("segment 0");
    assert_eq!(seg.get_segment_id(), 0x1234abcd);
    let mut path = framework::EngineString::new();
    seg.get_path(&mut path);
    assert!(path.as_str().contains("data/Plug"), "{}", path.as_str());

    // no file to open (and not in the CD data directory): Shutdown, the RM unchanged
    let v = av_iface::EngineString::from_str("090f8619;%DataDirectory%Empty");
    assert!(Application::create_db_segment_callback(&key, &v, data));
    assert_eq!(face.get_segment_count(), before + 1);
    let _ = std::fs::remove_dir_all(&tmp);
    drop(fw);
}
