//! Tests against the retail `SimCity` 4 Deluxe (Mac, Steam) data files.
//! Run with `cargo test -p script -- --ignored`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufReader;
use std::path::PathBuf;

use persist::{DBPF, PersistResourceManager, ResourceKey};
use script::ids;
use script::lua::Lua5;
use script::lua::script_server::SCRIPT_SERVER_OPEN_FLAGS;
use script::ui::{UIScriptService, WinProp, WinTree};

/// `TypeID` of the UI scripts (raw text; identified by content: `<LEGACY`).
const TYPE_UI_SCRIPT: u32 = 0x0000_0000;
/// `TypeID` of the Lua sources (identified by content).
const TYPE_LUA: u32 = 0xCA63_E2A3;

fn dat(name: &str) -> PathBuf {
    framework::install_dir::game_data_dir().unwrap_or_default().join(name)
}

/// All entries of a `TypeID` whose content is NUL-free text, from `SimCity_1.dat`.
fn text_entries(type_id: u32) -> Vec<(ResourceKey, Vec<u8>)> {
    let path = dat("SimCity_1.dat");
    let mut r = BufReader::new(std::fs::File::open(&path).unwrap());
    let d = DBPF::read(&mut r).unwrap();
    let mut out = Vec::new();
    for e in d.entries.iter().filter(|e| e.tgi.type_id == type_id) {
        let b = d.read_entry(&mut r, e).unwrap();
        let body_len = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        if body_len + 1 >= b.len() {
            out.push((e.tgi, b));
        }
    }
    out
}

fn is_ui_script(b: &[u8]) -> bool {
    String::from_utf8_lossy(b).to_ascii_lowercase().contains("<legacy")
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn every_ui_script_parses() {
    let scripts: Vec<_> = text_entries(TYPE_UI_SCRIPT).into_iter().filter(|(_, b)| is_ui_script(b)).collect();
    assert_eq!(scripts.len(), 281, "UI scripts in SimCity_1.dat");
    let mut groups = BTreeMap::<u32, usize>::new();
    let mut unknown_parms = BTreeMap::<String, usize>::new();
    let mut unknown_tags = BTreeSet::<String>::new();
    let mut total_controls = 0;
    let mut clsids = BTreeMap::<u32, usize>::new();
    for (key, src) in &scripts {
        *groups.entry(key.group_id).or_default() += 1;
        let mut svc = UIScriptService::new();
        svc.init();
        let mut host = WinTree::with_legacy_classes();
        svc.set_legacy_parent(None);
        let text = String::from_utf8_lossy(src).into_owned();
        let set = svc.execute_script_string(&mut host, &text);
        let set = set.unwrap_or_else(|| panic!("{key:?}: script failed"));
        assert!(set.size() > 0, "{key:?}: no controls");
        for w in set.windows() {
            let w = w.unwrap_or_else(|| panic!("{key:?}: control without window"));
            let d = host.win(w);
            assert!(d.inited && d.pulled_to_front);
            if let Some(WinProp::Variant(framework::VariantValue::Uint32(c))) = d.props.get(&ids::WINPROP_CLSID) {
                *clsids.entry(*c).or_default() += 1;
            }
        }
        total_controls += set.size();
        let terp = svc.script_interpreter();
        for p in terp.unknown_parms.drain(..) {
            *unknown_parms.entry(p).or_default() += 1;
        }
        unknown_tags.extend(terp.unknown_tags.drain(..));
    }
    eprintln!("groups {groups:X?}");
    eprintln!("controls {total_controls}, CLSIDs {clsids:X?}");
    eprintln!("unknown tags {unknown_tags:?}");
    eprintln!("unknown parms ({}) {unknown_parms:?}", unknown_parms.len());
    assert_eq!(groups.get(&0x96A0_06B0), Some(&271));
    assert_eq!(groups.get(&0x0800_0600), Some(&10));
    assert!(unknown_tags.is_empty(), "{unknown_tags:?}");
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn ui_script_tree_matches_source() {
    let key = ResourceKey { type_id: TYPE_UI_SCRIPT, group_id: 0x96A0_06B0, instance_id: 0x2C1D_8024 };
    let mut rm = PersistResourceManager::new();
    rm.load_archive_from_path(&dat("SimCity_1.dat")).unwrap();
    let mut host = WinTree::with_legacy_classes();
    let mut svc = UIScriptService::new();
    svc.init();
    let set = svc.execute_script_resource(&mut host, &rm, &key).expect("parses");
    let first = set.windows().next().flatten().unwrap();
    let root = host.win(first).clone();
    // The class ID is not a known Frame control, so the window is matched by its WinGenInterface interface and treated as SC3WinGen.
    assert_eq!(root.clsid, ids::CLSID_SC3WINGEN);
    assert_eq!(
        root.props.get(&ids::WINPROP_CLSID),
        Some(&WinProp::Variant(framework::VariantValue::Uint32(0x89e1567c)))
    );
    assert_eq!(
        root.props.get(&ids::WINPROP_IID),
        Some(&WinProp::Variant(framework::VariantValue::Uint32(ids::IID_IGZWINGEN)))
    );
    assert_eq!(root.id, 0x1000_0006);
    assert_eq!(root.area, Some([0, 0, 212, 320]));
    assert_eq!(root.fill_color, Some((0, 0, 0)));
    // winflag_visible=yes enabled=yes moveable=yes sizeable=no sortable=no pbuff=no
    // pbufftrans=yes pbufferase=yes pbuffvid=no alphablend=no acceptfocus=no mousetrans=no ignoremouse=no
    assert_eq!(root.flags, 0x1 | 0x2 | 0x100 | 0x20000 | 0x40000);
    assert_eq!(root.parent, None, "no legacy parent -> window-manager root");
    assert_eq!(root.interpreted, vec![(ids::IID_IGZWINGEN, true), (ids::IID_IGZWINGEN, false)]);
    // The root's first child is a legacy window covering the area (12,0,212,320).
    let child = host.win(root.children[0]).clone();
    assert_eq!(child.id, 0x1000_0005);
    assert_eq!(child.area, Some([12, 0, 212, 320]));
    assert_eq!(child.flags & 0x4, 0x4, "alphablend=yes");
    // <CHILDREN> <LEGACY clsid=WinBtn iid=WinBtnInterface id=0x4bb92c1f area=(168,9,190,29) fillcolor=(204,204,204)
    let btn = host.win(child.children[0]).clone();
    assert_eq!(btn.clsid, 585956423);
    assert_eq!(btn.id, 0x4bb9_2c1f);
    assert_eq!(btn.area, Some([168, 9, 190, 29]));
    assert_eq!(btn.fill_color, Some((204, 204, 204)));
    assert_eq!(btn.interpreted[0], (34832, true));
    // GetByID through the control set
    assert_eq!(set.get_by_id_as_win(&host, 0x4bb9_2c1f), Some(child.children[0]));
    // the tree is fully nested under the single root
    let walk = host.walk();
    assert_eq!(walk.len(), set.size());
    assert_eq!(host.roots.len(), 1);
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn create_window_from_script_uses_resolution_group() {
    let mut rm = PersistResourceManager::new();
    rm.load_archive_from_path(&dat("SimCity_1.dat")).unwrap();
    let low: Vec<ResourceKey> =
        rm.keys().filter(|k| k.type_id == TYPE_UI_SCRIPT && k.group_id == 0x0800_0600).copied().collect();
    assert_eq!(low.len(), 10);
    let k = low
        .iter()
        .find(|k| rm.find_resource(&ResourceKey { group_id: 0x96A0_06B0, ..**k }))
        .expect("an instance with both groups");
    let base = ResourceKey { group_id: 0x96A0_06B0, ..*k };
    let svc = UIScriptService::new();
    let mut host = WinTree::with_legacy_classes();
    // no window manager: original group
    assert_eq!(svc.resolve_script_key(&host, &rm, &base).group_id, 0x96A0_06B0);
    host.screen = Some((800, 600));
    assert_eq!(svc.resolve_script_key(&host, &rm, &base).group_id, 0x0800_0600);
    host.screen = Some((1024, 768)); // The requested window ID is not present, so the fallback path is taken.
    assert_eq!(svc.resolve_script_key(&host, &rm, &base).group_id, 0x96A0_06B0);
    // and the whole path builds a window under the given parent
    host.screen = Some((800, 600));
    let parent = {
        use script::ui::WinHost;
        host.create_window(ids::CLSID_SC3WINGEN).unwrap()
    };
    let src = rm.get_resource(&ResourceKey { group_id: 0x0800_0600, ..*k }).unwrap();
    let text = String::from_utf8_lossy(&src);
    let first_id = text.split(" id=").nth(1).and_then(|s| s.split_whitespace().next()).unwrap();
    let id = u32::from_str_radix(first_id.trim_start_matches("0x"), 16).unwrap();
    let mut svc = UIScriptService::new();
    svc.init();
    let w = svc.create_window_from_script(&mut host, &rm, &base, Some(parent), id).expect("window by id");
    assert_eq!(host.win(w).parent, Some(parent));
    assert!(!host.win(w).removed, "SetOwnControls(false) keeps the windows");
}

/// Name -> source of the Lua resources (first `-- name.lua` comment line).
/// The source is kept as raw bytes: six resources carry Windows-1252 bytes
/// (`\x85`, `\x92`, `\xa7`) that the game hands to Lua unchanged.
fn lua_sources() -> BTreeMap<String, (ResourceKey, Vec<u8>)> {
    let mut m = BTreeMap::new();
    for (k, b) in text_entries(TYPE_LUA) {
        let body = b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())].to_vec();
        let src = String::from_utf8_lossy(&body).into_owned();
        // The script header names the file as written, so the suffix is matched case-sensitively on purpose.
        #[allow(clippy::case_sensitive_file_extension_comparisons)]
        let name = src
            .lines()
            .take(6)
            .find_map(|l| {
                let t = l.trim_start_matches('-').trim();
                t.ends_with(".lua").then(|| t.to_ascii_lowercase())
            })
            .unwrap_or_else(|| format!("{:08x}", k.instance_id));
        m.insert(name, (k, body));
    }
    m
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn every_lua_script_compiles_on_lua_5_0() {
    let all = text_entries(TYPE_LUA);
    assert_eq!(all.len(), 158);
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let m = lua.main_thread();
    let mut failed = Vec::new();
    for (k, b) in &all {
        let body = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
        let st = m.load_buffer(body, &format!("{:08x}", k.instance_id));
        if st != 0 {
            failed.push((k.instance_id, st, m.to_string(-1).unwrap_or_default()));
        }
        m.pop(1);
    }
    // 0xFFAEC42B is a prose document ("Conventions and other information on
    // advisor scrips.") stored with the Lua type; it is not Lua.
    assert_eq!(failed, vec![(0xFFAE_C42B, 3, "[string \"ffaec42b\"]:2: `=' expected near `and'".to_owned())]);
}

#[test]
#[ignore = "needs the Steam install of SimCity 4 Deluxe"]
fn real_lua_scripts_run() {
    let sources = lua_sources();
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let errors: std::rc::Rc<std::cell::RefCell<Vec<String>>> = std::rc::Rc::default();
    let e2 = errors.clone();
    lua.set_error_reporter(Some(std::rc::Rc::new(move |_, _, msg: &str| e2.borrow_mut().push(msg.to_owned()))), true);
    let m = lua.main_thread();
    // `dofile` is resolved from the game resources by cSCLua (the original game); here a
    // table of the sources by file name stands in for it.
    m.push_string("__sources");
    m.push_new_table();
    for (name, (_, src)) in &sources {
        m.push_string(name);
        m.push_lstring(src);
        m.set_table(-3);
    }
    m.set_table(-10001);
    assert_eq!(
        m.do_string(
            r#"function dofile(n)
                 local s = __sources[string.lower(n)]
                 if not s then error("no script " .. n) end
                 local f = assert(loadstring(s, n))
                 return f()
               end"#
        ),
        0
    );
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    for name in sources.keys() {
        let st = m.do_string(&format!("dofile({name:?})"));
        if st == 0 { ok.push(name.clone()) } else { failed.push(name.clone()) }
    }
    eprintln!("ran {} / {} ({} need game bindings)", ok.len(), sources.len(), failed.len());
    let mut kinds = BTreeMap::<String, usize>::new();
    for e in errors.borrow().iter() {
        let k = e.split(':').skip(2).collect::<Vec<_>>().join(":");
        *kinds.entry(k.chars().take(70).collect()).or_default() += 1;
    }
    eprintln!("errors by kind: {kinds:#?}");
    for must in ["_constants.lua", "_templates.lua", "pedestrians.lua", "vehicles.lua"] {
        if sources.contains_key(must) {
            assert!(ok.contains(&must.to_string()), "{must} failed");
        }
    }
    // The rest call the game bindings (cSCLua / GameDataRegistry, out of scope).
    assert!(ok.len() >= 70, "{failed:?}");
    // a value defined by the scripts
    m.get_global("_constants_lua");
    assert_eq!(m.to_number(-1), 1.0);
    m.pop(1);
}
