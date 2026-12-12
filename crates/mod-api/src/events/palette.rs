//! The events API 1.2 adds: the palette of the transport map (hook 73).
//!
//! The map draws nine networks of its own. A rule (`TransportMapExtraNetworks`) adds others; this hook styles them:
//! every subscriber answers a colour per network, and per network the last answer in load order wins. A network no
//! subscriber styles is not drawn. A mod can only style the networks the event lists: it never adds one to the map.

use crate::wire::wire_struct;

/// The most colours one answer to [`TransportMapPaletteEvent`] may hold: one per network type.
pub const MAX_MAP_COLOURS: usize = 13;

/// The index of the Road's colour in [`TransportMapPaletteEvent::base`].
pub const MAP_ROAD_COLOUR: usize = 3;

/// The index of the Highway's colour in [`TransportMapPaletteEvent::base`].
pub const MAP_HIGHWAY_COLOUR: usize = 8;

/// The transport map builds its palette (hook 73), once per change of its inputs. Render only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TransportMapPaletteEvent {
    /// A number that changes whenever an input of the palette changed (the mods, their settings, the rules or the
    /// colours below), so a mod that caches its answer knows when to compute it again.
    pub revision: u64,
    /// The map's own colours (ARGB), by map index: the nine networks at 0 to 8, then the zone and lot colours.
    /// A colour whose alpha is 0 is not drawn.
    pub base: [u32; 14],
    /// The extra networks the map draws this time, one bit per network type.
    pub extra_networks: u32,
}

impl TransportMapPaletteEvent {
    /// The network types of [`Self::extra_networks`], in type order.
    pub fn networks(&self) -> impl Iterator<Item = u8> + '_ {
        (0..u8::try_from(MAX_MAP_COLOURS).unwrap_or(u8::MAX)).filter(|&nt| self.extra_networks >> nt & 1 != 0)
    }

    /// The colour of a network whose own colour is `own`: that colour when there is one, else the Highway's when
    /// it is drawn, else the Road's when it is drawn, else hidden (0).
    #[must_use]
    pub fn colour_or_fallback(&self, own: Option<u32>) -> u32 {
        if let Some(colour) = own {
            return colour;
        }
        [MAP_HIGHWAY_COLOUR, MAP_ROAD_COLOUR].into_iter().map(|at| self.base[at]).find(|c| c >> 24 != 0).unwrap_or(0)
    }
}

/// One network's colour on the transport map: ARGB; an alpha of 0 hides the network.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct MapColour {
    pub network_type: u8,
    pub argb: u32,
}

impl MapColour {
    /// Whether the colour hides its network (alpha 0).
    #[must_use]
    pub const fn is_hidden(self) -> bool {
        self.argb >> 24 == 0
    }
}

wire_struct!(TransportMapPaletteEvent { revision, base, extra_networks });
wire_struct!(MapColour { network_type, argb });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Wire, from_bytes, to_bytes};
    use std::fmt::Debug;
    use std::fmt::Write as _;

    fn hex<T: Wire + PartialEq + Debug>(value: &T) -> String {
        let bytes = to_bytes(value);
        assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(value));
        bytes.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
    }

    /// Behaviour: the palette event and its answer encode to exactly these bytes.
    /// Why: the layouts are frozen for 1.x the moment they ship; an older guest's decoder refuses trailing bytes,
    /// so a field added later would silently turn the hook off for every such guest.
    #[test]
    fn palette_layouts_are_pinned() {
        let base: [u32; 14] = std::array::from_fn(|i| 0xff00_0000 | u32::try_from(i).expect("fits"));
        let event = TransportMapPaletteEvent { revision: 0x0102_0304_0506_0708, base, extra_networks: 0x0880 };
        let base_hex: String = (0u8..14).map(|i| format!("{i:02x}0000ff")).collect();
        assert_eq!(hex(&event), "0807060504030201".to_owned() + &base_hex + "80080000");
        assert_eq!(hex(&MapColour { network_type: 7, argb: 0xff00_00ff }), "07ff0000ff");
        let answer = vec![MapColour { network_type: 11, argb: 0x00ff_00ff }];
        assert_eq!(hex(&answer), "01000000".to_owned() + "0b" + "ff00ff00");
    }

    /// Behaviour: the event lists the extra networks in type order, and nothing past the thirteen types.
    #[test]
    fn the_event_lists_its_networks_in_type_order() {
        let event =
            TransportMapPaletteEvent { revision: 0, base: [0; 14], extra_networks: (1 << 11) | (1 << 7) | (1 << 20) };
        assert_eq!(event.networks().collect::<Vec<_>>(), [7, 11]);
    }

    /// Behaviour: a network's own colour wins; without one the Highway's when drawn, else the Road's when drawn,
    /// else hidden. Why: the order the map used for its extra networks before the palette was a hook.
    #[test]
    fn the_fallback_is_the_highway_then_the_road_then_hidden() {
        let event = |road: u32, highway: u32| {
            let mut base = [0xffff_ffff; 14];
            base[MAP_ROAD_COLOUR] = road;
            base[MAP_HIGHWAY_COLOUR] = highway;
            TransportMapPaletteEvent { revision: 0, base, extra_networks: 0 }
        };
        let (road, highway) = (0xff11_2233, 0x8044_5566);
        assert_eq!(event(road, highway).colour_or_fallback(Some(0xff00_ff00)), 0xff00_ff00);
        assert_eq!(event(road, highway).colour_or_fallback(Some(0)), 0, "an own hidden colour stays hidden");
        assert_eq!(event(road, highway).colour_or_fallback(None), highway);
        assert_eq!(event(road, 0x0044_5566).colour_or_fallback(None), road);
        assert_eq!(event(0x0011_2233, 0x0044_5566).colour_or_fallback(None), 0);
    }

    /// Behaviour: a colour with alpha 0 hides its network, whatever its other channels.
    #[test]
    fn alpha_zero_hides() {
        assert!(MapColour { network_type: 11, argb: 0x00ff_ffff }.is_hidden());
        assert!(!MapColour { network_type: 11, argb: 0x0100_0000 }.is_hidden());
    }
}
