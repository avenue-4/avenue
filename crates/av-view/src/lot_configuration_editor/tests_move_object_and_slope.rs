use super::*;

fn obj(x: f32, z: f32) -> LotConfigurationObject {
    LotConfigurationObject {
        kind: 1,
        flags_1: 0,
        byte_2: 0,
        flags_3: 0,
        x,
        y: 0.0,
        z,
        rect_10: x + 2.5,
        rect_14: z + 1.25,
        rect_18: x - 2.5,
        rect_1c: z - 1.25,
        dword_20: 0,
        object_id: 0xdead_beef,
        ids: Vec::new(),
    }
}

/// `MoveObject`(.., float, float) (cpp:9795): dx = x1 - f4, dz = x2 - fc, each field plus the
/// delta, in the original's order (f1c = f1c + v10, f10 = v4 + f10, f18 = v4 + f18).
#[test]
fn translate_object_to_matches_decompile() {
    let mut o = obj(10.1, -3.7);
    let (x0, z0, f10, f14, f18, f1c) = (o.x, o.z, o.rect_10, o.rect_14, o.rect_18, o.rect_1c);
    translate_object_to(&mut o, 33.3, 0.7);
    let dx = 33.3f32 - x0;
    let dz = 0.7f32 - z0;
    assert_eq!(o.x.to_bits(), (x0 + dx).to_bits());
    assert_eq!(o.z.to_bits(), (dz + z0).to_bits());
    assert_eq!(o.rect_10.to_bits(), (dx + f10).to_bits());
    assert_eq!(o.rect_14.to_bits(), (dz + f14).to_bits());
    assert_eq!(o.rect_18.to_bits(), (dx + f18).to_bits());
    assert_eq!(o.rect_1c.to_bits(), (f1c + dz).to_bits());
    // Not the plain target: 10.1 + (33.3 - 10.1) rounds in f32.
    assert_eq!(o.x.to_bits(), (10.1f32 + (33.3f32 - 10.1f32)).to_bits());
}

/// `DoEditMouseMove` (cpp:3937): v14 = (x*s - f4) - f2d8; v16 = (y*s - fc) - f2dc; MoveObject(v14
/// + f4, v16 + fc).
#[test]
fn drag_target_matches_decompile() {
    let o = obj(7.3, 2.9);
    let (tx, tz) = drag_target(&o, 13, -5, 0.6, 0.35, -1.1);
    assert_eq!(tx.to_bits(), (((13.0f32 * 0.6f32) - 7.3f32) - 0.35f32 + 7.3f32).to_bits());
    assert_eq!(tz.to_bits(), (((-5.0f32 * 0.6f32) - 2.9f32) - -1.1f32 + 2.9f32).to_bits());
}

/// The status format of `DoEditMouseMove` (cpp:3937, "%08x: Pixel: (%d,%d) World: (%.1f,%.1f)").
#[test]
fn mouse_status_text_format() {
    assert_eq!(mouse_status_text(0x1abc, 12, -3, 0.5), "00001abc: Pixel: (12,-3) World: (6.0,-1.5)");
    assert_eq!(mouse_status_text(0, 0, 1, 0.25), "00000000: Pixel: (0,1) World: (0.0,0.2)");
}

/// `DoSet3DViewSlopeUI` (cpp:9819): `!(v11 > f58) && !(f5c > v11)`, then `v10 >= 81`.
#[test]
fn slope_verdict_branches() {
    assert_eq!(slope_verdict(30, 60.0, 10.0), SlopeVerdict::Accepted);
    assert_eq!(slope_verdict(80, 90.0, 0.0), SlopeVerdict::Accepted);
    assert_eq!(slope_verdict(81, 90.0, 0.0), SlopeVerdict::Limited);
    assert_eq!(slope_verdict(61, 60.0, 10.0), SlopeVerdict::OutOfRange);
    assert_eq!(slope_verdict(9, 60.0, 10.0), SlopeVerdict::OutOfRange);
    assert_eq!(slope_verdict(85, f32::NAN, f32::NAN), SlopeVerdict::Limited);
    // Unsigned to float: 0xffffffff is 4294967296.0f, past any bound.
    assert_eq!(slope_verdict(u32::MAX, 1e9, 0.0), SlopeVerdict::OutOfRange);
}

/// The inline strings, from their stores in the original (little-endian qwords/dwords).
#[test]
fn inline_strings_match_stores() {
    fn bytes(parts: &[(i64, usize)]) -> String {
        let mut b = Vec::new();
        for &(v, n) in parts {
            b.extend_from_slice(&v.to_le_bytes()[..n]);
        }
        String::from_utf8(b).unwrap().trim_end_matches('\0').to_string()
    }
    // cpp:3569 (DoOutsideAreaMenu).
    assert_eq!(bytes(&[(1702256979, 4), (1866672160, 4), (1869771886, 4), (693316972, 4)]), OUTSIDE_AREA_MENU[0]);
    assert_eq!(
        bytes(&[(3347090555463426387, 8), (8389765490064502318, 8), (7379544170876923762, 8), (693316980, 4)]),
        OUTSIDE_AREA_MENU[1]
    );
    assert_eq!(bytes(&[(2960685, 4)]), OUTSIDE_AREA_MENU[3]);
    assert_eq!(bytes(&[(2318841635131909448, 8), (691095080, 4)]), OUTSIDE_AREA_MENU[4]);
    assert_eq!(OUTSIDE_AREA_MENU[2].len(), 33);
    // cpp:9819 (DoSet3DViewSlopeUI): 44 bytes, then the memcpy of 27.
    assert_eq!(
        bytes(&[
            (8316213806966467667, 8),
            (7306080440097795872, 8),
            (8674334407775579424, 8),
            (2338324186539324960, 8),
            (8316293034886197094, 8),
            (1953459232, 4)
        ]),
        TEXT_SLOPE_OUT_OF_RANGE
    );
    assert_eq!(TEXT_SLOPE_LIMITED.len(), 27);
    assert_eq!(VIEW_SLOPE_CAPTION.len(), 26);
    // cpp:11622 (DoSetLotNameUI) and cpp:13656 (GetRetainingWallName).
    assert_eq!(bytes(&[(1852732732, 4), (1684368737, 4), (62, 1)]), TEXT_UNNAMED);
    assert_eq!(bytes(&[(1852534389, 4), (30575, 2), (110, 1)]), TEXT_UNKNOWN);
    // cpp:11687: the IDs as the original's signed ints.
    assert_eq!(LOT_SIZE_KEY.instance_id.cast_signed(), -383369755);
    assert_eq!(LOT_SIZE_ID.cast_signed(), -1993937218);
    assert_eq!(LOT_SIZE_COMBO_X.cast_signed(), 153545945);
    assert_eq!(LOT_SIZE_COMBO_Z.cast_signed(), -383324882);
}
