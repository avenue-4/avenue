//! Walks every controller (table order, then list order) and runs the per-controller view-changed handler, which sets flag 4 from a frustum test of the position and box corners (flag 512 counts as visible).
//! The services are fetched once per loop ([`ViewChangedEnv`]); these tests check that the loop leaves the same flag 4 on every controller as the per-controller path.
use super::*;
use av_iface::app::ViewUtilityStatics;
use av_iface::prelude::ctx;

/// A terrain whose altitude is 5 everywhere.
struct Terrain;
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        5.0
    }
}
impl FakeTerrainInterface for Terrain {}

/// A 1024 x 1024 city where every location is in bounds.
struct City(Rc<dyn TerrainInterface>);
impl Object for City {}
impl FakeCityInterface for City {
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        true
    }
    fn size_x(&self) -> f32 {
        1024.0
    }
    fn size_z(&self) -> f32 {
        1024.0
    }
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        Some(self.0.clone())
    }
}

/// A frustum that holds the points with x < 50 (the real one is the view's; this only has to
/// tell some controllers from others).
struct HalfFrustum;
impl ViewUtilityStatics for HalfFrustum {
    fn viewport_units_to_world_units(&self, u: f32) -> f32 {
        u
    }
    fn get_zoom_and_rotation(&self, _: &mut i32, _: &mut i32) {}
    fn get_visible_edges(&self, _: &mut i32, _: &mut i32) {}
    fn get_camera_view_angles(&self, _: &mut f32, _: &mut f32, _: &mut f32) {}
    fn project_point_to_view_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_from_view_coordinates_to_viewport_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_to_viewport_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_to_viewport_coordinates_2d(&self, _: &mut [f32; 3]) {}
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, _: &mut [f32; 3]) {}
    fn get_view_frustum_bounding_box(&self, _: &mut [f32; 3], _: &mut [f32; 3]) {}
    fn is_bounding_box_in_view_frustum(&self, _: &[f32; 3], _: &[f32; 3]) -> bool {
        false
    }
    fn is_point_in_view_frustum(&self, p: &[f32; 3]) -> bool {
        p[0] < 50.0
    }
    fn viewport_position_to_ray(&self, _: i32, _: i32, _: &mut [f32; 3], _: &mut [f32; 3]) -> bool {
        false
    }
    fn get_viewport_point_intersection_with_ground_plane(&self, _: i32, _: i32, _: &mut [f32; 3]) -> bool {
        false
    }
    fn triangle_pick(&self, _: &mut PickContext, _: &[f32; 3], _: &[f32; 3], _: &[f32; 3]) -> bool {
        false
    }
    fn model_pick(
        &self,
        _: &mut PickContext,
        _: Option<&Rc<dyn ModelInstanceInterface>>,
        _: Option<&Rc<dyn MeshAndMaterialInterface>>,
    ) -> bool {
        false
    }
    fn transform_bounding_box(&self, _: &Transform, _: &mut BoundingBox) {}
    fn get_object_y_rotation_angle(&self, _: i32) -> f32 {
        0.0
    }
    fn get_yaw_angle_2d(&self, _: f32, _: f32) -> f32 {
        0.0
    }
    fn get_vector_for_edge(&self, _: &mut [f32; 3], _: i32) {}
}

const VISIBLE: AutomataControllerControllerFlag = AutomataControllerControllerFlag(4);
const ALWAYS: AutomataControllerControllerFlag = AutomataControllerControllerFlag(512);

fn world() {
    let terrain: Rc<dyn TerrainInterface> = Rc::new(Terrain);
    ctx().set_city(Some(Rc::new(City(terrain.clone())) as Rc<dyn CityInterface>));
    ctx().set_terrain(Some(terrain));
    ctx().set_view_utility_statics(Some(Rc::new(HalfFrustum) as Rc<dyn ViewUtilityStatics>));
}

fn done() {
    ctx().set_city(None);
    ctx().set_terrain(None);
    ctx().set_view_utility_statics(None);
}

/// Attractors at x = 0, 30, ..., 270 over 4 occupant keys; every third one carries flag 512.
fn populate(m: &AutomataControllerManager) -> Vec<Rc<AutomataAttractor>> {
    let mut all = Vec::new();
    let mut table = m.controllers.borrow_mut();
    for i in 0..10usize {
        let at = AutomataAttractor::new();
        at.base.put_position([i.to_f32_lossy() * 30.0, 1.0, 40.0]);
        at.base.set_flag(ALWAYS, i % 3 == 2);
        let k = i % 4;
        if table.get(&k).is_none() {
            table.insert(k, OccupantControllers { occupant: None, controllers: Vec::new() });
        }
        table.get_mut(&k).unwrap().controllers.push(at.clone() as Rc<dyn AutomataControllerInterface>);
        all.push(at);
    }
    all
}

#[test]
fn hoisted_loop_sets_the_same_flags_as_per_controller_calls() {
    world();
    let m = AutomataControllerManager::new();
    let all = populate(&m);
    // The per-controller path (no loop env): the reference flags.
    for at in &all {
        at.base.set_flag(VISIBLE, false);
        assert!(at.handle_view_changed());
    }
    let expected: Vec<bool> = all.iter().map(|a| a.base.check_flag(VISIBLE)).collect();
    assert!(expected.iter().any(|v| *v) && expected.iter().any(|v| !*v), "both outcomes covered");
    // The manager loop, from the opposite starting flags, twice (the scratch buffer is reused).
    for _ in 0..2 {
        for (at, e) in all.iter().zip(&expected) {
            at.base.set_flag(VISIBLE, !e);
        }
        m.handle_view_changed();
        let got: Vec<bool> = all.iter().map(|a| a.base.check_flag(VISIBLE)).collect();
        assert_eq!(got, expected);
    }
    VIEW_CHANGED_ENV.with(|e| assert!(e.borrow().is_none(), "the loop env is gone after the loop"));
    done();
}

#[test]
fn without_terrain_the_loop_leaves_the_flags() {
    world();
    ctx().set_terrain(None);
    let m = AutomataControllerManager::new();
    let all = populate(&m);
    for at in &all {
        at.base.set_flag(VISIBLE, true);
    }
    m.handle_view_changed();
    assert!(all.iter().all(|a| a.base.check_flag(VISIBLE)), " returns before SetFlag");
    done();
}

/// Behaviour: a live view-change pass handed to later slices still reaches every controller once
/// and leaves the manager idle.
/// Why: spreading a 25k-controller pass over frames must not skip the tail or restart forever.
#[test]
fn sliced_pass_reaches_every_controller_and_ends() {
    world();
    let m = AutomataControllerManager::new();
    let all = populate(&m);
    let reference: Vec<bool> = {
        for at in &all {
            at.base.set_flag(VISIBLE, false);
            at.handle_view_changed();
        }
        all.iter().map(|a| a.base.check_flag(VISIBLE)).collect()
    };
    for (at, e) in all.iter().zip(&reference) {
        at.base.set_flag(VISIBLE, !e);
    }
    m.put_view_pass_gen(m.rd(|s| s.view_pass_gen) + 1);
    {
        let mut list = Vec::new();
        for v in m.controllers.borrow().values() {
            list.extend(v.controllers.iter().cloned());
        }
        *m.view_scratch.borrow_mut() = list;
    }
    m.put_view_cursor(0);
    m.put_view_pass_active(true);
    for _ in 0..4 {
        m.continue_view_pass(std::time::Duration::ZERO);
    }
    assert!(!m.rd(|s| s.view_pass_active));
    let got: Vec<bool> = all.iter().map(|a| a.base.check_flag(VISIBLE)).collect();
    assert_eq!(got, reference);
    done();
}

/// Behaviour: in vanilla mode the view-change pass runs whole and at once, as the original does, and starts no time-sliced pass.
/// Why: `--vanilla` must not spread the pass over frames.
#[test]
fn vanilla_view_pass_is_unsliced() {
    world();
    let m = AutomataControllerManager::new();
    let all = populate(&m);
    for at in &all {
        at.base.set_flag(VISIBLE, false);
        at.handle_view_changed();
    }
    let expected: Vec<bool> = all.iter().map(|a| a.base.check_flag(VISIBLE)).collect();
    for (at, e) in all.iter().zip(&expected) {
        at.base.set_flag(VISIBLE, !e);
    }
    let gen_before = m.rd(|s| s.view_pass_gen);
    let _v = framework::vanilla::force_vanilla(true);
    m.handle_view_changed();
    assert_eq!(m.rd(|s| s.view_pass_gen), gen_before, "no sliced pass was started");
    assert!(!m.rd(|s| s.view_pass_active));
    let got: Vec<bool> = all.iter().map(|a| a.base.check_flag(VISIBLE)).collect();
    assert_eq!(got, expected);
    done();
}
