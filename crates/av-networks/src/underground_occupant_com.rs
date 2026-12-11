//! The pipe and subway occupants as COM objects, following the pattern of [`NetworkOccupantCom`](crate::network_occupant_com): the body [`NetworkOccupant`] lives in a separate `Rc`, the base occupant and 3D model instance subobjects are embedded, and the underground part plus the kind's own fields are held in an [`UndergroundKind`].
//! The bodies read the object through the [`UndergroundOccupantHost`].
//! Both kinds are one type here; the per-kind behaviour that would be a vtable is selected with a `match`.
//! Querying the pipe or subway interface IDs (`0x49c05b9f`, `0xca16374f`), or `0xa9764c8c`, yields the network-occupant face used by the plumbing simulator and disasters, except `0x4a10afc2`, which yields [`UndergroundOccupantVirtuals`].
//! The underground occupant view is obtained through [`IID_PORT_UNDERGROUND_OCCUPANT_COM`], which only the port uses.

use std::rc::{Rc, Weak};

use ::av_lib::occupant::Occupant;
use ::av_scene3d::model::ModelInstanceBasic;
use av_iface::*;
use framework::DynObj;
#[cfg(test)]
use framework::object::RoleLookup;

use crate::network_occupant::{DrawAttributes, NetworkDrawContext, NetworkOccupant, NetworkOccupantVirtuals};
use crate::network_occupant_com::{IID_NETWORK_OCCUPANT_QI, NETWORK_OCCUPANT_TYPE};
use crate::pipe_occupant::{CLSID_PIPE_OCCUPANT, PipeOccupant, PipeOccupantVirtuals};
use crate::subway_occupant::{CLSID_SUBWAY_OCCUPANT, SubwayOccupant, SubwayOccupantHost};
use crate::underground_connection_occupant::UndergroundOccupantVirtuals;
use crate::underground_network_tool::{IID_UNDERGROUND_OCCUPANT, UndergroundToolOccupant};
use crate::underground_occupant::{
    CustomGeometryRef, IID_UNDERGROUND_A9764C8C, UndergroundDrawContext, UndergroundOccupant, UndergroundOccupantHost,
    find_underground_connection, find_underground_host,
};

/// This IID exists only in Avenue. It is the QI that delivers the concrete object
/// (`Rc<UndergroundOccupantCom>`), in place of a cast to the underground occupant type.
/// The original binary has no such IID.
pub const IID_PORT_UNDERGROUND_OCCUPANT_COM: u32 = 0xffff_0001;

/// A parte própria da classe concreta.
pub enum UndergroundKind {
    /// PipeOccupant (sizeof 0x360).
    Pipe(PipeOccupant),
    /// SubwayOccupant (sizeof 0x3b8).
    Subway(SubwayOccupant),
}

/// The COM object of the pipe and the subway.
pub struct UndergroundOccupantCom {
    /// Self handle: `me_rc`, `self_occupant`, `as_network_occupant`, `as_model_instance`, `query_rest` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// O corpo NetworkOccupant.
    pub net: Rc<NetworkOccupant>,
    /// The base occupant.
    pub occ: Occupant,
    /// The basic 3D model instance.
    pub model_basic: ModelInstanceBasic,
    /// From here on.
    pub kind: UndergroundKind,
}

framework::concrete_slot!(UndergroundOccupantCom);

/// O `static_cast<PipeOccupant*>` do simulador de encanamento ([`crate::pipe_occupant::PipeCast`]).
pub(crate) fn pipe_cast(
    occ: &Rc<dyn NetworkOccupantInterface>,
    f: &mut dyn FnMut(&PipeOccupant, &dyn PipeOccupantVirtuals),
) {
    let com = UndergroundOccupantCom::of(occ)
        .expect("static_cast<cSC4PipeOccupant*>: the occupant is not a pipe of the port");
    match &com.kind {
        UndergroundKind::Pipe(p) => f(p, &*com),
        UndergroundKind::Subway(_) => panic!("static_cast<cSC4PipeOccupant*> of a subway"),
    }
}

impl UndergroundOccupantCom {
    fn build(kind: UndergroundKind) -> Rc<Self> {
        let net = NetworkOccupant::new_rc();
        let occ = Occupant::new();
        occ.set_type(NETWORK_OCCUPANT_TYPE);
        let rc = {
            let rc =
                Rc::new_cyclic(|me| Self { me: me.clone(), net, occ, model_basic: ModelInstanceBasic::new(), kind });
            UndergroundOccupantCom::publish_concrete(&rc);
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn Serializable>));
            rc
        };
        rc.wire();
        match &rc.kind {
            UndergroundKind::Pipe(p) => p.construct(&*rc),
            UndergroundKind::Subway(s) => s.construct(&*rc),
        }
        rc
    }

    /// Creates a new pipe occupant.
    pub fn new_pipe() -> Rc<Self> {
        Self::build(UndergroundKind::Pipe(PipeOccupant::new()))
    }
    /// Creates a new subway occupant.
    pub fn new_subway() -> Rc<Self> {
        Self::build(UndergroundKind::Subway(SubwayOccupant::new()))
    }

    /// The concrete object behind any face (QI [`IID_PORT_UNDERGROUND_OCCUPANT_COM`]).
    pub fn of<T: Object + ?Sized>(obj: &Rc<T>) -> Option<Rc<Self>> {
        Self::concrete(obj)
    }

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
        self.me.upgrade().expect("cSC4UndergroundOccupant already released")
    }

    /// The underground occupant part, which starts at `kind`.
    pub fn ug(&self) -> &UndergroundOccupant {
        match &self.kind {
            UndergroundKind::Pipe(p) => &p.base,
            UndergroundKind::Subway(s) => &s.base,
        }
    }

    /// Kind-specific initialisation; the pipe and subway kinds each have their own.
    fn kind_init(&self) -> bool {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.init(self),
            UndergroundKind::Subway(s) => s.init(self),
        }
    }
    /// Kind-specific shutdown; the pipe and subway kinds each have their own.
    fn kind_shutdown(&self) -> bool {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.shutdown(self),
            UndergroundKind::Subway(s) => s.shutdown(self),
        }
    }
    /// The subway kind supplies its own path info; the pipe kind uses the network occupant's `get_path_info`.
    fn kind_get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        match &self.kind {
            UndergroundKind::Subway(s) => s.get_path_info(self),
            UndergroundKind::Pipe(_) => self.net.get_path_info(self),
        }
    }
    /// Returns the CLSID for this kind (pipe or subway).
    pub fn clsid(&self) -> u32 {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.get_gzclsid(),
            UndergroundKind::Subway(s) => s.get_gzclsid(),
        }
    }

    /// Position of the underground occupant: x and z are the average of the four base vertices (summed in order, then multiplied by 0.25).
    /// y is the lowest of the terrain heights, starting from the largest finite `f32`.
    pub fn ug_get_position(&self, out: &mut [f32; 3]) {
        let v = self.net.vertices.borrow();
        let h = self.ug().terrain_heights_get();
        let (mut x, mut z, mut y) = (0f32, 0f32, f32::MAX);
        for i in 0..4 {
            x += v[i].pos[0];
            z += v[i].pos[2];
            if y > h[i] {
                y = h[i];
            }
        }
        *out = [x * 0.25, y, z * 0.25];
    }
}

/// Implements the `OccupantInterface` face, overriding `Init`, `Shutdown`, `GetPosition`, `GetBoundingBox`, `PostOccupantMessage` and `SetHighlight`.
impl OccupantInterface for UndergroundOccupantCom {
    fn as_underground_occupant(&self) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        self.me.upgrade().map(|m| m as Rc<dyn UndergroundOccupantVirtuals>)
    }
    fn as_network_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::NetworkOccupantInterface>)
    }
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn underground_piece_kind(&self) -> Option<av_iface::UndergroundPieceKind> {
        Some(match &self.kind {
            UndergroundKind::Pipe(_) => av_iface::UndergroundPieceKind::Pipe,
            UndergroundKind::Subway(_) => av_iface::UndergroundPieceKind::Subway,
        })
    }
    /// A pipe answers with its network-occupant interface; a subway is not a pipe.
    fn as_pipe_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        match &self.kind {
            UndergroundKind::Pipe(_) => self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>),
            UndergroundKind::Subway(_) => None,
        }
    }
    fn init(&self) -> bool {
        self.kind_init()
    }
    fn shutdown(&self) -> bool {
        self.kind_shutdown()
    }
    framework::delegate! { to self.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.ug_get_position(out_position);
    }
    /// Setting the position has no effect.
    fn set_position(&self, vector: &[f32; 3]) {
        self.net.set_position(vector);
    }
    fn get_bounding_box(&self, min_corner: &mut [f32; 3], max_corner: &mut [f32; 3]) {
        self.ug().get_bounding_box(self, min_corner, max_corner);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, flags: i32);
        fn can_remove(&self, remove: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, data_value: u32) {
        self.ug().post_occupant_message(self, msg_type, data_value);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    /// Does nothing.
    fn set_highlight(&self, _a0: i32, _a1: bool) {}
    fn set_visibility(&self, visible: bool, second_flag: bool) {
        self.occ.set_visibility(self, visible, second_flag);
    }
    framework::delegate! { to self.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, box_values: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.occ.set_flag(self, flag_bits);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.occ.clear_flag(self, flag_bits);
    }
    fn is_flag_set(&self, flag_set: u32) -> bool {
        self.occ.is_flag_set(flag_set)
    }
    fn get_flags(&self) -> u32 {
        self.occ.get_flags()
    }
    fn creation_serial(&self) -> u64 {
        self.occ.creation_serial()
    }
}

/// The slots that the bodies of the base call through the vtable and that these classes override.
impl NetworkOccupantVirtuals for UndergroundOccupantCom {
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
    fn set_network_flag(&self, _b: &NetworkOccupant, f: u32) {
        self.ug().set_network_flag(self, f);
    }
    fn clear_network_flag(&self, _b: &NetworkOccupant, f: u32) {
        self.ug().clear_network_flag(self, f);
    }
    /// Slot 49 `GetPathInfo`.
    fn get_path_info(&self, _b: &NetworkOccupant) -> Option<Rc<dyn PathInfoInterface>> {
        self.kind_get_path_info()
    }
    /// Slot 76 `Init()`.
    fn init_occupant(&self, _b: &NetworkOccupant) -> bool {
        self.kind_init()
    }
    fn get_position(&self, _b: &NetworkOccupant, out: &mut [f32; 3]) {
        self.ug_get_position(out);
    }
    fn get_bounding_box(&self, _b: &NetworkOccupant, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.ug().get_bounding_box(self, mn, mx);
    }
    fn compute_bounding_box(&self, _b: &NetworkOccupant, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.ug().compute_bounding_box(self, mn, mx);
    }
    fn change_zoom_level(&self, _b: &NetworkOccupant, ctx: &mut dyn NetworkDrawContext) {
        crate::underground_occupant::change_zoom_level(ctx);
    }
}

impl UndergroundOccupantHost for UndergroundOccupantCom {
    fn network_hooks(&self) -> &dyn crate::network_occupant::NetworkOccupantVirtuals {
        self
    }
    fn underground(&self) -> &UndergroundOccupant {
        self.ug()
    }
    fn network(&self) -> &NetworkOccupant {
        &self.net
    }
    fn draw_attributes(&self) -> DrawAttributes {
        self.model_basic.get_draw_attributes()
    }
    fn set_draw_attributes(&self, a: DrawAttributes) {
        self.model_basic.set_draw_attributes(&a);
    }
    fn is_initialized(&self) -> bool {
        self.occ.is_initialized()
    }
    fn occupant_flags(&self) -> u32 {
        self.occ.get_flags()
    }
    fn occupant_post_message(&self, msg_type: u32, data_word: u32) {
        self.occ.post_occupant_message(self, msg_type, data_word);
    }
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn ModelInstanceInterface>)
    }
    fn add_ref(&self) -> u32 {
        self.occ.add_ref()
    }
    fn network_construct(&self) {
        self.net.construct();
    }
    fn network_init(&self) -> bool {
        self.net.init_occupant(self)
    }
    fn network_init_verts(&self, verts: &[[f32; 3]; 4]) -> bool {
        self.net.init(self, verts)
    }
    /// Shutdown for the network-occupant part; it runs the base occupant's shutdown and is not dispatched virtually.
    fn network_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    fn network_write(&self, s: &dyn OStream) -> bool {
        self.net.write(self, s)
    }
    fn network_read(&self, s: &dyn IStream) -> bool {
        self.net.read(self, s)
    }
    framework::delegate! { to self.net;
        fn has_network_flag(&self, f: u32) -> bool;
        fn get_rotation(&self) -> i32;
        fn get_flip(&self) -> bool;
        fn get_network_flag(&self) -> u32;
    }
    fn set_network_flag(&self, f: u32) {
        self.ug().set_network_flag(self, f);
    }
    fn clear_network_flag(&self, f: u32) {
        self.ug().clear_network_flag(self, f);
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        self.ug_get_position(out);
    }
    fn compute_bounding_box(&self, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.ug().compute_bounding_box(self, mn, mx);
    }
    fn get_gziid(&self) -> u32 {
        self.ug().get_gziid()
    }
    /// Model instance offset; it differs between pipe and subway.
    fn get_model_instance_offset(&self) -> u32 {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.get_model_instance_offset(),
            UndergroundKind::Subway(s) => s.get_model_instance_offset(),
        }
    }
    fn occupant_unknown(&self) -> Rc<dyn Object> {
        av_iface::occupant_handle(self.me_rc())
    }
    fn create_underground_model(&self, rotation: i32, flip: bool, b: bool) {
        self.ug().create_underground_model(self, rotation, flip, b);
    }
    fn get_hookup_data(&self, y: &mut f32, is_connected: &mut bool, edge: i32) {
        self.ug().get_hookup_data(self, y, is_connected, edge);
    }
    fn get_zipper_candidate_count(&self, other: &dyn UndergroundOccupantHost, edge: i32, depth: i32) -> i32 {
        self.ug().get_zipper_candidate_count(self, other, edge, depth)
    }
    fn get_custom_geometry_info(&self) -> Option<CustomGeometryRef> {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.get_custom_geometry_info(),
            UndergroundKind::Subway(s) => s.get_custom_geometry_info(),
        }
    }
    fn get_network_type(&self) -> u32 {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.get_network_type(),
            UndergroundKind::Subway(s) => s.get_network_type(),
        }
    }
    /// The pipe has its own draw colour; the subway uses the base's.
    fn get_draw_color(&self) -> [f32; 3] {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.get_draw_color(),
            UndergroundKind::Subway(s) => s.base.get_draw_color(),
        }
    }
    fn get_current_texture_bindings(
        &self,
        a: &mut Option<Rc<TextureBindingRef>>,
        b: &mut Option<Rc<TextureBindingRef>>,
    ) {
        self.ug().get_current_texture_bindings(self, a, b);
    }
    fn find_underground_occupant(&self, x: i32, z: i32, iid: u32) -> Option<Rc<dyn UndergroundOccupantHost>> {
        find_underground_host(self, x, z, iid)
    }
    fn find_underground_connection_occupant(&self, x: i32, z: i32, kind: u32) -> bool {
        find_underground_connection(x, z, kind)
    }
    fn underground_host_of(&self, n: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundOccupantHost>> {
        let occ = n.as_occupant();
        Self::of(&occ).map(|c| c as Rc<dyn UndergroundOccupantHost>)
    }
}

impl SubwayOccupantHost for UndergroundOccupantCom {
    fn create_geometry(&self, b: bool) {
        self.ug().create_geometry(self, b);
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>)
    }
}

/// The UndergroundOccupant slots the underground tools call (same vtable entries in the pipe
/// and the subway: `tools/sc4skel.py PipeOccupant` / `SubwayOccupant`).
impl UndergroundToolOccupant for UndergroundOccupantCom {
    /// Does nothing.
    fn set_highlight(&self, _a: i32, _b: bool) {}
    /// Sets the vertex heights from the given four values.
    fn set_vertex_heights_103(&self, h: &[f32; 4]) {
        self.ug().set_vertex_heights(self, h);
    }
    fn create_geometry(&self, b: bool) {
        self.ug().create_geometry(self, b);
    }
    fn create_walls(&self, b: bool) {
        self.ug().create_walls(self, b);
    }
    fn create_floor(&self, b: bool) {
        self.ug().create_floor(self, b);
    }
    /// Creating a highlight does nothing.
    fn create_highlight(&self, _b: bool) {}
    fn get_terrain_heights(&self, h: &mut [f32; 4]) {
        self.ug().get_terrain_heights(h);
    }
    fn set_terrain_heights(&self, h: &[f32; 4]) {
        self.ug().set_terrain_heights(self, h);
    }
}

/// Creates a new pipe occupant for the pipe tool.
pub(crate) fn new_pipe_tool_occupant() -> Rc<dyn UndergroundToolOccupant> {
    UndergroundOccupantCom::new_pipe()
}

/// Creates a new subway occupant for the subway tool.
pub(crate) fn new_subway_tool_occupant() -> Rc<dyn UndergroundToolOccupant> {
    UndergroundOccupantCom::new_subway()
}

/// The UndergroundOccupant* `FindUndergroundOccupant` gives, seen with the tool's slots (the same
/// pointer in the original; here the concrete object behind its OccupantInterface face).
pub(crate) fn underground_tool_occupant_of(
    occ: &Rc<dyn UndergroundOccupantVirtuals>,
) -> Option<Rc<dyn UndergroundToolOccupant>> {
    let o = occ.as_occupant();
    UndergroundOccupantCom::of(&o).map(|c| c as Rc<dyn UndergroundToolOccupant>)
}

impl PipeOccupantVirtuals for UndergroundOccupantCom {
    fn model_state_changed(&self, b: bool) {
        self.ug().model_state_changed(self, b);
    }
}

impl UndergroundOccupantVirtuals for UndergroundOccupantCom {
    /// Reports the three hidden-triangle flags stored in the object's fields.
    fn get_hidden_triangles(&self, a: &mut bool, b: &mut bool, c: &mut bool) {
        let u = self.ug();
        *a = u.quad_flip_328_get();
        *b = u.tri_a_329_get();
        *c = u.tri_b_32a_get();
    }
    fn model_state_changed(&self, changed: bool) {
        self.ug().model_state_changed(self, changed);
    }
    fn get_cell(&self, x: &mut i32, z: &mut i32) {
        let (mut ux, mut uz) = (0u32, 0u32);
        self.net.get_occupied_cell(&mut ux, &mut uz);
        *x = ux.cast_signed();
        *z = uz.cast_signed();
    }
    fn slot_108(&self, v: bool) {
        self.ug().create_walls(self, v);
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me_rc() as Rc<dyn OccupantInterface>
    }
    /// Returns query data: the piece identifier, a second integer field, the y of each of the four base vertices (vertex records are 24 bytes apart), and the model height.
    /// The float values are copied bit-for-bit.
    fn get_query_data(&self, a: &mut u32, b: &mut i32, c: &mut [f32; 4], d: &mut f32) {
        let u = self.ug();
        *a = self.net.piece_id().cast_unsigned();
        *b = u.value_348_get().cast_signed();
        let v = self.net.vertices.borrow();
        for (o, v) in c.iter_mut().zip(v.iter()) {
            *o = v.pos[1];
        }
        *d = u.model_y_get();
    }
}

/// The port-only concrete face ([`IID_PORT_UNDERGROUND_OCCUPANT_COM`]).
impl framework::object::InterfaceId for UndergroundOccupantCom {
    const IID: u32 = IID_PORT_UNDERGROUND_OCCUPANT_COM;
}
framework::role_slot!(UndergroundOccupantCom);

impl UndergroundZipperPiece for UndergroundOccupantCom {
    /// Neither the pipe nor the subway overrides this; the base behaviour applies.
    fn get_zipper_piece_type(&self, out: &mut bool) -> i32 {
        self.ug().get_zipper_piece_type(self, out)
    }
}

impl UndergroundOccupantCom {
    /// Interface IDs that depend on the class (pipe `0x49c05b9f` or subway `0xca16374f`) are answered first by the kind's own face.
    /// The remaining IDs are checked in order against the underground base (`0xa821ef94`, `0xa9764c8c`, `0x4a10afc2`), then the base occupant and 3D model instance faces.
    /// IDs that give `this` hand out the network-occupant face, except `0x4a10afc2` (the underground occupant view), which hands out [`UndergroundOccupantVirtuals`].
    /// The class IDs reach that view through [`crate::underground_network_tool::underground_view`].
    fn query_rest(&self, iid: u32) -> Option<DynObj> {
        let me = self.me.upgrade()?;
        // Queried during path setup, which cannot name this type directly. This is the port-only face of the same object, see `UndergroundZipperPiece`.
        if iid == IID_PORT_UNDERGROUND_ZIPPER_PIECE {
            return Some(framework::answer!(dyn UndergroundZipperPiece, me));
        }
        let own = match &self.kind {
            UndergroundKind::Pipe(_) => iid == CLSID_PIPE_OCCUPANT,
            UndergroundKind::Subway(_) => iid == CLSID_SUBWAY_OCCUPANT,
        };
        if iid == IID_UNDERGROUND_OCCUPANT {
            return Some(framework::answer!(dyn UndergroundOccupantVirtuals, me));
        }
        if own || iid == IID_NETWORK_OCCUPANT_QI || iid == IID_UNDERGROUND_A9764C8C {
            return Some(framework::answer!(dyn NetworkOccupantInterface, me));
        }
        if let Some(face) =
            self.occ.query_face_with(iid, me.clone() as Rc<dyn OccupantInterface>, me.clone() as Rc<dyn Serializable>)
        {
            return Some(face);
        }
        if iid == IID_IS3_D_MODEL_INSTANCE {
            return Some(framework::answer!(dyn ModelInstanceInterface, me));
        }
        None
    }
}

impl Object for UndergroundOccupantCom {
    framework::interfaces! { roles UndergroundOccupantCom {
        struct UndergroundOccupantCom,
        dyn NetworkOccupantInterface,
        dyn OccupantInterface,
        dyn Serializable,
    } }
    // The interface lookup: see [`UndergroundOccupantCom::query_rest`]; the port-only concrete face
    // first (no original IID).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        if iid == <Self as framework::object::InterfaceId>::IID {
            return Some(framework::answer!(Self, self));
        }
        self.query_rest(iid)
    }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count by delegating to the network occupant's `add_ref`.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Decrements the reference count by delegating to the network occupant's `release`.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for UndergroundOccupantCom {
    /// Serialises the occupant. The pipe and subway variants each implement this separately.
    fn write(&self, s: &dyn OStream) -> bool {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.write(self, s),
            UndergroundKind::Subway(x) => x.write(self, s),
        }
    }
    /// Deserialises the occupant. The pipe and subway variants each implement this separately.
    fn read(&self, s: &dyn IStream) -> bool {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.read(self, s),
            UndergroundKind::Subway(x) => x.read(self, s),
        }
    }
    fn get_gzclsid(&self) -> u32 {
        self.clsid()
    }
}

impl NetworkOccupantInterface for UndergroundOccupantCom {
    fn as_underground_zipper_piece(self: Rc<Self>) -> Option<Rc<dyn UndergroundZipperPiece>> {
        Some(self)
    }
    fn as_underground_occupant(&self) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        self.me.upgrade().map(|m| m as Rc<dyn UndergroundOccupantVirtuals>)
    }
    /// Slot 3, `Init`: takes four 3-component float points. The pipe and subway variants each implement it separately.
    fn init(&self, points: &[[f32; 3]; 4]) -> bool {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.init_with_verts(self, points),
            UndergroundKind::Subway(s) => s.init_with_verts(self, points),
        }
    }
    /// Slot 4, `Shutdown`. The pipe and subway variants each implement it separately.
    fn shutdown(&self) -> bool {
        self.kind_shutdown()
    }
    framework::delegate! { to self.net;
        fn is_managed_globally(&self) -> bool;
        fn check_for_retrofit(&self) -> bool;
        fn set_retrofit_flag(&self, retrofit: bool);
        fn has_network_flag(&self, network_flag: u32) -> bool;
        fn has_any_network_flag(&self, any_network_flag: u32) -> bool;
    }
    fn set_network_flag(&self, network_flag: u32) {
        self.ug().set_network_flag(self, network_flag);
    }
    fn clear_network_flag(&self, network_flag: u32) {
        self.ug().clear_network_flag(self, network_flag);
    }
    framework::delegate! { to self.net;
        fn get_network_flag(&self) -> u32;
        fn get_connection_node_edge_types(&self, out_edge_types: &mut u32, out_edge_types2: &mut u32) -> bool;
        fn set_connection_node_edge_types(&self, edge_types: u32, edge_types2: u32);
        fn get_connection_path_id_override(&self) -> i32;
    }
    framework::delegate! { to self.net, hooks self;
        fn set_connection_path_id_override(&self, path_id_override: u32);
        fn is_immovable(&self) -> bool;
        fn set_immovable(&self, immovable: bool);
        fn is_usable(&self) -> bool;
        fn set_usable(&self, usable: bool);
    }
    fn is_placed(&self) -> bool {
        self.ug().is_placed(self)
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
        fn set_under_texture(&self, under_texture: u32);
    }
    fn set_quad_draw(&self, piece_id: u32, rotation: u8) {
        self.ug().set_quad_draw(self, piece_id, rotation);
    }
    fn add_part(&self, vertices: &[[f32; 3]], tex_coords: &[[f32; 2]], indices: &[u32; 3], part_word: u32) {
        self.net.add_part(self, vertices, tex_coords, indices, part_word);
    }
    fn has_view_dependent_model(&self) -> bool {
        self.ug().has_view_dependent_model()
    }
    fn get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out_models: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max_models: i32,
        out_count: &mut i32,
    ) -> bool {
        self.ug().get_model_instances(self, zoom, rotation, out_models, max_models, out_count)
    }
    fn get_vertex_heights(&self, out_heights: &mut [f32; 4]) {
        self.ug().get_vertex_heights(self, out_heights);
    }
    fn get_vertex_height(&self, index: i32) -> f32 {
        self.net.get_vertex_height(index)
    }
    fn set_vertex_heights(&self, heights: &[f32; 4]) {
        self.net.set_vertex_heights(heights);
    }
    fn set_edge_types_flag(&self, network_type: NetworkManager_eNetworkType, edge_types_flag: u32) {
        self.net.set_edge_types_flag(network_type.0, edge_types_flag);
    }
    fn get_edge_types_flag(&self, network_type: NetworkManager_eNetworkType) -> i32 {
        self.net.get_edge_types_flag(network_type.0).cast_signed()
    }
    fn set_edge_type(&self, network_type: NetworkManager_eNetworkType, edge_index: i32, edge_type: u8) {
        self.net.set_edge_type(network_type.0, edge_index, edge_type);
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
    fn set_edge_store(&self, edge_store: &EdgeConnectionStore) {
        self.net.set_edge_store(edge_store);
    }
    /// Returns a shared `Rc` handle to the edge store. The trait returns `Rc`, so this is a clone rather than a direct reference.
    fn get_edge_store(&self) -> Rc<EdgeConnectionStore> {
        let mut c = EdgeConnectionStore::default();
        c.assign(&self.net.get_edge_store().borrow());
        Rc::new(c)
    }
    fn mark_lighting_update_needed(&self) {
        self.net.mark_lighting_update_needed(self);
    }
    fn connects_to_neighbor(&self, direction: i32, network_kind: NetworkManager_eNetworkType) -> bool {
        self.net.connects_to_neighbor(self, direction, network_kind.0)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.net.as_occupant()
    }
    /// The subway variant has its own path info. The pipe variant inherits the base implementation.
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.kind_get_path_info()
    }
    framework::delegate! { to self.net;
        fn release_path_info(&self);
        fn set_path_id_override(&self, path_id_override: u32);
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
    /// The subway variant has its own altitude calculation. The pipe variant inherits the base implementation.
    fn get_altitude(&self, x: f32, z: f32) -> f32 {
        match &self.kind {
            UndergroundKind::Subway(s) => s.get_altitude(x, z),
            UndergroundKind::Pipe(_) => self.net.get_altitude(x, z),
        }
    }
    framework::delegate! { to self.net;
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
        fn transform_node(&self, out_position: &mut Vector3);
    }
    fn is_part_of_the_same_structure(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.net.is_part_of_the_same_structure(
            self,
            &**network_occupant.expect("IsPartOfTheSameStructure(nullptr): the original reads the pointer"),
        )
    }
    framework::delegate! { to self.net;
        fn get_passage_ceiling(&self, out_passage_ceiling: &mut f32) -> bool;
        fn set_passage_ceiling(&self, passage_ceiling: f32);
        fn get_one_way_directions(&self) -> i32;
        fn set_one_way_directions(&self, one_way_directions: u8);
        fn get_complex_piece_origin(&self, out_x: &mut i32, out_z: &mut i32) -> bool;
        fn set_complex_piece_origin(&self, x: i32, z: i32);
        fn is_support_pylon_present(&self) -> bool;
    }
}

impl ModelInstanceInterface for UndergroundOccupantCom {
    /// The occupant is its own owner.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.me_rc()))
    }
    framework::delegate! { to self.model_basic;
        fn set_owner(&self, owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    framework::delegate! { to self.net;
        fn get_transform(&self, out_transform: &mut Transform);
        fn set_transform(&self, transform: &Transform);
    }
    framework::delegate! { to self.net, hooks self;
        fn get_bounds(&self, out_bounding_box: &mut BoundingBox);
        fn get_world_bounds(&self, out_world_bounds: &mut BoundingBox);
    }
    /// Uses the pick context's ray (origin at offset 0x0, direction at offset 0xc) and writes the hit distance at offset 0x30.
    fn pick(&self, pick_context: &mut PickContext) -> bool {
        self.net.pick(&pick_context.origin, &pick_context.dir, &mut pick_context.dist)
    }
    /// Draws the occupant through the [`UndergroundDrawContext`].
    fn draw(&self, draw_context: &DrawContext, is_translucent_pass: bool) -> bool {
        self.ug().draw(self, &mut crate::network_occupant_com::S3dNetworkDraw(draw_context), is_translucent_pass) != 0
    }
    /// Draw variant that returns an `i32`. A return value of 2 requests the renderer's next pass.
    fn draw_pass(&self, draw_context: &DrawContext, repeat_pass: bool) -> i32 {
        self.ug().draw(self, &mut crate::network_occupant_com::S3dNetworkDraw(draw_context), repeat_pass)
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
    /// `GetSortValue`. The pipe and subway variants each implement it separately.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        match &self.kind {
            UndergroundKind::Pipe(p) => p.get_sort_value(self, out_sort_value),
            UndergroundKind::Subway(s) => s.get_sort_value(self, out_sort_value),
        };
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.model_basic.get_res_model()
    }
}

/// O `DrawContext` do av_scene3d como [`UndergroundDrawContext`] (o resto em [`crate::network_occupant_com::S3dNetworkDraw`]).
impl UndergroundDrawContext for crate::network_occupant_com::S3dNetworkDraw<'_> {
    /// The pass.
    fn pass(&self) -> i32 {
        self.0.view_params.get()[0].cast_signed()
    }
    fn draw_prims_v3f(&mut self, prim: u32, format: u32, count: u32, verts: &[crate::network_model::VfV3fC4ubT2f]) {
        assert!(verts.len() >= count as usize);
        // SAFETY: `count` vértices sVF_V3F_C4UB_T2F (repr(C), 0x18 B).
        unsafe { self.0.draw_prims_buffer(prim, format, count, verts.as_ptr().cast::<u8>()) }
    }
    fn set_shade(&mut self, c: &[f32; 3]) {
        self.0.set_shade(&Vector3 { x: c[0], y: c[1], z: c[2] });
    }
    /// Takes the matrix row by row.
    fn set_model_transform(&mut self, m: &[f32; 16]) {
        self.0
            .set_model_transform_matrix(&Matrix4 { m: std::array::from_fn(|r| std::array::from_fn(|c| m[r * 4 + c])) });
    }
    fn set_render_state_material(&mut self, mat: *mut Material, attrs: &[u32; 5]) {
        self.0.set_render_state_material_ptr(mat, attrs);
    }
    fn enable_cull_face_flag(&mut self, on: bool) {
        self.0.enable_cull_face_flag(on);
    }
    fn render_mesh(&mut self, mesh: *mut ModelMesh) {
        self.0.render_mesh_ptr(mesh);
    }
}

#[cfg(test)]
mod tests_vertex_heights_and_hooks;

#[cfg(test)]
mod tests_b0283 {
    use super::*;

    /// A subway occupant answers the port-only underground-zipper-piece interface query made during path setup, and `GetZipperPieceType` is reachable through that interface.
    /// This cast was never installed in production (see B0283).
    #[test]
    fn subway_occupant_gives_the_zipper_piece() {
        let s = UndergroundOccupantCom::new_subway();
        let occ: Rc<dyn NetworkOccupantInterface> = s.clone();
        let zip = occ.role::<dyn UndergroundZipperPiece>().expect("the QI answers");
        let mut flag = false;
        assert_eq!(zip.get_zipper_piece_type(&mut flag), s.ug().get_zipper_piece_type(&*s, &mut flag));
    }

    /// Behaviour: a reloaded subway occupant whose `create_underground_model` is reached from
    /// `TrafficNetworkMap::handle_post_city_init` -> `get_path_info` before `init()` lazily fetches its
    /// `CustomGeometryInfo` instead of panicking with `tCustomGeometryInfo +0x350`.
    #[test]
    fn create_underground_model_lazily_populates_geometry_before_init() {
        struct NoTextures;
        impl Object for NoTextures {}
        impl av_iface::FakeTextureBindingFactoryInterface for NoTextures {
            fn get_binding_by_key(&self, _key: &PersistResourceKey) -> Option<Rc<TextureBindingRef>> {
                None
            }
        }
        struct NoApp;
        impl Object for NoApp {}
        impl av_iface::FakeApplicationInterface for NoApp {
            fn register_shutdown_callback_function(
                &self,
                _f: Option<fn(*mut std::ffi::c_void) -> bool>,
                _d: *mut std::ffi::c_void,
            ) -> bool {
                true
            }
        }
        let om = av_testkit::FakeOccupantManager::new().rc();
        let city = av_testkit::FakeCity::new().with_occupant_manager(om.clone()).rc();
        let _w = av_testkit::World::builder()
            .city(city)
            .occupant_manager(om)
            .texture_binding_factory(Rc::new(NoTextures))
            .sc4(Rc::new(NoApp))
            .build();
        av_iface::prelude::ctx().set_rm(Some(av_iface::sl::FnResourceManager::get_resource(|_, _| None)));
        let s = UndergroundOccupantCom::new_subway();
        s.net.piece_id.set(0x200);
        assert!(s.ug().geometry.borrow().is_none());
        s.ug().create_underground_model(&*s, 0, false, false);
        assert!(s.ug().geometry.borrow().is_some());
        av_iface::prelude::ctx().set_rm(None);
    }
}

/// Moves the network body, the occupant record and the pipe or subway part.
impl av_iface::world_translate::WorldTranslate for UndergroundOccupantCom {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.net.translate_world(dx_cells, dz_cells);
        self.occ.translate_world(dx_cells, dz_cells);
        match &self.kind {
            UndergroundKind::Pipe(p) => p.translate_world(dx_cells, dz_cells),
            UndergroundKind::Subway(s) => s.translate_world(dx_cells, dz_cells),
        }
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn pipe_and_subway_shift_body_and_cell() {
        for c in [UndergroundOccupantCom::new_pipe(), UndergroundOccupantCom::new_subway()] {
            c.net.bbox.set([0.0, 0.0, 0.0, 16.0, 1.0, 16.0]);
            c.occ.set_occupant_manager_b_box(&[1, 2, 3, 4]);
            let base = match &c.kind {
                UndergroundKind::Pipe(p) => &p.base,
                UndergroundKind::Subway(s) => &s.base,
            };
            base.cell_x_set(7);
            c.translate_world(256, 256);
            assert_eq!(c.net.bbox.get(), [4096.0, 0.0, 4096.0, 4112.0, 1.0, 4112.0]);
            assert_eq!(base.cell_x_get(), 263);
            let mut b = [0u8; 4];
            assert!(!c.occ.get_occupant_manager_b_box(&mut b));
        }
    }
}
