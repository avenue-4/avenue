//! The viewport clear and the background ground tiles with the `endless_horizon` mod on: both must be the original's.
//! The clear colour is always the one the renderer stores, and outside the city the background picture is tiled over
//! the ground as in the original, so the mod never leaves a black or fog-coloured border around the city.
use super::*;
use graphic::wgpu_driver::NullDriver;
use graphic::wgpu_driver::gdriver::argb_from_floats;

/// The stored viewport clear colour the tests set (a dark slate blue, unlike any fog or sky colour).
const STORED: [f32; 4] = [0.1, 0.2, 0.3, 1.0];
/// The texture id of the background picture.
const BACKGROUND: u32 = 77;

/// One `DrawPrims` call: primitive, vertex format, count and the vertex bytes.
type Prims = (u32, u32, u32, Vec<u8>);

/// A draw context that records every `DrawPrims` call and the textures set; the other calls do nothing.
#[derive(Default)]
struct RecordingContext {
    prims: RefCell<Vec<Prims>>,
    textures: RefCell<Vec<u32>>,
}

impl RenderDrawContext for RecordingContext {
    fn zoom(&self) -> i32 {
        1
    }
    fn set_highlight_color(&self, _: u32, _: &[f32; 4]) {}
    fn set_lighting(&self, _: bool) {}
    fn set_camera(&self, _: Option<&Rc<dyn RenderCamera>>) {}
    fn set_model_view_transform_changed(&self) {}
    fn enable_color_mask_flag(&self, _: bool) {}
    fn enable_depth_mask_flag(&self, _: bool) {}
    fn enable_depth_test_flag(&self, _: bool) {}
    fn enable_texture_state_flag(&self, _: bool, _: i32) {}
    fn set_depth_func(&self, _: i32) {}
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[u8]) {
        self.prims.borrow_mut().push((prim, format, count, vertices.to_vec()));
    }
    fn set_texture(&self, texture: u32, _: i32) {
        self.textures.borrow_mut().push(texture);
    }
    fn set_view_update_reason(&self, _: i32) {}
    fn set_zoom_and_rotation_fields(&self, _: i32, _: i32) {}
    fn set_draw_phase(&self, _: i32) {}
    fn pass(&self) -> u32 {
        0
    }
    fn set_pass(&self, _: u32) {}
    fn set_default_render_state_unilaterally(&self) {}
    fn set_fog(&self, _: bool, _: Option<&[f32; 4]>, _: f32, _: f32) {}
    fn get_lighting(&self) -> bool {
        true
    }
    fn enable_blend_state_flag(&self, _: bool) {}
    fn enable_alpha_test_flag(&self, _: bool) {}
    fn set_tex_env_mode(&self, _: i32, _: i32) {}
    fn set_tex_filtering(&self, _: i32, _: i32, _: i32) {}
    fn set_tex_wrap_modes(&self, _: i32, _: i32, _: i32) {}
    fn set_depth_offset(&self, _: i32) {}
    fn set_terrain(&self, _: Option<Rc<dyn TerrainInterface>>, _: Option<Rc<dyn TerrainViewInterface>>) {}
    fn draw_model(&self, _: &Rc<dyn ModelInstanceInterface>, _: bool) -> i32 {
        0
    }
    fn update_view_object(&self, _: &Rc<dyn ViewObject3DInterface>) {}
}

/// A 1 km city seen from a camera whose draw frustum reaches 512 m past each of its edges.
struct ViewOverTheEdge {
    /// Whether the draw frustum is a sub-rectangle of the viewport.
    subrect: bool,
}

impl RenderViewUtilities for ViewOverTheEdge {
    fn ray_intersects_ground_plane(&self, _: &[f32; 3], _: &[f32; 3], _: &mut [f32; 3]) -> bool {
        false
    }
    fn view_center_xz(&self) -> (f32, f32) {
        (512.0, 512.0)
    }
    fn rotation(&self) -> i32 {
        0
    }
    fn project_point_to_fixed_view_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_bounding_box_to_viewport_rectangle(
        &self,
        _: &[f32; 3],
        _: &[f32; 3],
        _: &mut [i32; 2],
        _: &mut [i32; 2],
    ) {
    }
    fn build_draw_frustum_data_from_viewport_rect(&self, _: &[i32; 2], _: &[i32; 2]) {}
    fn project_point_from_viewport_coordinates_to_fixed_view_coordinates(&self, _: &mut [f32; 3]) {}
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_to_viewport_z(&self, _: &[f32; 3]) -> f32 {
        0.0
    }
    fn viewport_size(&self) -> [i32; 2] {
        [64, 48]
    }
    fn draw_frustum_viewport_rect(&self) -> [i32; 4] {
        [8, 8, 56, 40]
    }
    fn set_city_size(&self, _: f32, _: f32) {}
    fn zoom(&self) -> i32 {
        1
    }
    fn visible_terrain_metrics(&self) -> [f32; 8] {
        [0.0; 8]
    }
    fn set_visible_terrain_metrics(&self, _: [f32; 8]) {}
    fn project_point_to_viewport_coordinates(&self, _: &mut [f32; 3]) {}
    fn clip_world_position_to_city_position(&self, _: &mut [f32; 3]) {}
    fn is_ready(&self) -> bool {
        true
    }
    fn draw_frustum_is_subrect(&self) -> bool {
        self.subrect
    }
    fn draw_frustum_ground_plane_positions(&self) -> [[f32; 2]; 4] {
        [[-512.0, -512.0], [1536.0, -512.0], [-512.0, 1536.0], [1536.0, 1536.0]]
    }
    fn ground_plane_visible_area_rectangle(&self) -> ([f32; 3], [f32; 3]) {
        ([-512.0, 0.0, -512.0], [1536.0, 0.0, 1536.0])
    }
    /// Puts every ground point in the middle row of the viewport, so the sky and foreground bands are drawn.
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        p[0] = 32.0;
        p[1] = 24.0;
    }
    /// Corners 2 and 3 differ by a ray pointing down and forward, so the ground is crossed.
    fn view_frustum_corner(&self, i: usize) -> [f32; 3] {
        match i {
            2 => [512.0, 800.0, 612.0],
            3 => [512.0, 700.0, 662.0],
            _ => [512.0, 600.0, 712.0],
        }
    }
}

/// Render options that leave the lighting on around the background.
struct LitOptions;

impl RenderOptions for LitOptions {
    fn clip_rect_enabled(&self) -> bool {
        false
    }
    fn backing_store_zoom_limits(&self) -> [i32; 3] {
        [5; 3]
    }
    fn backing_store_max_zoom(&self) -> i32 {
        5
    }
    fn f7d0(&self) -> bool {
        false
    }
    fn f450(&self) -> bool {
        false
    }
    fn f750(&self) -> bool {
        false
    }
}

/// A renderer over the recording context, the given view and a null-sink driver installed as the graphics driver,
/// with the horizon forced on in a live run. The driver is removed when the returned guard drops.
struct Scene {
    render: Rc<Render3D>,
    context: Rc<RecordingContext>,
    driver: Rc<NullDriver>,
    _live: framework::clock::ThreadDeterministic,
    _on: crate::test_support::PublishedRules,
}

impl Drop for Scene {
    fn drop(&mut self) {
        with_driver_statics(|s| s.g_driver = None);
    }
}

fn scene(view: ViewOverTheEdge, background_picture: bool) -> Scene {
    let live = framework::clock::deterministic_on_this_thread(false);
    let on = crate::test_support::horizon_on();
    assert!(crate::horizon_rules::active());
    let driver = NullDriver::new_null_ready(64, 48);
    with_driver_statics(|s| s.g_driver = Some(driver.clone() as Rc<dyn GDriverInterface>));
    let render = Render3D::new_zeroed();
    let context = Rc::new(RecordingContext::default());
    *render.draw_context.borrow_mut() = Some(context.clone() as Rc<dyn RenderDrawContext>);
    *render.view_utilities.borrow_mut() = Some(Rc::new(view) as Rc<dyn RenderViewUtilities>);
    *render.options.borrow_mut() = Some(Rc::new(LitOptions) as Rc<dyn RenderOptions>);
    render.st.wr(|s| {
        s.camera_view = 2;
        s.background_picture_enabled = background_picture;
        s.background_texture = BACKGROUND;
        s.background_flag = true;
        s.city_size = [1024.0, 1024.0];
        s.viewport_clear_color = STORED;
        s.viewport_width = 64;
        s.viewport_height = 48;
        s.clear_depth_value = 1.0;
    });
    Scene { render, context, driver, _live: live, _on: on }
}

/// The colour bytes of the first vertex of a `DrawPrims(1, 1, 4)` rectangle (x, y, z, then the colour).
fn rectangle_color(vertices: &[u8]) -> [u8; 4] {
    [vertices[12], vertices[13], vertices[14], vertices[15]]
}

/// Behaviour: with the horizon on, the clear colour the driver keeps after a solid-colour clear is the stored viewport
/// clear colour, and the viewport rectangle a sub-rectangle draw frustum clears to outside the city has that colour.
/// Why: `ClearViewportWithSolidColor` puts the stored colour back after its clear, and `ClearViewport` fills a
/// sub-rectangle with the stored colour; a fog colour there showed a coloured or black frame around the city.
#[test]
fn clear_color_is_always_the_stored_one() {
    let sc = scene(ViewOverTheEdge { subrect: true }, false);
    sc.render.clear_viewport_with_solid_color_impl(&[1.0, 0.0, 0.0, 1.0], true);
    let stored = argb_from_floats(STORED[0], STORED[1], STORED[2], STORED[3]);
    assert_eq!(sc.driver.with_state(|g| g.clear_color), stored, "the stored colour is back after the clear");

    sc.render.clear_viewport_impl(false);
    let prims = sc.context.prims.borrow();
    let rectangles: Vec<_> =
        prims.iter().filter(|(prim, format, count, _)| (*prim, *format, *count) == (1, 1, 4)).collect();
    assert_eq!(rectangles.len(), 1, "one viewport rectangle");
    let want = [color_channel(STORED[0]), color_channel(STORED[1]), color_channel(STORED[2]), color_channel(STORED[3])];
    assert_eq!(rectangle_color(&rectangles[0].3), want, "the rectangle has the stored colour");
    assert_eq!(sc.driver.with_state(|g| g.clear_color), stored, "the clear leaves the stored colour");
}

/// Behaviour: with the horizon on and a draw frustum reaching past the city's edges, the background picture is tiled
/// over the ground outside the city: one textured quad per 512 m tile at zoom 1 (every tile of the visible area but
/// those inside the city), and the bands above and below the ground are filled with the stored clear colour.
/// Why: `ClearViewport` draws the background ground tiles whenever the frustum leaves the city; skipping them left the
/// cleared colour (black or fog) around the city.
#[test]
fn background_tiles_drawn_outside_city_with_horizon_on() {
    let sc = scene(ViewOverTheEdge { subrect: false }, true);
    let before = sc.driver.with_state(|g| g.clear_color);
    sc.render.clear_viewport_impl(false);
    let tiles =
        Render3D::background_ground_tiles([-512.0, 0.0, -512.0], [1536.0, 0.0, 1536.0], 512, [1024.0, 1024.0], false);
    assert!(!tiles.is_empty());
    let prims = sc.context.prims.borrow();
    let quads: Vec<_> = prims.iter().filter(|(prim, format, count, _)| (*prim, *format, *count) == (1, 2, 4)).collect();
    assert_eq!(quads.len(), tiles.len(), "one quad per tile outside the city");
    for (quad, [x0, z0, x1, z1]) in quads.iter().zip(&tiles) {
        let v = [
            [*x0, 0.0, *z0, 0.0, 0.0],
            [*x0, 0.0, *z1, 0.0, 1.0],
            [*x1, 0.0, *z0, 1.0, 0.0],
            [*x1, 0.0, *z1, 1.0, 1.0],
        ];
        assert_eq!(quad.3, quad_bytes(&v));
    }
    assert_eq!(*sc.context.textures.borrow(), vec![BACKGROUND], "the tiles use the background picture");
    let want = [color_channel(STORED[0]), color_channel(STORED[1]), color_channel(STORED[2]), color_channel(STORED[3])];
    let bands: Vec<_> = prims.iter().filter(|(prim, format, count, _)| (*prim, *format, *count) == (1, 1, 4)).collect();
    assert_eq!(bands.len(), 2, "the bands above and below the ground");
    assert!(bands.iter().all(|b| rectangle_color(&b.3) == want), "the bands have the stored colour");
    assert_eq!(
        sc.driver.with_state(|g| g.clear_color),
        before,
        "the clear colour is left alone: only depth is cleared"
    );
}
