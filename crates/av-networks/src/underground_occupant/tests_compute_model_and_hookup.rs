//! Tests `ComputeModelYPosition`, `GetHookupData`, `AddWallQuad`, `GetBoundingBox`/`ComputeBoundingBox` and `MakeCustomUndergroundPiece` against recorded expected output: every piece branch with and without kUsePieceDepth, all 8 rotation/flip entries of the two jump tables, the 4 hookup edges, NaN in the box comparisons, and the custom piece with no, one and two neighbours (flip u/v, the y range against the z range, negative list entries, scale with and without the hookup flag).
//! `FindUndergroundOccupant` is replaced by a logging stub on both sides. The fake host is generated from the `fn` lines of [`UndergroundOccupantHost`]; every method is `unreachable!` except the five slots these functions call.
use super::*;
use std::cell::RefCell;
use std::fmt::Write as _;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static NEIGHBOURS: RefCell<Vec<Option<Rc<dyn UndergroundOccupantHost>>>> = const { RefCell::new(Vec::new()) };
}

struct Host {
    u: UndergroundOccupant,
    n: NetworkOccupant,
}

impl UndergroundOccupantHost for Host {
    fn network_hooks(&self) -> &dyn crate::network_occupant::NetworkOccupantVirtuals {
        &crate::network_occupant::BaseVirtuals
    }
    fn underground(&self) -> &UndergroundOccupant {
        &self.u
    }
    fn network(&self) -> &NetworkOccupant {
        &self.n
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        // Slot 82 of the driver forwards to the network occupant's const position getter.
        self.n.get_position(out);
    }
    fn find_underground_occupant(&self, x: i32, z: i32, iid: u32) -> Option<Rc<dyn UndergroundOccupantHost>> {
        let n = NEIGHBOURS.with(|v| {
            let mut v = v.borrow_mut();
            if v.is_empty() { None } else { v.remove(0) }
        });
        LOG.with(|l| write!(l.borrow_mut(), " find({x},{z},{iid:08x})={}", i32::from(n.is_some())).unwrap());
        n
    }
    fn get_hookup_data(&self, y: &mut f32, hookup_flag: &mut bool, edge: i32) {
        self.u.get_hookup_data(self, y, hookup_flag, edge);
    }
    fn draw_attributes(&self) -> DrawAttributes {
        unreachable!("draw_attributes")
    }
    fn set_draw_attributes(&self, _a: DrawAttributes) {
        unreachable!("set_draw_attributes")
    }
    fn is_initialized(&self) -> bool {
        unreachable!("is_initialized")
    }
    fn occupant_flags(&self) -> u32 {
        unreachable!("occupant_flags")
    }
    fn occupant_post_message(&self, _msg_type: u32, _msg_data: u32) {
        unreachable!("occupant_post_message")
    }
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("as_model_instance")
    }
    fn add_ref(&self) -> u32 {
        unreachable!("add_ref")
    }
    fn network_construct(&self) {
        unreachable!("network_construct")
    }
    fn network_init(&self) -> bool {
        unreachable!("network_init")
    }
    fn network_init_verts(&self, _verts: &[[f32; 3]; 4]) -> bool {
        unreachable!("network_init_verts")
    }
    fn network_shutdown(&self) -> bool {
        unreachable!("network_shutdown")
    }
    fn network_write(&self, _s: &dyn OStream) -> bool {
        unreachable!("network_write")
    }
    fn network_read(&self, _s: &dyn IStream) -> bool {
        unreachable!("network_read")
    }
    fn has_network_flag(&self, _f: u32) -> bool {
        unreachable!("has_network_flag")
    }
    // Slots 24/25/12 are the network occupant's rotation, flip and network-flag getters, and slots 10/11 are this type's overrides, matching the vtable layout in the test script below.
    framework::delegate! { to self.n;
        fn get_rotation(&self) -> i32;
        fn get_flip(&self) -> bool;
        fn get_network_flag(&self) -> u32;
    }
    fn set_network_flag(&self, f: u32) {
        self.u.set_network_flag(self, f);
    }
    fn clear_network_flag(&self, f: u32) {
        self.u.clear_network_flag(self, f);
    }
    fn compute_bounding_box(&self, _mn: &mut [f32; 3], _mx: &mut [f32; 3]) {
        unreachable!("compute_bounding_box")
    }
    fn get_gziid(&self) -> u32 {
        unreachable!("get_gziid")
    }
    fn create_underground_model(&self, _rotation: i32, _flip: bool, _b: bool) {
        unreachable!("create_underground_model")
    }
    fn get_model_instance_offset(&self) -> u32 {
        unreachable!("get_model_instance_offset")
    }
    fn occupant_unknown(&self) -> Rc<dyn Object> {
        unreachable!("occupant_unknown")
    }
    fn get_zipper_candidate_count(&self, _other: &dyn UndergroundOccupantHost, _edge: i32, _depth: i32) -> i32 {
        unreachable!("get_zipper_candidate_count")
    }
    fn get_custom_geometry_info(&self) -> Option<CustomGeometryRef> {
        unreachable!("get_custom_geometry_info")
    }
    fn get_network_type(&self) -> u32 {
        unreachable!("get_network_type")
    }
    fn get_draw_color(&self) -> [f32; 3] {
        unreachable!("get_draw_color")
    }
    fn get_current_texture_bindings(
        &self,
        _a: &mut Option<Rc<TextureBindingRef>>,
        _b: &mut Option<Rc<TextureBindingRef>>,
    ) {
        unreachable!("get_current_texture_bindings")
    }
    fn find_underground_connection_occupant(&self, _x: i32, _z: i32, _kind: u32) -> bool {
        unreachable!("find_underground_connection_occupant")
    }
    fn underground_host_of(&self, _n: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundOccupantHost>> {
        unreachable!("underground_host_of")
    }
}

fn host() -> Host {
    Host { u: UndergroundOccupant::new(), n: NetworkOccupant::default() }
}

// Tests `SetQuadFlipAndTriHide`, `SetNetworkFlag`/`ClearNetworkFlag`, `CreateTransformationMatrix`, `GetVertexHeights` and `GetCurrentTextureBindings` against recorded expected output. `this` is a zeroed 0x358-byte buffer whose vtable has the real slots 10/11 (the overrides), 12 (`GetNetworkFlag`), 24/25 (`GetRotation`/`GetFlip`) and 82 (the network occupant's const `GetPosition`), as in the driver above; the code under test runs on the fake host with the same slots.

/// Checks `is_imaginary_connection` as implemented. `FindUndergroundOccupant` needs the city, so it
/// goes through the logging fake. If bit 31 is clear it returns 0 without searching. The cell is
/// found from a base value plus edgeToCellOffset[edge], with the network stored alongside. If
/// nobody is there it returns 0; otherwise it calls setns on the neighbour's `GetNetworkFlag`, then
/// releases it.
#[test]
fn r_o0_02_is_imaginary_connection_follows_disassembly() {
    let h = host();
    h.u.cell_x_set(5);
    h.u.cell_z_set(9);
    h.u.gziid_set(0x1234);
    let run = |edge: i32, flags: u32, nb: Option<u32>| {
        h.n.network_flag.set(flags);
        LOG.with(|l| l.borrow_mut().clear());
        NEIGHBOURS.with(|v| {
            let mut v = v.borrow_mut();
            v.clear();
            if let Some(f) = nb {
                let o = host();
                o.n.network_flag.set(f);
                v.push(Some(Rc::new(o) as Rc<dyn UndergroundOccupantHost>));
            }
        });
        let r = h.u.is_imaginary_connection(&h, edge);
        (r, LOG.with(|l| l.borrow().clone()))
    };
    assert_eq!(run(2, 0x7fff_ffff, Some(0)), (false, String::new()));
    assert_eq!(run(2, 0x8000_0000, None), (false, " find(6,9,00001234)=0".to_string()));
    assert_eq!(run(1, 0x8000_0000, Some(0x7fff_ffff)), (true, " find(5,8,00001234)=1".to_string()));
    assert_eq!(run(0, 0x8000_0001, Some(0x8000_0000)), (false, " find(4,9,00001234)=1".to_string()));
    assert_eq!(run(3, 0xffff_ffff, Some(0)), (true, " find(5,10,00001234)=1".to_string()));
    NEIGHBOURS.with(|v| v.borrow_mut().clear());
}
