//! Registers the four overlay managers with the renderer via `AddViewObject`: `(p + 8, 2, 0)`, `(2, 1100)`, `(5, 1000)` and `(5, 1100)`. Without them `DrawOverlays` never runs, so there are no shadows, no cell grid and no brush ring.
use super::*;
use crate::terrain_view3_d::{TerrainInitViewObject as O, TerrainView3D};
use std::cell::RefCell;

/// A renderer that records `AddViewObject` (the object's address, the layer, the priority).
#[derive(Default)]
struct Renderer(RefCell<Vec<(usize, i32, u32)>>);
impl Object for Renderer {}
impl FakeRender3DInterface for Renderer {
    fn add_view_object(&self, o: Option<&Rc<dyn ViewObject3DInterface>>, layer: i32, prio: u32) -> bool {
        let p = o.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize);
        self.0.borrow_mut().push((p, layer, prio));
        true
    }
}

/// Behaviour: the overlay managers Init queued reach the renderer with their layer and
/// priority, in Init's order (an overlay manager is a 3D view object).
/// Why: B0020, the shadows, the network cell grid and the terraform brush ring are drawn by
/// the managers' Update.
#[test]
fn flush_renderer_adds_the_overlay_managers() {
    let r = Rc::new(Renderer::default());
    ctx().set_renderer(Some(r.clone() as Rc<dyn Render3DInterface>));
    let mut view = TerrainView3D::new();
    let managers: Vec<Rc<crate::overlay_manager::OverlayManager>> =
        (0..4).map(|_| crate::overlay_manager::OverlayManager::new()).collect();
    for (i, m) in managers.iter().enumerate() {
        view.overlay_managers[i] = Some(m.clone());
    }
    let host = SlTerrainPostCityInitHost {
        com: RefCell::new(None),
        water: None,
        queued: RefCell::new(vec![
            (O::Overlay(0), 2, 0),
            (O::Overlay(1), 2, 1100),
            (O::Overlay(2), 5, 1000),
            (O::Overlay(3), 5, 1100),
        ]),
    };
    host.flush_renderer(&view);
    ctx().set_renderer(None);
    let addr = |m: &Rc<crate::overlay_manager::OverlayManager>| Rc::as_ptr(m).cast::<()>() as usize;
    let want = vec![
        (addr(&managers[0]), 2, 0),
        (addr(&managers[1]), 2, 1100),
        (addr(&managers[2]), 5, 1000),
        (addr(&managers[3]), 5, 1100),
    ];
    assert_eq!(*r.0.borrow(), want);
}
