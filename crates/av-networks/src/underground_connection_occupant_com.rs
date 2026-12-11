//! Pipe and subway connection occupants share this single COM type, following the pattern of
//! [`UndergroundOccupantCom`](crate::underground_occupant_com): the body
//! [`UndergroundConnectionOccupant`] (base occupant with the serializable interface), plus an
//! embedded message target and model instance `model_basic`.
//! Dispatch that differs per class is a `match` here rather than a vtable.
//! Querying the `UndergroundConnectionKind` interface yields the face that
//! `FindUndergroundConnectionOccupant` reads.
//! The concrete object is retrieved via [`IID_PORT_UNDERGROUND_CONNECTION_COM`], which only the port uses.

use std::rc::{Rc, Weak};

use ::av_scene3d::model::ModelInstanceBasic;
use av_iface::*;
use framework::DynObj;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::pipe_connection_occupant::PipeConnectionOccupant;
use crate::subway_connection_occupant::SubwayConnectionOccupant;
use crate::underground_connection_occupant::{
    CLSID_UNDERGROUND_CONNECTION_OCCUPANT, ConnectionDrawContext, IID_IS3D_MODEL_INSTANCE,
    IID_UNDERGROUND_CONNECTION_OCCUPANT_2, UndergroundConnectionKind, UndergroundConnectionOccupant,
    UndergroundConnectionThis, UndergroundOccupantVirtuals,
};

/// IID only of the port: the QI that gives the concrete object (`Rc<UndergroundConnectionOccupantCom>`). It does not
/// exist in the binary.
pub const IID_PORT_UNDERGROUND_CONNECTION_COM: u32 = 0xffff_0002;

/// The class's own part (no field beyond the base: sizeof 0x300 in both).
pub enum ConnectionKind {
    Pipe(PipeConnectionOccupant),
    Subway(SubwayConnectionOccupant),
}

/// The COM object of the pipe and subway connection.
pub struct UndergroundConnectionOccupantCom {
    /// Self handle: `me_rc`, `self_occupant`, `query_rest`, `model_instance` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// Basic 3D model instance, as `ModelInstanceBasic`.
    pub model_basic: ModelInstanceBasic,
    pub kind: ConnectionKind,
}

framework::concrete_slot!(UndergroundConnectionOccupantCom);

impl UndergroundConnectionOccupantCom {
    fn build(kind: ConnectionKind) -> Rc<Self> {
        let rc = {
            let rc = Rc::new_cyclic(|me| Self { me: me.clone(), model_basic: ModelInstanceBasic::new(), kind });
            UndergroundConnectionOccupantCom::publish_concrete(&rc);
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn UndergroundConnectionKind>));
            rc
        };
        let w: Weak<dyn UndergroundConnectionThis> = Rc::downgrade(&rc) as Weak<dyn UndergroundConnectionThis>;
        rc.base().set_this(w);
        rc
    }

    /// Creates a new pipe connection occupant, constructing the base occupant first.
    pub fn new_pipe() -> Rc<Self> {
        Self::build(ConnectionKind::Pipe(PipeConnectionOccupant { base: UndergroundConnectionOccupant::new() }))
    }
    /// Creates a new subway connection occupant.
    pub fn new_subway() -> Rc<Self> {
        Self::build(ConnectionKind::Subway(SubwayConnectionOccupant::new()))
    }

    /// The concrete object behind any face (QI [`IID_PORT_UNDERGROUND_CONNECTION_COM`]).
    pub fn of<T: Object + ?Sized>(obj: &Rc<T>) -> Option<Rc<Self>> {
        Self::concrete(obj)
    }

    fn me_rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4UndergroundConnectionOccupant already released")
    }

    /// A base UndergroundConnectionOccupant.
    pub fn base(&self) -> &UndergroundConnectionOccupant {
        match &self.kind {
            ConnectionKind::Pipe(p) => &p.base,
            ConnectionKind::Subway(s) => &s.base,
        }
    }

    /// Pipe and subway variants of `Init()`, both implemented by `kind_init`.
    fn kind_init(&self) -> bool {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.init(),
            ConnectionKind::Subway(s) => s.init(),
        }
    }
    /// Pipe and subway variants of `Shutdown()`, both implemented by `kind_shutdown`.
    fn kind_shutdown(&self) -> bool {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.shutdown(),
            ConnectionKind::Subway(s) => s.shutdown(),
        }
    }
    /// Returns the class ID for the pipe and subway variants.
    pub fn clsid(&self) -> u32 {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.get_gzclsid(),
            ConnectionKind::Subway(s) => s.get_gzclsid(),
        }
    }
    /// Returns the network-occupant interface ID for the pipe and subway variants (the slot `FindUndergroundConnectionOccupant` reads).
    pub fn network_occupant_gziid(&self) -> u32 {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.get_network_occupant_gziid(),
            ConnectionKind::Subway(s) => s.get_network_occupant_gziid(),
        }
    }
}

impl OccupantInterface for UndergroundConnectionOccupantCom {
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn underground_piece_kind(&self) -> Option<av_iface::UndergroundPieceKind> {
        Some(match &self.kind {
            ConnectionKind::Pipe(_) => av_iface::UndergroundPieceKind::PipeConnection,
            ConnectionKind::Subway(_) => av_iface::UndergroundPieceKind::SubwayConnection,
        })
    }
    /// A pipe connection answers with itself; a subway connection is not one.
    fn as_pipe_connection_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        match &self.kind {
            ConnectionKind::Pipe(_) => self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>),
            ConnectionKind::Subway(_) => None,
        }
    }
    fn init(&self) -> bool {
        self.kind_init()
    }
    fn shutdown(&self) -> bool {
        self.kind_shutdown()
    }
    fn is_initialized(&self) -> bool {
        self.base().occ.is_initialized()
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.base().occ.as_property_holder()
    }
    fn get_type(&self) -> u32 {
        self.base().occ.get_type()
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.base().get_position(out_position);
    }
    fn set_position(&self, position: &[f32; 3]) {
        self.base().set_position(position);
    }
    fn get_bounding_box(&self, out_min_corner: &mut [f32; 3], out_max_corner: &mut [f32; 3]) {
        self.base().get_bounding_box(out_min_corner, out_max_corner);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.base().occ.get_bounding_city_cells(self, out_rect);
    }
    fn set_removal_flags(&self, removal_flags: i32) {
        self.base().occ.set_removal_flags(removal_flags);
    }
    fn unset_removal_flags(&self, removal_flags: i32) {
        self.base().occ.unset_removal_flags(removal_flags);
    }
    fn can_remove(&self, remove_arg: i32) -> bool {
        self.base().occ.can_remove(remove_arg)
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.base().post_occupant_message(msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.base().occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.base().set_highlight(highlight, highlight_flag);
    }
    fn set_visibility(&self, visible: bool, visible_flag: bool) {
        self.base().occ.set_visibility(self, visible, visible_flag);
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        self.base().occ.get_placeable_object()
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        self.base().occ.get_or_create_placeable_object()
    }
    fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        self.base().occ.set_placeable_object(placeable_object);
    }
    fn is_occupant_group(&self, occupant_group: u32) -> bool {
        self.base().occ.is_occupant_group(self, occupant_group)
    }
    fn add_occupant_group(&self, occupant_group: u32) {
        self.base().occ.add_occupant_group(self, occupant_group);
    }
    fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool {
        self.base().occ.get_occupant_groups(self, out_groups)
    }
    fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool {
        self.base().occ.get_occupant_manager_b_box(out_box)
    }
    fn set_occupant_manager_b_box(&self, box_bytes: &[u8; 4]) {
        self.base().occ.set_occupant_manager_b_box(box_bytes);
    }
    fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool {
        self.base().occ.get_lot_tag(out_lot_tag)
    }
    fn set_lot_tag(&self, lot_tag: u32) {
        self.base().occ.set_lot_tag(lot_tag);
    }
    fn set_flag(&self, flag: u32) {
        self.base().occ.set_flag(self, flag);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.base().occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag: u32) {
        self.base().occ.clear_flag(self, flag);
    }
    fn is_flag_set(&self, flag_set: u32) -> bool {
        self.base().occ.is_flag_set(flag_set)
    }
    fn get_flags(&self) -> u32 {
        self.base().occ.get_flags()
    }
    fn creation_serial(&self) -> u64 {
        self.base().occ.creation_serial()
    }
}

/// The port-only concrete face ([`IID_PORT_UNDERGROUND_CONNECTION_COM`]).
impl framework::object::InterfaceId for UndergroundConnectionOccupantCom {
    const IID: u32 = IID_PORT_UNDERGROUND_CONNECTION_COM;
}
framework::role_slot!(UndergroundConnectionOccupantCom);

impl UndergroundConnectionOccupantCom {
    /// Remaining interface queries, in order: the variant's own interface, then the underground connection occupant's faces, then the base occupant and model-instance interfaces.
    fn query_rest(&self, iid: u32) -> Option<DynObj> {
        let me = self.me.upgrade()?;
        if iid == self.clsid() {
            return Some(framework::answer!(dyn OccupantInterface, me));
        }
        if iid == CLSID_UNDERGROUND_CONNECTION_OCCUPANT || iid == IID_UNDERGROUND_CONNECTION_OCCUPANT_2 {
            return Some(framework::answer!(dyn UndergroundConnectionKind, me));
        }
        if let Some(face) = self.base().occ.query_face_with(
            iid,
            me.clone() as Rc<dyn OccupantInterface>,
            me.clone() as Rc<dyn Serializable>,
        ) {
            return Some(face);
        }
        if iid == IID_IS3D_MODEL_INSTANCE {
            return Some(framework::answer!(dyn ModelInstanceInterface, me));
        }
        None
    }
}

impl Object for UndergroundConnectionOccupantCom {
    framework::interfaces! { roles UndergroundConnectionOccupantCom {
        struct UndergroundConnectionOccupantCom,
        dyn UndergroundConnectionKind,
        dyn OccupantInterface,
        dyn Serializable,
    } }
    // The interface lookup: see [`UndergroundConnectionOccupantCom::query_rest`]; the port-only
    // concrete face first (no original IID).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        if iid == <Self as framework::object::InterfaceId>::IID {
            return Some(framework::answer!(Self, self));
        }
        self.query_rest(iid)
    }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Reference counting is delegated to the base occupant.
            framework::refcount::Op::AddRef => self.base().add_ref(),
            // Reference counting is delegated to the base occupant.
            framework::refcount::Op::Release => self.base().release(),
            framework::refcount::Op::Get => self.base().occ.ref_count(),
        }
    }
}

impl Serializable for UndergroundConnectionOccupantCom {
    fn write(&self, s: &dyn OStream) -> bool {
        self.base().write(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.base().read(s)
    }
    fn get_gzclsid(&self) -> u32 {
        self.clsid()
    }
}

impl MessageTarget2Interface for UndergroundConnectionOccupantCom {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base().do_message(msg)
    }
    /// Registry census only: the type name reported for the subscriber must be the concrete pipe or subway class, not this single type shared by both.
    fn census_type_name(&self) -> &'static str {
        match &self.kind {
            ConnectionKind::Pipe(_) => std::any::type_name::<PipeConnectionOccupant>(),
            ConnectionKind::Subway(_) => std::any::type_name::<SubwayConnectionOccupant>(),
        }
    }
}

impl UndergroundConnectionKind for UndergroundConnectionOccupantCom {
    /// Slot 50 `GetNetworkOccupantIID`.
    fn connection_kind(&self) -> u32 {
        self.network_occupant_gziid()
    }
}

impl UndergroundConnectionThis for UndergroundConnectionOccupantCom {
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me_rc() as Rc<dyn OccupantInterface>
    }
    fn message_target(&self) -> TargetRef {
        self.me_rc() as TargetRef
    }
    fn query_occupant_interface(&self, occ: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.query_occupant_interface(&**occ),
            ConnectionKind::Subway(s) => s.query_occupant_interface(&**occ),
        }
    }
    /// Updates the network occupant.
    fn update_network_occupant(&self) {
        self.base().update_network_occupant();
    }
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn ModelInstanceInterface>)
    }
}

/// O `DrawContext` do av_scene3d como [`ConnectionDrawContext`].
impl ConnectionDrawContext for crate::network_occupant_com::S3dNetworkDraw<'_> {
    fn set_model_shade(&mut self, inst: &Rc<dyn ModelInstanceInterface>) {
        self.0.set_model_shade(Some(inst), None);
    }
}

impl ModelInstanceInterface for UndergroundConnectionOccupantCom {
    framework::delegate! { to self.model_basic;
        fn get_owner(&self) -> Option<Rc<dyn Object>>;
        fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, custom_data: *mut std::ffi::c_void);
    }
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.base().get_bounds(out_bounding_box);
    }
    fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.base().get_world_bounds(out_bounding_box);
    }
    fn get_transform(&self, out_transform: &mut Transform) {
        self.base().get_transform(out_transform);
    }
    fn set_transform(&self, transform: &Transform) {
        self.base().set_transform(transform);
    }
    fn pick(&self, _a0: &mut PickContext) -> bool {
        self.model_basic.pick()
    }
    fn draw(&self, draw_context: &DrawContext, is_repeat_pass: bool) -> bool {
        self.base().draw(&mut crate::network_occupant_com::S3dNetworkDraw(draw_context), is_repeat_pass) != 0
    }
    /// Returns an int: 2 means the renderer should run its next pass.
    fn draw_pass(&self, draw_context: &DrawContext, is_repeat_pass: bool) -> i32 {
        self.base().draw(&mut crate::network_occupant_com::S3dNetworkDraw(draw_context), is_repeat_pass)
    }
    framework::delegate! { to self.model_basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, new_properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.model_basic.set_draw_attributes(&a);
    }
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.get_sort_value(out_sort_value),
            ConnectionKind::Subway(s) => s.get_sort_value(out_sort_value),
        }
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.model_basic.get_res_model()
    }
}

#[cfg(test)]
mod tests_model_state_changed;

#[cfg(test)]
mod census_name_tests {
    use super::*;
    use framework::message2::MessageTarget2Interface;

    /// The underground connection occupant's `Init` subscribes this object to four notifications at the end of setup, so the subscriber's type name is the concrete pipe or subway class. The registry census matches both sides by that name, so this one port type for both variants must report the same class name.
    #[test]
    fn census_names_the_concrete_connection_class() {
        let pipe = UndergroundConnectionOccupantCom::new_pipe();
        let subway = UndergroundConnectionOccupantCom::new_subway();
        assert!(pipe.census_type_name().ends_with("::PipeConnectionOccupant"), "{}", pipe.census_type_name());
        assert!(subway.census_type_name().ends_with("::SubwayConnectionOccupant"), "{}", subway.census_type_name());
    }
}

/// Moves the pipe or subway connection, which owns its occupant record.
impl av_iface::world_translate::WorldTranslate for UndergroundConnectionOccupantCom {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        match &self.kind {
            ConnectionKind::Pipe(p) => p.translate_world(dx_cells, dz_cells),
            ConnectionKind::Subway(s) => s.translate_world(dx_cells, dz_cells),
        }
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn pipe_and_subway_connection_shift_position() {
        for c in [UndergroundConnectionOccupantCom::new_pipe(), UndergroundConnectionOccupantCom::new_subway()] {
            c.base().position_set([16.0, 1.0, 32.0]);
            c.translate_world(256, 256);
            assert_eq!(c.base().position_get(), [4112.0, 1.0, 4128.0]);
        }
    }
}
