use super::*;

// The 47 boundary rule keys are all distinct, so the map ends up holding every one of them.
// The int splits into rotation and flip bytes; setting it to 256 turns key 0x2100 into 0x2400, flipped.
#[test]
fn boundary_rules_fill_the_map() {
    let d = LotDeveloper::new();
    d.init_boundary_rules();
    let m = d.boundary_rules_ref();
    assert_eq!(m.len(), 47);
    assert_eq!(m[&0x2100], BoundaryLotTextureRule { texture: 0x2400, rotation: 0, flip: 1 });
    assert_eq!(m[&0x1002], BoundaryLotTextureRule { texture: 0x2400, rotation: 3, flip: 1 });
    assert_eq!(m[&0x0], BoundaryLotTextureRule { texture: 0x3000, rotation: 0, flip: 0 });
}
