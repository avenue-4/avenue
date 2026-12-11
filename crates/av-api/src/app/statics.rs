//! The static functions of the avenue classes that lower crates call (the static-class slots of
//! the services table, [`av_core::Scope::Static`]): `ViewUtilities`, cSC4ViewInputControlQuery
//! the constructor of cSC4ViewInputControlPlaceLot and BuildingOccupant's static side.

use crate::*;
use std::rc::Rc;

/// A trait of static view functions over the current view's state (zoom, rotation, frustum, projection), called from crates below `App`.
/// The `avenue` stores its implementer at boot in the static-class slot `ctx().view_utility_statics()` ([`av_core::Scope::Static`]), through which the lower crates call these functions.
/// The `f32` array parameters are 3-float vectors, with x, y and z at indices 0, 1 and 2.
#[av_derive::fakeable]
pub trait ViewUtilityStatics {
    fn viewport_units_to_world_units(&self, units: f32) -> f32;
    fn get_zoom_and_rotation(&self, zoom: &mut i32, rotation: &mut i32);
    fn get_visible_edges(&self, edge1: &mut i32, edge2: &mut i32);
    fn get_camera_view_angles(&self, a: &mut f32, b: &mut f32, c: &mut f32);
    fn project_point_to_view_coordinates(&self, point: &mut [f32; 3]);
    fn project_point_from_view_coordinates_to_viewport_coordinates(&self, point: &mut [f32; 3]);
    fn project_point_to_viewport_coordinates(&self, point: &mut [f32; 3]);
    /// Reads all three components (the view projection) and writes back only the first two.
    fn project_point_to_viewport_coordinates_2d(&self, point: &mut [f32; 3]);
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, point: &mut [f32; 3]);
    fn get_view_frustum_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]);
    fn is_bounding_box_in_view_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool;
    fn is_point_in_view_frustum(&self, point: &[f32; 3]) -> bool;
    fn viewport_position_to_ray(&self, x: i32, y: i32, origin: &mut [f32; 3], direction: &mut [f32; 3]) -> bool;
    fn get_viewport_point_intersection_with_ground_plane(&self, x: i32, y: i32, point: &mut [f32; 3]) -> bool;
    /// On a hit, writes the nearest distance into the pick context's nearest-distance field.
    fn triangle_pick(
        &self,
        context: &mut PickContext,
        vertex_a: &[f32; 3],
        vertex_b: &[f32; 3],
        vertex_c: &[f32; 3],
    ) -> bool;
    /// Returns a `bool` hit result.
    fn model_pick(
        &self,
        context: &mut PickContext,
        instance: Option<&Rc<dyn ModelInstanceInterface>>,
        mesh_and_material: Option<&Rc<dyn MeshAndMaterialInterface>>,
    ) -> bool;
    fn transform_bounding_box(&self, transform: &Transform, bbox: &mut BoundingBox);
    fn get_object_y_rotation_angle(&self, rotation: i32) -> f32;
    /// Returns the yaw angle of the 2D vector (x, z), computed with `atan2`.
    fn get_yaw_angle_2d(&self, x: f32, z: f32) -> f32;
    fn get_vector_for_edge(&self, out: &mut [f32; 3], edge: i32);
    /// The view direction (look-at minus eye), normalized whenever the camera position is updated.
    /// Other code reads this field directly; there is no separate accessor.
    /// The `avenue` implementation returns the stored view direction; the default only serves test fakes that never reach it.
    fn view_direction(&self) -> [f32; 3] {
        // SL::spViewUtilities is zero-initialized static state until UpdateCameraPosition runs.
        [0.0; 3]
    }
    /// The view rotation angle (rotation multiplied by pi/2), set whenever the camera position is updated.
    /// Other code reads this field directly; there is no separate accessor.
    /// The `avenue` implementation returns the stored angle; the default only serves test fakes that never reach it.
    fn rotation_angle_f24(&self) -> f32 {
        0.0
    }
    /// The viewport width and height, read directly from the fields by other code; there is no accessor.
    fn viewport_size(&self) -> (i32, i32) {
        (0, 0)
    }
}

/// The static functions of the view input control query that the lower crates call.
///
/// Unlike the original game, the query dialog function is not linked directly; the `avenue` stores
/// its implementer at boot in the static-class slot `ctx().view_input_control_query_statics()`
/// ([`av_core::Scope::Static`]).
#[av_derive::fakeable]
pub trait ViewInputControlQueryStatics {
    /// Returns a `bool`.
    fn do_query_dialog(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool;
}

/// cSC4ViewInputControlPlaceLot as the lower crates use it. The input-control slots (Init,
/// Shutdown, `OnMouseDownL`...) come from ViewInputControlInterface (supertrait); `PlaceLot` is the
/// class's own.
#[av_derive::fakeable]
pub trait ViewInputControlPlaceLotInj: ViewInputControlInterface {
    fn place_lot(&self, position: &Vector3, rotation: i32, effects: bool, rect: &mut GridRect<i32>) -> bool;
}

/// Constructor for the place-lot view input control, called from the lower crates.
/// Lower crates reach it through the static-class slot `ctx().view_input_control_place_lot_statics()`, which the `avenue` fills in at boot.
pub trait ViewInputControlPlaceLotStatics {
    /// Constructs a place-lot view input control from a mode, a lot id, a further unsigned value and a flag.
    fn new_place_lot(&self, mode: i32, lot_id: u32, b: u32, effects: bool) -> Rc<dyn ViewInputControlPlaceLotInj>;
}

/// The constructor as a plain function (what the `avenue` stores).
impl ViewInputControlPlaceLotStatics for fn(i32, u32, u32, bool) -> Rc<dyn ViewInputControlPlaceLotInj> {
    fn new_place_lot(&self, mode: i32, lot_id: u32, b: u32, effects: bool) -> Rc<dyn ViewInputControlPlaceLotInj> {
        self(mode, lot_id, b, effects)
    }
}

/// The static side of the building occupant that the simulator calls directly: a static function
/// and the class's constructor. The object itself is used through the building occupant interface.
///
/// Unlike the original game, the two are not linked statically; the `avenue` stores the implementer
/// at boot in the static-class slot `ctx().building_occupant_statics()`.
#[av_derive::fakeable]
pub trait BuildingOccupantStaticsInterface {
    /// Maps a zone type to a density value using a lookup table: zone types 1 through 9 map to their table entry, and any other zone yields 0.
    fn convert_zone_to_density(&self, zone: ZoneManager_ZoneType) -> u32;
    /// Creates a new building occupant, returned as a shared `Rc`.
    /// The `Rc` allocates the occupant and its last drop frees it, so no per-class pool is needed; Rust's memory management provides this.
    fn new_building_occupant(&self) -> Rc<dyn BuildingOccupantInterface>;
}

/// The functions of avenue that the crates carved out of it call (docs/ARCHITECTURE-TARGET.md
/// 11.1, S3): mostly its `sl` module (glue the boot owns: a string, a buffer, and the `SL` globals
/// whose types are the app's concrete classes), and the command line.
///
/// Unlike the original game, these are not direct calls inside the app; the carved crates sit
/// below the app, so the `avenue` stores its implementer at boot in the static-class slot
/// `ctx().app_statics()`. Each method forwards to the `avenue::sl` function it names, unchanged.
/// With the slot empty (a crate's own tests) each one answers what that function answers with the
/// SL globals null.
pub trait AppStaticsInterface {
    /// `avenue::sl::sl_string_load`: `cSLString::Load` / `LoadString` over `SL::spRM`.
    fn sl_string_load(&self, group: u32, instance: u32, convert_tokens: bool) -> Option<String>;
    /// `avenue::sl::sl_buffer_load_path`: cSLBuffer(path) (the file read and decoded).
    fn sl_buffer_load_path(&self, path: &str) -> Option<Rc<dyn BufferInterface>>;
    /// `avenue::sl::sl_buffer_load`: cSLBuffer(key) over `SL::spRM`, decoded as PNG.
    fn sl_buffer_load(&self, type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn av_win::draw::BufferInterface>>;
    /// `avenue::sl::sl_buffer_load_key`: cSLBuffer(key) over `SL::spRM`.
    fn sl_buffer_load_key(&self, type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn BufferInterface>>;
    /// `avenue::sl::rm()`: `SL::spRM` as the app's resource manager face.
    fn rm(&self) -> Option<Rc<dyn crate::iface::PersistResourceManagerInterface>>;
    /// Returns the regions directory, or `None` when the game service handle is not present.
    fn regions_directory(&self) -> Option<String>;
    /// `avenue::sl::win_sc4_app()`: `SL::spWinApp`.
    fn win_app(&self) -> Option<Rc<dyn WinAppInterface>>;
    /// Reports whether the command-line switch `name` is present in `args`, writing its value into `value`.
    /// The `quotes` flag is passed through to that lookup.
    fn cmd_line_is_switch_present(&self, args: &[String], name: &str, value: &mut Vec<u8>, quotes: bool) -> bool;
    /// Creates a window from a UI script (`key`, `parent`, `id`) through the UI script service.
    fn create_window_from_script_key(
        &self,
        key: &crate::iface::ResourceKey,
        parent: &av_win::WinRef,
        id: u32,
    ) -> Option<av_win::WinRef>;
    /// `avenue::sl::sc4_create_window_from_script_opt(key, parent, id)` (a null parent allowed).
    fn create_window_from_script_opt(
        &self,
        key: &crate::iface::ResourceKey,
        parent: Option<&av_win::WinRef>,
        id: u32,
    ) -> Option<av_win::WinRef>;
    /// `avenue::sl::sc4_create_window_from_script_iid(key, parent, id, iid)`: the window only when
    /// it answers `iid`.
    fn create_window_from_script_iid(
        &self,
        key: &crate::iface::ResourceKey,
        parent: &av_win::WinRef,
        id: u32,
        iid: u32,
    ) -> Option<av_win::WinRef>;
    /// `avenue::sl::sc4_create_window_from_script_instance(instance, parent, id, iid)`.
    fn create_window_from_script_instance(
        &self,
        instance: u32,
        parent: &av_win::WinRef,
        id: u32,
        iid: u32,
    ) -> Option<av_win::WinRef>;
    /// `avenue::sl::preferences()` (`SL::spPreferences`) through the bytes face the app hands out
    /// (`sl::PrefsBytes`, the same block).
    fn preferences(&self) -> Option<Rc<Preferences>>;
    /// `avenue::sl::sc4_load_string(group, instance)`: `LoadString`.
    fn load_string(&self, group: u32, instance: u32) -> Option<String>;
    /// `avenue::sl::sl_string(group, instance)`: cSLString(group, instance).
    fn sl_string(&self, group: u32, instance: u32) -> Option<String>;
    /// `avenue::sl::gs()`: `SL::spGS`.
    fn gs(&self) -> Option<Rc<dyn av_win::draw::GraphicSystemInterface>>;
    /// Runs a scripted modal dialog for `instance` and `id` using the app's dialog services, returning a `u32` result.
    fn do_scripted_modal_dialog(&self, instance: u32, id: u32) -> u32;
    /// `avenue::com::classes_misc::load_key_accelerator(instance)`: the key config through spRM
    /// into a new WinKeyAccelerator.
    fn load_key_accelerator(
        &self,
        instance: u32,
    ) -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>>;
    /// `avenue::platform::compose_3d(area)`: the driver's frame under the GUI (port platform).
    fn compose_3d(&self, area: framework::math::Rect);
    /// Creates a new image factory for local, short-lived use, returned as a shared `GimexFactoryInterface`.
    fn new_gimex_factory(&self) -> Rc<dyn crate::gz::GimexFactoryInterface>;
    /// `avenue::sl::win_sc4_app()` -> its current screen (`WinApp::current_screen`).
    fn win_app_current_screen(&self) -> Option<av_win::WinRef>;
}

#[cfg(test)]
mod tests;
