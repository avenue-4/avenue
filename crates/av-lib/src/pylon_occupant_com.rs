//! The pylon occupant as a COM object: [`PylonOccupant`] exposed through the interfaces listed here (`PylonOccupantInterface`, `MessageTarget2Interface`, `OccupantInterface`, `Serializable`, the property-holder interfaces and the 3D model instance interface). A single Rc answers every interface, rather than using per-interface pointer offsets.

use av_iface::prelude::ctx;
use std::rc::{Rc, Weak};

use av_iface::{
    BoundingBox, DispatchManagerDispatchState, DispatchManagerDispatchType, EngineString, GridRect, IStream,
    ModelInstanceInterface, OStream, Object, OccupantInterface, PylonOccupantInterface, PylonOccupantUIState,
    Serializable, Transform,
};
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::message2::{MessageRef, TargetRef};

use crate::pylon_occupant::{PylonDrawContext, PylonOccupant, PylonOccupantVirtuals, VertexV3FT2F};

/// Draw tests the boolean render property at record 28 of the render properties, which hides the pylons.
pub const RENDER_PROPERTY_HIDE_PYLONS: u32 = 28;

/// Creates the pylon occupant as a COM object.
pub struct PylonOccupantObject {
    me: Weak<PylonOccupantObject>,
    pub pylon: PylonOccupant,
}

impl PylonOccupantObject {
    /// Creates a new [`PylonOccupant`] with a reference count of 0. The object answers the base's virtual calls by passing itself as the hooks.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), pylon: PylonOccupant::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PylonOccupant outside its Rc")
    }
}

impl PylonOccupantVirtuals for PylonOccupantObject {
    /// Reports the current dispatch state.
    fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
        self.pylon.get_dispatch_state()
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    /// Removes this pylon's model instance from the renderer.
    fn remove_from_renderer(&self) {
        if let Some(r) = ctx().try_renderer() {
            r.remove_model(Some(&(self.me() as Rc<dyn ModelInstanceInterface>)));
        }
    }
    fn as_model_instance(&self) -> Rc<dyn ModelInstanceInterface> {
        self.me() as Rc<dyn ModelInstanceInterface>
    }
    fn as_message_target(&self) -> TargetRef {
        self.me() as TargetRef
    }
}

impl Object for PylonOccupantObject {
    // Answers interface queries: PylonOccupantInterface returns this object, and MessageTarget2Interface returns the message-target face. Anything else is delegated to the occupant's query, then to the 3D model instance's query. The model-instance interface id 1 is already answered by the occupant.
    framework::interfaces! { PylonOccupantObject {
        dyn PylonOccupantInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.pylon.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.pylon.occ.property_holder_face(),
        dyn av_iface::ModelInstanceInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count.
            framework::refcount::Op::AddRef => self.pylon.add_ref(),
            // Decrements the reference count.
            framework::refcount::Op::Release => self.pylon.release(),
            framework::refcount::Op::Get => self.pylon.occ.ref_count(),
        }
    }
}

/// Implementation of the `PylonOccupantInterface` interface.
impl PylonOccupantInterface for PylonOccupantObject {
    framework::delegate! { to self.pylon, hooks self;
        /// Returns this object viewed as an occupant.
        fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
        /// Initialises the pylon occupant.
        fn init(&self) -> bool;
        /// Shuts the pylon occupant down.
        fn shutdown(&self) -> bool;
    }
    framework::delegate! { to self.pylon;
        /// Sets the UI state.
        fn set_ui_state(&self, ui_state: PylonOccupantUIState);
        /// Returns the UI state.
        fn get_ui_state(&self) -> PylonOccupantUIState;
        /// Sets the bitmap info from an integer and a string.
        fn set_bitmap_info(&self, bitmap_info: i32, string: &EngineString);
        /// Sets the dispatch type.
        fn set_dispatch_type(&self, dispatch_type: DispatchManagerDispatchType);
        /// Returns the dispatch type.
        fn get_dispatch_type(&self) -> DispatchManagerDispatchType;
        /// Sets the dispatch state.
        fn set_dispatch_state(&self, dispatch_state: DispatchManagerDispatchState);
        /// Returns the dispatch state.
        fn get_dispatch_state(&self) -> DispatchManagerDispatchState;
        /// Sets the 16-bit call number.
        fn set_call_number(&self, call_number: u16);
        /// Returns the call number.
        fn get_call_number(&self) -> u32;
        /// Sets the drag state.
        fn set_drag_state(&self, drag_state: bool);
        /// Returns the drag state.
        fn get_drag_state(&self) -> bool;
        /// Sets the source occupant.
        fn set_source_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>);
        /// Returns the source occupant.
        fn get_source_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
        /// Sets the pylon owner.
        fn set_pylon_owner(&self, owner: Option<&Rc<dyn Object>>);
        /// Returns the pylon owner.
        fn get_pylon_owner(&self) -> Option<Rc<dyn Object>>;
    }
}

/// The message target interface.
impl framework::message2::MessageTarget2Interface for PylonOccupantObject {
    /// Handles a message sent to this object, reached through the message-target face.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.pylon.do_message(self, &**msg)
    }
}

/// The serializable interface.
impl Serializable for PylonOccupantObject {
    framework::delegate! { to self.pylon, hooks self;
        /// Writes the object to an output stream without modifying it.
        fn write(&self, s: &dyn OStream) -> bool;
    }
    framework::delegate! { to self.pylon;
        /// Reads the object's state from an input stream.
        fn read(&self, s: &dyn IStream) -> bool;
        /// Returns the class ID for this type.
        fn get_gzclsid(&self) -> u32;
    }
}

/// The av_scene3d `DrawContext` (what Render3D hands out) as [`PylonDrawContext`].
pub struct S3dPylonDraw<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl PylonDrawContext for S3dPylonDraw<'_> {
    /// The draw pass: the first entry of the draw context's view parameters.
    fn pass(&self) -> i32 {
        self.0.view_params.get()[0].cast_signed()
    }
    /// Reads render property 28 from the render properties record, the same record read by the bool value accessor. The render-properties pointer is assumed non-null; a null pointer would crash.
    fn pylons_hidden(&self) -> bool {
        self.0
            .render_properties
            .borrow()
            .clone()
            .expect("SC4DrawContext +0x50 (null read in the original)")
            .bool_value(RENDER_PROPERTY_HIDE_PYLONS)
    }
    framework::delegate! { to self.0;
        /// DrawContext::SetModelTransform(Transform const&).
        fn set_model_transform(&self, t: &Transform);
        /// DrawContext::ClearTexTransform(int).
        fn clear_tex_transform(&self, stage: i32);
        /// DrawContext::SetTransparency(float).
        fn set_transparency(&self, a: f32);
        /// DrawContext::ResetTransparency().
        fn reset_transparency(&self);
        /// DrawContext::SetRenderState(PackedRenderStateBits const&).
        fn set_render_state(&self, s: &PackedRenderStateBits);
    }
    /// `DrawContext::SetTexture(int`, int).
    fn set_texture(&self, id: u32, stage: i32) {
        self.0.set_texture(id.cast_signed(), stage);
    }
    /// Draws primitives through the draw context, given the primitive type, vertex format, vertex count and vertex data.
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: &[VertexV3FT2F; 4]) {
        assert!(count as usize <= verts.len());
        // SAFETY: `count` (<= 4) repr(C) sVF_V3F_T2F vertices of 20 bytes.
        unsafe {
            self.0.draw_prims_buffer(prim.cast_unsigned(), format.cast_unsigned(), count, verts.as_ptr().cast::<u8>());
        }
    }
}

/// The 3D model instance interface. The pylon overrides some methods; the rest come from the base model-instance implementation.
impl ModelInstanceInterface for PylonOccupantObject {
    /// Returns the owner recorded on the occupant base.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.me()))
    }
    /// Does nothing; the owner cannot be changed through this interface.
    fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>) {
        self.pylon.set_owner(new_owner);
    }
    framework::delegate! { to self.pylon.model;
        /// Returns the custom data pointer.
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        /// Sets the custom data pointer.
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    framework::delegate! { to self.pylon;
        /// Writes the bounding box into the given output.
        fn get_bounds(&self, out_bounding_box: &mut BoundingBox);
        fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox);
        fn get_transform(&self, out_transform: &mut Transform);
        fn set_transform(&self, transform: &Transform);
    }
    /// Reads the pick ray from the context, along with its view utilities (which are not null-checked) and the best distance found so far.
    fn pick(&self, pick_context: &mut av_iface::PickContext) -> bool {
        let vu = pick_context
            .view_utilities
            .clone()
            .expect("cSC4PylonOccupant::Pick: cSC4PickContext +0x20 (SC4ViewUtilities) is null");
        self.pylon.pick(&pick_context.origin, &pick_context.dir, &*vu, &mut pick_context.dist)
    }
    /// Draws the occupant through the context's [`PylonDrawContext`] view.
    /// The transparent pass requests a repeat draw by returning 2. This bool form reports any nonzero answer as true; the full integer answer is available from [`draw_pass`].
    fn draw(&self, draw_context: &av_iface::DrawContext, is_transparent_pass: bool) -> bool {
        self.pylon.draw(self, &S3dPylonDraw(draw_context), is_transparent_pass) != 0
    }
    /// Draws the occupant and returns the renderer's pass code; 2 asks for another pass.
    fn draw_pass(&self, draw_context: &av_iface::DrawContext, repeat_pass: bool) -> i32 {
        self.pylon.draw(self, &S3dPylonDraw(draw_context), repeat_pass)
    }
    framework::delegate! { to self.pylon.model;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.pylon.model.set_draw_attributes(&a);
    }
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        self.pylon.get_sort_value(out_sort_value);
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        self.pylon.model.get_res_model()
    }
}

/// Implements the `OccupantInterface` interface. Init, Shutdown, `GetPosition`, `SetPosition`, `GetBoundingBox` and `SetVisibility` are provided by this type; the remaining methods are inherited from the base occupant.
impl OccupantInterface for PylonOccupantObject {
    fn as_pylon_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PylonOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PylonOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    framework::delegate! { to self.pylon, hooks self;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
    }
    framework::delegate! { to self.pylon.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn av_iface::PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.pylon.get_position(Some(out_position));
    }
    fn set_position(&self, vector: &[f32; 3]) {
        self.pylon.set_position(self, Some(vector));
    }
    fn get_bounding_box(&self, out_min_corner: &mut [f32; 3], out_max_corner: &mut [f32; 3]) {
        self.pylon.get_bounding_box(out_min_corner, out_max_corner);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.pylon.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.pylon.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove_arg: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.pylon.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.pylon.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, is_highlighted: bool) {
        self.pylon.occ.set_highlight(self, highlight, is_highlighted);
    }
    fn set_visibility(&self, visible: bool, selectable: bool) {
        self.pylon.set_visibility(self, visible, selectable);
    }
    framework::delegate! { to self.pylon.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn av_iface::PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.pylon.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, occupant_group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.pylon.occ;
        fn get_occupant_manager_b_box(&self, out_b_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.pylon.occ.set_flag(self, flag_bits);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.pylon.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.pylon.occ.clear_flag(self, flag_bits);
    }
    framework::delegate! { to self.pylon.occ;
        fn is_flag_set(&self, flag_index: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

#[cfg(test)]
mod tests;
