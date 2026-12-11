//! The static-class slots of the services table ([`av_core::Scope::Static`]): the static functions and constructors of the app's classes that the crates below call directly. The app stores its implementers once, during startup before the services that call them exist, so every later reader finds them.

use av_iface::prelude::ctx;
use av_iface::*;
use std::rc::Rc;

/// Stores every static-class slot the app fills.
pub fn install_static_slots() {
    // ViewUtilities (the app's, looked up in SL::spViewUtilities on every call).
    ctx().set_view_utility_statics(Some(Rc::new(SlViewUtilities)));
    // Implementation of the view input control's query dialog, used by the advisors crate.
    ctx().set_view_input_control_query_statics(Some(Rc::new(crate::view_input_control_query::QueryStatics)));
    // Constructor for the place-lot view input control, used by the PlaceLot command in the tool command system support of av_lib.
    let new_place_lot: fn(i32, u32, u32, bool) -> Rc<dyn ViewInputControlPlaceLotInj> =
        crate::view_input_control_place_lot::new_place_lot_inj;
    ctx().set_view_input_control_place_lot_statics(Some(Rc::new(new_place_lot)));
    // Building occupant implementation for Sim: the zone developer's density conversion and the constructor used when adding a new building occupant.
    ctx().set_building_occupant_statics(Some(Rc::new(crate::building_occupant::BuildingOccupantStatics)));
    // Constructor for marked cell views, used by the crates below for the automata debug views.
    let new_marked: fn() -> Rc<dyn MarkedCellViewInterface> = crate::marked_cell_view::new_marked_cell_view;
    ctx().set_marked_cell_view_statics(Some(Rc::new(new_marked)));
    // Querying the top of the Lua stack for the host interface answers for any live Lua host (the app's, spLua, and the advisor system's), but only through its main state. A coroutine is a separate thread object that does not answer the query.
    ctx().set_sclua_of_state_statics(Some(Rc::new(|l: *mut av_iface::lua_State| {
        ::av_lua::lua::Lua::of_state(l.cast::<std::ffi::c_void>()).map(|s| s as Rc<dyn LuaInterface>)
    })));
    // Base image window procedure for the situation UI, from the advisors crate, built when the city situation manager sets up its dialog.
    ctx().set_advisor_ui_image_win_proc_statics(Some(Rc::new(
        ::av_advisors::advisor_ui_image_win_proc::AdvisorUIImageWinProcStatics,
    )));
    // The app's `sl` functions for the crates carved out of avenue (step 3a)
    install_app_statics();
    // The resource manager's environment for strings, files, buffers and the HTML hook: string lookup (language and LTEXT), resource-as-file lookup, buffer loading and the HTML hook. Each call looks up the live resource manager, so these slots can be stored before that service exists. Buffers are loaded at startup right after the SL app init step, before the tool-tip manager initialises.
    ctx().set_sl_string_env(Some(Rc::new(super::sl_statics::AppSLStringEnv)));
    ctx().set_sp_rm_buffer(Some(Rc::new(super::sl_statics::AppSLBufferRm)));
    // PylonOccupant's call-number graphics (GS / WCM font, the dispatch view's).
    ctx().set_pylon_call_number_graphics(Some(Rc::new(
        crate::dispatch_vehicle_view::PylonCallNumberGraphicsImpl::default(),
    )));
}

/// The view utilities service as [`ViewUtilityStatics`]: each call reads the global and calls the matching method of the app's view utilities (see `crate::view_utilities`). It holds no state; the underlying object belongs to the SL library.
struct SlViewUtilities;

fn with_sl_vu<R>(f: impl FnOnce(&crate::view_utilities::ViewUtilities) -> R) -> R {
    let vu = ctx().view_utilities();
    crate::view_utilities::with_view_utilities(&vu, f)
}

impl ViewUtilityStatics for SlViewUtilities {
    fn viewport_units_to_world_units(&self, units: f32) -> f32 {
        with_sl_vu(|v| v.viewport_units_to_world_units(units))
    }
    fn get_zoom_and_rotation(&self, zoom: &mut i32, rotation: &mut i32) {
        with_sl_vu(|v| {
            *zoom = v.zoom;
            *rotation = v.rotation;
        });
    }
    fn get_visible_edges(&self, e1: &mut i32, e2: &mut i32) {
        with_sl_vu(|v| v.get_visible_edges(e1, e2));
    }
    fn get_camera_view_angles(&self, a: &mut f32, b: &mut f32, c: &mut f32) {
        with_sl_vu(|v| v.get_camera_view_angles(a, b, c));
    }
    fn project_point_to_view_coordinates(&self, p: &mut [f32; 3]) {
        with_sl_vu(|v| v.project_point_to_view_coordinates(p));
    }
    fn project_point_from_view_coordinates_to_viewport_coordinates(&self, p: &mut [f32; 3]) {
        with_sl_vu(|v| v.project_point_from_view_coordinates_to_viewport_coordinates(p));
    }
    fn project_point_to_viewport_coordinates(&self, p: &mut [f32; 3]) {
        with_sl_vu(|v| v.project_point_to_viewport_coordinates(p));
    }
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        with_sl_vu(|v| v.project_point_to_viewport_coordinates_2d(p));
    }
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, p: &mut [f32; 3]) {
        with_sl_vu(|v| v.unproject_point_from_viewport_coordinates_to_world_coordinates(p));
    }
    fn get_view_frustum_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        with_sl_vu(|v| v.get_view_frustum_bounding_box(min, max));
    }
    fn is_bounding_box_in_view_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        with_sl_vu(|v| v.is_bounding_box_in_view_frustum(min, max))
    }
    fn is_point_in_view_frustum(&self, p: &[f32; 3]) -> bool {
        with_sl_vu(|v| v.is_point_in_view_frustum(p))
    }
    fn viewport_position_to_ray(&self, x: i32, y: i32, o: &mut [f32; 3], d: &mut [f32; 3]) -> bool {
        with_sl_vu(|v| v.viewport_position_to_ray(x, y, o, d))
    }
    fn get_viewport_point_intersection_with_ground_plane(&self, x: i32, y: i32, p: &mut [f32; 3]) -> bool {
        with_sl_vu(|v| v.get_viewport_point_intersection_with_ground_plane(x, y, p))
    }
    fn triangle_pick(
        &self,
        context: &mut PickContext,
        vertex_a: &[f32; 3],
        vertex_b: &[f32; 3],
        vertex_c: &[f32; 3],
    ) -> bool {
        crate::view_utilities::with_pick_ray(context, |ctx| {
            crate::view_utilities::ViewUtilities::triangle_pick(ctx, vertex_a, vertex_b, vertex_c)
        })
    }
    /// Model pick: dereferences both pointer arguments.
    fn model_pick(
        &self,
        c: &mut PickContext,
        i: Option<&Rc<dyn ModelInstanceInterface>>,
        m: Option<&Rc<dyn MeshAndMaterialInterface>>,
    ) -> bool {
        let (i, m) = (i.expect("ModelPick: null cIS3DModelInstance"), m.expect("ModelPick: null cIS3DMeshAndMaterial"));
        crate::view_utilities::with_pick_ray(c, |ctx| crate::view_utilities::ViewUtilities::model_pick(ctx, &**i, &**m))
    }
    fn transform_bounding_box(&self, t: &Transform, b: &mut BoundingBox) {
        crate::view_utilities::ViewUtilities::transform_bounding_box(t, b);
    }
    fn get_object_y_rotation_angle(&self, r: i32) -> f32 {
        crate::view_utilities::ViewUtilities::get_object_y_rotation_angle(r)
    }
    fn get_yaw_angle_2d(&self, x: f32, z: f32) -> f32 {
        crate::view_utilities::ViewUtilities::get_yaw_angle_2d(x, z)
    }
    fn get_vector_for_edge(&self, out: &mut [f32; 3], edge: i32) {
        crate::view_utilities::ViewUtilities::get_vector_for_edge(out, edge);
    }
    fn view_direction(&self) -> [f32; 3] {
        with_sl_vu(|v| v.view_dir)
    }
    fn rotation_angle_f24(&self) -> f32 {
        with_sl_vu(|v| v.rotation_angle)
    }
    fn viewport_size(&self) -> (i32, i32) {
        with_sl_vu(|v| (v.viewport_width, v.viewport_height))
    }
}

/// Stores the app's `sl` functions in `ctx().app_statics()` (part of [`install_static_slots`]; also
/// for tests that set the SL globals by hand and then call code carved out of avenue).
pub fn install_app_statics() {
    ctx().set_app_statics(Some(Rc::new(AppStatics)));
}

/// The app's `sl` module behind `ctx().app_statics()` (the crates carved out of avenue, step
/// 3a): each method is the `crate::sl` function it names.
pub struct AppStatics;

impl AppStaticsInterface for AppStatics {
    fn sl_string_load(&self, group: u32, instance: u32, convert_tokens: bool) -> Option<String> {
        crate::sl::sl_string_load(group, instance, convert_tokens)
    }
    fn sl_buffer_load_path(&self, path: &str) -> Option<Rc<dyn BufferInterface>> {
        crate::sl::sl_buffer_load_path(path)
    }
    fn sl_buffer_load(&self, type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
        crate::sl::sl_buffer_load(type_id, group, instance)
    }
    fn cmd_line_is_switch_present(&self, args: &[String], name: &str, value: &mut Vec<u8>, quotes: bool) -> bool {
        crate::app::prefs::CmdLine { args }.is_switch_present(name, value, quotes)
    }
    fn sl_buffer_load_key(&self, type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn BufferInterface>> {
        crate::sl::sl_buffer_load_key(type_id, group, instance)
    }
    fn rm(&self) -> Option<Rc<dyn crate::iface::PersistResourceManagerInterface>> {
        crate::sl::rm()
    }
    fn regions_directory(&self) -> Option<String> {
        crate::sl::sc4().map(|app| app.get_regions_directory())
    }
    fn win_app(&self) -> Option<Rc<dyn WinAppInterface>> {
        crate::sl::win_app().map(|w| w as Rc<dyn WinAppInterface>)
    }
    fn create_window_from_script_key(
        &self,
        key: &crate::iface::ResourceKey,
        parent: &av_win::WinRef,
        id: u32,
    ) -> Option<av_win::WinRef> {
        crate::sl::create_window_from_script_key(key, parent, id)
    }
    fn create_window_from_script_opt(
        &self,
        key: &crate::iface::ResourceKey,
        parent: Option<&av_win::WinRef>,
        id: u32,
    ) -> Option<av_win::WinRef> {
        crate::sl::create_window_from_script_opt(key, parent, id)
    }
    fn create_window_from_script_iid(
        &self,
        key: &crate::iface::ResourceKey,
        parent: &av_win::WinRef,
        id: u32,
        iid: u32,
    ) -> Option<av_win::WinRef> {
        crate::sl::create_window_from_script_iid(key, parent, id, iid)
    }
    fn create_window_from_script_instance(
        &self,
        instance: u32,
        parent: &av_win::WinRef,
        id: u32,
        iid: u32,
    ) -> Option<av_win::WinRef> {
        crate::sl::create_window_from_script_instance(instance, parent, id, iid)
    }
    fn preferences(&self) -> Option<Rc<av_iface::app::Preferences>> {
        crate::sl::preferences().map(|p| Rc::new(crate::sl::PrefsBytes(p)) as Rc<av_iface::app::Preferences>)
    }
    fn load_string(&self, group: u32, instance: u32) -> Option<String> {
        crate::sl::load_string(group, instance)
    }
    fn sl_string(&self, group: u32, instance: u32) -> Option<String> {
        crate::sl::sl_string(group, instance)
    }
    fn gs(&self) -> Option<Rc<dyn av_win::draw::GraphicSystemInterface>> {
        crate::sl::gs()
    }
    fn do_scripted_modal_dialog(&self, instance: u32, id: u32) -> u32 {
        crate::app::do_scripted_modal_dialog(instance, id)
    }
    fn load_key_accelerator(
        &self,
        instance: u32,
    ) -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>> {
        crate::com::classes_misc::load_key_accelerator(instance)
    }
    fn compose_3d(&self, area: framework::math::Rect) {
        crate::platform::compose_3d(area);
    }
    fn new_gimex_factory(&self) -> Rc<dyn av_iface::gz::GimexFactoryInterface> {
        crate::gimex_factory::GimexFactory::new()
    }
    fn win_app_current_screen(&self) -> Option<av_win::WinRef> {
        crate::sl::win_app().and_then(|w| w.current_screen.borrow().clone())
    }
}
