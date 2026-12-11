//! The v0.2 manifest tables: `[resources]` and `[network_policy]`. Both are declarative, so the game knows them at
//! boot, before any mod code runs.

use std::collections::BTreeMap;

use avenue_mod_api::NetworkKind;
use serde::{Deserialize, Deserializer};

use crate::error::ManifestError;

/// `[resources]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    /// The game applies the exemplar patch files of the package.
    #[serde(default)]
    pub patches: bool,
}

/// A network by its manifest name: the lowercase words of [`NetworkKind::name`] joined by '-'.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network(pub NetworkKind);

fn manifest_name(kind: NetworkKind) -> String {
    kind.name().to_ascii_lowercase().replace(' ', "-")
}

impl<'de> Deserialize<'de> for Network {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Network, D::Error> {
        let text = String::deserialize(deserializer)?;
        network(&text).map(Network).ok_or_else(|| serde::de::Error::custom(format!("{text:?} names no network")))
    }
}

fn network(text: &str) -> Option<NetworkKind> {
    NetworkKind::ALL.into_iter().find(|kind| manifest_name(*kind) == text)
}

/// `[network_policy]`: rules of the network tools a mod changes while it is on.
///
/// ```toml
/// [network_policy]
/// diagonal_streets = true
/// autoconnect = ["street", "road"]
/// tunnels = ["rail"]
/// ferry_clearance = 12.0
/// region_map_networks = ["highway"]
/// lot_road_access = ["road", "street", "one-way-road"]
/// transit_pairs = [["rail", "light-rail"]]
/// parallel_bridges = true
/// flex_pieces = true
///
/// [network_policy.slope_limits]
/// road = 0.4
/// ```
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkPolicy {
    #[serde(default)]
    pub diagonal_streets: bool,
    /// The networks whose ends join by themselves.
    #[serde(default)]
    pub autoconnect: Vec<Network>,
    /// The networks that may tunnel.
    #[serde(default)]
    pub tunnels: Vec<Network>,
    /// The steepest slope (rise over run) of a network, by name.
    #[serde(default)]
    pub slope_limits: BTreeMap<String, f32>,
    /// Metres a ferry needs under a bridge.
    #[serde(default)]
    pub ferry_clearance: Option<f32>,
    #[serde(default)]
    pub region_map_networks: Vec<Network>,
    /// The networks that give a lot road access.
    #[serde(default)]
    pub lot_road_access: Vec<Network>,
    /// Pairs a transit rider may change between.
    #[serde(default)]
    pub transit_pairs: Vec<[Network; 2]>,
    #[serde(default)]
    pub parallel_bridges: bool,
    #[serde(default)]
    pub flex_pieces: bool,
}

impl NetworkPolicy {
    pub(crate) fn check(&self) -> Result<(), ManifestError> {
        let bad = |field: String, value: String, message: &str| ManifestError::InvalidRequirement {
            field,
            value,
            message: message.to_owned(),
        };
        let positive = |value: f32| value.is_finite() && value > 0.0;
        for (name, limit) in &self.slope_limits {
            if network(name).is_none() {
                return Err(bad("network_policy.slope_limits".to_owned(), name.clone(), "it names no network"));
            }
            if !positive(*limit) {
                let field = format!("network_policy.slope_limits.{name}");
                return Err(bad(field, limit.to_string(), "expected a positive number"));
            }
        }
        match self.ferry_clearance {
            Some(clearance) if !positive(clearance) => Err(bad(
                "network_policy.ferry_clearance".to_owned(),
                clearance.to_string(),
                "expected a positive number",
            )),
            _ => Ok(()),
        }
    }

    /// The slope limits with their networks.
    pub fn slope_limit(&self, kind: NetworkKind) -> Option<f32> {
        self.slope_limits.get(&manifest_name(kind)).copied()
    }
}
