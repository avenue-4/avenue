//! The COM object wrapping [`NetworkOccupant`], whose body is defined in `network_occupant.rs`. It aggregates the occupant base, the serializable face and the 3D model-instance subobject as separate members rather than one inline block. The body lives in its own `Rc` and is linked back by the `Weak` handles that `NetworkOccupant` already keeps (`occupant`, `model_instance`, `me`).

use std::rc::{Rc, Weak};

use ::av_lib::occupant::Occupant;
use ::av_scene3d::model::ModelInstanceBasic;
use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::*;

use crate::network_occupant::{NetworkDrawContext, NetworkOccupant, NetworkOccupantVirtuals, NetworkVertex};

/// Class ID reported by `GetCLSID`.
pub const CLSID_NETWORK_OCCUPANT: u32 = 0xc9c0_5c6e;
/// Occupant type written into the base occupant at construction.
pub const NETWORK_OCCUPANT_TYPE: u32 = 0xc772_bf98;
/// The two IIDs that interface answers with `this`, as the network-occupant interface.
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
pub const IID_NETWORK_OCCUPANT_QI_2: u32 = 0xa976_4c8c;

/// O objeto COM de NetworkOccupant.
pub struct NetworkOccupantCom {
    /// Self handle: `me_rc`, `as_network_occupant` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The body (the fields from this point on, and the functions of `NetworkOccupant`).
    pub net: Rc<NetworkOccupant>,
    /// The occupant record (`Occupant`), with its holder stored inside it.
    pub occ: Occupant,
    pub model_basic: ModelInstanceBasic,
}

impl NetworkOccupantCom {
    /// Creates a new network occupant COM object: the base occupant tagged with the network occupant type, the 3D model-instance subobject, and the body ([`NetworkOccupant::construct`]).
    pub fn new() -> Rc<Self> {
        let net = NetworkOccupant::new_rc();
        net.construct();
        let occ = Occupant::new();
        occ.set_type(NETWORK_OCCUPANT_TYPE);
        let rc = Rc::new_cyclic(|me| NetworkOccupantCom {
            me: me.clone(),
            net,
            occ,
            model_basic: ModelInstanceBasic::new(),
        });
        rc.wire();
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn Serializable>));
        rc
    }

    /// Links the body to its subobjects.
    fn wire(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        let occ_w: Weak<dyn OccupantInterface> = w.clone();
        let model_w: Weak<dyn ModelInstanceInterface> = w;
        *self.net.occupant.borrow_mut() = Some(occ_w);
        *self.net.model_instance.borrow_mut() = Some(model_w);
        *self.net.props.borrow_mut() = self.occ.as_property_holder();
        *self.net.occupant_base.borrow_mut() = None;
    }

    fn me_rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4NetworkOccupant already released")
    }

    /// Initialises the object through the occupant interface.
    fn occ_init(&self) -> bool {
        self.net.init_occupant(self)
    }
    /// Shuts down through the occupant interface by delegating to the base occupant's shutdown.
    fn occ_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    /// Position getter; forwards to the underlying implementation.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        self.net.get_position(p);
    }
    /// Intentionally empty: setting the position has no effect.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.net.set_position(p);
    }
    /// Bounding box getter; forwards to the underlying implementation.
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        self.net.get_bounding_box(a, b);
    }
}

::av_lib::sc4_occupant_impl!(NetworkOccupantCom, occ, self_handle me, kind {
    fn as_network_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::NetworkOccupantInterface>)
    }
});

/// NetworkOccupant's vtable: the calls to the base Occupant (Init/Write/Read) go to the embedded [`Occupant`];
/// the rest are the trait's default bodies.
impl NetworkOccupantVirtuals for NetworkOccupantCom {
    fn as_network_occupant(&self, _b: &NetworkOccupant) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>)
    }
    fn occupant_base_init(&self, _b: &NetworkOccupant) -> bool {
        self.occ.init(self)
    }
    fn occupant_base_write(&self, _b: &NetworkOccupant, s: &dyn OStream) -> bool {
        self.occ.write(self, s)
    }
    fn occupant_base_read(&self, _b: &NetworkOccupant, s: &dyn IStream) -> bool {
        self.occ.read(s)
    }
}

impl Object for NetworkOccupantCom {
    // Answers the two network-occupant IIDs with `this`. Other IIDs are delegated to the base occupant (serializable, occupant, unknown and property-holder interfaces). Anything still unmatched goes last to the 3D model instance's the interface lookup (`ModelInstanceInterface`).
    framework::interfaces! { NetworkOccupantCom {
        id IID_NETWORK_OCCUPANT_QI_2 => |o| framework::answer!(dyn NetworkOccupantInterface, o.me_rc()),
        dyn NetworkOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn PropertyHolderInterface => |o| o.occ.property_holder_face(),
        dyn ModelInstanceInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // AddRef is delegated to the base occupant's reference count.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Release is delegated to the base occupant's reference count.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for NetworkOccupantCom {
    framework::delegate! { to self.net;
        fn get_gzclsid(&self) -> u32;
    }
    framework::delegate! { to self.net, hooks self;
        fn write(&self, s: &dyn OStream) -> bool;
        fn read(&self, s: &dyn IStream) -> bool;
    }
}

impl NetworkOccupantInterface for NetworkOccupantCom {
    fn init(&self, values: &[[f32; 3]; 4]) -> bool {
        self.net.init(self, values)
    }
    framework::delegate! { to self.net;
        fn shutdown(&self) -> bool;
        fn is_managed_globally(&self) -> bool;
        fn check_for_retrofit(&self) -> bool;
        fn set_retrofit_flag(&self, on: bool);
        fn has_network_flag(&self, network_flag: u32) -> bool;
        fn has_any_network_flag(&self, flags: u32) -> bool;
    }
    fn set_network_flag(&self, network_flag: u32) {
        self.net.set_network_flag(self, network_flag);
    }
    fn clear_network_flag(&self, value: u32) {
        self.net.clear_network_flag(self, value);
    }
    framework::delegate! { to self.net;
        fn get_network_flag(&self) -> u32;
        fn get_connection_node_edge_types(&self, out_edge_type: &mut u32, out_edge_type2: &mut u32) -> bool;
        fn set_connection_node_edge_types(&self, edges_a: u32, edges_b: u32);
        fn get_connection_path_id_override(&self) -> i32;
    }
    framework::delegate! { to self.net, hooks self;
        fn set_connection_path_id_override(&self, path_override: u32);
        fn is_immovable(&self) -> bool;
        fn set_immovable(&self, immovable: bool);
        fn is_usable(&self) -> bool;
        fn set_usable(&self, usable: bool);
    }
    fn is_placed(&self) -> bool {
        self.net.is_placed()
    }
    fn is_of_type(&self, network_type: NetworkManager_eNetworkType) -> bool {
        self.net.is_of_type(self, network_type.0)
    }
    framework::delegate! { to self.net;
        fn piece_id(&self) -> i32;
        fn get_rotation(&self) -> i32;
        fn get_flip(&self) -> bool;
        fn get_rotation_and_flip(&self) -> i32;
        fn set_variation(&self, variation: u8);
        fn get_variation(&self) -> i32;
        fn set_under_texture(&self, texture: u32);
    }
    fn set_quad_draw(&self, quad_value: u32, quad_rotation: u8) {
        self.net.set_quad_draw(self, quad_value, quad_rotation);
    }
    fn add_part(&self, positions: &[[f32; 3]], tex_coords: &[[f32; 2]], indices: &[u32; 3], part_word: u32) {
        self.net.add_part(self, positions, tex_coords, indices, part_word);
    }
    fn has_view_dependent_model(&self) -> bool {
        self.net.has_view_dependent_model()
    }
    fn get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out_models: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max_count: i32,
        out_count: &mut i32,
    ) -> bool {
        self.net.get_model_instances(self, zoom, rotation, out_models, max_count, out_count)
    }
    framework::delegate! { to self.net;
        fn get_vertex_heights(&self, out_heights: &mut [f32; 4]);
        fn get_vertex_height(&self, index: i32) -> f32;
        fn set_vertex_heights(&self, heights: &[f32; 4]);
    }
    fn set_edge_types_flag(&self, network_type: NetworkManager_eNetworkType, edge_types_flag: u32) {
        self.net.set_edge_types_flag(network_type.0, edge_types_flag);
    }
    fn get_edge_types_flag(&self, network_type: NetworkManager_eNetworkType) -> i32 {
        self.net.get_edge_types_flag(network_type.0).cast_signed()
    }
    fn set_edge_type(&self, network_type: NetworkManager_eNetworkType, edge_type: i32, edge_value: u8) {
        self.net.set_edge_type(network_type.0, edge_type, edge_value);
    }
    fn get_active_edges(&self) -> i32 {
        self.net.get_active_edges()
    }
    fn get_active_edges_for_type(&self, network_type: NetworkManager_eNetworkType) -> i32 {
        self.net.get_active_edges_for_type(network_type.0)
    }
    fn get_active_edges_for_type_no_group(&self, network_type: NetworkManager_eNetworkType) -> i32 {
        self.net.get_active_edges_for_type_no_group(network_type.0)
    }
    fn get_grouped_edges(&self) -> i32 {
        self.net.get_grouped_edges()
    }
    fn set_edge_store(&self, edge_connection_store: &EdgeConnectionStore) {
        self.net.set_edge_store(edge_connection_store);
    }
    /// Returns the edge-connection store. The store is held inside the object; here it is handed out as a shared `Rc` handle, which the trait requires.
    fn get_edge_store(&self) -> Rc<EdgeConnectionStore> {
        let mut c = EdgeConnectionStore::default();
        c.assign(&self.net.get_edge_store().borrow());
        Rc::new(c)
    }
    fn mark_lighting_update_needed(&self) {
        self.net.mark_lighting_update_needed(self);
    }
    fn connects_to_neighbor(&self, direction: i32, network_type: NetworkManager_eNetworkType) -> bool {
        self.net.connects_to_neighbor(self, direction, network_type.0)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.net.as_occupant()
    }
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.net.get_path_info(self)
    }
    framework::delegate! { to self.net;
        fn release_path_info(&self);
        fn set_path_id_override(&self, path_override: u32);
        fn get_path_id_override(&self) -> i32;
    }
    fn path_connection_exists(&self, path_type: PathInfoPathType, entry: u8, exit: u8) -> i32 {
        self.net.path_connection_exists(self, path_type.0, entry, exit)
    }
    fn add_path_connection(&self, path_type: PathInfoPathType, entry: u8, exit: u8) {
        self.net.add_path_connection(self, path_type.0, entry, exit);
    }
    fn is_intersection(&self) -> bool {
        self.net.is_intersection(self)
    }
    framework::delegate! { to self.net;
        fn get_altitude(&self, x: f32, z: f32) -> f32;
        fn get_normal(&self, x: f32, z: f32) -> Vector3;
        fn set_translucency(&self, on: bool, alpha: u8);
        fn get_occupied_cell(&self, out_x: &mut u32, out_z: &mut u32);
        fn is_lit(&self) -> bool;
    }
    fn set_lit(&self, lit: bool) {
        self.net.set_lit(self, lit);
    }
    framework::delegate! { to self.net;
        fn can_be_lit(&self) -> bool;
        fn get_cost_of_demolition(&self) -> i64;
        fn set_cost_of_demolition(&self, cost: i64);
        fn transform_node(&self, out_vector: &mut Vector3);
    }
    fn is_part_of_the_same_structure(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.net.is_part_of_the_same_structure(
            self,
            &**network_occupant.expect("IsPartOfTheSameStructure(nullptr): the original reads the pointer"),
        )
    }
    framework::delegate! { to self.net;
        fn get_passage_ceiling(&self, out_ceiling: &mut f32) -> bool;
        fn set_passage_ceiling(&self, ceiling: f32);
        fn get_one_way_directions(&self) -> i32;
        fn set_one_way_directions(&self, one_way: u8);
        fn get_complex_piece_origin(&self, out_x: &mut i32, out_z: &mut i32) -> bool;
        fn set_complex_piece_origin(&self, x: i32, z: i32);
        fn is_support_pylon_present(&self) -> bool;
    }
}

impl ModelInstanceInterface for NetworkOccupantCom {
    /// Returns this object as its own owner.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.me_rc()))
    }
    framework::delegate! { to self.model_basic;
        fn set_owner(&self, owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, custom_data: *mut std::ffi::c_void);
    }
    framework::delegate! { to self.net;
        fn get_transform(&self, out_transform: &mut Transform);
        fn set_transform(&self, transform: &Transform);
    }
    framework::delegate! { to self.net, hooks self;
        fn get_bounds(&self, out_bounding_box: &mut BoundingBox);
        fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox);
    }
    /// Pick test: reads the ray (origin and direction) and the pick distance from the pick context.
    fn pick(&self, pick_context: &mut PickContext) -> bool {
        self.net.pick(&pick_context.origin, &pick_context.dir, &mut pick_context.dist)
    }
    /// Draws the occupant through the [`NetworkDrawContext`] view of the draw context.
    fn draw(&self, draw_context: &DrawContext, draw_flag: bool) -> bool {
        self.net.draw(self, &mut S3dNetworkDraw(draw_context), draw_flag)
    }
    framework::delegate! { to self.model_basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.model_basic.set_draw_attributes(&a);
    }
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        self.net.get_sort_value(self, out_sort_value);
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.model_basic.get_res_model()
    }
}

/// The av_scene3d's `DrawContext` (what Render3D passes) seen as [`NetworkDrawContext`]: each method is the `DrawContext`
/// function cited in the trait (direct calls in the original).
pub struct S3dNetworkDraw<'a>(pub &'a ::av_scene3d::draw_context::DrawContext);

impl NetworkDrawContext for S3dNetworkDraw<'_> {
    /// The zoom level, as an integer.
    fn zoom(&self) -> i32 {
        self.0.view_params.get()[4].cast_signed()
    }
    /// The lighting manager (the 3D renderer holds it as an `Rc<dyn LightingManagerInterface>`).
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        self.0.lighting_manager.borrow().clone()
    }
    fn set_render_state(&mut self, rs: &PackedRenderStateBits) {
        self.0.set_render_state(rs);
    }
    fn reset_model_view_transform(&mut self) {
        self.0.reset_model_view_transform();
    }
    fn reset_shade(&mut self) {
        self.0.reset_shade();
    }
    fn set_self_lit_shade(&mut self, c: &[f32; 3]) {
        self.0.set_self_lit_shade(&Vector3 { x: c[0], y: c[1], z: c[2] });
    }
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32) {
        self.0.set_tex_wrap_modes(s.cast_signed(), t.cast_signed(), stage);
    }
    fn set_tex_filtering(&mut self, min: u32, mag: u32, stage: i32) {
        self.0.set_tex_filtering(min.cast_signed(), mag.cast_signed(), stage);
    }
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[NetworkVertex]) {
        // SAFETY: NetworkVertex is repr(C) of 0x18 B (the sVF_V3F_C4UB_T2F); Draw only passes vertices of the occupant
        // itself, alive until the DrawPrimsIndexed right after.
        unsafe { self.0.set_vertex_buffer(format, count, verts.as_ptr().cast::<u8>()) }
    }
    fn set_texture(&mut self, tex: u32, stage: i32) {
        self.0.set_texture(tex.cast_signed(), stage);
    }
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, idx: &[u16]) {
        self.0.draw_prims_indexed(prim, count, idx);
    }
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[NetworkVertex]) {
        assert!(verts.len() >= count as usize);
        // SAFETY: `count` vértices repr(C) de 0x18 B.
        unsafe { self.0.draw_prims_buffer(prim, format, count, verts.as_ptr().cast::<u8>()) }
    }
}

/// Moves the body and the occupant record (which resets its cached cell box).
impl av_iface::world_translate::WorldTranslate for NetworkOccupantCom {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.net.translate_world(dx_cells, dz_cells);
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn com_shifts_body_and_resets_box() {
        let c = NetworkOccupantCom::new();
        c.net.bbox.set([0.0, 0.0, 0.0, 16.0, 1.0, 16.0]);
        c.occ.set_occupant_manager_b_box(&[1, 2, 3, 4]);
        c.translate_world(256, 256);
        assert_eq!(c.net.bbox.get(), [4096.0, 0.0, 4096.0, 4112.0, 1.0, 4112.0]);
        let mut b = [0u8; 4];
        assert!(!c.occ.get_occupant_manager_b_box(&mut b));
    }
}
