//! Parts: behaviour a native mod attached to one kind of object. The seven methods below are what a site calls
//! when an object of that kind changes; with no Part attached each is an empty loop.

use avenue_mod_api::{
    BuildingPart, BuildingTypeId, CellXZ, LotConfigId, LotPart, NetworkPart, NetworkType, ObjRef, ObjectKind,
    VehicleId, VehiclePart, VehicleType,
};

use super::call_sim;
use super::mods::Mods;
use super::objects::ObjectState;
use super::registration::DeclaredParts;
use super::slots::ModKey;
use crate::world::{Order, WorldView};

/// The Parts of every mod, by kind of object, each with the key of its mod; and the identities of the objects the
/// Parts and the mods' object handlers are told about ([`ObjectState`], `runtime/objects.rs`).
#[derive(Default)]
pub(crate) struct Parts {
    lots: Vec<(LotConfigId, ModKey, Box<dyn LotPart>)>,
    buildings: Vec<(BuildingTypeId, ModKey, Box<dyn BuildingPart>)>,
    networks: Vec<(NetworkType, ModKey, Box<dyn NetworkPart>)>,
    vehicles: Vec<(VehicleType, ModKey, Box<dyn VehiclePart>)>,
    pub(crate) objects: ObjectState,
}

impl Parts {
    pub fn add(&mut self, owner: ModKey, declared: DeclaredParts) {
        self.lots.extend(declared.lots.into_iter().map(|(kind, part)| (kind, owner, part)));
        self.buildings.extend(declared.buildings.into_iter().map(|(kind, part)| (kind, owner, part)));
        self.networks.extend(declared.networks.into_iter().map(|(kind, part)| (kind, owner, part)));
        self.vehicles.extend(declared.vehicles.into_iter().map(|(kind, part)| (kind, owner, part)));
    }

    pub fn drop_owner(&mut self, owner: ModKey) {
        self.lots.retain(|(_, mod_index, _)| *mod_index != owner);
        self.buildings.retain(|(_, mod_index, _)| *mod_index != owner);
        self.networks.retain(|(_, mod_index, _)| *mod_index != owner);
        self.vehicles.retain(|(_, mod_index, _)| *mod_index != owner);
    }

    pub fn is_empty(&self) -> bool {
        self.lots.is_empty() && self.buildings.is_empty() && self.networks.is_empty() && self.vehicles.is_empty()
    }

    /// Whether a Part is attached to objects of `kind`.
    pub fn has_kind(&self, kind: ObjectKind) -> bool {
        match kind {
            ObjectKind::Lot => !self.lots.is_empty(),
            ObjectKind::Building => !self.buildings.is_empty(),
            ObjectKind::Network => !self.networks.is_empty(),
            ObjectKind::Vehicle => !self.vehicles.is_empty(),
        }
    }

    /// How many Parts `owner` holds, across kinds.
    #[cfg(test)]
    pub fn count_of(&self, owner: ModKey) -> usize {
        self.lots.iter().filter(|(_, key, _)| *key == owner).count()
            + self.buildings.iter().filter(|(_, key, _)| *key == owner).count()
            + self.networks.iter().filter(|(_, key, _)| *key == owner).count()
            + self.vehicles.iter().filter(|(_, key, _)| *key == owner).count()
    }

    /// Puts every list back in load order (stable within one mod), after a mod was enabled live at the end.
    pub fn sort_by_rank(&mut self, rank: impl Fn(ModKey) -> usize) {
        self.lots.sort_by_key(|(_, key, _)| rank(*key));
        self.buildings.sort_by_key(|(_, key, _)| rank(*key));
        self.networks.sort_by_key(|(_, key, _)| rank(*key));
        self.vehicles.sort_by_key(|(_, key, _)| rank(*key));
    }
}

/// Writes one site method: every Part of the kind, in load order, called with the mod's host.
macro_rules! part_call {
    ($name:ident, $list:ident, $method:ident, $kind:ident: $kind_ty:ty, $arg:ident: $arg_ty:ty) => {
        pub fn $name(&mut self, world: &dyn WorldView, $kind: $kind_ty, $arg: $arg_ty, out: &mut Vec<Order>) {
            for (declared, owner, part) in &self.parts.$list {
                if *declared != $kind {
                    continue;
                }
                let Some(loaded) = self.loaded.get_mut(*owner) else { continue };
                call_sim(
                    &mut self.session,
                    *owner,
                    loaded,
                    world,
                    None,
                    &[],
                    out,
                    |_, host| part.$method(host, $arg),
                    |_| (),
                );
            }
            self.refresh_if_dirty();
        }
    };
}

impl Mods {
    /// Whether any mod attached a Part.
    #[inline]
    #[must_use]
    pub fn has_parts(&self) -> bool {
        !self.parts.is_empty()
    }

    part_call!(lot_placed, lots, placed, lot: LotConfigId, object: ObjRef);
    part_call!(lot_removed, lots, removed, lot: LotConfigId, object: ObjRef);
    part_call!(building_built, buildings, built, building: BuildingTypeId, object: ObjRef);
    part_call!(building_demolished, buildings, demolished, building: BuildingTypeId, object: ObjRef);
    part_call!(network_changed, networks, changed, network: NetworkType, cell: CellXZ);
    part_call!(vehicle_spawned, vehicles, spawned, vehicle: VehicleType, id: VehicleId);
    part_call!(vehicle_despawned, vehicles, despawned, vehicle: VehicleType, id: VehicleId);
}
