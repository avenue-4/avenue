//! UI script service and window host: control-set lookup and release, parent stack, per-script
//! vocabulary, resolution-specific script keys, resource and file loading, and malformed scripts.

use framework::VariantValue;
use persist::{DBPFWriter, PersistResourceManager, ResourceKey};
use script::ids;
use script::terp::Param;
use script::ui::legacy_control::control_classes;
use script::ui::service::{SETUP_TOKENS, SETUP_TOKENS_PRIVATE, ato_uint32_hex, resolution_group};
use script::ui::vocabulary_table::LEGACY_VOCABULARY;
use script::ui::{ScriptResources, UIScriptService, WinHost, WinId, WinProp, WinTree};

fn word(w: &str) -> u32 {
    LEGACY_VOCABULARY.iter().find(|(_, x, _)| *x == w).map_or_else(|| panic!("{w}"), |t| t.2)
}

fn service() -> UIScriptService {
    let mut s = UIScriptService::new();
    assert!(s.init());
    s
}

fn temp_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("script_ui_{tag}_{}", std::process::id()))
}

/// In-memory script resources keyed by TGI.
#[derive(Default)]
struct Res(Vec<(ResourceKey, Vec<u8>)>);

impl ScriptResources for Res {
    fn exists(&self, key: &ResourceKey) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }
    fn load(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, b)| b.clone())
    }
}

fn key(group: u32) -> ResourceKey {
    ResourceKey { type_id: 0xA5BC_B1C2, group_id: group, instance_id: 0x0000_1234 }
}

/// The hex reader behind the resolution groups skips leading C whitespace and an optional `0x`,
/// then reads at most eight hex digits and stops at the first other character.
#[test]
fn hex_reader_follows_rz_ato_uint32_hex() {
    assert_eq!(ato_uint32_hex(b"  0x1F"), 0x1F);
    assert_eq!(ato_uint32_hex(b"\t\n\x0b\x0c\r0XaB"), 0xAB);
    assert_eq!(ato_uint32_hex(b"123456789"), 0x1234_5678, "only eight digits are read");
    assert_eq!(ato_uint32_hex(b"12g4"), 0x12, "stops at the first non-hex character");
    assert_eq!(ato_uint32_hex(b""), 0);
    assert_eq!(ato_uint32_hex(b"0x"), 0);
    assert_eq!(ato_uint32_hex(b"0"), 0);
    assert_eq!(ato_uint32_hex(b"x12"), 0, "a bare x is not a prefix");
    assert_eq!(ato_uint32_hex(b"0x0x1"), 0, "only one prefix is skipped");
    assert_eq!(ato_uint32_hex(b"ffffffff"), u32::MAX);
    // A five-digit width keeps the first eight digits of "0x100000600", not the low 32 bits.
    assert_eq!(resolution_group(10000, 600), 0x1000_0060);
    assert_eq!(resolution_group(0, 0), 0);
    assert_eq!(resolution_group(640, 480), 0x0640_0480);
}

/// The interpreter is created on first use with the private and public setup words in its one
/// base vocabulary, and the same interpreter is handed out afterwards.
#[test]
fn interpreter_is_set_up_lazily_with_the_setup_tokens() {
    assert_eq!(UIScriptService::SERVICE_ID, ids::SID_GZUISCRIPT_SERVICE);
    assert_eq!(UIScriptService::PRIORITY, -3_000_000);
    let mut s = service();
    let t = s.script_interpreter();
    assert_eq!(t.vocabulary_depth(), 1);
    for (w, v) in SETUP_TOKENS_PRIVATE.iter().chain(SETUP_TOKENS.iter()) {
        assert_eq!(t.get_uint32(w.as_bytes()), Some(*v), "{w}");
    }
    assert_eq!(t.get_uint32(b"legacy"), Some(ids::CLSID_GZLEGACY_CONTROL), "words are case-insensitive");
    assert!(t.add_token_u32("wave_word", 77));
    assert_eq!(s.script_interpreter().get_uint32(b"wave_word"), Some(77), "the interpreter is kept");
}

/// Shutdown drops the interpreter (a new one is built on the next use) and can be repeated; a
/// service that was never initialised keeps its interpreter on shutdown.
#[test]
fn shutdown_drops_the_interpreter_and_is_idempotent() {
    let mut s = service();
    s.script_interpreter().add_token_u32("gone_after_shutdown", 1);
    assert!(s.shutdown());
    assert!(s.shutdown());
    assert_eq!(s.script_interpreter().get_uint32(b"gone_after_shutdown"), None);

    let mut never_inited = UIScriptService::new();
    never_inited.script_interpreter().add_token_u32("kept", 2);
    assert!(never_inited.shutdown());
    assert_eq!(never_inited.script_interpreter().get_uint32(b"kept"), Some(2));
}

/// Controls are found by index and by their window id; a lookup that matches nothing is `None`.
#[test]
fn control_set_lookup_by_index_and_window_id() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let set = s
        .execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=10><LEGACY clsid=GZWinBtn id=20>")
        .expect("script ran");
    assert_eq!(set.size(), 2);
    assert!(set.get_by_index(1).is_some());
    assert!(set.get_by_index(2).is_none());
    let w: Vec<WinId> = set.windows().map(Option::unwrap).collect();
    assert_eq!(set.get_by_id_as_win(&host, 20), Some(w[1]));
    assert_eq!(set.get_by_id_as_win(&host, 10), Some(w[0]));
    assert_eq!(set.get_by_id(&host, 20).unwrap().borrow().id(&host), 20);
    assert!(set.get_by_id(&host, 99).is_none());
    assert_eq!(set.get_by_id_as_win(&host, 99), None);
    assert_eq!(host.win(w[1]).id, 20);
}

/// Releasing a set removes the windows its controls own; after `set_own_controls(false)` the
/// windows stay where the script put them.
#[test]
fn release_removes_owned_windows_only() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let owned = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=1><LEGACY clsid=GZWinText id=2>");
    let owned = owned.unwrap();
    assert_eq!(host.roots.len(), 2);
    owned.release(&mut host);
    assert!(host.roots.is_empty());
    assert!(host.windows.iter().all(|w| w.removed));

    let mut kept = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=3>").unwrap();
    kept.set_own_controls(false);
    kept.release(&mut host);
    assert_eq!(host.roots, vec![2]);
    assert!(!host.win(2).removed);
}

/// A syntax error after a control was built returns no set, removes the windows already created,
/// and leaves the vocabulary stack as it was before the script.
#[test]
fn failed_script_releases_its_windows_and_balances_the_vocabulary() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let depth = s.script_interpreter().vocabulary_depth();
    let set = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=1><LEGACY clsid=GZWinBtn id==2>");
    assert!(set.is_none());
    assert_eq!(host.windows.len(), 1, "the second control never got a window");
    assert!(host.win(0).removed);
    assert!(host.roots.is_empty());
    assert_eq!(s.script_interpreter().vocabulary_depth(), depth);
    // The service is usable again.
    let set = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=5>").unwrap();
    assert_eq!(set.size(), 1);
    assert_eq!(s.script_interpreter().vocabulary_depth(), depth);
}

/// `<children>` nests controls, `</children>` returns to the previous parent, and unbalanced
/// `</children>` or `<children>` without a pending control do nothing.
#[test]
fn children_nesting_three_levels_and_unbalanced_tags() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let src = "</children></children><children>\
        <LEGACY clsid=GZWinFlatRect id=1><children>\
          <LEGACY clsid=GZWinFlatRect id=2><children>\
            <LEGACY clsid=GZWinText id=3>\
          </children>\
        </children>\
        <LEGACY clsid=GZWinText id=4></children></children>";
    let set = s.execute_script_string(&mut host, src).unwrap();
    assert_eq!(set.size(), 4);
    let w: Vec<WinId> = set.windows().map(Option::unwrap).collect();
    assert_eq!(host.walk(), vec![(0, w[0]), (1, w[1]), (2, w[2]), (0, w[3])]);
    assert_eq!(host.win(w[2]).parent, Some(w[1]));
    assert_eq!(host.roots, vec![w[0], w[3]]);
}

/// `<define>` words live in the per-script vocabulary: they can shadow a base word (even the
/// LEGACY tag) for that script only, `<define name=..>` without `val` removes the word, and a
/// name that is not a string is ignored.
#[test]
fn define_is_per_script_and_can_shadow_or_remove_words() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    // LEGACY shadowed by tag 0: no control is created in this script.
    let set = s.execute_script_string(&mut host, "<define name=\"LEGACY\" val=0><LEGACY clsid=GZWinText id=1>");
    assert_eq!(set.unwrap().size(), 0);
    // The next script sees the base word again.
    assert_eq!(s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=1>").unwrap().size(), 1);

    // Defined, then removed: the word reads back as a plain string, so there is no class id.
    let btn = word("GZWinBtn");
    let src = format!("<define name=\"BTN\" val={btn}><define name=\"BTN\"><LEGACY clsid=BTN id=2>");
    let set = s.execute_script_string(&mut host, &src).unwrap();
    assert_eq!(set.size(), 1);
    assert_eq!(set.windows().next(), Some(None));

    // A numeric or vocabulary name is not a string: ignored.
    let set = s.execute_script_string(&mut host, "<define name=5 val=6><define name=children val=9><children>");
    assert_eq!(set.unwrap().size(), 0);
    assert_eq!(s.script_interpreter().get_uint32(b"children"), Some(1));

    // A defined word does not survive its script.
    let src = format!("<define name=\"MYBTN\" val={btn}>");
    assert!(s.execute_script_string(&mut host, &src).is_some());
    let set = s.execute_script_string(&mut host, "<LEGACY clsid=MYBTN id=3>").unwrap();
    assert_eq!(set.windows().next(), Some(None));
}

/// `SetLegacyParent` makes the given window the parent of the script's top-level controls for
/// one run; the parent stack is emptied when the script ends.
#[test]
fn legacy_parent_holds_for_one_script() {
    let mut host = WinTree::new();
    let p = host.create_window(0x1234).unwrap();
    host.add_child(None, p);
    let mut s = service();
    assert!(s.set_legacy_parent(Some(p)));
    let set = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=7>").unwrap();
    let w = set.windows().next().unwrap().unwrap();
    assert_eq!(host.win(w).parent, Some(p));
    assert_eq!(host.win(p).children, vec![w]);
    let set = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinText id=8>").unwrap();
    let w2 = set.windows().next().unwrap().unwrap();
    assert_eq!(host.win(w2).parent, None);
    assert_eq!(host.roots, vec![p, w2]);
}

/// The legacy win proc is handed only to `WinGenInterface` windows (SC3WinGen here).
#[test]
fn legacy_win_proc_goes_to_win_gen_windows_only() {
    let mut host = WinTree::new();
    let mut s = service();
    s.set_legacy_win_proc(Some(42));
    let src = format!("<LEGACY clsid={} id=1><LEGACY clsid=GZWinText id=2>", ids::CLSID_SC3WINGEN);
    let set = s.execute_script_string(&mut host, &src).unwrap();
    let w: Vec<WinId> = set.windows().map(Option::unwrap).collect();
    assert_eq!(host.win(w[0]).clsid, ids::CLSID_SC3WINGEN);
    assert!(host.is_win_gen(w[0]));
    assert_eq!(host.win(w[0]).win_proc, Some(42));
    assert!(!host.is_win_gen(w[1]));
    assert_eq!(host.win(w[1]).win_proc, None);
    s.set_legacy_win_proc(None);
    let set = s.execute_script_string(&mut host, &src).unwrap();
    assert_eq!(host.win(set.windows().next().unwrap().unwrap()).win_proc, None);
}

/// `CreateWindowFromScript` loads the resolution-specific script when the window manager has a
/// screen size and that resource exists, falls back to the given key otherwise, returns the
/// window with the requested id and leaves the windows in place.
#[test]
fn create_window_from_script_picks_the_resolution_group() {
    let base = key(0x0ABC);
    let hires = key(resolution_group(1024, 768));
    let res = Res(vec![
        (base, b"<LEGACY clsid=GZWinText id=5 caption=\"base\">".to_vec()),
        (hires, b"<LEGACY clsid=GZWinText id=5 caption=\"hi-res\">".to_vec()),
    ]);
    let mut s = service();

    let mut host = WinTree::with_legacy_classes();
    assert_eq!(s.resolve_script_key(&host, &res, &base), base, "no window manager: key unchanged");
    let w = s.create_window_from_script(&mut host, &res, &base, None, 5).unwrap();
    assert_eq!(host.win(w).caption.as_deref(), Some("base"));

    let mut host = WinTree::with_legacy_classes();
    host.screen = Some((1024, 768));
    assert_eq!(s.resolve_script_key(&host, &res, &base), hires);
    let w = s.create_window_from_script(&mut host, &res, &base, None, 5).unwrap();
    assert_eq!(host.win(w).caption.as_deref(), Some("hi-res"));
    assert!(!host.win(w).removed, "the set no longer owns the window");
    assert_eq!(host.roots, vec![w]);

    let mut host = WinTree::with_legacy_classes();
    host.screen = Some((800, 600));
    assert_eq!(s.resolve_script_key(&host, &res, &base), base, "no 800x600 script: fallback");

    // An id the script does not create: no window returned, the created one stays.
    let mut host = WinTree::with_legacy_classes();
    assert_eq!(s.create_window_from_script(&mut host, &res, &base, None, 999), None);
    assert_eq!(host.windows.len(), 1);
    assert!(!host.win(0).removed);

    // A missing resource runs nothing.
    let mut host = WinTree::with_legacy_classes();
    assert_eq!(s.create_window_from_script(&mut host, &res, &key(0xDEAD), None, 5), None);
    assert!(host.windows.is_empty());
}

/// The resource manager is a script source: a UI script stored in a DBPF is found, loaded and run;
/// an empty manager has nothing.
#[test]
fn persist_resource_manager_serves_ui_scripts_from_a_dbpf() {
    let k = key(0x0BAD_F00D);
    let empty = PersistResourceManager::new();
    assert!(!empty.exists(&k));
    assert_eq!(ScriptResources::load(&empty, &k), None);

    let path = temp_path("dbpf.dat");
    {
        let mut f = std::fs::File::create(&path).unwrap();
        let mut w = DBPFWriter::new();
        w.write_record(&mut f, k, b"<LEGACY clsid=GZWinText id=31 caption=\"from dbpf\">").unwrap();
        w.flush(&mut f).unwrap();
    }
    let mut rm = PersistResourceManager::new();
    rm.load_archive_from_path(&path).unwrap();
    assert!(rm.exists(&k));
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let w = s.create_window_from_script(&mut host, &rm, &k, None, 31).unwrap();
    assert_eq!(host.win(w).caption.as_deref(), Some("from dbpf"));
    let _ = std::fs::remove_file(&path);
}

/// A script file runs like a string; a missing or empty file runs nothing and returns no set.
#[test]
fn execute_script_file_missing_empty_and_present() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let missing = temp_path("missing.txt");
    assert!(s.execute_script_file(&mut host, missing.to_str().unwrap()).is_none());
    let empty = temp_path("empty.txt");
    std::fs::write(&empty, b"").unwrap();
    assert!(s.execute_script_file(&mut host, empty.to_str().unwrap()).is_none());
    let full = temp_path("full.txt");
    std::fs::write(&full, b"<LEGACY clsid=GZWinText id=1>\n<LEGACY clsid=GZWinBtn id=2>\n").unwrap();
    let set = s.execute_script_file(&mut host, full.to_str().unwrap()).unwrap();
    assert_eq!(set.size(), 2);
    assert_eq!(host.windows.len(), 2);
    let _ = std::fs::remove_file(&empty);
    let _ = std::fs::remove_file(&full);
}

/// Hundreds of controls in one script: every control is in the set, in order, each at the root.
#[test]
fn many_controls_in_one_script() {
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let src: String = (1..=500).map(|i| format!("<LEGACY clsid=GZWinText id={i}>")).collect();
    let set = s.execute_script_string(&mut host, &src).unwrap();
    assert_eq!(set.size(), 500);
    assert_eq!(host.roots.len(), 500);
    for i in [1u32, 250, 500] {
        let w = set.get_by_id_as_win(&host, i).unwrap();
        assert_eq!(host.win(w).id, i);
    }
}

/// Malformed scripts never panic: each gives the documented result and no stray window.
#[test]
fn malformed_scripts_are_rejected_or_ignored_without_panicking() {
    // (script, script succeeds, controls in the set)
    let cases: [(&str, bool, usize); 12] = [
        ("", true, 0),
        ("<", true, 0),
        (">", true, 0), // text outside a tag is a literal, even '>'
        ("<>", true, 0),
        ("<\"q\">", false, 0),
        ("<= >", false, 0),
        ("<LEGACY clsid=", true, 0),               // the tag never closes: no control
        ("<LEGACY clsid=\"unterminated", true, 0), // unterminated string at end of input
        ("\0<LEGACY clsid=GZWinText>", true, 0),   // text ends at the first NUL
        ("<LEGACY clsid=GZWinText id=1 =>", false, 0),
        ("<LEGACY>", true, 1),              // no clsid: a control without a window
        ("<LEGACY clsid=0 id=4>", true, 1), // clsid 0: no window either
    ];
    for (src, ok, n) in cases {
        let mut host = WinTree::with_legacy_classes();
        let mut s = service();
        let set = s.execute_script_string(&mut host, src);
        assert_eq!(set.is_some(), ok, "{src:?}");
        if let Some(set) = set {
            assert_eq!(set.size(), n, "{src:?}");
            assert!(set.windows().all(|w| w.is_none()), "{src:?}");
        }
        assert!(host.roots.is_empty(), "{src:?}");
    }
}

/// Script bytes that are not UTF-8 are decoded lossily, and of repeated parameters the first one
/// wins.
#[test]
fn non_utf8_resource_text_and_repeated_parameters() {
    let k = key(1);
    let res = Res(vec![(k, b"<LEGACY clsid=GZWinText clsid=GZWinBtn id=3 id=4 caption=\"\xff\xfeok\">".to_vec())]);
    let mut host = WinTree::with_legacy_classes();
    let mut s = service();
    let set = s.execute_script_resource(&mut host, &res, &k).unwrap();
    let w = set.windows().next().unwrap().unwrap();
    assert_eq!(host.win(w).clsid, word("GZWinText"));
    assert_eq!(host.win(w).id, 3);
    assert_eq!(host.win(w).caption.as_deref(), Some("\u{FFFD}\u{FFFD}ok"));
}

/// A host that cannot create any window: controls are still collected, without windows, and a
/// windowless control answers id 0.
#[test]
fn host_without_windows_and_default_host_methods() {
    #[derive(Default)]
    struct NoWindows {
        calls: usize,
    }
    impl WinHost for NoWindows {
        fn create_window(&mut self, _clsid: u32) -> Option<WinId> {
            self.calls += 1;
            None
        }
        fn set_param(&mut self, _: WinId, _: u32, _: WinProp) {}
        fn set_flag(&mut self, _: WinId, _: u32, _: bool) {}
        fn set_id(&mut self, _: WinId, _: u32) {}
        fn get_id(&self, _: WinId) -> u32 {
            unreachable!("no window exists")
        }
        fn set_area(&mut self, _: WinId, _: [i32; 4]) {}
        fn set_position(&mut self, _: WinId, _: i32, _: i32) {}
        fn set_size(&mut self, _: WinId, _: i32, _: i32) {}
        fn set_fill_color(&mut self, _: WinId, _: u8, _: u8, _: u8) {}
        fn set_caption(&mut self, _: WinId, _: &str) {}
        fn init(&mut self, _: WinId) {}
        fn add_child(&mut self, _: Option<WinId>, _: WinId) {}
        fn pull_to_front(&mut self, _: WinId) {}
        fn remove_window(&mut self, _: WinId) {}
    }
    let mut host = NoWindows::default();
    // The trait defaults: no window manager, no strings, no resolutions, not a WinGen.
    assert!(!host.is_win_gen(0));
    assert_eq!(host.screen_size(), None);
    assert_eq!(host.load_string(1, 2), None);
    assert_eq!(host.native_resolution(0), None);
    host.set_win_proc(0, 1);
    host.interpret_properties(0, 0, &[], true);

    let mut s = service();
    let set = s.execute_script_string(&mut host, "<LEGACY clsid=GZWinBtn id=9>").unwrap();
    assert_eq!(host.calls, 3, "the class, the first class with its IID, then cGZWinCustom");
    assert_eq!(set.size(), 1);
    assert_eq!(set.get_by_index(0).unwrap().borrow().id(&host), 0);
    assert!(set.get_by_id(&host, 0).is_some());
    assert_eq!(set.get_by_id_as_win(&host, 0), None);
    set.release(&mut host);
}

/// `WinTree` records every host call: class filter, parameters, flags, geometry, caption, tree
/// edits, removal, win procs, property interpretation and the window-manager queries.
#[test]
fn win_tree_records_every_host_call() {
    let mut t = WinTree::with_legacy_classes();
    assert_eq!(t.create_window(0xDEAD_BEEF), None, "not a legacy class");
    let text = word("GZWinText");
    assert!(control_classes().any(|(c, _)| c == text));
    let a = t.create_window(text).unwrap();
    let b = t.create_window(text).unwrap();
    let c = t.create_window(text).unwrap();
    t.set_param(a, 7, WinProp::Variant(VariantValue::Uint32(1)));
    t.set_param(a, 7, WinProp::Bytes(vec![1, 2]));
    assert_eq!(t.win(a).props.get(&7), Some(&WinProp::Bytes(vec![1, 2])), "last write wins");
    t.set_flag(a, 0b101, true);
    t.set_flag(a, 0b001, false);
    assert_eq!(t.win(a).flags, 0b100);
    t.set_id(a, 33);
    assert_eq!(t.get_id(a), 33);
    t.set_area(a, [1, 2, 3, 4]);
    t.set_position(a, -5, 6);
    t.set_size(a, 7, 8);
    t.set_fill_color(a, 255, 0, 128);
    t.set_caption(a, "cap");
    t.init(a);
    t.pull_to_front(a);
    let d = t.win(a);
    assert_eq!(
        (d.area, d.position, d.size, d.fill_color, d.caption.as_deref(), d.inited, d.pulled_to_front),
        (Some([1, 2, 3, 4]), Some((-5, 6)), Some((7, 8)), Some((255, 0, 128)), Some("cap"), true, true)
    );
    t.add_child(None, a);
    t.add_child(Some(a), b);
    t.add_child(Some(a), c);
    assert_eq!(t.walk(), vec![(0, a), (1, b), (1, c)]);
    t.remove_window(b);
    assert_eq!(t.win(a).children, vec![c]);
    assert!(t.win(b).removed);
    t.remove_window(a);
    assert!(t.roots.is_empty());
    assert!(t.walk().is_empty());
    t.set_win_proc(c, 9);
    assert_eq!(t.win(c).win_proc, Some(9));
    let p1: Vec<Param> = vec![(1, Some(VariantValue::Uint32(5)))];
    let p2: Vec<Param> = vec![(2, None)];
    t.interpret_properties(c, 0x11, &p1, true);
    t.interpret_properties(c, 0x11, &p2, false);
    assert_eq!(t.win(c).interpreted, vec![(0x11, true), (0x11, false)]);
    assert_eq!(t.win(c).params, p1, "the first parameter list is kept");
    assert_eq!(t.screen_size(), None);
    t.screen = Some((1280, 1024));
    assert_eq!(t.screen_size(), Some((1280, 1024)));
    t.strings.insert((1, 2), "s".into());
    assert_eq!(t.load_string(1, 2).as_deref(), Some("s"));
    assert_eq!(t.load_string(2, 1), None);
    t.native_resolutions = vec![(640, 480)];
    assert_eq!(t.native_resolution(0), Some((640, 480)));
    assert_eq!(t.native_resolution(1), None);
    // Without a class filter any class is accepted.
    let mut any = WinTree::new();
    assert_eq!(any.create_window(0xDEAD_BEEF), Some(0));
    assert!(!any.is_win_gen(0));
}
