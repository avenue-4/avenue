//! The colours of the extra networks of the transport map, compiled once per change of their inputs.
//!
//! The map draws nine networks of its own at map indices 0 to 8; indices 9 to 13 are the zone and lot colours. The
//! `transport_map_extra_networks` rule adds networks; the k-th drawn extra network, in type order, takes map index
//! `14 + k` with its own colour. Packed into the map grid that is `15 + k`, at most 27: never one of the wide
//! networks that spread to their neighbours, and always drawn over the nine of the map.
//!
//! The colours come from the palette seam ([`crate::extension_hooks::map_palette`]). With no seam registered, or
//! when it leaves the game's colours, every extra network takes the one colour the caller's `legacy` gives (the
//! colour the map used before the seam existed). With an answer, a network it gives no colour is not drawn.

use std::cell::RefCell;

use framework::cast::*;

use super::{K_FLAG_FOR_NETWORK_TYPE, MAP_INDEX_TO_NETWORK_TYPE};
use crate::extension_hooks::{self, MapColour, MapPaletteInput};

/// The network flags the map draws with no extra network.
pub(crate) const CORE_NETWORK_FLAGS: u32 = 0x1f4f;

/// The first map index of an extra network.
pub(crate) const FIRST_EXTRA_MAP_INDEX: u32 = 14;

/// One drawn extra network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MapExtra {
    pub(crate) map_index: u32,
    pub(crate) network_type: u32,
    pub(crate) argb: u32,
}

/// What the palette was compiled from: a change of any part compiles it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaletteKey {
    /// The generation of the published rules (the extra networks come from them).
    pub(crate) rules: u64,
    /// [`extension_hooks::map_palette_revision`]: the seam registered or removed, the mods or their settings.
    pub(crate) palette: u64,
    pub(crate) base: [u32; 14],
    pub(crate) extra_networks: u32,
}

/// The drawn extra networks, in map-index order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledMapPalette {
    pub(crate) extras: Vec<MapExtra>,
}

impl CompiledMapPalette {
    /// The palette with no extra network: the original map.
    pub(crate) const fn vanilla() -> CompiledMapPalette {
        CompiledMapPalette { extras: Vec::new() }
    }

    /// The network flags the map reads from its occupants: its own and those of the drawn extra networks.
    pub(crate) fn network_flags(&self) -> u32 {
        self.extras.iter().fold(CORE_NETWORK_FLAGS, |flags, e| flags | K_FLAG_FOR_NETWORK_TYPE[e.network_type as usize])
    }

    /// The (map index, network type) pairs the map walks: the nine of the original, then the drawn extras.
    pub(crate) fn map_types(&self) -> Vec<(u32, u32)> {
        MAP_INDEX_TO_NETWORK_TYPE
            .iter()
            .enumerate()
            .map(|(mi, &nt)| (mi.trunc::<u32>(), nt))
            .chain(self.extras.iter().map(|e| (e.map_index, e.network_type)))
            .collect()
    }

    /// The colour of map index `index`: the table's below the extras, the extra's own from there.
    pub(crate) fn colour(&self, colors: &[u32; 14], index: usize) -> u32 {
        match index.checked_sub(FIRST_EXTRA_MAP_INDEX as usize) {
            None => colors[index],
            Some(k) => self.extras.get(k).map_or(0, |e| e.argb),
        }
    }
}

/// The extra networks of `extra_networks` the map does not draw already, in type order.
fn extra_types(extra_networks: u32) -> impl Iterator<Item = u32> {
    (0..K_FLAG_FOR_NETWORK_TYPE.len().trunc::<u32>())
        .filter(move |&nt| extra_networks >> nt & 1 != 0 && !MAP_INDEX_TO_NETWORK_TYPE.contains(&nt))
}

/// Compiles the palette of `extra_networks`: `answer` is the seam's (`None` without one); `legacy` is asked, at
/// most once, only when there is no answer. A hidden colour (alpha 0) leaves its network off the map, so the layers
/// below it stay visible.
pub(crate) fn compile(
    extra_networks: u32,
    answer: Option<&[MapColour]>,
    legacy: impl FnOnce() -> u32,
) -> CompiledMapPalette {
    let mut legacy = Some(legacy);
    let mut legacy_colour = None;
    let mut extras = Vec::new();
    for network_type in extra_types(extra_networks) {
        let argb = match answer {
            Some(colours) => {
                colours.iter().rev().find(|c| u32::from(c.network_type) == network_type).map_or(0, |c| c.argb)
            }
            None => *legacy_colour.get_or_insert_with(|| legacy.take().map_or(0, |f| f())),
        };
        if argb >> 24 == 0 {
            continue;
        }
        let map_index = FIRST_EXTRA_MAP_INDEX + extras.len().trunc::<u32>();
        extras.push(MapExtra { map_index, network_type, argb });
    }
    CompiledMapPalette { extras }
}

/// The last compiled palette of this thread, its key and the revision handed to the seam with it.
struct Cached {
    key: PaletteKey,
    revision: u64,
    palette: CompiledMapPalette,
}

thread_local! {
    static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

/// The palette of `extra_networks` over the table `base`. With no extra network it is the original map's, and
/// neither the seam nor `legacy` is asked. With a seam registered, it is asked once per [`PaletteKey`]: the same
/// inputs reuse the palette compiled last. Without a seam, `legacy` is asked on every call, as the map always did.
pub(crate) fn current(base: &[u32; 14], extra_networks: u32, legacy: impl FnOnce() -> u32) -> CompiledMapPalette {
    if extra_networks == 0 {
        return CompiledMapPalette::vanilla();
    }
    if !extension_hooks::map_palette_hooked() {
        return compile(extra_networks, None, legacy);
    }
    let key = PaletteKey {
        rules: framework::extension::rules::generation(),
        palette: extension_hooks::map_palette_revision(),
        base: *base,
        extra_networks,
    };
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(cached) = cache.as_ref().filter(|c| c.key == key) {
            return cached.palette.clone();
        }
        let revision = cache.as_ref().map_or(1, |c| c.revision + 1);
        let input = MapPaletteInput { base, extra_networks, revision };
        let answer = extension_hooks::map_palette(&input);
        let palette = compile(extra_networks, answer.as_deref(), legacy);
        *cache = Some(Cached { key, revision, palette: palette.clone() });
        palette
    })
}
