//! Disasters: the disaster layer (ongoing state, locations, cost), its seven disaster managers (active instances) and the fire manager's cause.
//! Menu path, for tests that click: the god tab's disaster button is a tab of the main panel and opens the disaster catalog window. Its item lists the disasters, and each catalog item invokes the disaster with its id (the [`DisasterKind::menu_id`]). For the torch (fire) that makes the torch tool current. For the others, an effect input control is used, and a left click on the map starts it. The meteor, robot and UFO rows sit at screen points (125, 452), (125, 501), (125, 305) (`UIR.DISASTER_ROW`).

use std::collections::BTreeMap;

use av_iface::prelude::ctx;

use super::setup::Setup;
use super::{City, R};
use crate::{leaf_diff, snapshot};

/// A disaster offered by the god tab's menu, identified by the id that invoking it takes: the instance of the game's exemplars {0x6534284a, 0x29b6c670, id}.
/// The torch's id is 2849933188 (0xa9de8784).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DisasterKind {
    Fire,
    Volcano,
    Earthquake,
    PipeBurst,
    Meteor,
    Tornado,
    Lightning,
    Riot,
    RobotAttack,
    Truckasaurus,
    Ufo,
}

leaf_diff!(DisasterKind);

impl DisasterKind {
    pub const ALL: [DisasterKind; 11] = [
        DisasterKind::Fire,
        DisasterKind::Volcano,
        DisasterKind::Earthquake,
        DisasterKind::PipeBurst,
        DisasterKind::Meteor,
        DisasterKind::Tornado,
        DisasterKind::Lightning,
        DisasterKind::Riot,
        DisasterKind::RobotAttack,
        DisasterKind::Truckasaurus,
        DisasterKind::Ufo,
    ];

    /// The id of the menu item (`InvokeDisaster`'s argument).
    pub fn menu_id(self) -> u32 {
        match self {
            DisasterKind::Fire => 0xa9de8784,
            DisasterKind::Volcano => 0x1,
            DisasterKind::Earthquake => 0x2,
            DisasterKind::PipeBurst => 0x3,
            DisasterKind::Meteor => 0x5,
            DisasterKind::Tornado => 0x6,
            DisasterKind::Lightning => 0x7,
            DisasterKind::Riot => 0x4a38206d,
            DisasterKind::RobotAttack => 0x0a760f65,
            DisasterKind::Truckasaurus => 0x0c059a77,
            DisasterKind::Ufo => 0x4b9547f1,
        }
    }

    /// The layer's own manager for this disaster, or None for the effect disasters (meteor, tornado, lightning, robot, truckasaurus, UFO), which the effect manager runs from the menu item's exemplar.
    pub fn manager_id(self) -> Option<u32> {
        match self {
            DisasterKind::Fire => Some(MANAGER_FIRE),
            DisasterKind::Volcano => Some(MANAGER_VOLCANO),
            DisasterKind::Earthquake => Some(MANAGER_EARTHQUAKE),
            DisasterKind::PipeBurst => Some(MANAGER_PIPE_BURST),
            DisasterKind::Riot => Some(MANAGER_RIOT),
            _ => None,
        }
    }
}

/// Manager ids of the layer's own managers; each is the manager's ID (Fire 1646058035, Toxic -335870972, Volcano -993457769, Effect 1786463127).
pub const MANAGER_VOLCANO: u32 = 0xc4c90997;
pub const MANAGER_FIRE: u32 = 0x621cda33;
pub const MANAGER_EARTHQUAKE: u32 = 0x42963812;
pub const MANAGER_PIPE_BURST: u32 = 0x4a1332e8;
pub const MANAGER_RIOT: u32 = 0xca380b06;
pub const MANAGER_EFFECT: u32 = 0x6a7b4397;
pub const MANAGER_TOXIC: u32 = 0xebfb0404;

/// The seven managers, in dlist order, with their snapshot names.
const MANAGERS: [(u32, &str); 7] = [
    (MANAGER_VOLCANO, "volcano"),
    (MANAGER_FIRE, "fire"),
    (MANAGER_EARTHQUAKE, "earthquake"),
    (MANAGER_PIPE_BURST, "pipe_burst"),
    (MANAGER_RIOT, "riot"),
    (MANAGER_EFFECT, "effect"),
    (MANAGER_TOXIC, "toxic"),
];

snapshot! {
    /// The disaster layer.
    pub struct DisasterState {
        pub enabled: bool,
        pub ongoing: bool,
        pub locations: u64,
        /// Number of occupants removed by disasters.
        pub cost_count: i32,
        /// Their total cost.
        pub cost_total: i64,
        /// Active instance count per manager, keyed by manager name; only the managers the layer holds appear.
        pub active_instances: BTreeMap<String, i32>,
        /// The fire manager's cause; None when there is no fire manager.
        pub fire_cause: Option<i32>,
    }
}

impl City {
    fn disaster_layer(&self) -> R<std::rc::Rc<dyn av_iface::DisasterLayerInterface>> {
        self.get("disaster layer", |c| c.get_disaster_layer())
    }

    pub fn disaster_ongoing(&self) -> R<bool> {
        Ok(self.disaster_layer()?.is_a_disaster_ongoing())
    }

    pub fn disasters_enabled(&self) -> R<bool> {
        Ok(self.disaster_layer()?.disasters_enabled())
    }

    pub fn disaster_location_count(&self) -> R<u64> {
        Ok(self.disaster_layer()?.get_disaster_location_count())
    }

    /// Active instance count of the manager for `kind`; an error for the effect disasters, which have no manager of their own.
    pub fn active_disasters(&self, kind: DisasterKind) -> R<i32> {
        let id = kind.manager_id().ok_or_else(|| format!("{kind:?} has no manager of its own (effect disaster)"))?;
        let m =
            self.disaster_layer()?.get_disaster_manager(id).ok_or_else(|| format!("no disaster manager {id:#x}"))?;
        Ok(m.get_active_instance_count())
    }

    /// Disaster cost as (occupants removed, total cost).
    pub fn disaster_cost(&self) -> R<(i32, i64)> {
        let l = self.disaster_layer()?;
        let c = l.get_disaster_cost();
        Ok((c.count, c.cost))
    }

    /// The disaster layer in one snapshot.
    pub fn disasters(&self) -> R<DisasterState> {
        let l = self.disaster_layer()?;
        let (cost_count, cost_total) = self.disaster_cost()?;
        let mut active = BTreeMap::new();
        let mut fire_cause = None;
        for (id, name) in MANAGERS {
            if let Some(m) = l.get_disaster_manager(id) {
                active.insert(name.to_string(), m.get_active_instance_count());
                if id == MANAGER_FIRE {
                    fire_cause = m.as_fire_manager().map(|f| f.get_cause());
                }
            }
        }
        Ok(DisasterState {
            enabled: l.disasters_enabled(),
            ongoing: l.is_a_disaster_ongoing(),
            locations: l.get_disaster_location_count(),
            cost_count,
            cost_total,
            active_instances: active,
            fire_cause,
        })
    }
}

impl Setup<'_> {
    /// Starts a disaster of `kind` at cell (x, z) using the layer's own manager, which ignites or starts it at that cell (for fire, the cell is ignited). This is not the menu path (the menu invokes the disaster and then waits for a map click; see the module docs), so it only covers kinds with a manager of their own (fire, volcano, earthquake, pipe burst, riot). The effect disasters return an error, so drive them with menu clicks.
    pub fn start_disaster(&self, kind: DisasterKind, x: i32, z: i32) -> R<()> {
        let id = kind
            .manager_id()
            .ok_or_else(|| format!("{kind:?} is an effect disaster: start it from the disaster menu"))?;
        let l = ctx().try_disaster_layer().ok_or("no disaster layer")?;
        let m = l.get_disaster_manager(id).ok_or_else(|| format!("no disaster manager {id:#x}"))?;
        m.attempt_disaster_start_at(x, z);
        Ok(())
    }
}
