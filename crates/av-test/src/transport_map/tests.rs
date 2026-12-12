use std::sync::{Mutex, MutexGuard, PoisonError};

use super::*;

/// The rules and the seam are one per process: the tests that publish or register take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn vertex(x: f32, y: f32, z: f32, color: u32) -> VertexV3FC4UB {
    VertexV3FC4UB { x, y, z, color }
}

fn sample() -> Vec<VertexV3FC4UB> {
    vec![vertex(0.0, 1.5, 16.0, 0xff00_00ff), vertex(16.0, 2.0, 16.0, 0x00ff_00ff), vertex(8.0, 1.75, 8.0, 0x0000_ffff)]
}

fn input() -> MapPaletteInput<'static> {
    static BASE: [u32; 14] = [0; 14];
    MapPaletteInput { base: &BASE, extra_networks: 0x800, revision: 1 }
}

const RED: MapColour = MapColour { network_type: 5, argb: 0xffff_0000 };
const GREEN: MapColour = MapColour { network_type: 11, argb: 0xff00_ff00 };

/// The hash is the FNV-1a 64 of the little-endian words `x y z colour` of each vertex (the values come from an
/// independent Python computation), so a recorded golden stays comparable across builds.
#[test]
fn the_hash_is_the_pinned_fnv_of_the_vertex_words() {
    assert_eq!(hash_vertices(&[]), 0xcbf2_9ce4_8422_2325);
    assert_eq!(hash_vertices(&sample()[..2]), 0x6d84_c818_3e0c_2091);
    assert_eq!(hash_vertices(&sample()), 0x66ec_d85d_e2b3_d8c2);
}

/// A moved vertex, a recoloured vertex and a reordered buffer are all different pictures.
#[test]
fn the_hash_sees_position_colour_and_order() {
    let base = sample();
    let mut moved = base.clone();
    moved[1].y = 2.5;
    let mut recoloured = base.clone();
    recoloured[2].color = 0x0000_feff;
    let mut reordered = base.clone();
    reordered.swap(0, 1);
    for other in [moved, recoloured, reordered] {
        assert_ne!(hash_vertices(&other), hash_vertices(&base));
    }
}

/// The summary names each colour once as `rrggbbaa` (the buffer's bytes are RGBA) with its vertex count.
#[test]
fn the_summary_counts_each_colour_once() {
    let mut vertices = sample();
    vertices.push(vertex(1.0, 1.0, 1.0, 0xff00_00ff));
    assert_eq!(colour_summary(&vertices), "ff0000ff:2 ff00ff00:1 ffff0000:1");
    assert_eq!(colour_summary(&[]), "");
}

/// The Lua arguments name the setups; a bad mode or pair is refused.
#[test]
fn the_lua_arguments_name_the_setups() {
    assert_eq!(Setup::parse("vanilla", 5, &[]), Ok(Setup::Vanilla));
    assert_eq!(Setup::parse("vanilla_seam", 5, &[]), Ok(Setup::VanillaWithSeam));
    assert_eq!(Setup::parse("unstyled", 0x800, &[]), Ok(Setup::Unstyled(0x800)));
    assert!(Setup::parse("legacy", 0x800, &[]).is_err(), "the legacy colour is gone");
    assert_eq!(
        Setup::parse("styled", 0x820, &[(5.0, f64::from(RED.argb)), (11.0, f64::from(GREEN.argb))]),
        Ok(Setup::Styled { mask: 0x820, colours: vec![RED, GREEN] })
    );
    assert!(Setup::parse("styled", 0x820, &[(13.0, 1.0)]).is_err());
    assert!(Setup::parse("styled", 0x820, &[(5.0, -1.0)]).is_err());
    assert!(Setup::parse("coloured", 0, &[]).is_err());
}

/// A styled setup answers through the real seam, the rule carries its mask, and dropping the guard puts both back.
#[test]
fn a_styled_setup_answers_through_the_real_seam_and_is_taken_back() {
    let _turn = turn();
    assert!(!extension_hooks::map_palette_hooked());
    let before = rules::with_current(|r| r.transport_map_extra_networks);
    let guard = Guard::apply(&Setup::Styled { mask: 0x820, colours: vec![RED, GREEN] }).unwrap();
    assert!(extension_hooks::map_palette_hooked());
    assert_eq!(rules::with_current(|r| r.transport_map_extra_networks), 0x820);
    assert_eq!(extension_hooks::map_palette(&input()), Some(vec![RED, GREEN]));
    assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    drop(guard);
    assert!(!extension_hooks::map_palette_hooked());
    assert_eq!(rules::with_current(|r| r.transport_map_extra_networks), before);
    assert_eq!(extension_hooks::map_palette(&input()), None);
}

/// The unstyled setup has no provider; the vanilla-with-seam one has an empty one and no extra network.
#[test]
fn unstyled_has_no_provider_and_vanilla_with_seam_has_a_silent_one() {
    let _turn = turn();
    {
        let _guard = Guard::apply(&Setup::Unstyled(0x800)).unwrap();
        assert!(!extension_hooks::map_palette_hooked());
        assert_eq!(rules::with_current(|r| r.transport_map_extra_networks), 0x800);
    }
    {
        let _guard = Guard::apply(&Setup::VanillaWithSeam).unwrap();
        assert!(extension_hooks::map_palette_hooked());
        assert_eq!(rules::with_current(|r| r.transport_map_extra_networks), 0);
        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    }
    assert!(!extension_hooks::map_palette_hooked());
}

/// The game registers its own palette provider at boot (it answers nothing without mods): a setup takes it out
/// for the capture, and the slot holds only the setup's provider while it lasts.
#[test]
fn a_setup_takes_the_boot_provider_out_of_the_slot() {
    let _turn = turn();
    extension_hooks::register_map_palette_hook(|_| Some(vec![RED]));
    {
        let _guard = Guard::apply(&Setup::Unstyled(0x800)).unwrap();
        assert!(!extension_hooks::map_palette_hooked(), "unstyled means no provider at all");
    }
    extension_hooks::register_map_palette_hook(|_| Some(vec![RED]));
    {
        let _guard = Guard::apply(&Setup::Styled { mask: 0x820, colours: vec![GREEN] }).unwrap();
        assert_eq!(
            extension_hooks::map_palette(&input()),
            Some(vec![GREEN]),
            "the setup's provider answers, not the boot's"
        );
    }
    assert!(!extension_hooks::map_palette_hooked());
}

/// Without a city the capture says so instead of building a map.
#[test]
fn a_capture_needs_a_city() {
    let _turn = turn();
    assert_eq!(capture(&Setup::Vanilla), Err("no city".into()));
    assert!(!extension_hooks::map_palette_hooked());
}
