//! Stubs of the traits the fakes of `tests/oracle_my_sim_move_in.rs` do not use (generated
//! from the av_iface traits; any call is a test failure).

macro_rules! view_stubs {
    () => {
        fn get_renderer(&self) -> Option<Rc<dyn Render3DInterface>> {
            unreachable!("get_renderer")
        }
        fn get_model_maker(&self) -> Option<Rc<ModelMaker>> {
            unreachable!("get_model_maker")
        }
        fn get_view_manager(&self) -> Option<Rc<dyn ViewManager>> {
            unreachable!("get_view_manager")
        }
        fn process_command(
            &self,
            command_id: u32,
            command_parameters: &dyn CommandParameterSetInterface,
            command_output: &dyn CommandParameterSetInterface,
        ) -> bool {
            unreachable!("process_command")
        }
        fn set_zoom(&self, zoom: i32) -> bool {
            unreachable!("set_zoom")
        }
        fn zoom_in(&self) -> bool {
            unreachable!("zoom_in")
        }
        fn zoom_out(&self) -> bool {
            unreachable!("zoom_out")
        }
        fn set_zoom_limits(&self, min_zoom: i32, max_zoom: i32) -> bool {
            unreachable!("set_zoom_limits")
        }
        fn can_zoom_in(&self) -> bool {
            unreachable!("can_zoom_in")
        }
        fn can_zoom_out(&self) -> bool {
            unreachable!("can_zoom_out")
        }
        fn set_rotation(&self, rotation: i32) -> bool {
            unreachable!("set_rotation")
        }
        fn rotate_left(&self) -> bool {
            unreachable!("rotate_left")
        }
        fn rotate_right(&self) -> bool {
            unreachable!("rotate_right")
        }
        fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> bool {
            unreachable!("set_zoom_and_rotation")
        }
        fn get_current_view_filter_info(&self) -> Option<Rc<ViewFilterInformation>> {
            unreachable!("get_current_view_filter_info")
        }
        fn set_current_view_filter_info(&self, info: Option<&Rc<ViewFilterInformation>>) -> bool {
            unreachable!("set_current_view_filter_info")
        }
        fn get_current_view_level_info(&self, out_view_level_information: &mut ViewLevelInfo) {
            unreachable!("get_current_view_level_info")
        }
        fn set_current_view_level_info(&self, view_level_information: &mut ViewLevelInfo) {
            unreachable!("set_current_view_level_info")
        }
        fn get_current_view_level(&self) -> i32 {
            unreachable!("get_current_view_level")
        }
        fn set_current_view_level(&self, view_level: u32) {
            unreachable!("set_current_view_level")
        }
        fn set_current_view_input_control(
            &self,
            view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
            stack_operation: View3DWin_ViewInputControlStackOperation,
        ) -> bool {
            unreachable!("set_current_view_input_control")
        }
        fn remove_all_view_input_controls(&self, keep_persistent: bool) -> bool {
            unreachable!("remove_all_view_input_controls")
        }
        fn add_persistent_view_input_control(
            &self,
            view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
        ) -> bool {
            unreachable!("add_persistent_view_input_control")
        }
        fn remove_persistent_view_input_control(
            &self,
            view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
        ) -> bool {
            unreachable!("remove_persistent_view_input_control")
        }
        fn remove_all_persistent_view_input_controls(&self) -> bool {
            unreachable!("remove_all_persistent_view_input_controls")
        }
        fn get_key_accelerator(&self) -> Option<Rc<dyn WinKeyAcceleratorInterface>> {
            unreachable!("get_key_accelerator")
        }
        fn set_key_accelerator(&self, accelerator: Option<&Rc<dyn WinKeyAcceleratorInterface>>) {
            unreachable!("set_key_accelerator")
        }
        fn set_scrolling(&self, enabled: bool, angle: f32, speed: f32) {
            unreachable!("set_scrolling")
        }
        fn scroll_stop(&self) -> bool {
            unreachable!("scroll_stop")
        }
        fn kill_keyboard_scrolling(&self) {
            unreachable!("kill_keyboard_scrolling")
        }
        fn pick_terrain(&self, x: i32, y: i32, out_hit_point: &mut [f32; 3], terrain_only: bool) -> bool {
            unreachable!("pick_terrain")
        }
        fn display_terrain_pick_debug_string(&self, x: i32, y: i32) {
            unreachable!("display_terrain_pick_debug_string")
        }
        fn get_terrain_query_enabled(&self) -> bool {
            unreachable!("get_terrain_query_enabled")
        }
        fn set_cursor_text(
            &self,
            x: u32,
            y: u32,
            string: Option<&EngineString>,
            string_2: Option<&EngineString>,
            cursor_text_icon: View3DWin_CursorTextIcon,
        ) {
            unreachable!("set_cursor_text")
        }
        fn clear_cursor_text(&self, cursor_text_id: u32) {
            unreachable!("clear_cursor_text")
        }
        fn set_cost_indicator(&self, cost: u32) {
            unreachable!("set_cost_indicator")
        }
        fn set_cost_indicator_with_cost(&self, cost: u32, pending_cost: u32) {
            unreachable!("set_cost_indicator_with_cost")
        }
        fn clear_cost_indicator(&self, clear_pending: bool) {
            unreachable!("clear_cost_indicator")
        }
        fn set_error_report_string(&self, report: &str) {
            unreachable!("set_error_report_string")
        }
        fn get_global_effect_trigger_state(&self, global_effect_id: u32) -> bool {
            unreachable!("get_global_effect_trigger_state")
        }
        fn assert_global_effect_trigger(&self, global_effect_id: u32) {
            unreachable!("assert_global_effect_trigger")
        }
        fn retract_global_effect_trigger(&self, global_effect_id: u32) {
            unreachable!("retract_global_effect_trigger")
        }
        fn get_coverage_helper(&self) -> Option<Rc<CoverageRadiusEffectHelper>> {
            unreachable!("get_coverage_helper")
        }
        fn set_cursor_text_position3_d(&self, position: &Vector3) {
            unreachable!("set_cursor_text_position3_d")
        }
        fn get_last_selected_building(&self) -> i32 {
            unreachable!("get_last_selected_building")
        }
        fn get_last_selected_lot(&self) -> i32 {
            unreachable!("get_last_selected_lot")
        }
        fn set_last_selected_building(&self, building_id: u32) {
            unreachable!("set_last_selected_building")
        }
        fn set_last_selected_lot(&self, lot_id: u32) {
            unreachable!("set_last_selected_lot")
        }
        fn minimize_ui(&self, hidden: bool) -> bool {
            unreachable!("minimize_ui")
        }
        fn show_mission_status_panel(&self, mission_id: u32) {
            unreachable!("show_mission_status_panel")
        }
        fn hide_mission_status_panel(&self) {
            unreachable!("hide_mission_status_panel")
        }
        fn update_mission_status_panel(&self) {
            unreachable!("update_mission_status_panel")
        }
        fn close_secondary_menu(&self) {
            unreachable!("close_secondary_menu")
        }
        fn close_tertiary_menu(&self) {
            unreachable!("close_tertiary_menu")
        }
    };
}
macro_rules! occ_stubs {
    () => {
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
        fn get_position(&self, out_position: &mut [f32; 3]) {
            unreachable!("get_position")
        }
        fn set_position(&self, position: &[f32; 3]) {
            unreachable!("set_position")
        }
        fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
            unreachable!("get_bounding_box")
        }
        fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
            unreachable!("get_bounding_city_cells")
        }
        fn set_removal_flags(&self, flags: i32) {
            unreachable!("set_removal_flags")
        }
        fn unset_removal_flags(&self, flags: i32) {
            unreachable!("unset_removal_flags")
        }
        fn can_remove(&self, flags: i32) -> bool {
            unreachable!("can_remove")
        }
        fn post_occupant_message(&self, msg_id: u32, event_param: u32) {
            unreachable!("post_occupant_message")
        }
        fn set_visibility(&self, visible: bool, enabled: bool) {
            unreachable!("set_visibility")
        }
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
            unreachable!("get_placeable_object")
        }
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
            unreachable!("get_or_create_placeable_object")
        }
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
            unreachable!("set_placeable_object")
        }
        fn is_occupant_group(&self, group: u32) -> bool {
            unreachable!("is_occupant_group")
        }
        fn add_occupant_group(&self, group_id: u32) {
            unreachable!("add_occupant_group")
        }
        fn get_occupant_groups(&self, out_groups: &mut BTreeSet<u32>) -> bool {
            unreachable!("get_occupant_groups")
        }
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool {
            unreachable!("get_occupant_manager_b_box")
        }
        fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]) {
            unreachable!("set_occupant_manager_b_box")
        }
        fn get_lot_tag(&self, out_tag: &mut u32) -> bool {
            unreachable!("get_lot_tag")
        }
        fn set_lot_tag(&self, tag: u32) {
            unreachable!("set_lot_tag")
        }
        fn set_flag(&self, mask: u32) {
            unreachable!("set_flag")
        }
        fn set_all_flags(&self, flags: u32) {
            unreachable!("set_all_flags")
        }
        fn clear_flag(&self, flag_bit: u32) {
            unreachable!("clear_flag")
        }
        fn is_flag_set(&self, flag_bit: u32) -> bool {
            unreachable!("is_flag_set")
        }
        fn get_flags(&self) -> u32 {
            unreachable!("get_flags")
        }
    };
}
macro_rules! bld_stubs {
    () => {
        fn get_building_type(&self) -> i32 {
            unreachable!("get_building_type")
        }
        fn set_building_type(&self, building_type: u32) {
            unreachable!("set_building_type")
        }
        fn get_building_age(&self) -> i32 {
            unreachable!("get_building_age")
        }
        fn set_building_age(&self, age: i32) {
            unreachable!("set_building_age")
        }
        fn set_bounding_box(&self, min_corner: &[f32; 3], max_corner: &[f32; 3]) {
            unreachable!("set_bounding_box")
        }
        fn set_completion_percent(&self, percent: &Percentage) {
            unreachable!("set_completion_percent")
        }
        fn get_building_name(&self) -> EngineString {
            unreachable!("get_building_name")
        }
        fn get_exemplar_name(&self) -> EngineString {
            unreachable!("get_exemplar_name")
        }
        fn get_orientation(&self) -> i32 {
            unreachable!("get_orientation")
        }
        fn set_orientation(&self, orientation: i32) -> bool {
            unreachable!("set_orientation")
        }
        fn is_lit(&self) -> bool {
            unreachable!("is_lit")
        }
        fn set_lit(&self, on: bool) {
            unreachable!("set_lit")
        }
        fn set_name(&self, name: &mut EngineString) {
            unreachable!("set_name")
        }
        fn get_name(&self, out_name: &mut EngineString) -> bool {
            unreachable!("get_name")
        }
    };
}
macro_rules! agent_stubs {
    () => {
        fn init(&self) -> bool {
            unreachable!("init")
        }
        fn shutdown(&self) -> bool {
            unreachable!("shutdown")
        }
        fn get_active_my_sims(&self, out_sims: &mut Vec<Rc<dyn MySimInterface>>) -> bool {
            unreachable!("get_active_my_sims")
        }
        fn move_in(
            &self,
            out_name: &mut EngineString,
            is_new: bool,
            age: u8,
            out_address: &mut EngineString,
            household_id: u32,
            out_reason: &mut EngineString,
            building_type: u8,
        ) {
            unreachable!("move_in")
        }
        fn track_location(&self, sim: Option<&Rc<dyn MySimInterface>>) {
            unreachable!("track_location")
        }
        fn hide_location(&self) {
            unreachable!("hide_location")
        }
        fn cancel_move_in(&self) {
            unreachable!("cancel_move_in")
        }
        fn set_active_ui_panel_sim(&self, sim_id: i32) {
            unreachable!("set_active_ui_panel_sim")
        }
        fn get_active_ui_panel_sim(&self, out_sim_id: &mut i32) -> Option<Rc<dyn MySimInterface>> {
            unreachable!("get_active_ui_panel_sim")
        }
    };
}
macro_rules! sim_stubs {
    () => {
        fn as_advisor(&self) -> Option<Rc<dyn AdvisorInterface>> {
            unreachable!("as_advisor")
        }
        fn move_in(
            &self,
            building_type: u8,
            out_name: &mut EngineString,
            is_new: bool,
            age: u8,
            out_address: &mut EngineString,
            household_id: u32,
            out_reason: &mut EngineString,
        ) {
            unreachable!("move_in")
        }
        fn find_new_residence(&self) -> bool {
            unreachable!("find_new_residence")
        }
        fn change_residence(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
            unreachable!("change_residence")
        }
        fn change_job(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
            unreachable!("change_job")
        }
        fn delete_from_game(&self) -> bool {
            unreachable!("delete_from_game")
        }
        fn get_slot(&self) -> i32 {
            unreachable!("get_slot")
        }
        fn get_residence(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
            unreachable!("get_residence")
        }
        fn get_job(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
            unreachable!("get_job")
        }
        fn get_location(&self, out_location: &mut [f32; 3]) -> bool {
            unreachable!("get_location")
        }
        fn get_vehicle_key(&self) -> PersistResourceKey {
            unreachable!("get_vehicle_key")
        }
        fn get_sign(&self) -> i32 {
            unreachable!("get_sign")
        }
        fn get_age(&self) -> i32 {
            unreachable!("get_age")
        }
        fn is_male(&self) -> bool {
            unreachable!("is_male")
        }
        fn get_wealth(&self) -> i32 {
            unreachable!("get_wealth")
        }
        fn is_active(&self) -> bool {
            unreachable!("is_active")
        }
        fn get_bio(&self) -> EngineString {
            unreachable!("get_bio")
        }
        fn get_bitmap_id(&self) -> i32 {
            unreachable!("get_bitmap_id")
        }
        fn get_bitmap_file(&self) -> EngineString {
            unreachable!("get_bitmap_file")
        }
        fn get_bitmap_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
            unreachable!("get_bitmap_buffer")
        }
        fn get_home_name(&self) -> EngineString {
            unreachable!("get_home_name")
        }
        fn get_job_name(&self) -> EngineString {
            unreachable!("get_job_name")
        }
        fn get_job_title(&self) -> EngineString {
            unreachable!("get_job_title")
        }
        fn get_eq_as_text(&self, out_string: &mut EngineString) -> bool {
            unreachable!("get_eq_as_text")
        }
        fn get_hq_as_text(&self, out_string: &mut EngineString) -> bool {
            unreachable!("get_hq_as_text")
        }
        fn find(&self) {
            unreachable!("find")
        }
        fn show_residence(&self) {
            unreachable!("show_residence")
        }
        fn hide_residence(&self) {
            unreachable!("hide_residence")
        }
        fn show_location(&self) {
            unreachable!("show_location")
        }
        fn hide_location(&self) -> bool {
            unreachable!("hide_location")
        }
        fn set_pylon_visibility(&self, pylon_visibility: bool) {
            unreachable!("set_pylon_visibility")
        }
        fn update_residence(&self) {
            unreachable!("update_residence")
        }
        fn leave_for_work(&self) {
            unreachable!("leave_for_work")
        }
        fn return_home(&self) {
            unreachable!("return_home")
        }
        fn announce_move_in(&self) {
            unreachable!("announce_move_in")
        }
        fn do_script_command(&self, value: i32) {
            unreachable!("do_script_command")
        }
        fn do_building_added(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
            unreachable!("do_building_added")
        }
        fn do_building_changed(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) {
            unreachable!("do_building_changed")
        }
        fn do_building_removed(
            &self,
            building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
            disaster_type: u32,
        ) {
            unreachable!("do_building_removed")
        }
        fn do_fire_added(&self, x: f32, z: f32) {
            unreachable!("do_fire_added")
        }
        fn do_pipe_burst(&self, x: f32, z: f32) {
            unreachable!("do_pipe_burst")
        }
        fn do_tornado(&self, x: f32, z: f32) {
            unreachable!("do_tornado")
        }
        fn do_disaster(&self, disaster_type: u32, x: i32, z: i32) {
            unreachable!("do_disaster")
        }
        fn do_neighbor_connection_removed(&self, x: i32, z: i32) {
            unreachable!("do_neighbor_connection_removed")
        }
        fn distance_to_closest(&self, id: u32) -> i32 {
            unreachable!("distance_to_closest")
        }
        fn distance_to_closest_special(&self, id: u32) -> u32 {
            unreachable!("distance_to_closest_special")
        }
        fn local_school_grade(&self, id: u32) -> f32 {
            unreachable!("local_school_grade")
        }
        fn local_hospital_grade(&self, id: u32) -> f32 {
            unreachable!("local_hospital_grade")
        }
        fn play_night_sound(&self) {
            unreachable!("play_night_sound")
        }
        fn get_current_screen_location_xy(&self, out_x: &mut i32, out_y: &mut i32) -> bool {
            unreachable!("get_current_screen_location_xy")
        }
        fn get_job_title_for_building(
            &self,
            building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
            out_string: &mut EngineString,
        ) {
            unreachable!("get_job_title_for_building")
        }
        fn request_to_play_sound(&self) -> bool {
            unreachable!("request_to_play_sound")
        }
        fn set_car(&self, res_exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
            unreachable!("set_car")
        }
        fn set_pedestrian(&self, res_exemplar: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
            unreachable!("set_pedestrian")
        }
        fn get_model_button_bitmap_id(&self, include_flag: bool) -> i32 {
            unreachable!("get_model_button_bitmap_id")
        }
        fn get_next_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
            unreachable!("get_next_balloon_advice")
        }
        fn get_next_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
            unreachable!("get_next_balloon_event_advice")
        }
        fn get_current_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
            unreachable!("get_current_balloon_advice")
        }
        fn get_current_balloon_event_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
            unreachable!("get_current_balloon_event_advice")
        }
        fn can_u_drive_it(&self) -> bool {
            unreachable!("can_u_drive_it")
        }
        fn enter_u_drive_it(&self) -> bool {
            unreachable!("enter_u_drive_it")
        }
        fn exit_u_drive_it(&self) -> bool {
            unreachable!("exit_u_drive_it")
        }
        fn create_dispatch_tool(&self) -> bool {
            unreachable!("create_dispatch_tool")
        }
        fn activate_lua_context(&self) -> bool {
            unreachable!("activate_lua_context")
        }
    };
}
macro_rules! wrap_stubs {
    () => {
        fn init(&self) -> bool {
            unreachable!("init")
        }
        fn shutdown(&self) -> bool {
            unreachable!("shutdown")
        }
        fn get_id(&self) -> u32 {
            unreachable!("get_id")
        }
        fn set_id(&self, new_id: u32) {
            unreachable!("set_id")
        }
        fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
            unreachable!("get_cursor")
        }
        fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
            unreachable!("set_cursor")
        }
        fn set_cursor_by_id(&self, cursor_id: u32) {
            unreachable!("set_cursor_by_id")
        }
        fn set_window(&self, window: Option<&Rc<dyn WinInterface>>) {
            unreachable!("set_window")
        }
        fn is_self_scrolling_view(&self) -> bool {
            unreachable!("is_self_scrolling_view")
        }
        fn should_stack(&self) -> bool {
            unreachable!("should_stack")
        }
        fn on_character(&self, character: i8) -> bool {
            unreachable!("on_character")
        }
        fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
            unreachable!("on_key_down")
        }
        fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
            unreachable!("on_key_up")
        }
        fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
            unreachable!("on_mouse_down_l")
        }
        fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
            unreachable!("on_mouse_down_r")
        }
        fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
            unreachable!("on_mouse_up_l")
        }
        fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
            unreachable!("on_mouse_up_r")
        }
        fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
            unreachable!("on_mouse_move")
        }
        fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
            unreachable!("on_mouse_wheel")
        }
        fn on_mouse_exit(&self) -> bool {
            unreachable!("on_mouse_exit")
        }
        fn activate(&self) {
            unreachable!("activate")
        }
        fn deactivate(&self) {
            unreachable!("deactivate")
        }
        fn am_capturing(&self) -> bool {
            unreachable!("am_capturing")
        }
    };
}
