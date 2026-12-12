//! The palette of the transport map's extra networks: per-network colours from the palette seam, compiled once per
//! change of their inputs, with the original map untouched when no extra network is drawn.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use framework::extension::rules::RuleSet;

use super::palette::{self, CORE_NETWORK_FLAGS, CompiledMapPalette, MapExtra};
use super::{K_DEFAULT_COLORS, LayoutGridDims, MAP_INDEX_TO_NETWORK_TYPE, occupant_map_flags};
use crate::extension_hooks::{self, MapColour, MapPaletteInput, test_lock};

const BLUE: u32 = 0xff00_00ff;
const GREEN: u32 = 0xff00_ff00;
const LEGACY: u32 = 0xff12_3456;

fn colour(network_type: u8, argb: u32) -> MapColour {
    MapColour { network_type, argb }
}

fn no_legacy() -> u32 {
    panic!("the legacy colour is read only without an answer")
}

/// Behaviour: two extra networks with different colours on the same map take their own map indices (14 and 15, in
/// type order) and their own colours; packed into the grid they stay distinct and each looks up its own colour.
/// Why: before the palette every extra network shared one map index and one colour.
#[test]
fn two_extra_networks_draw_in_their_own_colours() {
    let answer = [colour(7, BLUE), colour(11, GREEN)];
    let compiled = palette::compile((1 << 7) | (1 << 11), Some(&answer), no_legacy);
    assert_eq!(
        compiled.extras,
        [
            MapExtra { map_index: 14, network_type: 7, argb: BLUE },
            MapExtra { map_index: 15, network_type: 11, argb: GREEN }
        ]
    );
    let dims = LayoutGridDims::new(256, 256);
    let (a, b) = (dims.pack(14, 3, 4).cast_unsigned(), dims.pack(15, 3, 4).cast_unsigned());
    assert_ne!(a & 0xff, b & 0xff, "the two networks are told apart in the grid");
    let looked_up = |packed: u32| compiled.colour(&K_DEFAULT_COLORS, ((packed & 0xff) - 1) as usize);
    assert_eq!((looked_up(a), looked_up(b)), (BLUE, GREEN));
    assert_eq!(compiled.colour(&K_DEFAULT_COLORS, 3), K_DEFAULT_COLORS[3], "the table's colours are unchanged");
}

/// Behaviour: a colour with alpha 0 leaves its network out of the extras and of the map types, so it draws nothing
/// and does not cover the layers below it; the next visible network takes the first free index.
#[test]
fn a_hidden_override_draws_nothing_and_keeps_the_lower_layer() {
    let answer = [colour(7, 0x00ff_ffff), colour(11, GREEN)];
    let compiled = palette::compile((1 << 7) | (1 << 11), Some(&answer), no_legacy);
    assert_eq!(compiled.extras, [MapExtra { map_index: 14, network_type: 11, argb: GREEN }]);
    assert!(compiled.map_types().iter().all(|&(_, nt)| nt != 7));
    assert_eq!(compiled.network_flags(), CORE_NETWORK_FLAGS | (1 << 11), "a hidden network is not read");
}

/// Behaviour: an answer's colour wins over the legacy colour, which is then not even read; for a network answered
/// twice the last colour wins.
#[test]
fn an_explicit_colour_wins_over_the_legacy_colour() {
    let answer = [colour(11, BLUE), colour(11, GREEN)];
    let compiled = palette::compile(1 << 11, Some(&answer), no_legacy);
    assert_eq!(compiled.extras, [MapExtra { map_index: 14, network_type: 11, argb: GREEN }]);
}

/// Behaviour: with no answer every extra network takes the legacy colour, read once; a hidden legacy colour draws
/// none. Why: the transitional case of a requester with no style provider keeps today's map.
#[test]
fn without_a_provider_the_legacy_colour_still_applies() {
    let reads = AtomicU32::new(0);
    let compiled = palette::compile((1 << 7) | (1 << 11), None, || {
        reads.fetch_add(1, Ordering::SeqCst);
        LEGACY
    });
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        compiled.extras,
        [
            MapExtra { map_index: 14, network_type: 7, argb: LEGACY },
            MapExtra { map_index: 15, network_type: 11, argb: LEGACY }
        ]
    );
    assert!(palette::compile(1 << 11, None, || 0x0012_3456).extras.is_empty());
}

/// Behaviour: with an answer, a network it gives no colour is not drawn.
/// Why: installing a style provider must not add or recolour a network it does not style.
#[test]
fn with_a_provider_a_network_it_does_not_style_is_hidden() {
    let compiled = palette::compile((1 << 7) | (1 << 11), Some(&[colour(11, GREEN)]), no_legacy);
    assert_eq!(compiled.extras, [MapExtra { map_index: 14, network_type: 11, argb: GREEN }]);
    assert!(palette::compile(1 << 7, Some(&[]), no_legacy).extras.is_empty());
}

static CALLS: AtomicU32 = AtomicU32::new(0);
static LAST_REVISION: AtomicU64 = AtomicU64::new(0);
static LAST_EXTRA: AtomicU32 = AtomicU32::new(0);

fn counting_hook(input: &MapPaletteInput<'_>) -> Option<Vec<MapColour>> {
    CALLS.fetch_add(1, Ordering::SeqCst);
    LAST_REVISION.store(input.revision, Ordering::SeqCst);
    LAST_EXTRA.store(input.extra_networks, Ordering::SeqCst);
    Some(vec![colour(11, GREEN)])
}

/// Behaviour: with a seam registered, the palette is compiled once per key: two builds with the same inputs ask the
/// seam once; a revision bump, a rules publish and a changed table colour each ask it again, with a new revision.
/// Why: the hook runs once per palette, settings or resource revision, not on every build of the map.
#[test]
fn the_palette_compiles_once_per_revision() {
    let _lock = test_lock::hold();
    CALLS.store(0, Ordering::SeqCst);
    extension_hooks::register_map_palette_hook(counting_hook);
    let mut base = K_DEFAULT_COLORS;
    let want = CompiledMapPalette { extras: vec![MapExtra { map_index: 14, network_type: 11, argb: GREEN }] };
    assert_eq!(palette::current(&base, 1 << 11, no_legacy), want);
    assert_eq!(palette::current(&base, 1 << 11, no_legacy), want);
    assert_eq!(CALLS.load(Ordering::SeqCst), 1, "the same inputs reuse the compiled palette");
    assert_eq!(LAST_EXTRA.load(Ordering::SeqCst), 1 << 11);
    let mut revision = LAST_REVISION.load(Ordering::SeqCst);

    let mut asked_again = |change: &mut dyn FnMut(&mut [u32; 14]), calls: u32| {
        change(&mut base);
        palette::current(&base, 1 << 11, no_legacy);
        assert_eq!(CALLS.load(Ordering::SeqCst), calls);
        let now = LAST_REVISION.load(Ordering::SeqCst);
        assert_ne!(now, revision, "the seam is told the palette changed");
        revision = now;
    };
    asked_again(&mut |_| extension_hooks::bump_map_palette_revision(), 2);
    asked_again(&mut |_| framework::extension::rules::publish(RuleSet::default()), 3);
    asked_again(&mut |base| base[8] = 0xff00_0001, 4);
}

/// Behaviour: with no extra network the palette is the original map's: the nine map types, the original network
/// flags, and neither the seam nor the legacy colour is asked, even with a seam registered.
/// Why: the original game (and every deterministic run) must not change or pay for the palette.
#[test]
fn vanilla_map_is_unchanged() {
    let _lock = test_lock::hold();
    CALLS.store(0, Ordering::SeqCst);
    extension_hooks::register_map_palette_hook(counting_hook);
    let compiled = palette::current(&K_DEFAULT_COLORS, 0, no_legacy);
    assert_eq!(compiled, CompiledMapPalette::vanilla());
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    assert_eq!(compiled.network_flags(), 0x1f4f);
    let nine: Vec<(u32, u32)> = (0u32..).zip(MAP_INDEX_TO_NETWORK_TYPE).collect();
    assert_eq!(compiled.map_types(), nine);
    for index in 0..14 {
        assert_eq!(compiled.colour(&K_DEFAULT_COLORS, index), K_DEFAULT_COLORS[index]);
    }
}

/// The original reading of an occupant's network flags, as the map did it before the extra networks.
fn original_flags(raw: u32, edge_types: impl Fn(u32) -> u32) -> u32 {
    let mut flags = raw & 0x1f4f;
    if flags == 9 {
        let e = edge_types(0);
        let t = ((e & 0x0707_0707).wrapping_add(0x0707_0707)) & 0x0808_0808;
        if t.wrapping_add(0x0fff_ffff) & t == 0 {
            let e = edge_types(3);
            let t = ((e & 0x0707_0707).wrapping_add(0x0707_0707)) & 0x0808_0808;
            flags = if t.wrapping_add(0x0fff_ffff) & t < 1 { 8 } else { 9 };
        }
    }
    flags
}

/// Behaviour: with the original network flags, an occupant's flags read exactly as the original map read them, for
/// every network combination (including the Road-and-Rail cell, whatever its edges) and with stray high bits.
#[test]
fn the_original_flags_read_bit_for_bit() {
    let edges = [0, 0x0000_0002, 0x0202_0202, 0x0404_0404, 0x0000_0700, 0x0707_0707];
    for raw in (0u32..0x2000).chain([0x0010_0009, 0xffff_ffff, 0x8000_0089]) {
        for &road in &edges {
            for &rail in &edges {
                let types = |nt: u32| if nt == 0 { road } else { rail };
                assert_eq!(occupant_map_flags(raw, CORE_NETWORK_FLAGS, types), original_flags(raw, types), "{raw:#x}");
            }
        }
    }
}

/// Behaviour: with extra networks drawn, the occupant filter and an occupant's flags include them, and the
/// Road-and-Rail reading of the map's own networks is unchanged by an extra network on the same cell.
/// Why: network 7 is outside the original flags; without the widening it is never drawn.
#[test]
fn the_occupant_filter_includes_the_extra_networks() {
    let compiled = palette::compile((1 << 7) | (1 << 11), Some(&[colour(7, BLUE), colour(11, GREEN)]), no_legacy);
    let flags = compiled.network_flags();
    assert_eq!(flags, 0x1f4f | (1 << 7));
    let no_edges = |_| 0;
    assert_eq!(occupant_map_flags(1 << 7, flags, no_edges), 1 << 7);
    assert_eq!(occupant_map_flags(9 | (1 << 7), flags, no_edges), original_flags(9, no_edges) | (1 << 7));
    assert_eq!(occupant_map_flags(1 << 5, flags, no_edges), 0, "a network the map does not draw stays out");
}

/// Behaviour: every extra network packs to a low byte of 15..=27, after the nine of the map, and none is a wide
/// network (packed 5, 8, 9) that spreads to its neighbours.
#[test]
fn extras_never_propagate_and_layer_after_the_core() {
    let answer: Vec<MapColour> = (0u8..13).map(|nt| colour(nt, BLUE)).collect();
    let compiled = palette::compile(0x1fff, Some(&answer), no_legacy);
    assert_eq!(compiled.extras.len(), 13 - MAP_INDEX_TO_NETWORK_TYPE.len());
    let dims = LayoutGridDims::new(256, 256);
    let types = compiled.map_types();
    for (position, &(mi, _)) in types.iter().enumerate().skip(MAP_INDEX_TO_NETWORK_TYPE.len()) {
        let low = dims.pack(mi, 1, 2).cast_unsigned() & 0xff;
        assert!((15..=27).contains(&low), "{low}");
        assert_eq!((800u64 >> (low & 63)) & 1, 0, "an extra never spreads");
        assert!(types[..position].iter().all(|&(core, _)| core < mi), "drawn after every layer before it");
    }
}
