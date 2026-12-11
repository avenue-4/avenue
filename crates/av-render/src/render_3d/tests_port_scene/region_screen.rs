//! The region screen's renderer and the retained static scene. The region screen builds a
//! renderer of its own that never loads a city, and its map is a list-2 view object, so live play
//! must draw that list on every full redraw rather than capture it once and replay it. A renderer
//! with a city keeps its retained scene.
use super::*;

/// A list-2 view object that counts its draws, standing in for the region screen's map.
#[derive(Default)]
struct DrawCounter(Cell<u32>);

impl Object for DrawCounter {}

impl ViewObject3DInterface for DrawCounter {
    fn update(&self, _: &av_iface::DrawContext) -> bool {
        self.0.set(self.0.get() + 1);
        true
    }
    fn pick(
        &self,
        _: &av_iface::Vector3,
        _: &av_iface::Vector3,
        _: Option<&av_iface::DrawContext>,
        _: Option<&mut [f32; 3]>,
    ) -> bool {
        false
    }
}

/// [`renderer_with_classic_view`] at zoom 1 with a quad grid, a [`DrawCounter`] added the way the
/// region view adds its map (`add_view_object(map, 0, 1000)`, which puts it in list 2), and a
/// [`TestDriver`] installed. With `city` false it is the region screen's renderer: it never gets a
/// city's post-init, so its city size stays unknown, and its view utilities keep the 4096 m square
/// that init gives them.
fn renderer_with_list_two_map(city: bool) -> (Rc<Render3D>, Rc<TestDriver>, Rc<DrawCounter>) {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    r.st.borrow_mut().viewport_width = 1280;
    r.st.borrow_mut().viewport_height = 720;
    if !city {
        r.st.borrow_mut().city_size = [0.0; 2];
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        let mut v = cell.borrow_mut();
        (v.city_width, v.city_depth) = (4096.0, 4096.0);
    }
    let map = Rc::new(DrawCounter::default());
    let obj: Rc<dyn ViewObject3DInterface> = map.clone();
    assert!(r.add_view_object_impl(Some(&obj), 0, 1000));
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    (r, drv, map)
}

/// Moves the renderer's camera `dx` metres along x, eye and target together, the way a drag pans
/// the view.
fn pan_camera(r: &Render3D, dx: f32) {
    let rc = r.camera.borrow().as_ref().and_then(|c| c.camera_rc()).unwrap();
    let mut c = rc.borrow_mut();
    c.set_position([1500.0 + dx, 1400.0, 1500.0]);
    c.look_at([500.0 + dx, 0.0, 500.0], [0.0, 1.0, 0.0]);
}

/// Behaviour: in live play with a retained-scene driver installed, a renderer with no city (the
/// region screen's) draws its static view the original way on every full redraw. Each draw runs
/// the list-2 view objects (the region map), and nothing is captured into a retained-scene slot or
/// replayed from one.
/// Why: the original draws the static view directly every time; the retained scene is an Avenue
/// cache of a city's static view. The region renderer never learns a city size, but in Classic its
/// view utilities keep a default 4096 m square, so the frame still asked for a region and took the
/// retained path. The map was captured once and replayed while the player dragged it, jumped when
/// a hover forced a full redraw, and the saved backing store kept the stale map under the UI:
/// stutter and flicker while panning the region.
#[test]
fn region_screen_draws_its_map_every_frame_without_a_retained_scene() {
    let (r, drv, map) = renderer_with_list_two_map(false);
    assert!(r.port_static_needed_region().is_some(), "the default 4096 m square still yields a region");
    let dc = r.dc();
    for frame in 0..3u8 {
        pan_camera(&r, f32::from(frame) * 40.0);
        r.port_draw_static(&*dc);
    }
    assert_eq!(map.0.get(), 3, "the region map is drawn on every frame");
    assert!(drv.captured.borrow().is_empty() && drv.offscreen.borrow().is_empty(), "never captured");
    assert!(drv.replayed.borrow().is_empty() && drv.batches.borrow().is_empty(), "never replayed");
    assert!(r.port_static_slots.borrow().is_empty(), "no retained-scene slot");
    assert!(!r.st.rd(|s| s.port_static_camera_moved), "the backing store is saved as the original saves it");
    set_port_static_scene_driver(None);
}

/// Behaviour: with a city loaded, the same renderer and list-2 view object take the retained path.
/// The first full redraw captures the slot, drawing the list once, and a pan inside the captured
/// region replays the slot from VRAM without drawing the list again.
/// Why: the region screen must not take the city view's retained scene away; panning a city
/// replays its static view rather than drawing it again.
#[test]
fn a_loaded_city_still_captures_once_and_replays_its_retained_scene() {
    let (r, drv, map) = renderer_with_list_two_map(true);
    let dc = r.dc();
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![classic(1, 0)], "the first draw captures the slot");
    assert_eq!(map.0.get(), 1, "the capture draws the list once");
    pan_camera(&r, 40.0);
    r.port_draw_static(&*dc);
    assert!(r.st.rd(|s| s.port_static_camera_moved), "the camera moved");
    assert_eq!(*drv.replayed.borrow(), vec![classic(1, 0)], "the pan replays the slot");
    assert_eq!(drv.captured.borrow().len(), 1, "not captured again");
    assert_eq!(map.0.get(), 1, "the replay does not draw the list again");
    set_port_static_scene_driver(None);
}
