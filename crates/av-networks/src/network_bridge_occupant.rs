//! Bridge piece: a pre-built-model network occupant whose model's registered effects are switched on once the water below it goes past 12 m.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::model_reg_effects::ModelRegEffects;
use av_iface::*;

use crate::network_occupant_with_pre_built_model::{NetworkOccupantBase, NetworkOccupantWithPreBuiltModel};

pub const CLSID_NETWORK_BRIDGE_OCCUPANT: u32 = 0x49cc_1bcd;
/// Water depth threshold for the bridge: the effects start once the water level exceeds the terrain altitude by more than 12.0 (`water_level - altitude > 12.0`).
pub const BRIDGE_EFFECTS_MIN_WATER_DEPTH: f32 = 12.0;

/// NetworkBridgeOccupant (sizeof 0x258).
pub struct NetworkBridgeOccupant {
    pub base: NetworkOccupantWithPreBuiltModel,
    pub reg_effects: RefCell<ModelRegEffects>,
}

impl Default for NetworkBridgeOccupant {
    fn default() -> Self {
        Self::new()
    }
}

/// Drop order: the registered effects are torn down first (their map, then their model reference is released), then the base occupant is dropped.
impl Drop for NetworkBridgeOccupant {
    fn drop(&mut self) {
        let fx = self.reg_effects.get_mut();
        fx.effects.clear();
        let m = fx.model.take();
        drop(m);
    }
}

impl NetworkBridgeOccupant {
    /// Instances are not drawn from a fixed-size block allocator here; memory is owned by the `Rc` that holds the occupant. Fields start as the constructor leaves them: an empty base and an empty effects set.
    pub fn new() -> Self {
        Self { base: NetworkOccupantWithPreBuiltModel::new(), reg_effects: RefCell::new(ModelRegEffects::new()) }
    }

    /// Adds a reference by delegating to the base occupant's reference counting.
    pub fn add_ref(&self, this: &dyn NetworkOccupantBase) -> u32 {
        this.base_add_ref()
    }

    /// Releases a reference by delegating to the base occupant's reference counting.
    pub fn release(&self, this: &dyn NetworkOccupantBase) -> u32 {
        this.base_release()
    }

    /// If the occupant was never started, reports success straight away. Otherwise, if the effects hold a model, shuts the effects down and clears their model, then shuts down the base occupant.
    pub fn shutdown(&self, this: &dyn NetworkOccupantBase) -> bool {
        if !this.is_initialized() {
            return true;
        }
        {
            let mut fx = self.reg_effects.borrow_mut();
            if fx.model.is_some() {
                fx.shutdown();
                fx.set_model(None);
            }
        }
        self.base.shutdown(this)
    }

    /// If already initialized, returns true; otherwise delegates initialization to the base occupant.
    pub fn init(&self, this: &dyn crate::network_tunnel_occupant::PreBuiltModelHost) -> bool {
        if this.is_initialized() {
            return true;
        }
        this.pre_built_model_init()
    }

    pub fn can_be_lit(&self) -> bool {
        true
    }

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_NETWORK_BRIDGE_OCCUPANT
    }

    /// Swaps the effects' model: if one was set it is shut down, the new model is set, and the effects are initialized. If terrain is present, all effects are switched on and an update is triggered when the water level minus the terrain altitude at the occupant's position exceeds 12.
    pub fn update_base_model(&self, this: &dyn NetworkOccupantBase, model: Option<&Rc<dyn ModelInstanceInterface>>) {
        let mut fx = self.reg_effects.borrow_mut();
        if fx.model.is_some() {
            fx.shutdown();
        }
        fx.set_model(model);
        if model.is_none() {
            return;
        }
        fx.init();
        let mut pos = [0f32; 3];
        this.get_position(&mut pos);
        let Some(terrain) = ctx().try_terrain() else { return };
        let water = terrain.get_water_level_xz(pos[0], pos[2]);
        let altitude = terrain.get_altitude(pos[0], pos[2]);
        if water - altitude > BRIDGE_EFFECTS_MIN_WATER_DEPTH {
            fx.start_all_effects(VisualEffectTransitionType::default());
            fx.update();
        }
    }
}

/// A bridge keeps its world-space data in the network occupant body; its prebuilt model has only relative offsets.
impl av_iface::world_translate::WorldTranslate for NetworkBridgeOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.base.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn bridge_keeps_relative_offsets() {
        let b = NetworkBridgeOccupant::new();
        b.base.model_offset.set([0.0, 3.0, 0.0]);
        b.translate_world(256, 256);
        assert_eq!(b.base.model_offset.get(), [0.0, 3.0, 0.0]);
    }
}
