//! The mods' answer to the palette seam of the transport map: the colours of its extra networks.
//!
//! Every mod that subscribes to `TransportMapPalette` answers a colour per network it styles. Per network the last
//! answer in load order wins; when two mods give one network different colours, both are told in their logs. A
//! mod can only style the networks the map draws: a colour for any other network is ignored, so a style provider
//! never adds a network to the map. A network no mod styles is not drawn: when no mod answers, the map draws no
//! extra network at all.

use av_mods::ModId;
use av_networks::extension_hooks::{MapColour, MapPaletteInput};
use avenue_mod_api::TransportMapPaletteEvent;

/// The number of network types.
const NETWORK_TYPES: u8 = 13;

/// Two mods gave one network different colours; the later one's stands.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Conflict {
    network_type: u8,
    earlier: ModId,
    later: ModId,
}

/// The merged colours, by network type, and the conflicts met on the way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Merged {
    colours: Vec<MapColour>,
    conflicts: Vec<Conflict>,
}

/// Merges the answers (in load order) for the networks of `extra_networks`: the last colour per network wins.
fn merge(extra_networks: u32, answers: &[(ModId, Vec<avenue_mod_api::MapColour>)]) -> Merged {
    let mut by_type: [Option<(u32, &ModId)>; NETWORK_TYPES as usize] = [None; NETWORK_TYPES as usize];
    let mut conflicts = Vec::new();
    for (owner, colours) in answers {
        for colour in colours {
            let network_type = colour.network_type;
            if network_type >= NETWORK_TYPES || extra_networks >> network_type & 1 == 0 {
                continue;
            }
            let slot = &mut by_type[usize::from(network_type)];
            if let Some((argb, earlier)) = *slot
                && earlier != owner
                && argb != colour.argb
            {
                conflicts.push(Conflict { network_type, earlier: earlier.clone(), later: owner.clone() });
            }
            *slot = Some((colour.argb, owner));
        }
    }
    let colours = (0..NETWORK_TYPES)
        .zip(by_type)
        .filter_map(|(network_type, slot)| slot.map(|(argb, _)| MapColour { network_type, argb }))
        .collect();
    Merged { colours, conflicts }
}

/// The palette seam: asks the mods, merges their answers and logs the conflicts; `None` when no mod answers (the
/// map then draws none of its extra networks).
pub(crate) fn palette_hook(input: &MapPaletteInput<'_>) -> Option<Vec<MapColour>> {
    let answers = av_mods::site::transport_map_palette(|| TransportMapPaletteEvent {
        revision: input.revision,
        base: *input.base,
        extra_networks: input.extra_networks,
    });
    if answers.is_empty() {
        return None;
    }
    let merged = merge(input.extra_networks, &answers);
    if !merged.conflicts.is_empty() {
        av_mods::site::with_mods(|mods| {
            for Conflict { network_type, earlier, later } in &merged.conflicts {
                let line = format!(
                    "transport_map_palette: {earlier} and {later} both colour network {network_type}; {later}'s colour is drawn"
                );
                mods.log_for(earlier.as_str(), line.clone());
                mods.log_for(later.as_str(), line);
            }
        });
    }
    Some(merged.colours)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colour(network_type: u8, argb: u32) -> avenue_mod_api::MapColour {
        avenue_mod_api::MapColour { network_type, argb }
    }

    fn id(id: &str) -> ModId {
        ModId::new(id).expect("a valid id")
    }

    /// Behaviour: per network the last answer in load order wins, a hidden colour included; two mods giving one
    /// network different colours make a conflict naming both; a colour for a network the map does not draw (or
    /// past the thirteen types) is ignored; the result is in type order.
    /// Why: the per-key merge of the palette (plan: per-key merging with diagnostics for new maps).
    #[test]
    fn overrides_merge_per_network_in_load_order() {
        let extra = (1 << 7) | (1 << 11) | (1 << 4);
        let answers = vec![
            (id("first"), vec![colour(11, 0xff00_00ff), colour(7, 0xff11_1111), colour(4, 0xff44_4444)]),
            (id("second"), vec![colour(11, 0xff00_ff00), colour(0, 0xffff_ffff), colour(200, 0xffff_ffff)]),
            (id("third"), vec![colour(7, 0x0011_1111), colour(4, 0xff44_4444)]),
        ];
        let merged = merge(extra, &answers);
        assert_eq!(
            merged.colours,
            [
                MapColour { network_type: 4, argb: 0xff44_4444 },
                MapColour { network_type: 7, argb: 0x0011_1111 },
                MapColour { network_type: 11, argb: 0xff00_ff00 },
            ]
        );
        assert_eq!(
            merged.conflicts,
            [
                Conflict { network_type: 11, earlier: id("first"), later: id("second") },
                Conflict { network_type: 7, earlier: id("first"), later: id("third") },
            ],
            "the same colour twice is no conflict"
        );
        assert_eq!(merge(0, &answers), Merged::default(), "with no extra network nothing is styled");
    }
}
