//! A deterministic capture of the transport map (the network layout view): the hash of its vertex buffer, the
//! colours it draws and how many times the palette seam was asked.
//!
//! The map is a list of coloured triangles (`NetworkLayoutView::vertices`: position and RGBA of each vertex); the
//! pixels on screen are those triangles through the camera, so equal buffers are equal pictures and a changed
//! colour or a changed cell is a changed buffer. The capture builds a fresh view over the open city
//! (`init` reads the colour table, `rebuild_map` walks the city's network occupants) and hashes the buffer with
//! FNV-1a 64 over `x, y, z` (the `f32` bits) and the colour word of every vertex, in order.
//!
//! One capture runs under one [`Setup`], which publishes the `transport_map_extra_networks` rule and, for a styled
//! setup, registers a fake palette provider in the real seam (`av_networks::extension_hooks`, the one a mod's
//! palette hook is registered in). Dropping the guard puts the rules and the seam back.
//!
//! The vanilla setup uses nothing but what existed before the palette seam (the rule, a fresh view, its buffer), so
//! the same capture code yields the value of the code before the seam. An extra network no provider styles is not
//! drawn, so the unstyled setup's map is the vanilla map.
//!
//! The Lua entry is `sc4test.transport_map(mode, mask [, type, argb, ...])` -> `hash, vertices, colours, calls`:
//! - `mode` `"vanilla"`: no extra network, no provider. `mask` is ignored.
//! - `"vanilla_seam"`: no extra network, a provider that must never be asked.
//! - `"unstyled"`: the extra networks of `mask`, no provider: none of them is drawn.
//! - `"styled"`: the extra networks of `mask`, a provider answering the (network type, ARGB) pairs given.
//! - `hash`: 16 hex digits; `vertices`: the buffer's length; `colours`: `rrggbbaa:count` words, in colour order,
//!   separated by spaces; `calls`: how many times the provider was asked.

use std::collections::BTreeMap;
use std::ffi::c_int;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use av_iface::prelude::ctx;
use av_networks::extension_hooks::{self, MapColour, MapPaletteInput};
use av_networks::network_layout_view::{NetworkLayoutView, VertexV3FC4UB};
use framework::cast::*;
use framework::extension::rules::{self, RuleSet};
use lua50_sys::*;

use crate::lua::{Ret, arg_num, arg_str, guarded, nil_msg};

/// What a capture runs under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setup {
    /// No extra network, no provider.
    Vanilla,
    /// No extra network, a provider registered: it must never be asked.
    VanillaWithSeam,
    /// The extra networks of the mask, no provider: none of them is drawn.
    Unstyled(u32),
    /// The extra networks of the mask, a provider answering `colours`.
    Styled { mask: u32, colours: Vec<MapColour> },
}

impl Setup {
    /// The extra networks the setup publishes.
    fn mask(&self) -> u32 {
        match self {
            Setup::Vanilla | Setup::VanillaWithSeam => 0,
            Setup::Unstyled(mask) | Setup::Styled { mask, .. } => *mask,
        }
    }

    /// What the fake provider answers, or `None` with no provider.
    fn answer(&self) -> Option<Vec<MapColour>> {
        match self {
            Setup::Vanilla | Setup::Unstyled(_) => None,
            Setup::VanillaWithSeam => Some(Vec::new()),
            Setup::Styled { colours, .. } => Some(colours.clone()),
        }
    }

    /// The setup the Lua entry's arguments name: `mode`, `mask` and (network type, ARGB) pairs.
    fn parse(mode: &str, mask: u32, pairs: &[(f64, f64)]) -> Result<Setup, String> {
        match mode {
            "vanilla" => Ok(Setup::Vanilla),
            "vanilla_seam" => Ok(Setup::VanillaWithSeam),
            "unstyled" => Ok(Setup::Unstyled(mask)),
            "styled" => {
                let mut colours = Vec::with_capacity(pairs.len());
                for &(network, argb) in pairs {
                    if !(0.0..13.0).contains(&network) || !(0.0..=f64::from(u32::MAX)).contains(&argb) {
                        return Err(format!("styled: bad pair {network} {argb}"));
                    }
                    colours.push(MapColour { network_type: network.trunc_sat::<u8>(), argb: argb.trunc_sat::<u32>() });
                }
                Ok(Setup::Styled { mask, colours })
            }
            _ => Err(format!("transport_map: unknown mode {mode:?}")),
        }
    }
}

/// What the fake provider answers and how often it was asked (the seam's hook is a plain function).
static ANSWER: Mutex<Vec<MapColour>> = Mutex::new(Vec::new());
static CALLS: AtomicU32 = AtomicU32::new(0);

/// The fake palette provider: counts the call and gives the answer of the setup.
fn fake_provider(_input: &MapPaletteInput<'_>) -> Option<Vec<MapColour>> {
    CALLS.fetch_add(1, Ordering::SeqCst);
    Some(ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
}

/// A setup in force: the rules and the seam as the setup left them, put back when dropped.
pub struct Guard {
    previous: RuleSet,
    registered: bool,
}

impl Guard {
    /// Publishes the setup's rule and registers its provider. The provider the game registered at boot (it
    /// answers nothing without mods, and the kernel runs none) is taken out for the capture and not put back: the
    /// slot is the setup's alone, so "no provider" really is none.
    pub fn apply(setup: &Setup) -> Result<Guard, String> {
        if extension_hooks::map_palette_hooked() {
            extension_hooks::unregister_map_palette_hook();
        }
        let previous = (*rules::current()).clone();
        let published = RuleSet { transport_map_extra_networks: setup.mask(), ..previous.clone() };
        let guard = Guard { previous, registered: setup.answer().is_some() };
        rules::publish(published);
        CALLS.store(0, Ordering::SeqCst);
        if let Some(answer) = setup.answer() {
            *ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = answer;
            extension_hooks::register_map_palette_hook(fake_provider);
        }
        Ok(guard)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.registered {
            extension_hooks::unregister_map_palette_hook();
        }
        rules::publish(self.previous.clone());
    }
}

/// FNV-1a 64 over `x, y, z` (the `f32` bits) and the colour word of every vertex, little-endian, in order.
#[must_use]
pub fn hash_vertices(vertices: &[VertexV3FC4UB]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |word: u32| {
        for byte in word.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for v in vertices {
        feed(v.x.to_bits());
        feed(v.y.to_bits());
        feed(v.z.to_bits());
        feed(v.color);
    }
    hash
}

/// `rrggbbaa:count` words, in colour order, one per distinct vertex colour (the buffer holds RGBA bytes).
#[must_use]
pub fn colour_summary(vertices: &[VertexV3FC4UB]) -> String {
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    for v in vertices {
        *counts.entry(v.color.swap_bytes()).or_default() += 1;
    }
    let mut out = String::new();
    for (colour, n) in counts {
        if !out.is_empty() {
            out.push(' ');
        }
        let _ = write!(out, "{colour:08x}:{n}");
    }
    out
}

/// One capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub hash: u64,
    pub vertices: usize,
    pub colours: String,
    /// How many times the provider was asked while the map was built.
    pub calls: u32,
}

/// Builds the map of the open city under `setup` and captures its buffer.
pub fn capture(setup: &Setup) -> Result<Capture, String> {
    if ctx().try_city().is_none() {
        return Err("no city".into());
    }
    let _guard = Guard::apply(setup)?;
    let view = NetworkLayoutView::new();
    view.init();
    view.rebuild_map();
    let vertices = view.vertices.borrow();
    Ok(Capture {
        hash: hash_vertices(&vertices),
        vertices: vertices.len(),
        colours: colour_summary(&vertices),
        calls: CALLS.load(Ordering::SeqCst),
    })
}

/// `transport_map(mode, mask [, type, argb, ...])` -> `hash, vertices, colours, calls` (the module doc).
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_transport_map(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let mode = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this function was called with.
    let mask = unsafe { arg_num(l, 2) };
    let mut pairs = Vec::new();
    let mut i = 3;
    // SAFETY: `l` is the live Lua state this function was called with.
    while let (Some(network), Some(argb)) = unsafe { (arg_num(l, i), arg_num(l, i + 1)) } {
        pairs.push((network, argb));
        i += 2;
    }
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let (Some(mode), Some(mask)) = (mode, mask) else {
                return nil_msg("transport_map(mode, mask [, type, argb, ...])");
            };
            let mask = mask.trunc_sat::<u32>();
            match Setup::parse(&mode, mask, &pairs).and_then(|s| capture(&s)) {
                Ok(c) => vec![
                    Ret::Str(format!("{:016x}", c.hash)),
                    Ret::Num(c.vertices.to_f64_lossy()),
                    Ret::Str(c.colours),
                    Ret::Num(f64::from(c.calls)),
                ],
                Err(e) => nil_msg(e),
            }
        })
    }
}

#[cfg(test)]
mod tests;
