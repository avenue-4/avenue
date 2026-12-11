//! Tests a growable building against the styles that are active. With "Build all styles at once" enabled, this checks every active style, not only the current year's style. Lot-configuration compatibility already works this way in that mode,.
use super::*;

/// Chicago 1890, New York 1940, Houston 1990 (the base game's three style ids).
const STYLES: [u32; 3] = [0x2000, 0x2001, 0x2002];

fn developer(one_at_a_time: u8) -> Rc<TractDeveloper> {
    let td = TractDeveloper::new();
    *td.active_styles_mut() = STYLES.to_vec();
    td.current_style_index.set(1);
    td.one_style_at_a_time.set(one_at_a_time);
    td
}

#[test]
fn b0431_original_checks_only_the_current_style_in_both_modes() {
    assert_eq!(developer(0).building_check_styles(1), vec![0x2001]);
    assert_eq!(developer(1).building_check_styles(1), vec![0x2001]);
}
