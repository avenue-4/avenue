//! This exists only in Avenue: the scene a neighbouring city's saved occupants are placed into while the seamless
//! region draws that city around the open one.
//!
//! The occupants of a neighbouring city are the game's own classes, read from that city's save, and they build their
//! models with the same code as the open city's. Where that code asks the game for the city's terrain, its overlay
//! managers or its lots, it asks [`terrain`], [`overlay_manager`] and [`lots_known`] instead: inside
//! [`with_scene`] they answer the neighbouring tile's render-only terrain, its own overlay managers and "no lots"
//! (the tile has no lot manager); outside it they answer the open city's services exactly as before, so the open
//! city's behaviour is unchanged.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{OverlayManagerInterface, TerrainInterface, TerrainViewOverlayManagerType};

/// A neighbouring tile's terrain and overlay managers, which its occupants are placed against.
pub struct PlacementScene {
    /// The tile's render-only terrain: altitudes, water levels and face normals in the tile's own coordinates.
    pub terrain: Rc<dyn TerrainInterface>,
    /// The tile's overlay managers by slot (0 and 1 hold the shadows and decals under the models, 2 and 3 those
    /// over them).
    pub overlays: [Option<Rc<dyn OverlayManagerInterface>>; 4],
    /// Whether the tile is drawn at night: every building and night-lit prop shows its night texture.
    pub night: bool,
}

thread_local! {
    /// The scene the occupants being placed belong to; `None` while the open city's occupants are handled.
    static SCENE: RefCell<Option<Rc<PlacementScene>>> = const { RefCell::new(None) };
}

/// Puts the previous scene back when dropped, so a panic while placing leaves no tile behind.
struct Restore(Option<Rc<PlacementScene>>);

impl Drop for Restore {
    fn drop(&mut self) {
        let previous = self.0.take();
        SCENE.with(|s| *s.borrow_mut() = previous);
    }
}

/// Runs `f` with `scene` as the scene occupants are placed into, then restores the previous one (also on a panic).
pub fn with_scene<R>(scene: Rc<PlacementScene>, f: impl FnOnce() -> R) -> R {
    let previous = SCENE.with(|s| s.borrow_mut().replace(scene));
    let _restore = Restore(previous);
    f()
}

/// The scene being placed into, if any.
#[must_use]
pub fn current() -> Option<Rc<PlacementScene>> {
    SCENE.with(|s| s.borrow().clone())
}

/// Whether a neighbouring tile's occupants are being placed now.
#[must_use]
pub fn active() -> bool {
    SCENE.with(|s| s.borrow().is_some())
}

/// The terrain occupants are placed on: the tile's inside a scene, else the open city's (`None` without one).
#[must_use]
pub fn terrain() -> Option<Rc<dyn TerrainInterface>> {
    match current() {
        Some(scene) => Some(scene.terrain.clone()),
        None => ctx().try_terrain(),
    }
}

/// The overlay manager of `slot`: the tile's inside a scene, else the open city's terrain view's.
#[must_use]
pub fn overlay_manager(slot: u32) -> Option<Rc<dyn OverlayManagerInterface>> {
    match current() {
        Some(scene) => scene.overlays.get(slot as usize).cloned().flatten(),
        None => crate::sl_accessor::terrain_view()?.get_overlay_manager(TerrainViewOverlayManagerType(slot)),
    }
}

/// Whether the lots under an occupant can be looked up: false inside a scene, where the tile has no lot manager and
/// every cell reads as off-lot ground.
#[must_use]
pub fn lots_known() -> bool {
    !active()
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_iface::{FakeTerrainInterface, FakeTerrainMapInterface, Object};

    struct Ground(f32);
    impl Object for Ground {}
    impl FakeTerrainMapInterface for Ground {
        fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
            self.0
        }
    }
    impl FakeTerrainInterface for Ground {}

    /// Behaviour: inside a scene the tile's terrain and overlay managers answer, lots are unknown, and the previous
    /// state comes back afterwards, also after a panic.
    /// Why: a neighbouring city's occupants must be placed on that city's ground, never on the open city's.
    #[test]
    fn the_scene_answers_inside_and_is_restored_after() {
        assert!(!active() && lots_known());
        let scene =
            Rc::new(PlacementScene { terrain: Rc::new(Ground(42.0)), overlays: [None, None, None, None], night: true });
        let altitude = with_scene(scene.clone(), || {
            assert!(active() && !lots_known());
            assert!(current().is_some_and(|s| s.night));
            assert!(overlay_manager(0).is_none() && overlay_manager(7).is_none());
            terrain().map(|t| t.get_altitude(1.0, 1.0))
        });
        assert_eq!(altitude, Some(42.0));
        assert!(!active());
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| with_scene(scene, || panic!("placing"))));
        assert!(caught.is_err());
        assert!(!active() && lots_known());
    }
}
