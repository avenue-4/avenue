use super::*;

fn obj(kind: u8, f1: u8, ids: Vec<u32>) -> LotConfigurationObject {
    LotConfigurationObject { kind, flags_1: f1, ids, ..Default::default() }
}

fn name(t: u32) -> String {
    format!("T{t}")
}

/// Menu items for building, docking, prop, network, lot texture, foundation and flora, with their inline strings decoded from the stores.
/// Prop items are optional or mandatory depending on bit 0 of the flag byte.
#[test]
fn menu_items_follow_decompile() {
    let n = &name;
    let b = object_menu_items(&obj(0, 0, vec![]), n).unwrap();
    assert_eq!(b.len(), 8);
    assert_eq!(b[3], "Set Building Rotation... (PageUp/PageDn)");
    assert_eq!(b[4], "Duplicate Building (Control-D)");
    assert_eq!(b[5], "Delete Building (Del)");
    assert_eq!(b[7], "Help... (F1)");
    assert_eq!(object_menu_items(&obj(5, 0, vec![]), n).unwrap(), ["---", "Docking constraint off"]);
    assert_eq!(object_menu_items(&obj(5, 0, vec![0]), n).unwrap()[1], "Docking constraint off");
    assert_eq!(object_menu_items(&obj(5, 0, vec![7]), n).unwrap()[1], "Docking constraint on");
    let p = object_menu_items(&obj(1, 0x10, vec![]), n).unwrap();
    assert_eq!(p.len(), 12);
    assert_eq!(p[3], "Set Prop to Optional");
    assert_eq!(
        &p[7..10],
        ["Enable in Low City Detail", "Enable in Medium City Detail <-- Current", "Enable in High City Detail"]
    );
    assert_eq!(p[11], "Help... (F1)");
    let p = object_menu_items(&obj(1, 0x31, vec![]), n).unwrap();
    assert_eq!(p[3], "Set Prop to Mandatory");
    assert!(p[7..10].iter().all(|s| !s.ends_with("Current")));
    let w = object_menu_items(&obj(7, 0, vec![3, 0x1234, 0xabcdef01]), n).unwrap();
    assert_eq!(
        w,
        [
            "Delete Network Node (Del)",
            "Change Network Type [T3]...",
            "Change Minimal Edges [00001234]...",
            "Change Maximal Edges [abcdef01]...",
            "Set path [00000000]...",
            "---",
            "Help... (F1)",
        ]
    );
    assert_eq!(object_menu_items(&obj(7, 0, vec![0, 0, 0, 0x2a]), n).unwrap()[4], "Set path [0000002a]...");
    let t = object_menu_items(&obj(2, 0, vec![]), n).unwrap();
    assert_eq!(t.len(), 11);
    assert_eq!(t[2], "Set Lot Texture Mirroring (M)");
    assert_eq!(t[6], "Enable in Low City Detail <-- Current");
    assert_eq!(object_menu_items(&obj(3, 0, vec![]), n).unwrap(), ["---", "Help... (F1)"]);
    let f = object_menu_items(&obj(4, 0x20, vec![]), n).unwrap();
    assert_eq!(f.len(), 9);
    assert_eq!(f[6], "Enable in High City Detail <-- Current");
    assert!(object_menu_items(&obj(6, 0, vec![]), n).is_none());
    assert!(object_menu_items(&obj(8, 0, vec![]), n).is_none());
}

/// Detail picks keep only bit 0 of the value.
/// Network submenus include `Set network type to "%s"` for types 0..12, "Uncertain, try again later", `"%08lx: %s"`, and "Oops".
#[test]
fn detail_picks_and_submenus() {
    assert_eq!(apply_detail_pick(0xff, 0), 1);
    assert_eq!(apply_detail_pick(0xfe, 1), 0x10);
    assert_eq!(apply_detail_pick(0x21, 1), 0x11);
    assert_eq!(apply_detail_pick(0x13, 2), 0x21);
    let v = network_type_menu_items(&name);
    assert_eq!(v.len(), 15);
    assert_eq!(v[0], "Set network type to \"T0\"");
    assert_eq!(v[12], "Set network type to \"T12\"");
    assert_eq!(&v[13..], ["---", "Uncertain, try again later"]);
    assert_eq!(edge_menu_items(&[(0x10, "a")]), ["00000010: a", "---", "Oops"]);
}
