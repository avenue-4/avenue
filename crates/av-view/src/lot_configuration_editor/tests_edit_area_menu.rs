use super::*;

fn bytes(parts: &[(i64, usize, usize)], len: usize) -> String {
    let mut b = [0u8; 32];
    for &(v, off, n) in parts {
        b[off..off + n].copy_from_slice(&v.to_le_bytes()[..n]);
    }
    String::from_utf8(b[..len].to_vec()).unwrap()
}

/// The menu's inline stores, in push order, each at its byte offset: the short
/// strings one byte past their base (length = first byte / 2), the long ones from the heap buffer.
#[test]
fn edit_area_menu_matches_stores() {
    let m = &EDIT_AREA_MENU;
    assert_eq!(bytes(&[(1869771886, 8, 4), (693316972, 12, 4), (1702256979, 0, 4), (1866672160, 4, 4)], 32 / 2), m[0]);
    assert_eq!(
        bytes(
            &[
                (7379544170876923762, 16, 8),
                (8389765490064502318, 8, 8),
                (3347090555463426387, 0, 8),
                (693316980, 24, 4)
            ],
            28
        ),
        m[1]
    );
    assert_eq!(m[2], "Save a Copy As... (Control-Alt-S)");
    for i in [3, 9, 18, 23] {
        assert_eq!(bytes(&[(2960685, 0, 4)], 6 / 2), m[i]);
    }
    assert_eq!(bytes(&[(3327648187835043360, 7, 8), (2338616479264826707, 0, 8)], 30 / 2), m[4]);
    assert_eq!(bytes(&[(3327648188053672736, 7, 8), (2338616479264826707, 0, 8)], 30 / 2), m[5]);
    assert_eq!(
        bytes(&[(3327648226523837537, 13, 8), (7598805555258683206, 8, 8), (2338616479264826707, 0, 8)], 42 / 2),
        m[6]
    );
    assert_eq!((m[7], m[8]), ("Set Lot Retaining Walls...", "Set Lot Compatibilities..."));
    assert_eq!(
        bytes(&[(774778471, 15, 4), (692201504, 19, 4), (7453010313381246274, 8, 8), (2339449917667566657, 0, 8)], 23),
        m[10]
    );
    assert_eq!(bytes(&[(3327648170739985478, 8, 8), (2339449917667566657, 0, 8), (692463648, 16, 4)], 40 / 2), m[11]);
    assert_eq!(bytes(&[(2318841635132109392, 8, 8), (2339449917667566657, 0, 8), (2707496, 16, 4)], 38 / 2), m[12]);
    assert_eq!((m[13], m[14]), ("Add New Lot Texture... (T)", "Add New Network Node... (N)"));
    assert_eq!(bytes(&[(8247343735772487794, 8, 8), (7310575121962656833, 0, 8), (1953392993, 16, 4)], 40 / 2), m[15]);
    assert_eq!(
        bytes(&[(8389759023090791278, 14, 8), (8317707895897483617, 8, 8), (8246765279663907905, 0, 8)], 44 / 2),
        m[16]
    );
    assert_eq!(m[17], "Edit Fences... (Control-F)");
    assert_eq!(bytes(&[(5127383872935908896, 8, 8), (4914307280916213575, 0, 8), (41, 16, 2)], 34 / 2), m[19]);
    assert_eq!(bytes(&[(2339450034533188659, 8, 8), (2335243286339806546, 0, 8), (2708008, 16, 4)], 38 / 2), m[20]);
    assert_eq!(
        bytes(&[(1852795252, 15, 4), (692267040, 19, 4), (8388346206430109812, 8, 8), (8019820656422254915, 0, 8)], 23),
        m[21]
    );
    assert_eq!(bytes(&[(8101813358945592681, 8, 8), (6206035272895063379, 0, 8), (774778469, 16, 4)], 40 / 2), m[22]);
    assert_eq!(bytes(&[(2318841635131909448, 0, 8), (691095080, 8, 4)], 24 / 2), m[24]);
}

/// `Refresh3DView`'s region: bounds 0..26, the u64 store 115964117019
/// (27 and 27), f20 = 1, 27 rows of -1 (216 = 27 * 8 bytes of row pointers).
#[test]
fn refresh_3d_region_matches_decompile() {
    let r = refresh_3d_region();
    assert_eq!((r.bounds.x1, r.bounds.y1, r.bounds.x2, r.bounds.y2), (0, 0, 26, 26));
    assert_eq!(((u64::from(r.height)) << 32) | u64::from(r.width), 115_964_117_019);
    assert_eq!(r.row_word_count, 1);
    assert_eq!(r.rows.len() * 8, 216);
    assert!(r.rows.iter().all(|w| w == &vec![u32::MAX]));
}

/// The four `PlaceNetworkOccupants` calls (`Refresh3DView`, cpp:14817, `f314 == 0`) for a 3x2 lot.
#[test]
fn lot_border_segments_match_decompile() {
    assert_eq!(lot_border_segments(3, 2), [(0, 0, 4, 0), (0, 0, 0, 3), (0, 3, 4, 3), (4, 0, 4, 3)]);
}

/// `CreateNewLotConfiguration` (cpp:14370): the stores on the new configuration and the title.
#[test]
fn create_new_lot_configuration_matches_decompile() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let e = WinLotConfigurationEditor::new();
    e.modified.set(true);
    e.identity.borrow_mut().path = "x.dat".into();
    e.lot_configuration_id.set(7);
    assert!(e.create_new_lot_configuration());
    let lc = e.lot_configuration.borrow().clone().unwrap();
    assert_eq!(lc.id.get(), 0);
    assert_eq!(lc.name.borrow().as_str(), "New Lot");
    // l64: f1 = 544695630, f5 = 28492, f7 = 116 (the 7-byte short string).
    let mut b = Vec::new();
    b.extend_from_slice(&544695630u32.to_le_bytes());
    b.extend_from_slice(&28492u16.to_le_bytes());
    b.push(116);
    assert_eq!(NEW_LOT_NAME.as_bytes(), &b[..]);
    assert_eq!((lc.size_x.get(), lc.size_z.get()), (1, 1));
    assert_eq!(lc.maximum_slope_before_foundation.get(), 5.0);
    assert_eq!(lc.maximum_slope.get(), 90.0);
    assert_eq!(lc.minimum_slope.get(), 0.0);
    assert_eq!(lc.is_compatible_with_water.get(), 0);
    assert!(!e.modified.get());
    assert_eq!(e.lot_configuration_id.get(), 0);
    assert!(e.identity.borrow().path.is_empty());
    assert_eq!(WinInterface::get_caption(&*e), "Lot Editor -- New Lot");
}
