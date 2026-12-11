//! The shapes the mods painted on the ground (the `terrain` capability). They are drawn only: nothing of the
//! simulation or of a save changes. The host keeps the checked shapes of each mod; the game reads them through
//! [`Mods::ground_shapes`] when [`Mods::ground_revision`] moved.

use std::collections::BTreeMap;

use avenue_mod_api::GroundShape;
use avenue_mod_api::ground::{MAX_GROUND_SHAPES, MAX_MOD_INDICES, MAX_MOD_VERTICES};

use super::mods::Mods;
use crate::id::ModId;

/// One painted shape, as the game reads it.
#[derive(Clone, Copy, Debug)]
pub struct GroundShapeRef<'a> {
    pub mod_id: &'a ModId,
    /// The mod's own number of the shape.
    pub id: u32,
    /// The value of [`Mods::ground_revision`] when this content was stored: a shape with the same mod, `id` and
    /// `revision` as before has not changed.
    pub revision: u64,
    pub shape: &'a GroundShape,
}

#[derive(Debug)]
struct Stored {
    shape: GroundShape,
    revision: u64,
}

/// The shapes of one mod and the totals its limits are held against.
#[derive(Debug, Default)]
struct ModShapes {
    shapes: BTreeMap<u32, Stored>,
    vertices: usize,
    indices: usize,
}

/// The session's ground shapes.
#[derive(Debug, Default)]
pub(crate) struct GroundStore {
    mods: BTreeMap<ModId, ModShapes>,
    /// Goes up on every change and never goes back.
    revision: u64,
}

impl GroundStore {
    /// Adds or replaces a mod's shape.
    ///
    /// # Errors
    /// Why the shape was not taken: it fails [`GroundShape::check`] or passes a per-mod limit. A shape already
    /// under `id` stays as it was.
    pub(crate) fn set(&mut self, by: &ModId, id: u32, shape: GroundShape) -> Result<(), String> {
        shape.check()?;
        let held = self.mods.get(by);
        let old = held.and_then(|held| held.shapes.get(&id)).map(|stored| &stored.shape);
        if old == Some(&shape) {
            return Ok(());
        }
        if old.is_none() && held.is_some_and(|held| held.shapes.len() >= MAX_GROUND_SHAPES) {
            return Err(format!("the mod already has {MAX_GROUND_SHAPES} shapes"));
        }
        let (old_vertices, old_indices) = old.map_or((0, 0), |old| (old.vertices.len(), old.indices.len()));
        let vertices = held.map_or(0, |held| held.vertices) - old_vertices + shape.vertices.len();
        let indices = held.map_or(0, |held| held.indices) - old_indices + shape.indices.len();
        if vertices > MAX_MOD_VERTICES {
            return Err(format!("the mod would have {vertices} vertices, over the {MAX_MOD_VERTICES} it may have"));
        }
        if indices > MAX_MOD_INDICES {
            return Err(format!("the mod would have {indices} indices, over the {MAX_MOD_INDICES} it may have"));
        }
        self.revision += 1;
        let held = self.mods.entry(by.clone()).or_default();
        held.vertices = vertices;
        held.indices = indices;
        held.shapes.insert(id, Stored { shape, revision: self.revision });
        Ok(())
    }

    /// Removes one shape of a mod, if it has it.
    pub(crate) fn remove(&mut self, by: &ModId, id: u32) {
        let Some(held) = self.mods.get_mut(by) else { return };
        let Some(gone) = held.shapes.remove(&id) else { return };
        held.vertices -= gone.shape.vertices.len();
        held.indices -= gone.shape.indices.len();
        self.revision += 1;
    }

    /// Removes every shape of a mod.
    pub(crate) fn release(&mut self, by: &ModId) {
        if self.mods.remove(by).is_some_and(|held| !held.shapes.is_empty()) {
            self.revision += 1;
        }
    }

    /// Removes every shape of every mod.
    pub(crate) fn clear(&mut self) {
        if self.mods.values().any(|held| !held.shapes.is_empty()) {
            self.revision += 1;
        }
        self.mods.clear();
    }

    /// The shapes of one mod, by `id`.
    fn of<'a>(&'a self, by: &ModId) -> impl Iterator<Item = GroundShapeRef<'a>> + use<'a> {
        self.mods.get_key_value(by).into_iter().flat_map(|(mod_id, held)| {
            held.shapes.iter().map(move |(id, stored)| GroundShapeRef {
                mod_id,
                id: *id,
                revision: stored.revision,
                shape: &stored.shape,
            })
        })
    }
}

impl Mods {
    /// Goes up each time [`Mods::ground_shapes`] changes.
    #[must_use]
    pub fn ground_revision(&self) -> u64 {
        self.session.ground.revision
    }

    /// Every shape painted on the ground: the mods in load order (a later mod paints over an earlier one), each
    /// mod's shapes by `id`. [`GroundShape::order`] ranks the shapes of one mod; the caller sorts by it.
    pub fn ground_shapes(&self) -> impl Iterator<Item = GroundShapeRef<'_>> {
        self.order.iter().filter_map(|key| self.loaded.get(*key)).flat_map(|loaded| self.session.ground.of(&loaded.id))
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::ground::{MAX_SHAPE_INDICES, MAX_SHAPE_VERTICES};
    use avenue_mod_api::{GroundVertex, UvMap};

    use super::*;

    fn shape(vertices: usize, indices: usize) -> GroundShape {
        let vertex = GroundVertex { x: 1.0, z: 2.0, rgba: [9; 4] };
        GroundShape {
            order: 0,
            texture: None,
            uv: UvMap::default(),
            vertices: vec![vertex; vertices],
            indices: vec![0; indices],
        }
    }

    fn id() -> ModId {
        ModId::new("painter").expect("valid")
    }

    #[test]
    fn the_revision_moves_only_when_a_shape_changes() {
        let mut store = GroundStore::default();
        store.remove(&id(), 1);
        store.release(&id());
        store.clear();
        assert_eq!(store.revision, 0);
        store.set(&id(), 1, shape(3, 3)).expect("taken");
        store.set(&id(), 1, shape(3, 3)).expect("taken");
        assert_eq!(store.revision, 1);
        store.set(&id(), 1, shape(3, 6)).expect("replaced");
        assert_eq!(store.of(&id()).map(|entry| entry.revision).collect::<Vec<_>>(), [2]);
        store.remove(&id(), 1);
        assert_eq!(store.revision, 3);
        store.clear();
        assert_eq!(store.revision, 3, "an emptied mod has nothing left to clear");
    }

    #[test]
    fn the_vertex_total_of_a_mod_is_capped_and_a_replacement_counts_once() {
        let mut store = GroundStore::default();
        let full = MAX_MOD_VERTICES / MAX_SHAPE_VERTICES;
        for n in 0..u32::try_from(full).expect("small") {
            store.set(&id(), n, shape(MAX_SHAPE_VERTICES, 3)).expect("under the cap");
        }
        assert!(store.set(&id(), 10_000, shape(1, 0)).expect_err("over").contains("vertices"));
        let mut other = shape(MAX_SHAPE_VERTICES, 3);
        other.order = 5;
        store.set(&id(), 0, other).expect("replacing a shape frees its vertices first");
        store.remove(&id(), 0);
        store.set(&id(), 10_000, shape(1, 0)).expect("room again");
        let second = ModId::new("second").expect("valid");
        store.set(&second, 0, shape(MAX_SHAPE_VERTICES, 3)).expect("each mod has its own total");
    }

    #[test]
    fn the_index_total_of_a_mod_is_capped() {
        let mut store = GroundStore::default();
        let full = MAX_MOD_INDICES / MAX_SHAPE_INDICES;
        for n in 0..u32::try_from(full).expect("small") {
            store.set(&id(), n, shape(3, MAX_SHAPE_INDICES)).expect("under the cap");
        }
        assert!(store.set(&id(), 10_000, shape(3, 3)).expect_err("over").contains("indices"));
    }
}
