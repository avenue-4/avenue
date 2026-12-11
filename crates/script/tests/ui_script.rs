//! UI script service on synthetic scripts + vocabulary data checks.

use framework::VariantValue;
use script::ids;
use script::ui::legacy_control::{clsid_to_iid_map, control_classes, local_vocabulary};
use script::ui::service::resolution_group;
use script::ui::vocabulary_table::LEGACY_VOCABULARY;
use script::ui::{UIScriptService, WinProp, WinTree};

fn word(w: &str) -> u32 {
    LEGACY_VOCABULARY.iter().find(|(_, x, _)| *x == w).map_or_else(|| panic!("{w}"), |t| t.2)
}

#[test]
fn vocabulary_table_matches_decompile() {
    assert_eq!(LEGACY_VOCABULARY.len(), 393);
    let mut per = std::collections::BTreeMap::<&str, usize>::new();
    for (f, _, _) in LEGACY_VOCABULARY {
        *per.entry(f).or_default() += 1;
    }
    // indirect calls per ControlVocabulary* function in the original game
    let expect = [
        ("GZWinCommon", 64),
        ("GZWinFlatRect", 11),
        ("GZWinText", 17),
        ("GZWinTextEdit", 28),
        ("GZWinListBox", 9),
        ("GZWinCombo", 6),
        ("GZWinBtn", 30),
        ("GZWinBMP", 5),
        ("GZWinSlider", 6),
        ("GZWinScrollbar", 5),
        ("GZWinLineInput", 14),
        ("GZWinOptGrp", 21),
        ("GZWinSpinner", 13),
        ("GZWinOutline", 5),
        ("GZWinTextTicker", 5),
        ("GZWinFileBrowser", 68),
        ("GZWinTreeView", 20),
        ("GZWinFolders", 2),
        ("GZWinGrid", 41),
        ("GZWinCustom", 2),
        ("SC3WinGen", 21),
    ];
    for (f, n) in expect {
        assert_eq!(per.get(f), Some(&n), "{f}");
    }
    // spot values from the reference index
    assert_eq!(word("clsid"), u32::MAX);
    assert_eq!(word("iid"), u32::MAX - 1);
    assert_eq!(word("winflag_alphablend"), 61478);
    assert_eq!(word("toggle"), 2560);
    assert_eq!(word("radio"), 2583);
    assert_eq!(word("wrapped"), 768);
    assert_eq!(word("rooticonexpandedselected"), 5131);
    assert_eq!(word("buttonfontcolordisabled"), 3849);
    // WinX / WinX words agree with the CLSID->IID map inserts
    for (f, x) in [
        ("GZWinFlatRect", "FlatRect"),
        ("GZWinBtn", "Btn"),
        ("GZWinBMP", "BMP"),
        ("GZWinGrid", "Grid"),
        ("GZWinOutline", "Outline"),
        ("GZWinTextTicker", "TextTicker"),
        ("GZWinFolders", "Folders"),
        ("GZWinOptGrp", "OptGrp"),
    ] {
        let clsid = word(&format!("GZWin{x}"));
        let iid = word(&format!("IGZWin{x}"));
        assert_eq!(clsid_to_iid_map().get(&clsid), Some(&iid), "{f}");
    }
    assert_eq!(control_classes().count(), 20);
    // the shared vocabulary keeps the first `center`
    let v = local_vocabulary();
    assert_eq!(v.borrow().get_translation("CENTER"), Some(VariantValue::Uint32(61448)));
    assert_eq!(v.borrow().len(), 392);
}

#[test]
fn resolution_groups() {
    assert_eq!(resolution_group(800, 600), 0x0800_0600);
    assert_eq!(resolution_group(1024, 768), 0x1024_0768);
    assert_eq!(resolution_group(1280, 1024), 0x1280_1024);
}

fn run(src: &str) -> (WinTree, Option<script::ui::ScriptableControlSet>) {
    let mut host = WinTree::with_legacy_classes();
    let mut svc = UIScriptService::new();
    svc.init();
    let set = svc.execute_script_string(&mut host, src);
    (host, set)
}

#[test]
fn children_nesting_and_define() {
    let src = r#"
        <define name="BTN" val=585956423>
        <LEGACY clsid=GZWinFlatRect id=1 area=(0,0,100,100)>
        <children>
           <LEGACY clsid=BTN id=2 pos=(5,6) size=(7,8) caption="Hi there" transparent>
           <children>
              <LEGACY clsid=GZWinText id=3 winflag_visible=no winflag_enabled=no>
           </children>
           <LEGACY clsid=0x12345 iid=IGZWinBtn id=4>
           <LEGACY clsid=0x12345 id=5>
        </children>
        <LEGACY id=6>
    "#;
    let (host, set) = run(src);
    let set = set.unwrap();
    assert_eq!(set.size(), 6, "LEGACY without clsid still yields a control (no window)");
    let w: Vec<_> = set.windows().collect();
    assert!(w[5].is_none());
    let r = host.win(w[0].unwrap());
    assert_eq!(r.clsid, word("GZWinFlatRect"));
    assert_eq!(r.parent, None);
    assert_eq!(r.children, vec![w[1].unwrap(), w[3].unwrap(), w[4].unwrap()]);
    let b = host.win(w[1].unwrap());
    assert_eq!(b.clsid, word("GZWinBtn"), "<define> made BTN a word");
    assert_eq!(b.position, Some((5, 6)));
    assert_eq!(b.size, Some((7, 8)));
    assert_eq!(b.caption.as_deref(), Some("Hi there"));
    assert_eq!(b.flags & 0x20000, 0x20000, "transparent");
    let t = host.win(w[2].unwrap());
    assert_eq!(t.parent, w[1]);
    assert_eq!(t.flags & 0x3, 0, "visible/enabled off");
    // unknown CLSID: fallback through the IID, else WinCustom
    assert_eq!(host.win(w[3].unwrap()).clsid, word("GZWinBtn"));
    assert_eq!(host.win(w[4].unwrap()).clsid, ids::CLSID_GZWIN_CUSTOM);
    assert_eq!(host.win(w[4].unwrap()).props.get(&ids::WINPROP_IID), None, "no iid -> property not set");
    // comments property always present (8 strings)
    match r.props.get(&ids::WINPROP_COMMENTS) {
        Some(WinProp::Strings(v)) => assert_eq!(v.len(), 8),
        other => panic!("{other:?}"),
    }
}

#[test]
fn failed_script_returns_no_set() {
    let (_, set) = run("<LEGACY clsid=GZWinBtn id==1>");
    assert!(set.is_none());
}

#[test]
fn captionres_and_resolution_captions() {
    let mut host = WinTree::with_legacy_classes();
    host.strings.insert((0x1234, 0x5678), "From LText".into());
    host.native_resolutions = vec![(800, 600), (1024, 768), (1280, 1024), (1600, 1200)];
    let mut svc = UIScriptService::new();
    svc.init();
    let set = svc
        .execute_script_string(
            &mut host,
            "<LEGACY clsid=GZWinText captionres={1234,5678}><LEGACY clsid=GZWinText captionres={0a554ae8,ca7e17da}>",
        )
        .unwrap();
    let w: Vec<_> = set.windows().map(Option::unwrap).collect();
    assert_eq!(host.win(w[0]).caption.as_deref(), Some("From LText"));
    let mut key = Vec::new();
    for x in [ids::TYPE_LTEXT, 0x1234u32, 0x5678] {
        key.extend_from_slice(&x.to_le_bytes());
    }
    assert_eq!(host.win(w[0]).props.get(&ids::WINPROP_CAPTION_RES_KEY), Some(&WinProp::Bytes(key)));
    assert_eq!(host.win(w[1]).caption.as_deref(), Some("1280x1024"));
}
