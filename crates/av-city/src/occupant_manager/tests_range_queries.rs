use super::*;
use av_iface::prelude::ctx;
use std::collections::BTreeSet;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
}
// Every call site builds the line with `format!`, so the log takes it owned.
#[allow(clippy::needless_pass_by_value, reason = "the 58 call sites build owned text with format!")]
fn say(s: String) {
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        l.push_str(&s);
        l.push('\n');
    });
}

struct FOcc {
    label: &'static str,
    mn: [f32; 3],
    mx: [f32; 3],
    ty: u32,
}
impl Object for FOcc {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef | framework::refcount::Op::Release => 1,
            framework::refcount::Op::Get => {
                unreachable!("ref_count")
            }
        }
    }
}
impl OccupantInterface for FOcc {
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        say(format!("bb {}", self.label));
        *out_min = self.mn;
        *out_max = self.mx;
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn is_initialized(&self) -> bool {
        unreachable!("is_initialized")
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unreachable!("as_property_holder")
    }
    fn get_position(&self, _a0: &mut [f32; 3]) {
        unreachable!("get_position")
    }
    fn set_position(&self, _a0: &[f32; 3]) {
        unreachable!("set_position")
    }
    fn get_bounding_city_cells(&self, _a0: &mut GridRect<i32>) {
        unreachable!("get_bounding_city_cells")
    }
    fn set_removal_flags(&self, _a0: i32) {
        unreachable!("set_removal_flags")
    }
    fn unset_removal_flags(&self, _a0: i32) {
        unreachable!("unset_removal_flags")
    }
    fn can_remove(&self, _a0: i32) -> bool {
        unreachable!("can_remove")
    }
    fn post_occupant_message(&self, _a0: u32, _a1: u32) {
        unreachable!("post_occupant_message")
    }
    fn get_highlight(&self) -> i32 {
        unreachable!("get_highlight")
    }
    fn set_highlight(&self, _a0: i32, _a1: bool) {
        unreachable!("set_highlight")
    }
    fn set_visibility(&self, _a0: bool, _a1: bool) {
        unreachable!("set_visibility")
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unreachable!("get_placeable_object")
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unreachable!("get_or_create_placeable_object")
    }
    fn set_placeable_object(&self, _a0: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        unreachable!("set_placeable_object")
    }
    fn is_occupant_group(&self, _a0: u32) -> bool {
        unreachable!("is_occupant_group")
    }
    fn add_occupant_group(&self, _a0: u32) {
        unreachable!("add_occupant_group")
    }
    fn get_occupant_groups(&self, _a0: &mut BTreeSet<u32>) -> bool {
        unreachable!("get_occupant_groups")
    }
    fn get_occupant_manager_b_box(&self, _a0: &mut [u8; 4]) -> bool {
        unreachable!("get_occupant_manager_b_box")
    }
    fn set_occupant_manager_b_box(&self, _a0: &[u8; 4]) {
        unreachable!("set_occupant_manager_b_box")
    }
    fn get_lot_tag(&self, _a0: &mut u32) -> bool {
        unreachable!("get_lot_tag")
    }
    fn set_lot_tag(&self, _a0: u32) {
        unreachable!("set_lot_tag")
    }
    fn set_flag(&self, _a0: u32) {
        unreachable!("set_flag")
    }
    fn set_all_flags(&self, _a0: u32) {
        unreachable!("set_all_flags")
    }
    fn clear_flag(&self, _a0: u32) {
        unreachable!("clear_flag")
    }
    fn is_flag_set(&self, _a0: u32) -> bool {
        unreachable!("is_flag_set")
    }
    fn get_flags(&self) -> u32 {
        unreachable!("get_flags")
    }
}

/// Regression test for `GetOccupantCount` returning 0 in Kensington.
/// The command parses its parameters into an occupant filter, which is then applied through a bounding-box query.
/// `BuildSpecification` resets the box to the most negative finite `f32` on all six values. The box test then skips any occupant where `omin.x >= max.x`, so every occupant is rejected.
/// Without a "Rect:", "`BBox`:" or "Cell..." token the count is also 0, so `GetOccupantCount` and `GetOccupantCount "Network"` returning 0 is expected behaviour, not a defect.
/// When a box is given, the type list filters the results.
/// A missing trailing space makes the last number read as 0 (`SplitToken`), so that box is empty as well.
#[test]
fn get_occupant_count_needs_a_box_like_the_original() {
    use ::av_lib::occupant_filter::StringSpecificationOccupantFilter as Spec;
    const NETWORK: u32 = 0xc772bf98;
    const BUILDING: u32 = 0x278128a0;
    let m = OccupantManager::new();
    m.set_city_size(4096.0, 4096.0);
    *m.type_filter.borrow_mut() = Some(OccupantTypeFilter::new());
    {
        let mut st = m.st.borrow_mut();
        st.grid = vec![vec![None; WORLD_CELLS]; WORLD_CELLS];
        st.initialized = true;
    }
    let mk =
        |label, mn: [f32; 3], mx: [f32; 3], ty| -> Rc<dyn OccupantInterface> { Rc::new(FOcc { label, mn, mx, ty }) };
    let road = mk("road", [10.0, 0.0, 10.0], [20.0, 5.0, 20.0], NETWORK);
    let house = mk("house", [11.0, 0.0, 11.0], [15.0, 9.0, 15.0], BUILDING);
    for o in [&road, &house] {
        m.st.borrow_mut().grid[64][64]
            .get_or_insert_with(VecDeque::new)
            .push_back(OccEntry { occ: o.clone(), single: true });
    }
    let om: Rc<dyn OccupantManagerInterface> = m.clone();
    ctx().set_occupant_manager(Some(om));
    let count = |specs: &[&str]| -> (bool, usize) {
        let specs: Vec<EngineString> = specs.iter().map(|s| EngineString::from_str(s)).collect();
        let f = Rc::new(Spec::from_specs(&specs));
        let mut list = Vec::new();
        let ok = Spec::get_occupants_by_bbox(&f, &mut list, u32::MAX);
        let n = list.len();
        m.release_occupant_list(&mut list);
        (ok, n)
    };
    assert_eq!(count(&[]), (true, 0), "no arguments: the -FLT_MAX box");
    assert_eq!(count(&["Network"]), (true, 0), "a type alone: the -FLT_MAX box");
    assert_eq!(count(&["Rect:0 0 64 64 "]), (true, 2));
    assert_eq!(count(&["Network", "Rect:0 0 64 64 "]), (true, 1));
    assert_eq!(count(&["Building", "Rect:0 0 64 64 "]), (true, 1));
    assert_eq!(count(&["Network", "Rect:0 0 64 64"]), (true, 0), "last number without a space is 0");
    assert_eq!(count(&["Network", "Rect:30 30 64 64 "]), (true, 0), "box beyond the road");
    ctx().set_occupant_manager(None);
}
