use super::*;

/// Stats string reports the decal and shadow counts as integers, formatted as "%d decals, %d shadows".
#[test]
fn stats_string_format() {
    let m = OverlayManager::new();
    {
        let mut st = m.st.borrow_mut();
        st.decal_count = 7;
        st.shadow_count = 0xffff_fffe;
    }
    let mut s = EngineString::from_str("old");
    m.get_stats_string(&mut s);
    assert_eq!(s.as_str(), "7 decals, -2 shadows");
}
