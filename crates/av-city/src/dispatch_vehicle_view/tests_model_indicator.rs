//! Exercises the type-6 `TrackOccupant` path and `Update3DModelIndicator` against small test doubles: the animated model, the tracked vehicle (occupant and automaton), the view environment and the draw context each record every call made to them, in order.
use super::*;
use av_iface::prelude::ctx;
use std::any::Any;
use std::rc::Weak;

type Log = Rc<RefCell<Vec<String>>>;

struct Anim {
    log: Log,
    me: Weak<Anim>,
    attrs: Cell<[u32; 5]>,
    world: Cell<(f32, f32)>,
    xf: RefCell<Transform>,
}

impl Anim {
    fn new(log: &Log) -> Rc<Anim> {
        Rc::new_cyclic(|me| Anim {
            log: log.clone(),
            me: me.clone(),
            attrs: Cell::new([0x0000_0101, 0, 0, 0, 0]),
            world: Cell::new((7.0, 2.5)),
            xf: RefCell::new(Transform::default()),
        })
    }
    fn lg(&self, s: &str) {
        self.log.borrow_mut().push(format!("anim.{s}"));
    }
}

impl Object for Anim {}

impl ModelInstanceInterface for Anim {
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        unreachable!()
    }
    fn set_owner(&self, owner: Option<&Rc<dyn Object>>) {
        self.lg(&format!("SetOwner {}", owner.is_some()));
    }
    fn get_custom_data(&self) -> *mut std::ffi::c_void {
        unreachable!()
    }
    fn set_custom_data(&self, _: *mut std::ffi::c_void) {
        unreachable!()
    }
    fn get_bounds(&self, _: &mut BoundingBox) {
        unreachable!()
    }
    fn get_world_bounds(&self, b: &mut BoundingBox) {
        self.lg(&format!("GetWorldBounds {} {}", b.min.y, b.max.y));
        let (lo, hi) = self.world.get();
        b.min.y = lo;
        b.max.y = hi;
    }
    fn get_transform(&self, t: &mut Transform) {
        self.lg("GetTransform");
        t.assign(&self.xf.borrow());
    }
    fn set_transform(&self, t: &Transform) {
        use std::fmt::Write as _;
        let mut s = format!("SetTransform {} {}", t.generation, t.flags);
        for r in &t.rot.rows {
            for v in [r.x, r.y, r.z] {
                let _ = write!(s, " {:08x}", v.to_bits());
            }
        }
        for v in t.trans_scale {
            let _ = write!(s, " {:08x}", v.to_bits());
        }
        self.lg(&s);
    }
    fn pick(&self, _: &mut PickContext) -> bool {
        unreachable!()
    }
    fn draw(&self, _: &DrawContext, _: bool) -> bool {
        unreachable!("drawn through the context")
    }
    fn get_properties(&self) -> i32 {
        unreachable!()
    }
    fn set_properties(&self, properties: i32) {
        self.lg(&format!("SetProperties {properties}"));
    }
    fn get_draw_attributes(&self) -> [u32; 5] {
        self.lg("GetDrawAttributes");
        self.attrs.get()
    }
    fn set_draw_attributes(&self, a: &mut DrawAttributeWords) {
        self.lg(&format!("SetDrawAttributes {:08x} {:08x} {:08x} {:08x} {:08x}", a[0], a[1], a[2], a[3], a[4]));
        self.attrs.set(*a);
    }
    fn get_sort_value(&self, _: &mut u32) {
        unreachable!()
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        unreachable!()
    }
}

impl ModelInstanceAnimatedInterface for Anim {
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.lg("AsModelInstance");
        Some(self.me.upgrade()? as Rc<dyn ModelInstanceInterface>)
    }
    fn set_position(&self, _: &Vector3) -> bool {
        unreachable!()
    }
    fn set_orientation(&self, _: &Vector3) -> i32 {
        unreachable!()
    }
    fn set_orientation_with_up(&self, _: &Vector3, _: &Vector3) -> i32 {
        unreachable!()
    }
    fn model_point_to_world_point(&self, _: &mut Vector3) {
        unreachable!()
    }
    fn model_point_to_world_point_xyz(&self, _: &mut [f32; 3]) {
        unreachable!()
    }
    fn model_vector_to_world_vector(&self, _: &mut Vector3) {
        unreachable!()
    }
    fn model_vector_to_world_vector_xyz(&self, _: &mut [f32; 3]) {
        unreachable!()
    }
    fn set_zoom_and_rotation(&self, z: i32, r: i32) -> i32 {
        self.lg(&format!("SetZoomAndRotation {z} {r}"));
        0
    }
    fn set_frameset(&self, _: i32) -> i32 {
        unreachable!()
    }
    fn set_frame(&self, _: i32) -> i32 {
        unreachable!()
    }
    fn get_frame(&self) -> i32 {
        unreachable!()
    }
    fn get_frame_count(&self) -> i32 {
        unreachable!()
    }
    fn increment_frame(&self) -> i32 {
        unreachable!()
    }
    fn set_auto_frame_rate(&self, r: f32) -> i32 {
        self.lg(&format!("SetAutoFrameRate {:08x}", r.to_bits()));
        0
    }
    fn do_auto_frame_update(&self, e: f32) -> i32 {
        self.lg(&format!("DoAutoFrameUpdate {e}"));
        0
    }
    fn set_play_mode(&self, _: i32) {
        unreachable!()
    }
    fn get_anim_info(&self) -> *mut AnimInfo {
        unreachable!()
    }
    fn set_opacity(&self, b: bool, a: f32) -> i32 {
        self.lg(&format!("SetOpacity {} {a}", i32::from(b)));
        2
    }
    fn set_highlight(&self, _: i32) -> i32 {
        unreachable!()
    }
    fn set_self_illuminated(&self, b: bool) -> i32 {
        self.lg(&format!("SetSelfIlluminated {}", i32::from(b)));
        2
    }
}

struct MOcc {
    me: std::rc::Weak<MOcc>,
    log: Log,
    ty: u32,
    pos: [f32; 3],
    auto: bool,
    flag: bool,
    state: Option<Rc<RefCell<tAutomataState>>>,
    group: u32,
}

impl MOcc {
    fn lg(&self, s: &str) {
        self.log.borrow_mut().push(format!("occ.{s}"));
    }
}

impl Object for MOcc {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.lg(&format!("InterfaceLookup {iid:08x}"));
        if iid == IID_AUTOMATON_DISPATCH && self.auto {
            return Some(framework::answer!(dyn AutomatonInterface, std::rc::Rc::clone(&self)));
        }
        None
    }
}

impl OccupantInterface for MOcc {
    // answered through the logged interface lookup, so the expected call logs stay the original's
    av_iface::occupant_accessors_by_interface_id!(self, self.me.upgrade()?);
    fn init(&self) -> bool {
        unimplemented!("ISC4Occupant::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4Occupant::shutdown")
    }
    fn is_initialized(&self) -> bool {
        unimplemented!("ISC4Occupant::is_initialized")
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unimplemented!("ISC4Occupant::as_property_holder")
    }
    fn get_type(&self) -> u32 {
        self.lg("GetType");
        self.ty
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.lg("GetPosition");
        *out_position = self.pos;
    }
    fn set_position(&self, _vector: &[f32; 3]) {
        unimplemented!("ISC4Occupant::set_position")
    }
    fn get_bounding_box(&self, _out_min: &mut [f32; 3], _out_max: &mut [f32; 3]) {
        unimplemented!("ISC4Occupant::get_bounding_box")
    }
    fn get_bounding_city_cells(&self, _out_rect: &mut GridRect<i32>) {
        unimplemented!("ISC4Occupant::get_bounding_city_cells")
    }
    fn set_removal_flags(&self, _removal_flags: i32) {
        unimplemented!("ISC4Occupant::set_removal_flags")
    }
    fn unset_removal_flags(&self, _removal_flags: i32) {
        unimplemented!("ISC4Occupant::unset_removal_flags")
    }
    fn can_remove(&self, _remove: i32) -> bool {
        unimplemented!("ISC4Occupant::can_remove")
    }
    fn post_occupant_message(&self, _msg_type: u32, _msg_data: u32) {
        unimplemented!("ISC4Occupant::post_occupant_message")
    }
    fn get_highlight(&self) -> i32 {
        unimplemented!("ISC4Occupant::get_highlight")
    }
    fn set_highlight(&self, _highlight: i32, _highlighted: bool) {
        unimplemented!("ISC4Occupant::set_highlight")
    }
    fn set_visibility(&self, _visible: bool, _recursive: bool) {
        unimplemented!("ISC4Occupant::set_visibility")
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unimplemented!("ISC4Occupant::get_placeable_object")
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unimplemented!("ISC4Occupant::get_or_create_placeable_object")
    }
    fn set_placeable_object(&self, _placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        unimplemented!("ISC4Occupant::set_placeable_object")
    }
    fn is_occupant_group(&self, _occupant_group: u32) -> bool {
        unimplemented!("ISC4Occupant::is_occupant_group")
    }
    fn add_occupant_group(&self, _group: u32) {
        unimplemented!("ISC4Occupant::add_occupant_group")
    }
    fn get_occupant_groups(&self, _out_groups: &mut BTreeSet<u32>) -> bool {
        unimplemented!("ISC4Occupant::get_occupant_groups")
    }
    fn get_occupant_manager_b_box(&self, _out_b_box: &mut [u8; 4]) -> bool {
        unimplemented!("ISC4Occupant::get_occupant_manager_b_box")
    }
    fn set_occupant_manager_b_box(&self, _b_box: &[u8; 4]) {
        unimplemented!("ISC4Occupant::set_occupant_manager_b_box")
    }
    fn get_lot_tag(&self, _out_lot_tag: &mut u32) -> bool {
        unimplemented!("ISC4Occupant::get_lot_tag")
    }
    fn set_lot_tag(&self, _lot_tag: u32) {
        unimplemented!("ISC4Occupant::set_lot_tag")
    }
    fn set_flag(&self, _flag_bits: u32) {
        unimplemented!("ISC4Occupant::set_flag")
    }
    fn set_all_flags(&self, _all_flags: u32) {
        unimplemented!("ISC4Occupant::set_all_flags")
    }
    fn clear_flag(&self, _flag_bits: u32) {
        unimplemented!("ISC4Occupant::clear_flag")
    }
    fn is_flag_set(&self, _flag_set: u32) -> bool {
        unimplemented!("ISC4Occupant::is_flag_set")
    }
    fn get_flags(&self) -> u32 {
        unimplemented!("ISC4Occupant::get_flags")
    }
}

impl AutomatonInterface for MOcc {
    fn init(&self) -> bool {
        unimplemented!("ISC4Automaton::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4Automaton::shutdown")
    }
    fn as_occupant_const(&self) -> Option<Rc<dyn OccupantInterface>> {
        unimplemented!("ISC4Automaton::as_occupant_const")
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        unimplemented!("ISC4Automaton::as_occupant")
    }
    fn get_position(&self, _out_position: &mut [f32; 3]) {
        unimplemented!("ISC4Automaton::get_position")
    }
    fn set_position(&self, _position: &[f32; 3]) {
        unimplemented!("ISC4Automaton::set_position")
    }
    fn set_visible(&self, _visible: bool) {
        unimplemented!("ISC4Automaton::set_visible")
    }
    fn set_destination(&self, _destination: &[f32; 3]) {
        unimplemented!("ISC4Automaton::set_destination")
    }
    fn get_destination(&self, _out_destination: &mut [f32; 3]) {
        unimplemented!("ISC4Automaton::get_destination")
    }
    fn get_transform(&self, _out_transform: &mut Transform) -> bool {
        unimplemented!("ISC4Automaton::get_transform")
    }
    fn remove(&self, _immediate: bool) {
        unimplemented!("ISC4Automaton::remove")
    }
    fn set_orientation(&self, _orientation: &[f32; 3]) {
        unimplemented!("ISC4Automaton::set_orientation")
    }
    fn get_orientation(&self, _out_orientation: &mut [f32; 3]) -> bool {
        unimplemented!("ISC4Automaton::get_orientation")
    }
    fn move_to(&self, _first_point: Option<&[f32; 3]>, _second_point: Option<&[f32; 3]>) -> bool {
        unimplemented!("ISC4Automaton::move_to")
    }
    fn get_radius(&self) -> f32 {
        unimplemented!("ISC4Automaton::get_radius")
    }
    fn get_disabled(&self) -> bool {
        unimplemented!("ISC4Automaton::get_disabled")
    }
    fn play_anim(&self, _key: &PersistResourceKey) -> bool {
        unimplemented!("ISC4Automaton::play_anim")
    }
    fn play_anim_by_id(&self, _anim_id: u32) -> bool {
        unimplemented!("ISC4Automaton::play_anim_by_id")
    }
    fn play_anim_by_name(&self, _anim_name: &EngineString) -> bool {
        unimplemented!("ISC4Automaton::play_anim_by_name")
    }
    fn attach_anim(
        &self,
        _key: &PersistResourceKey,
        _play_mode: AnimInfo_ePlayMode,
        _looping: bool,
        _blend_time: f32,
    ) -> bool {
        unimplemented!("ISC4Automaton::attach_anim")
    }
    fn get_call_number(&self) -> u16 {
        unimplemented!("ISC4Automaton::get_call_number")
    }
    fn set_call_number(&self, _call_number: u16) {
        unimplemented!("ISC4Automaton::set_call_number")
    }
    fn set_dispatch_state(&self, _dispatch_state: DispatchManagerDispatchState) {
        unimplemented!("ISC4Automaton::set_dispatch_state")
    }
    fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
        unimplemented!("ISC4Automaton::get_dispatch_state")
    }
    fn get_dispatch_info_id(&self) -> u32 {
        unimplemented!("ISC4Automaton::get_dispatch_info_id")
    }
    fn set_dispatch_info_id(&self, _dispatch_info_id: u32) {
        unimplemented!("ISC4Automaton::set_dispatch_info_id")
    }
    fn return_to_source_occupant(&self) {
        unimplemented!("ISC4Automaton::return_to_source_occupant")
    }
    fn set_automata_flag(&self, automata_flag: u32, enabled: bool) {
        self.lg(&format!("SetAutomataFlag {automata_flag:08x} {}", i32::from(enabled)));
    }
    fn check_automata_flag(&self, flag_id: u32) -> bool {
        self.lg(&format!("CheckAutomataFlag {flag_id:08x}"));
        self.flag
    }
    fn get_opacity(&self) -> f32 {
        unimplemented!("ISC4Automaton::get_opacity")
    }
    fn set_opacity(&self, _opacity: f32, _duration: f32) {
        unimplemented!("ISC4Automaton::set_opacity")
    }
    fn get_current_speed(&self) -> f32 {
        unimplemented!("ISC4Automaton::get_current_speed")
    }
    fn get_default_speed(&self) -> f32 {
        unimplemented!("ISC4Automaton::get_default_speed")
    }
    fn set_speed(&self, _speed: f32, _acceleration: f32) {
        unimplemented!("ISC4Automaton::set_speed")
    }
    fn get_max_speed(&self) -> f32 {
        unimplemented!("ISC4Automaton::get_max_speed")
    }
    fn get_actual_speed(&self) -> f32 {
        unimplemented!("ISC4Automaton::get_actual_speed")
    }
    fn add_callback(&self, _target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>) {
        unimplemented!("ISC4Automaton::add_callback")
    }
    fn remove_callback(&self, _target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>) {
        unimplemented!("ISC4Automaton::remove_callback")
    }
    fn add_reg_effect(&self, _point_name: &EngineString, _effect_name: &EngineString) {
        unimplemented!("ISC4Automaton::add_reg_effect")
    }
    fn find_reg_effect(&self, _name: &EngineString) -> Option<Rc<dyn VisualEffectInterface>> {
        unimplemented!("ISC4Automaton::find_reg_effect")
    }
    fn remove_reg_effect(&self, _name: &EngineString) {
        unimplemented!("ISC4Automaton::remove_reg_effect")
    }
    fn start_named_effects(
        &self,
        _name: &EngineString,
        _transition_type: VisualEffectTransitionType,
        _create: bool,
    ) -> bool {
        unimplemented!("ISC4Automaton::start_named_effects")
    }
    fn stop_named_effects(&self, _name: &EngineString, _transition_type: VisualEffectTransitionType) -> bool {
        unimplemented!("ISC4Automaton::stop_named_effects")
    }
    fn toggle_named_effects(
        &self,
        _name: &EngineString,
        _transition_type: VisualEffectTransitionType,
        _create: bool,
    ) -> bool {
        unimplemented!("ISC4Automaton::toggle_named_effects")
    }
    fn recreate_named_effects(
        &self,
        _name: &EngineString,
        _transition_type: VisualEffectTransitionType,
        _restart: bool,
    ) -> bool {
        unimplemented!("ISC4Automaton::recreate_named_effects")
    }
    fn get_leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
        unimplemented!("ISC4Automaton::get_leader")
    }
    fn set_leader(&self, _leader: Option<&Rc<dyn AutomatonInterface>>) {
        unimplemented!("ISC4Automaton::set_leader")
    }
    fn find_driving_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        unimplemented!("ISC4Automaton::find_driving_automaton")
    }
    fn set_state(
        &self,
        _state: u32,
        _automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
        _time: f32,
        _force: bool,
        _sub_state: u32,
        _variant: u32,
        _behavior: Option<&tBehaviorTemplate>,
    ) -> bool {
        unimplemented!("ISC4Automaton::set_state")
    }
    fn push_state(
        &self,
        _state: u32,
        _automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
        _time: f32,
        _force: bool,
        _sub_state: u32,
        _variant: u32,
        _behavior: Option<&tBehaviorTemplate>,
    ) -> bool {
        unimplemented!("ISC4Automaton::push_state")
    }
    fn pop_state(&self) -> bool {
        unimplemented!("ISC4Automaton::pop_state")
    }
    fn set_behavior(
        &self,
        _behavior_template: Option<&tBehaviorTemplate>,
        _automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        unimplemented!("ISC4Automaton::set_behavior")
    }
    fn push_behavior(
        &self,
        _behavior_template: Option<&tBehaviorTemplate>,
        _automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        unimplemented!("ISC4Automaton::push_behavior")
    }
    fn get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.lg("GetState");
        self.state.clone()
    }
    fn find_state(&self, _state_id: u32) -> Option<Rc<RefCell<tAutomataState>>> {
        unimplemented!("ISC4Automaton::find_state")
    }
    fn prev_state(&self, _state: Option<&tAutomataState>) -> Option<Rc<RefCell<tAutomataState>>> {
        unimplemented!("ISC4Automaton::prev_state")
    }
    fn get_behavior(&self) -> u32 {
        unimplemented!("ISC4Automaton::get_behavior")
    }
    fn handle_player_drive_command(&self, _command: Automaton_ePlayerDriveCommand, _on: bool) -> bool {
        unimplemented!("ISC4Automaton::handle_player_drive_command")
    }
    fn start_sfx(&self, _sfx_id: u32) -> bool {
        unimplemented!("ISC4Automaton::start_sfx")
    }
    fn stop_sfx(&self, _sfx_id: u32) -> bool {
        unimplemented!("ISC4Automaton::stop_sfx")
    }
    fn get_priority(&self) -> u8 {
        unimplemented!("ISC4Automaton::get_priority")
    }
    fn set_priority(&self, _priority: u8) {
        unimplemented!("ISC4Automaton::set_priority")
    }
    fn handle_collision(&self, _automaton: Option<&Rc<dyn AutomatonInterface>>, _position: &Vector3) -> bool {
        unimplemented!("ISC4Automaton::handle_collision")
    }
    fn get_collide_position(&self, _out_position: &mut Vector3) {
        unimplemented!("ISC4Automaton::get_collide_position")
    }
    fn get_automata_group(&self) -> u32 {
        self.lg("GetAutomataGroup");
        self.group
    }
    fn register_in_game_data_registry(&self) {
        unimplemented!("ISC4Automaton::register_in_game_data_registry")
    }
    fn unregister_in_game_data_registry(&self) {
        unimplemented!("ISC4Automaton::unregister_in_game_data_registry")
    }
}

struct MEnv {
    log: Log,
    anim: Option<Rc<Anim>>,
    groups: Vec<Rc<OccupantGroupTemplate>>,
}

impl DispatchViewEnv for MEnv {
    fn view3d_current_view_level(&self) -> i32 {
        unreachable!()
    }
    fn view3d_win(&self) -> Option<Rc<dyn WinInterface>> {
        unreachable!()
    }
    fn project_point_to_viewport_coordinates_2d(&self, _: &mut [f32; 3]) {
        unreachable!()
    }
    fn binding_texture_id(&self, _: &Rc<TextureBindingRef>) -> i32 {
        unreachable!()
    }
    fn get_zoom_and_rotation(&self) -> (i32, i32) {
        self.log.borrow_mut().push("vu.GetZoomAndRotation".into());
        (3, 2)
    }
    fn viewport_units_to_world_units(&self, _: f32) -> f32 {
        unreachable!()
    }
    fn view_utilities_f20_f5c_f64(&self) -> (f32, f32, f32) {
        unreachable!()
    }
    fn load_image_file(&self, _: &EngineString) -> Option<Rc<dyn BufferInterface>> {
        unreachable!()
    }
    fn load_ui_image(&self, _: u32) -> Option<Option<Rc<dyn BufferInterface>>> {
        unreachable!()
    }
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        unreachable!()
    }
    fn call_number_font(&self) -> Rc<dyn CallNumberFont> {
        unreachable!()
    }
    fn animated_model(&self, k: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        self.log.borrow_mut().push(format!(
            "GetAnimatedModelFromResourceKey {:08x} {:08x} {:08x}",
            k.type_id, k.group_id, k.instance_id
        ));
        self.anim.clone().map(|a| a as Rc<dyn ModelInstanceAnimatedInterface>)
    }
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        unreachable!("no model processor with a mesh")
    }
    fn automata_group(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>> {
        self.log.borrow_mut().push(format!("GetAutomataGroup({id})"));
        self.groups.iter().find(|g| g.group_id.get() == id).cloned()
    }
}

struct MDc(Log);
impl DispatchDrawContext for MDc {
    fn overlay_suppressed(&self) -> bool {
        unreachable!()
    }
    fn clear_tex_transform(&self, _: i32) {
        unreachable!()
    }
    fn set_model_transform(&self, _: &Transform) {
        unreachable!()
    }
    fn set_transparency(&self, _: f32) {
        unreachable!()
    }
    fn set_render_state(&self, _: &PackedRenderState) {
        unreachable!()
    }
    fn set_texture(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn draw_prims(&self, _: i32, _: i32, _: u32, _: &[[f32; 5]]) {
        unreachable!()
    }
    fn reset_transparency(&self) {
        unreachable!()
    }
    fn reset_model_view_transform(&self) {
        unreachable!()
    }
    fn f48_slot_25(&self) {
        unreachable!()
    }
    fn f48_slot_24(&self) {
        unreachable!()
    }
    fn draw_model(&self, _m: &Rc<dyn ModelInstanceInterface>, force: bool) -> bool {
        self.0.borrow_mut().push(format!("dc.Draw {}", i32::from(force)));
        true
    }
}

fn occ(log: &Log, auto: bool, is_flagged: bool, state: Option<Rc<RefCell<tAutomataState>>>, group: u32) -> Rc<MOcc> {
    Rc::new_cyclic(|me| MOcc {
        me: me.clone(),
        log: log.clone(),
        ty: 0x1234,
        pos: [10.0, -0.0, 30.0],
        auto,
        flag: is_flagged,
        state,
        group,
    })
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn hex(v: f32) -> String {
    format!("{:08x}", v.to_bits())
}

/// Type 6 without a model (`GetAnimatedModelFromResourceKey` false): flags 0x68 (bit 1 cleared
/// for a non-park occupant), no model, no processor; the entry is still tracked.
#[test]
fn track_occupant_type6_without_model() {
    let log: Log = Rc::default();
    set_dispatch_view_env(Some(Rc::new(MEnv { log: log.clone(), anim: None, groups: vec![] })));
    let view = DispatchVehicleView::new();
    let o = occ(&log, false, false, None, 0);
    let h = view.track_occupant(Some(&(o.clone() as Rc<dyn OccupantInterface>)), 6, 0, None);
    set_dispatch_view_env(None);
    assert_ne!(h, 0);
    let l = take(&log);
    assert_eq!(l[0], "GetAnimatedModelFromResourceKey 5ad0e817 badb57f1 8bb90000");
    assert!(!l.iter().any(|s| s.starts_with("anim.")));
    let m = view.track_infos.borrow();
    let t = m.values().next().unwrap();
    // 0x800: SortIndicatorPriority's top priority (the only entry).
    assert_eq!(t.flags, 0x868);
    assert!(t.animated_model.is_none() && t.model_processor.is_none());
    assert_eq!(t.overlay_size[1], 0.0);
    assert_eq!(view.indicator_count.borrow()[6], 1);
}

/// Type 6 with a model: owner, properties 1, zoom/rotation, the model and the processor, flag
/// 0x200, draw attributes bit 0x10, the absolute height of the world box, frame rate 0.012.
#[test]
fn track_occupant_type6_builds_the_model() {
    let log: Log = Rc::default();
    let anim = Anim::new(&log);
    set_dispatch_view_env(Some(Rc::new(MEnv { log: log.clone(), anim: Some(anim.clone()), groups: vec![] })));
    let view = DispatchVehicleView::new();
    let o = occ(&log, false, false, None, 0);
    view.track_occupant(Some(&(o.clone() as Rc<dyn OccupantInterface>)), 6, 0, None);
    set_dispatch_view_env(None);
    let l = take(&log);
    let want = [
        "GetAnimatedModelFromResourceKey 5ad0e817 badb57f1 8bb90000",
        "anim.AsModelInstance",
        "anim.SetOwner true",
        "anim.SetProperties 1",
        "vu.GetZoomAndRotation",
        "anim.SetZoomAndRotation 3 2",
        "anim.GetDrawAttributes",
        "anim.SetDrawAttributes 00000111 00000000 00000000 00000000 00000000",
        "anim.GetWorldBounds 1 0",
        "anim.SetAutoFrameRate 3c449ba6",
        "occ.GetType",
        "occ.GetType",
        "occ.GetType",
    ];
    assert_eq!(&l[..want.len()], &want[..]);
    let m = view.track_infos.borrow();
    let t = m.values().next().unwrap();
    assert_eq!(t.flags, 0xa68);
    assert!(Rc::ptr_eq(&(t.animated_model.clone().unwrap() as Rc<dyn Any>), &(anim.clone() as Rc<dyn Any>)));
    let mp = t.model_processor.as_ref().expect("cS3DModelProcessor at +0x130");
    // Setting a model that has no 3D mesh-and-material interface (the double has none) drops both the model and mesh pointers; the processor is kept.
    assert!(mp.model.is_none() && mp.mesh.is_none());
    // World box from (1,1,1)-(0,0,0), the double answers y 7 .. 2.5: |2.5 - 7|.
    assert_eq!(t.overlay_size[1], 4.5);
}

fn entry(view: &DispatchVehicleView, o: &Rc<MOcc>, anim: Option<&Rc<Anim>>, flags: u32, alpha: f32) -> TrackKey {
    let t = TrackInfo {
        tracker_type: 6,
        occupant: Some(o.clone() as Rc<dyn OccupantInterface>),
        flags,
        alpha,
        overlay_size: [0.0, 3.0],
        animated_model: anim.map(|a| a.clone() as Rc<dyn ModelInstanceAnimatedInterface>),
        ..Default::default()
    };
    view.track_infos.borrow_mut().insert((6, 0), t);
    (6, 0)
}

/// Without the model nothing is called.
#[test]
fn model_indicator_without_model_does_nothing() {
    let log: Log = Rc::default();
    set_dispatch_view_env(Some(Rc::new(MEnv { log: log.clone(), anim: None, groups: vec![] })));
    let view = DispatchVehicleView::new();
    let o = occ(&log, true, false, None, 0);
    let k = entry(&view, &o, None, 0x268, 1.0);
    view.update_3d_model_indicator(&MDc(log.clone()), k, 0.5);
    set_dispatch_view_env(None);
    assert!(take(&log).is_empty());
}

fn group(id: u32, hit_points: Option<f32>, parent: Option<&Rc<OccupantGroupTemplate>>) -> Rc<OccupantGroupTemplate> {
    let g = OccupantGroupTemplate::new();
    g.group_id.set(id);
    if let Some(hp) = hit_points {
        let mut b = vec![0u8; 148];
        b[0x5c..0x60].copy_from_slice(&hp.to_le_bytes());
        *g.buffer_e8.borrow_mut() = b;
    }
    *g.parent.borrow_mut() = parent.cloned();
    Rc::new(g)
}

fn drive_state(damage: u32) -> Rc<RefCell<tAutomataState>> {
    let s = ::av_automata::automata::AutomataStatePlayerDrive { damage, ..Default::default() };
    Rc::new(RefCell::new(s))
}

/// The damage ratio from the player-drive state over the `HitPoints` of the parent group's
/// params (the child has none), the blended colour, the 7-degree turn above the occupant,
/// opacity, frame update, self-illumination and the draw, in the original's order.
#[test]
fn model_indicator_damage_colour_and_transform() {
    let log: Log = Rc::default();
    let anim = Anim::new(&log);
    {
        let mut x = anim.xf.borrow_mut();
        x.rot.rows = [
            Vector3 { x: 1.0, y: 0.0, z: 0.0 },
            Vector3 { x: 0.0, y: 1.0, z: 0.0 },
            Vector3 { x: 0.0, y: 0.0, z: 1.0 },
        ];
        x.trans_scale = [5.0, 6.0, 7.0, 1.0];
    }
    let parent = group(9, Some(100.0), None);
    let child = group(4, None, Some(&parent));
    set_dispatch_view_env(Some(Rc::new(MEnv { log: log.clone(), anim: None, groups: vec![child, parent] })));
    let view = DispatchVehicleView::new();
    let o = occ(&log, true, false, Some(drive_state(25)), 4);
    let k = entry(&view, &o, Some(&anim), 0x268, 0.5);
    view.update_3d_model_indicator(&MDc(log.clone()), k, 0.25);
    set_dispatch_view_env(None);
    let l = take(&log);
    let d = 0.25f32;
    let rest = 1.0f32 - d;
    let r = 0.12890625f32 * rest + 0.921875f32 * d;
    let g = 0.89453125f32 * rest + 0.0546875f32 * d;
    let b = 0.09765625f32 * rest + 0.05859375f32 * d;
    let c = f32::from_bits(0x3f7e_1781);
    let sn = f32::from_bits(0x3df9_96a3);
    let y = 3.0f32 * 0.5 + (-0.0f32 + 10.0);
    let xf = format!(
        // f0: 1 after GetTransform's operator= (the double copies as the model does), + 3.
        "anim.SetTransform 4 5 {} {} {} {} {} {} {} {} {} {} {} {} {}",
        hex(1.0 * c - 0.0 * sn),
        hex(0.0),
        hex(0.0 * c + 1.0 * sn),
        hex(0.0 * c - 0.0 * sn),
        hex(1.0),
        hex(0.0 * c + 0.0 * sn),
        hex(0.0 * c - 1.0 * sn),
        hex(0.0),
        hex(1.0 * c + 0.0 * sn),
        hex(10.0),
        hex(y),
        hex(30.0),
        hex(1.0)
    );
    let want = vec![
        "anim.AsModelInstance".to_string(),
        "occ.InterfaceLookup a9b40f05".into(),
        "occ.GetState".into(),
        "occ.GetAutomataGroup".into(),
        "GetAutomataGroup(4)".into(),
        "occ.CheckAutomataFlag 08000000".into(),
        "anim.GetDrawAttributes".into(),
        format!("anim.SetDrawAttributes 00000101 {} {} {} 3f800000", hex(r), hex(g), hex(b)),
        "occ.GetPosition".into(),
        "vu.GetZoomAndRotation".into(),
        "anim.SetZoomAndRotation 3 2".into(),
        "anim.GetTransform".into(),
        xf,
        "anim.SetOpacity 1 0.5".into(),
        "anim.DoAutoFrameUpdate 0.25".into(),
        "anim.SetSelfIlluminated 1".into(),
        "dc.Draw 0".into(),
    ];
    assert_eq!(l, want);
}

/// Automata flag 0x8000000: damage 1.0 (the red end of the blend); fully opaque (the opacity
/// value 1.0 is not translucent); without flag 0x200 the colour is left alone.
#[test]
fn model_indicator_flagged_and_uncoloured() {
    let log: Log = Rc::default();
    let anim = Anim::new(&log);
    let g = group(4, Some(100.0), None);
    set_dispatch_view_env(Some(Rc::new(MEnv { log: log.clone(), anim: None, groups: vec![g] })));
    let view = DispatchVehicleView::new();
    let o = occ(&log, true, true, Some(drive_state(25)), 4);
    let k = entry(&view, &o, Some(&anim), 0x268, 1.0);
    view.update_3d_model_indicator(&MDc(log.clone()), k, 0.0);
    let l = take(&log);
    assert!(l.contains(&format!(
        "anim.SetDrawAttributes 00000101 {} {} {} 3f800000",
        hex(0.921875),
        hex(0.0546875),
        hex(0.05859375)
    )));
    assert!(l.contains(&"anim.SetOpacity 0 1".to_string()));
    view.ti(k, |t| t.flags = 0x68);
    view.update_3d_model_indicator(&MDc(log.clone()), k, 0.0);
    set_dispatch_view_env(None);
    let l = take(&log);
    assert!(!l.iter().any(|s| s.contains("DrawAttributes")));
    assert_eq!(l.last().unwrap(), "dc.Draw 0");
}

/// No automaton (QI fails), or an automaton with no group or `HitPoints` 0: damage 0 (the
/// green end); the state is only read when there are params with `HitPoints`.
#[test]
fn model_indicator_zero_damage_paths() {
    let green =
        format!("anim.SetDrawAttributes 00000101 {} {} {} 3f800000", hex(0.12890625), hex(0.89453125), hex(0.09765625));
    for (auto, grp, hp) in [(false, 4, Some(100.0)), (true, 0, Some(100.0)), (true, 4, Some(0.0)), (true, 4, None)] {
        let log: Log = Rc::default();
        let anim = Anim::new(&log);
        let g = group(4, hp, None);
        set_dispatch_view_env(Some(Rc::new(MEnv { log: log.clone(), anim: None, groups: vec![g] })));
        let view = DispatchVehicleView::new();
        let o = occ(&log, auto, false, Some(drive_state(25)), grp);
        let k = entry(&view, &o, Some(&anim), 0x268, 1.0);
        view.update_3d_model_indicator(&MDc(log.clone()), k, 0.0);
        set_dispatch_view_env(None);
        let l = take(&log);
        assert!(l.contains(&green), "{auto} {grp} {hp:?}: {l:?}");
        assert_eq!(l.iter().any(|s| s == "occ.CheckAutomataFlag 08000000"), auto && grp != 0, "{auto} {grp} {hp:?}");
    }
}

struct GFont(Log, Cell<i32>);
impl CallNumberFont for GFont {
    fn get_f78(&self) -> i32 {
        self.0.borrow_mut().push("font.get78".into());
        self.1.get()
    }
    fn set_f80(&self, v: i32) {
        self.0.borrow_mut().push(format!("font.set80 {v}"));
        self.1.set(v);
    }
    fn text_width(&self, t: &str) -> i32 {
        self.0.borrow_mut().push(format!("font.width {t}"));
        40
    }
    fn text_height(&self, t: &str) -> i32 {
        self.0.borrow_mut().push(format!("font.height {t}"));
        12
    }
    fn draw_text(
        &self,
        b: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        t: &str,
        c: u32,
        f: u32,
        offset_x: i32,
        offset_y: i32,
    ) {
        self.0.borrow_mut().push(format!(
            "font.draw {}x{} {x} {y} {t} {c:08x} {f:08x} {offset_x} {offset_y}",
            b.width(),
            b.height()
        ));
    }
}

struct GEnv {
    log: Log,
    font: Rc<GFont>,
    buffer: bool,
}
impl DispatchViewEnv for GEnv {
    fn view3d_current_view_level(&self) -> i32 {
        unreachable!()
    }
    fn view3d_win(&self) -> Option<Rc<dyn WinInterface>> {
        unreachable!()
    }
    fn project_point_to_viewport_coordinates_2d(&self, _: &mut [f32; 3]) {
        unreachable!()
    }
    fn binding_texture_id(&self, _: &Rc<TextureBindingRef>) -> i32 {
        unreachable!()
    }
    fn get_zoom_and_rotation(&self) -> (i32, i32) {
        unreachable!()
    }
    fn viewport_units_to_world_units(&self, _: f32) -> f32 {
        unreachable!()
    }
    fn view_utilities_f20_f5c_f64(&self) -> (f32, f32, f32) {
        unreachable!()
    }
    fn load_image_file(&self, _: &EngineString) -> Option<Rc<dyn BufferInterface>> {
        unreachable!()
    }
    fn load_ui_image(&self, _: u32) -> Option<Option<Rc<dyn BufferInterface>>> {
        unreachable!()
    }
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.log.borrow_mut().push("GS.CreateBuffer".into());
        self.buffer.then(|| graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>)
    }
    fn call_number_font(&self) -> Rc<dyn CallNumberFont> {
        self.log.borrow_mut().push("WCM.font 68963c4c".into());
        self.font.clone()
    }
    fn animated_model(&self, _: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        unreachable!()
    }
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        unreachable!()
    }
    fn automata_group(&self, _: u32) -> Option<Rc<OccupantGroupTemplate>> {
        unreachable!()
    }
}

/// Builds the pylon's call-number texture: the font is taken and set to 3 at the start, measured, a buffer is created, initialised to the square size, filled and drawn into; the font setting is restored at the end. Without a buffer nothing is drawn and the texture id is left unchanged.
#[test]
fn pylon_call_number_graphics() {
    use ::av_lib::pylon_occupant::PylonCallNumberGraphics;
    for buffer in [true, false] {
        let log: Log = Rc::default();
        let font = Rc::new(GFont(log.clone(), Cell::new(7)));
        set_dispatch_view_env(Some(Rc::new(GEnv { log: log.clone(), font: font.clone(), buffer })));
        ctx().set_g_driver(None);
        let g = PylonCallNumberGraphicsImpl::default();
        let old = g.begin();
        assert_eq!(old, 7);
        assert_eq!(g.text_width("12"), 40);
        assert_eq!(g.text_height("12"), 12);
        let mut tex = 5u32;
        g.render(64, "12", &mut tex);
        g.end(old);
        set_dispatch_view_env(None);
        assert_eq!(tex, 5, "no SL::spGDriver: SetupTexture is not reached");
        assert!(g.font.borrow().is_none(), "the font is released in end");
        let mut want = vec![
            "WCM.font 68963c4c",
            "font.get78",
            "font.set80 3",
            "font.width 12",
            "font.height 12",
            "GS.CreateBuffer",
        ];
        if buffer {
            want.push("font.draw 64x64 0 0 12 ff000000 08000000 0 0");
        }
        want.push("font.set80 7");
        assert_eq!(*log.borrow(), want);
    }
}
