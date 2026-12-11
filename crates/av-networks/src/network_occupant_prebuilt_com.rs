//! The three occupant kinds (pre-built model, bridge and tunnel) are one COM object, modelled on [`NetworkOccupantCom`](crate::network_occupant_com).
//! The occupant body [`NetworkOccupant`] lives in its own `Rc`. The occupant subobject (with its holder) and the 3D model-instance subobject are embedded. The kind-specific part is held in a [`PreBuiltKind`].
//! The kind-specific bodies read the base through [`NetworkOccupantBase`], which this object implements over the body.
//! Each kind's own part is an enum variant rather than a separate type, and each kind's overridden methods are a `match` over that variant.

use std::rc::{Rc, Weak};

use ::av_lib::occupant::Occupant;
use ::av_scene3d::model::ModelInstanceBasic;
use av_iface::*;
use framework::cast::*;

use crate::network_bridge_occupant::{CLSID_NETWORK_BRIDGE_OCCUPANT, NetworkBridgeOccupant};
use crate::network_occupant::{NetworkDrawContext, NetworkOccupant, NetworkOccupantVirtuals};
use crate::network_occupant_com::{IID_NETWORK_OCCUPANT_QI_2, NETWORK_OCCUPANT_TYPE};
use crate::network_occupant_with_pre_built_model::{NetworkOccupantBase, NetworkOccupantWithPreBuiltModel};
use crate::network_tunnel_occupant::{CLSID_TUNNEL_OCCUPANT, NetworkTunnelOccupant, PreBuiltModelHost};

/// A parte própria da classe concreta.
pub enum PreBuiltKind {
    /// NetworkOccupantWithPreBuiltModel (sizeof 0x230).
    Plain(NetworkOccupantWithPreBuiltModel),
    /// NetworkBridgeOccupant (sizeof 0x258).
    Bridge(NetworkBridgeOccupant),
    /// NetworkTunnelOccupant (sizeof 0x238).
    Tunnel(NetworkTunnelOccupant),
}

/// The COM object of the three classes of occupant with a ready model.
pub struct NetworkOccupantWithPreBuiltModelCom {
    /// Self handle: `me_rc`, `self_occupant`, `as_network_occupant`, `as_occupant` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    pub net: Rc<NetworkOccupant>,
    /// Occupant state. The holder of its inner field lives inside it.
    pub occ: Occupant,
    /// The basic 3D model instance.
    pub model_basic: ModelInstanceBasic,
    pub kind: PreBuiltKind,
}

impl NetworkOccupantWithPreBuiltModelCom {
    fn build(kind: PreBuiltKind) -> Rc<Self> {
        let net = NetworkOccupant::new_rc();
        let occ = Occupant::new();
        occ.set_type(NETWORK_OCCUPANT_TYPE);
        let rc = Rc::new_cyclic(|me| Self { me: me.clone(), net, occ, model_basic: ModelInstanceBasic::new(), kind });
        rc.wire();
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn Serializable>));
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn crate::network_manager::PreBuiltModelOccupant>));
        // Constructs the base body, the class's own fields, the flag `0x400000`, and two further fields.
        rc.pb().construct(&*rc);
        rc
    }

    /// Creates a new pre-built-model occupant, returned in an `Rc`.
    pub fn new_pre_built() -> Rc<Self> {
        Self::build(PreBuiltKind::Plain(NetworkOccupantWithPreBuiltModel::default()))
    }
    /// Creates a new bridge occupant: the base body plus an empty model-registration effects member.
    pub fn new_bridge() -> Rc<Self> {
        Self::build(PreBuiltKind::Bridge(NetworkBridgeOccupant::new()))
    }
    /// Creates a new tunnel occupant: the base body with its extra field set to null.
    pub fn new_tunnel() -> Rc<Self> {
        Self::build(PreBuiltKind::Tunnel(NetworkTunnelOccupant::new()))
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
        self.me.upgrade().expect("cSC4NetworkOccupantWithPreBuiltModel already released")
    }

    /// The `NetworkOccupantWithPreBuiltModel` part, starting at `kind`.
    pub fn pb(&self) -> &NetworkOccupantWithPreBuiltModel {
        match &self.kind {
            PreBuiltKind::Plain(p) => p,
            PreBuiltKind::Bridge(b) => &b.base,
            PreBuiltKind::Tunnel(t) => &t.base,
        }
    }

    /// Returns this kind's COM class ID.
    pub fn clsid(&self) -> u32 {
        match &self.kind {
            PreBuiltKind::Plain(p) => p.get_gzclsid(),
            PreBuiltKind::Bridge(b) => b.get_gzclsid(),
            PreBuiltKind::Tunnel(t) => t.get_gzclsid(),
        }
    }

    /// Kind-specific part of initialisation, called from the `Init` slot.
    fn kind_init(&self) -> bool {
        match &self.kind {
            PreBuiltKind::Plain(p) => p.init(self),
            PreBuiltKind::Bridge(b) => b.init(self),
            PreBuiltKind::Tunnel(t) => t.init(self),
        }
    }

    /// Kind-specific part of shutdown, called from the `Shutdown` slot.
    fn kind_shutdown(&self) -> bool {
        match &self.kind {
            PreBuiltKind::Plain(p) => p.shutdown(self),
            PreBuiltKind::Bridge(b) => b.shutdown(self),
            PreBuiltKind::Tunnel(t) => t.shutdown(self),
        }
    }

    /// Bridges have their own `can_be_lit` rule. The other kinds use the base occupant's rule.
    fn kind_can_be_lit(&self) -> bool {
        match &self.kind {
            PreBuiltKind::Bridge(b) => b.can_be_lit(),
            _ => self.net.can_be_lit(),
        }
    }

    /// Gets the position from the base body.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        self.net.get_position(p);
    }
    /// Setting the position does nothing here.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.net.set_position(p);
    }
    /// Gets the bounding box from the base body.
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        self.net.get_bounding_box(a, b);
    }
}

/// The occupant subobject's COM face, built with the av_lib `sc4_occupant_impl!` macro. It overrides Init, Shutdown, `SetVisibility` and `SetAllFlags`.
impl OccupantInterface for NetworkOccupantWithPreBuiltModelCom {
    fn as_network_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::NetworkOccupantInterface>)
    }
    /// Only a bridge piece is a bridge occupant; a plain piece and a tunnel are not.
    fn as_bridge_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::NetworkOccupantInterface>> {
        if matches!(self.kind, PreBuiltKind::Bridge(_)) {
            self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::NetworkOccupantInterface>)
        } else {
            None
        }
    }
    /// Only a tunnel piece is a tunnel occupant; a plain piece and a bridge are not.
    fn as_network_tunnel_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::NetworkTunnelOccupantInterface>> {
        if matches!(self.kind, PreBuiltKind::Tunnel(_)) {
            self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::NetworkTunnelOccupantInterface>)
        } else {
            None
        }
    }
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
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
        self.occ_get_position(out_position);
    }
    fn set_position(&self, vector: &[f32; 3]) {
        self.occ_set_position(vector);
    }
    fn get_bounding_box(&self, out_corner_min: &mut [f32; 3], out_corner_max: &mut [f32; 3]) {
        self.occ_get_bounding_box(out_corner_min, out_corner_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, visible: bool, force_update: bool) {
        self.pb().set_visibility(self, visible, force_update);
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
        fn get_occupant_manager_b_box(&self, out_b_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.occ.set_flag(self, flag_bits);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.pb().set_all_flags(self, all_flags);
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

/// The vtable slots that the base bodies call and that these classes override.
impl NetworkOccupantVirtuals for NetworkOccupantWithPreBuiltModelCom {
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
    fn get_path_info(&self, _b: &NetworkOccupant) -> Option<Rc<dyn PathInfoInterface>> {
        self.pb().get_path_info(self)
    }
    fn set_translucency(&self, _b: &NetworkOccupant, on: bool, alpha: u8) {
        self.pb().set_translucency(self, on, alpha);
    }
    /// Slot 62 `CanBeLit`.
    fn can_be_lit(&self, _b: &NetworkOccupant) -> bool {
        self.kind_can_be_lit()
    }
    /// Slot 76 `Init()`.
    fn init_occupant(&self, _b: &NetworkOccupant) -> bool {
        self.kind_init()
    }
    fn compute_bounding_box(&self, _b: &NetworkOccupant, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.pb().compute_bounding_box(self, mn, mx);
    }
    fn update_lighting(&self, _b: &NetworkOccupant, lm: Option<Rc<dyn LightingManagerInterface>>) {
        self.pb().update_lighting(self, lm);
    }
}

/// O que os corpos de `network_occupant_with_pre_built_model.rs` leem da base.
impl NetworkOccupantBase for NetworkOccupantWithPreBuiltModelCom {
    fn has_network_flag(&self, network_flag: u32) -> bool {
        self.net.has_network_flag(network_flag)
    }
    fn get_rotation(&self) -> u8 {
        self.net.get_rotation().trunc::<u8>()
    }
    fn get_flip(&self) -> bool {
        self.net.get_flip()
    }
    fn set_rotation_and_flip(&self, v: u8) {
        self.net.set_rotation_and_flip(v);
    }
    fn get_position(&self, pos: &mut [f32; 3]) {
        self.net.get_position_mut(self, pos);
    }
    fn get_position_const(&self, pos: &mut [f32; 3]) {
        self.net.get_position(pos);
    }
    fn compute_own_bounding_box(&self) {
        let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
        self.pb().compute_bounding_box(self, &mut mn, &mut mx);
        self.net.bbox.set([mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]]);
    }
    fn corner_y(&self, i: usize) -> f32 {
        self.net.vertices.borrow()[i].pos[1]
    }
    fn connection_path_id_override(&self) -> u32 {
        self.net.path_id_override.get()
    }
    fn connection_path_offset(&self) -> [f32; 2] {
        [self.net.path_offset_x.get(), self.net.path_offset_z.get()]
    }
    fn set_default_exemplar(&self, exemplar: Option<&Rc<dyn ResExemplarInterface>>) {
        ExemplarPropertyHolderInterface::set_default_exemplar(&**self.occ.holder(), exemplar);
    }
    fn add_property(&self, prop: &Rc<dyn PropertyInterface>, replace: bool) -> bool {
        PropertyHolderInterface::add_property(&**self.occ.holder(), Some(prop), replace);
        true
    }
    fn base_construct(&self) {
        self.net.construct();
    }
    fn network_flag_field(&self) -> u32 {
        self.net.network_flag.get()
    }
    fn set_network_flag_field(&self, flags: u32) {
        self.net.network_flag.set(flags);
    }
    fn set_connection_path_offset(&self, off: [f32; 2]) {
        self.net.path_offset_x.set(off[0]);
        self.net.path_offset_z.set(off[1]);
    }
    fn corner_pos(&self, i: usize) -> [f32; 3] {
        self.net.vertices.borrow()[i].pos
    }
    fn add_on_part_positions(&self) -> Vec<[[f32; 3]; 3]> {
        self.net.add_on_parts.borrow().iter().map(|p| [p.verts[0].pos, p.verts[1].pos, p.verts[2].pos]).collect()
    }
    fn is_initialized(&self) -> bool {
        self.occ.is_initialized()
    }
    fn is_flag_set(&self, flag_bit: u32) -> bool {
        self.occ.is_flag_set(flag_bit)
    }
    fn occupant_set_visibility(&self, a: bool, b: bool) {
        self.occ.set_visibility(self, a, b);
    }
    fn occupant_set_all_flags(&self, flags: u32) {
        self.occ.set_all_flags(flags);
    }
    fn base_add_ref(&self) -> u32 {
        self.occ.add_ref()
    }
    fn base_release(&self) -> u32 {
        self.occ.release()
    }
    /// Base-class shutdown, not virtual: it runs the occupant subobject's shutdown.
    fn base_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    fn base_write(&self, s: &dyn OStream) -> bool {
        self.net.write(self, s)
    }
    fn base_read(&self, s: &dyn IStream) -> bool {
        self.net.read(self, s)
    }
    fn base_draw(&self, ctx: &mut dyn NetworkDrawContext, draw_flag: bool) -> bool {
        self.net.draw(self, ctx, draw_flag)
    }
    fn base_compute_bounding_box(&self, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.net.compute_bounding_box(self, mn, mx);
    }
    fn base_set_translucency(&self, on: bool, alpha: u8) {
        self.net.set_translucency(on, alpha);
    }
    fn base_update_lighting(&self, lm: Option<Rc<dyn LightingManagerInterface>>) {
        self.net.update_lighting(self, &*lm.expect("cISC4LightingManager (UpdateLighting of the base)"));
    }
    fn base_set_lit(&self, on: bool) {
        self.net.set_lit(self, on);
    }
    fn piece_id(&self) -> u32 {
        self.net.piece_id().cast_unsigned()
    }
    fn get_rotation_and_flip(&self) -> u8 {
        self.net.get_rotation_and_flip().trunc::<u8>()
    }
    fn get_network_flag(&self) -> u32 {
        self.net.get_network_flag()
    }
    fn raised_edge_type_config(&self) -> u32 {
        self.net.get_edge_store().borrow().get_raised_edge_type_config()
    }
    fn get_occupied_cell(&self, x: &mut u32, z: &mut u32) -> bool {
        self.net.get_occupied_cell(x, z);
        true
    }
    fn get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max: i32,
        count: &mut i32,
    ) -> bool {
        NetworkOccupantInterface::get_model_instances(self, zoom, rotation, out, max, count)
    }
    fn is_own_model(&self, m: &Rc<dyn ModelInstanceInterface>) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(m), std::ptr::from_ref::<Self>(self))
    }
    fn get_default_exemplar(&self) -> Option<Rc<dyn ResExemplarInterface>> {
        ExemplarPropertyHolderInterface::get_default_exemplar(&**self.occ.holder())
    }
    fn path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.net.path_info.borrow().clone()
    }
    fn set_path_info(&self, p: Option<Rc<dyn PathInfoInterface>>) {
        *self.net.path_info.borrow_mut() = p;
    }
    fn clear_path_connections(&self) {
        self.net.path_connections.set([0; 32]);
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>)
    }
    fn base_init(&self) -> bool {
        self.net.init_occupant(self)
    }
    fn model_properties(&self) -> u32 {
        self.model_basic.get_properties().cast_unsigned()
    }
    fn set_model_properties(&self, p: u32) {
        self.model_basic.set_properties(p.cast_signed());
    }
    fn set_lit(&self, on: bool) {
        NetworkOccupantInterface::set_lit(self, on);
    }
    fn base_get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max: i32,
        count: &mut i32,
    ) -> bool {
        self.net.get_model_instances(self, zoom, rotation, out, max, count)
    }
    /// Updates the base model. Empty for the non-bridge kinds.
    fn update_base_model(&self, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        match &self.kind {
            PreBuiltKind::Bridge(b) => b.update_base_model(self, model),
            _ => self.pb().update_base_model(model),
        }
    }
    fn vertex0_alpha(&self) -> u8 {
        self.net.vertices.borrow()[0].color[3]
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
}

impl PreBuiltModelHost for NetworkOccupantWithPreBuiltModelCom {
    fn is_initialized(&self) -> bool {
        self.occ.is_initialized()
    }
    fn clear_network_flag(&self, network_flag: u32) {
        NetworkOccupantInterface::clear_network_flag(self, network_flag);
    }
    fn pre_built_model(&self) -> (&NetworkOccupantWithPreBuiltModel, &dyn NetworkOccupantBase) {
        (self.pb(), self)
    }
}

impl NetworkOccupantWithPreBuiltModelCom {
    /// Answers the class IID that depends on the kind. The bridge's or tunnel's concrete IID answers `this`, and the occupant face readers ask for is returned here. For tunnels the concrete face is returned, because its callers read the other end.
    /// The generic class IID answers with the concrete class. Retrofit, exemplar setting and occupant creation call `AddModel` and `RecomputeShearTransform` on that answer.
    fn class_face(&self, iid: u32) -> Option<framework::DynObj> {
        let own = match &self.kind {
            PreBuiltKind::Plain(_) => None,
            PreBuiltKind::Bridge(_) => Some(CLSID_NETWORK_BRIDGE_OCCUPANT),
            PreBuiltKind::Tunnel(_) => Some(CLSID_TUNNEL_OCCUPANT),
        };
        if Some(iid) == own {
            if let PreBuiltKind::Tunnel(_) = &self.kind {
                return Some(framework::answer!(dyn NetworkTunnelOccupantInterface, self.me_rc()));
            }
            return Some(framework::answer!(dyn NetworkOccupantInterface, self.me_rc()));
        }
        None
    }
}

impl Object for NetworkOccupantWithPreBuiltModelCom {
    // Queries are answered in order: the concrete class's IID, then the two occupant-network face IDs (which answer `this`), then the occupant subobject's faces, and last the 3D model-instance face.
    framework::interfaces! { NetworkOccupantWithPreBuiltModelCom {
        id CLSID_NETWORK_BRIDGE_OCCUPANT => |o| o.class_face(CLSID_NETWORK_BRIDGE_OCCUPANT),
        id CLSID_TUNNEL_OCCUPANT => |o| o.class_face(CLSID_TUNNEL_OCCUPANT),
        dyn crate::network_manager::PreBuiltModelOccupant,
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
            // AddRef forwards to the embedded occupant subobject's reference count.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Release forwards to the embedded occupant subobject's reference count.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

/// The tunnel kind's concrete face, answered only by the tunnel kind.
impl NetworkTunnelOccupantInterface for NetworkOccupantWithPreBuiltModelCom {
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>)
    }
    fn get_other_end_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        match &self.kind {
            PreBuiltKind::Tunnel(t) => t.get_other_end_occupant(),
            _ => unreachable!("InterfaceLookup(0x8a4bd52b) answers only the tunnel"),
        }
    }
    fn set_other_end_occupant(&self, other: Option<&Rc<dyn NetworkOccupantInterface>>) {
        match &self.kind {
            PreBuiltKind::Tunnel(t) => t.set_other_end_occupant(other),
            _ => unreachable!("InterfaceLookup(0x8a4bd52b) answers only the tunnel"),
        }
    }
}

impl Serializable for NetworkOccupantWithPreBuiltModelCom {
    /// Serialises the occupant. Bridges inherit the base write, and tunnels have their own.
    fn write(&self, s: &dyn OStream) -> bool {
        match &self.kind {
            PreBuiltKind::Tunnel(t) => t.write(self, s),
            _ => self.pb().write(self, s),
        }
    }
    /// Deserialises the occupant. Bridges inherit the base read, and tunnels have their own.
    fn read(&self, s: &dyn IStream) -> bool {
        match &self.kind {
            PreBuiltKind::Tunnel(t) => t.read(self, s),
            _ => self.pb().read(self, s),
        }
    }
    fn get_gzclsid(&self) -> u32 {
        self.clsid()
    }
}

impl NetworkOccupantInterface for NetworkOccupantWithPreBuiltModelCom {
    /// Only a tunnel piece is a tunnel occupant; a plain piece and a bridge are not.
    fn as_tunnel_occupant(&self) -> Option<Rc<dyn NetworkTunnelOccupantInterface>> {
        OccupantInterface::as_network_tunnel_occupant(self)
    }
    fn init(&self, values: &[[f32; 3]; 4]) -> bool {
        self.net.init(self, values)
    }
    fn shutdown(&self) -> bool {
        self.kind_shutdown()
    }
    fn is_managed_globally(&self) -> bool {
        self.pb().is_managed_globally()
    }
    framework::delegate! { to self.net;
        fn check_for_retrofit(&self) -> bool;
        fn set_retrofit_flag(&self, retrofit_flag: bool);
        fn has_network_flag(&self, network_flag: u32) -> bool;
        fn has_any_network_flag(&self, any_network_flag: u32) -> bool;
    }
    fn set_network_flag(&self, network_flag: u32) {
        self.net.set_network_flag(self, network_flag);
    }
    fn clear_network_flag(&self, network_flag: u32) {
        self.net.clear_network_flag(self, network_flag);
    }
    framework::delegate! { to self.net;
        fn get_network_flag(&self) -> u32;
        fn get_connection_node_edge_types(&self, out_first_edges: &mut u32, out_second_edges: &mut u32) -> bool;
        fn set_connection_node_edge_types(&self, first_edges: u32, second_edges: u32);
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
        fn set_under_texture(&self, under_texture: u32);
    }
    fn set_quad_draw(&self, piece_id: u32, quad_rotation: u8) {
        self.net.set_quad_draw(self, piece_id, quad_rotation);
    }
    fn add_part(&self, vertices: &[[f32; 3]], tex_coords: &[[f32; 2]], indices: &[u32; 3], first_word: u32) {
        self.net.add_part(self, vertices, tex_coords, indices, first_word);
    }
    fn has_view_dependent_model(&self) -> bool {
        self.pb().has_view_dependent_model()
    }
    fn get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out_instances: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max_count: i32,
        out_count: &mut i32,
    ) -> bool {
        // Delegates the model-instance lookup to the pre-built kind.
        self.pb().get_model_instances(self, zoom, rotation, out_instances, max_count, out_count)
    }
    framework::delegate! { to self.net;
        fn get_vertex_heights(&self, out_values: &mut [f32; 4]);
        fn get_vertex_height(&self, index: i32) -> f32;
        fn set_vertex_heights(&self, values: &[f32; 4]);
    }
    fn set_edge_types_flag(&self, network_type: NetworkManager_eNetworkType, edge_types_flag: u32) {
        self.net.set_edge_types_flag(network_type.0, edge_types_flag);
    }
    fn get_edge_types_flag(&self, network_type: NetworkManager_eNetworkType) -> i32 {
        self.net.get_edge_types_flag(network_type.0).cast_signed()
    }
    fn set_edge_type(&self, network_type: NetworkManager_eNetworkType, edge_type: i32, opposite_flag: u8) {
        self.net.set_edge_type(network_type.0, edge_type, opposite_flag);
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
    /// Returns a copy of the edge-connection store, since the trait hands out an `Rc`.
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
        self.pb().get_path_info(self)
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
    fn get_altitude(&self, x: f32, z: f32) -> f32 {
        self.pb().get_altitude(self, x, z)
    }
    fn get_normal(&self, x: f32, z: f32) -> Vector3 {
        self.pb().get_normal(self, x, z)
    }
    fn set_translucency(&self, on: bool, alpha: u8) {
        self.pb().set_translucency(self, on, alpha);
    }
    fn get_occupied_cell(&self, out_x: &mut u32, out_z: &mut u32) {
        self.net.get_occupied_cell(out_x, out_z);
    }
    fn is_lit(&self) -> bool {
        self.net.is_lit()
    }
    fn set_lit(&self, lit: bool) {
        self.pb().set_lit(self, lit);
    }
    /// Returns true for bridges; other occupants use the base behaviour.
    fn can_be_lit(&self) -> bool {
        self.kind_can_be_lit()
    }
    fn get_cost_of_demolition(&self) -> i64 {
        self.net.get_cost_of_demolition()
    }
    fn set_cost_of_demolition(&self, cost: i64) {
        self.net.set_cost_of_demolition(cost);
    }
    fn transform_node(&self, out_position: &mut Vector3) {
        self.pb().transform_node(self, out_position);
    }
    fn is_part_of_the_same_structure(&self, other: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.net.is_part_of_the_same_structure(
            self,
            &**other.expect("IsPartOfTheSameStructure(nullptr): the original reads the pointer"),
        )
    }
    framework::delegate! { to self.net;
        fn get_passage_ceiling(&self, out_passage_ceiling: &mut f32) -> bool;
        fn set_passage_ceiling(&self, passage_ceiling: f32);
        fn get_one_way_directions(&self) -> i32;
        fn set_one_way_directions(&self, one_way_directions: u8);
        fn get_complex_piece_origin(&self, out_origin_x: &mut i32, out_origin_z: &mut i32) -> bool;
        fn set_complex_piece_origin(&self, origin_x: i32, origin_z: i32);
    }
    /// Reports whether a support pylon is present.
    fn is_support_pylon_present(&self) -> bool {
        self.pb().is_support_pylon_present(self)
    }
}

impl ModelInstanceInterface for NetworkOccupantWithPreBuiltModelCom {
    /// Returns the object itself as its owner.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.me_rc()))
    }
    framework::delegate! { to self.model_basic;
        fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>);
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
    /// Uses the pick context's ray and distance to test for a hit.
    fn pick(&self, pick_context: &mut PickContext) -> bool {
        self.net.pick(&pick_context.origin, &pick_context.dir, &mut pick_context.dist)
    }
    /// Draws through the [`NetworkDrawContext`] view of the draw context.
    fn draw(&self, draw_context: &DrawContext, visible: bool) -> bool {
        self.pb().draw(self, &mut crate::network_occupant_com::S3dNetworkDraw(draw_context), visible)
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

impl crate::network_manager::PreBuiltModelOccupant for NetworkOccupantWithPreBuiltModelCom {
    /// Adds a model for the optional exemplar at the given offset, with rotation and flip encoded in one byte.
    fn add_model(&self, exemplar: Option<&Rc<dyn ResExemplarInterface>>, offset: &[f32; 3], rotation_and_flip: u8) {
        self.pb().add_model(self, exemplar, offset, rotation_and_flip);
    }
    /// Recomputes the shear transform.
    fn recompute_shear_transform(&self) {
        self.pb().recompute_shear_transform(self);
    }
    /// Writes the object's position into the given array.
    fn get_position(&self, pos: &mut [f32; 3]) {
        self.net.get_position_mut(self, pos);
    }
    /// Adds a support model with the given id and value, placed at the given offset.
    fn add_support_model(&self, id: u32, value: f32, offset: [f32; 3]) {
        self.pb().add_support_model(id, value, offset);
    }
}

/// Moves the body and the occupant record, then the class-specific part (a bridge or tunnel).
impl av_iface::world_translate::WorldTranslate for NetworkOccupantWithPreBuiltModelCom {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.net.translate_world(dx_cells, dz_cells);
        self.occ.translate_world(dx_cells, dz_cells);
        match &self.kind {
            PreBuiltKind::Plain(p) => p.translate_world(dx_cells, dz_cells),
            PreBuiltKind::Bridge(b) => b.translate_world(dx_cells, dz_cells),
            PreBuiltKind::Tunnel(t) => t.translate_world(dx_cells, dz_cells),
        }
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn bridge_and_tunnel_shift_body_and_reset_box() {
        for c in [NetworkOccupantWithPreBuiltModelCom::new_bridge(), NetworkOccupantWithPreBuiltModelCom::new_tunnel()]
        {
            c.net.transform.borrow_mut().trans_scale = [16.0, 2.0, 32.0, 1.0];
            c.occ.set_occupant_manager_b_box(&[1, 2, 3, 4]);
            c.translate_world(256, 256);
            assert_eq!(c.net.transform.borrow().trans_scale, [4112.0, 2.0, 4128.0, 1.0]);
            let mut b = [0u8; 4];
            assert!(!c.occ.get_occupant_manager_b_box(&mut b));
        }
    }
}
