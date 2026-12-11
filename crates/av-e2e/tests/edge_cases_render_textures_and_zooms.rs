//! Bug hunt: drawing a rich city at every zoom and rotation.
//!
//! Kensington (London, a grown city of the game's own data: roads, buildings, water, trees) is
//! opened with drawing on while the time runs (`Game::set_draw_while_running`), then:
//! 1. all five zooms at all four rotations, a screenshot at zooms 1, 3 and 5 of each rotation;
//!    every PNG is checked as a file (signature, IHDR size equal to the screen, IDAT, IEND) and
//!    the frame it holds as pixels (not one flat colour, not all black);
//! 2. a rapid storm of zoom and rotation keys with only one frame between them while the
//!    simulation runs and draws (the texture pool's LRU and the model background loader of B0444,
//!    "buildings pop in slowly when scrolling or zooming out"), then a final set of shots.
//!
//! The null GPU of the headless kernel draws the GUI but leaves the 3D layer black (`Game::shot`);
//! with `SC4TEST_GPU=1` the 3D layer is composed too, and the centre of the view (pure 3D) must
//! then hold a real picture that changes with the zoom.
//!
//! What must hold everywhere: no panic, no dialog left open, the camera always valid,
//! `check_state` after each step. Each test boots its own game in a child process and skips
//! without game data.

mod common;

use std::path::Path;

use av_e2e::{Game, e2e_test, original};
use common::camera;

/// The PNG signature (PNG spec 5.2).
const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// What one captured frame looks like.
#[derive(Clone, Debug)]
struct Frame {
    name: String,
    bytes: u64,
    colours: usize,
    non_black: f64,
    luma_var: f64,
    /// The same over the middle third of the screen (the 3D view only, no panel).
    centre_non_black: f64,
    centre_var: f64,
    /// A cheap hash of the middle third, to tell two zooms apart.
    centre_hash: u64,
}

fn gpu() -> bool {
    std::env::var_os("SC4TEST_GPU").is_some()
}

/// Checks the PNG container of `path`: signature, IHDR first with the screen's size and 8-bit
/// RGBA, at least one IDAT, IEND last. Returns the file size.
fn check_png(path: &Path, w: u32, h: u32) -> Result<u64, String> {
    let f = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if f.len() < 8 + 25 + 12 || f[..8] != PNG_SIG {
        return Err(format!("{}: not a PNG ({} bytes)", path.display(), f.len()));
    }
    let be = |o: usize| u32::from_be_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]);
    let mut at = 8;
    let mut chunks = Vec::new();
    while at + 12 <= f.len() {
        let len = be(at) as usize;
        let kind = String::from_utf8_lossy(&f[at + 4..at + 8]).into_owned();
        if at + 12 + len > f.len() {
            return Err(format!("{}: chunk {kind} runs past the end", path.display()));
        }
        if kind == "IHDR" {
            let (pw, ph) = (be(at + 8), be(at + 12));
            let (depth, colour) = (f[at + 16], f[at + 17]);
            if (pw, ph) != (w, h) || depth != 8 || colour != 6 {
                return Err(format!(
                    "{}: IHDR {pw}x{ph} depth {depth} colour {colour}, want {w}x{h} 8-bit RGBA",
                    path.display()
                ));
            }
        }
        chunks.push(kind);
        at += 12 + len;
    }
    let idat = chunks.iter().filter(|c| *c == "IDAT").count();
    if chunks.first().map(String::as_str) != Some("IHDR")
        || idat == 0
        || chunks.last().map(String::as_str) != Some("IEND")
    {
        return Err(format!("{}: chunks {chunks:?}", path.display()));
    }
    Ok(f.len() as u64)
}

/// Pixel statistics of an RGBA buffer `w` x `h`, over all of it and over its middle third.
fn stats(rgba: &[u8], w: u32, h: u32) -> (usize, f64, f64, f64, f64, u64) {
    let (w, h) = (w as usize, h as usize);
    let mut colours = std::collections::HashSet::new();
    let (mut n, mut nb, mut sum, mut sq) = (0f64, 0f64, 0f64, 0f64);
    let (mut cn, mut cnb, mut csum, mut csq) = (0f64, 0f64, 0f64, 0f64);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let i = (y * w + x) * 4;
            let Some(p) = rgba.get(i..i + 4) else { continue };
            let luma = 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
            if colours.len() < 4096 {
                colours.insert((p[0], p[1], p[2]));
            }
            n += 1.0;
            sum += luma;
            sq += luma * luma;
            if luma > 8.0 {
                nb += 1.0;
            }
            if x >= w / 3 && x < 2 * w / 3 && y >= h / 3 && y < 2 * h / 3 {
                cn += 1.0;
                csum += luma;
                csq += luma * luma;
                if luma > 8.0 {
                    cnb += 1.0;
                }
                for b in &p[..3] {
                    hash ^= *b as u64;
                    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
    }
    let var = |s: f64, q: f64, k: f64| if k > 0.0 { q / k - (s / k) * (s / k) } else { 0.0 };
    let frac = |a: f64, k: f64| if k > 0.0 { a / k } else { 0.0 };
    (colours.len(), frac(nb, n), var(sum, sq, n), frac(cnb, cn), var(csum, csq, cn), hash)
}

/// A screenshot named `name`, checked as a PNG file and as pixels.
fn capture(g: &Game, name: &str) -> Result<Frame, String> {
    let shot = original!(
        "cSC4View3DWin::ProcessCommand",
        "every zoom and rotation command redraws the view; the frame is never left blank"
    );
    let path = g.shot(format!("{name}.png"))?;
    let (w, h) = g.k.gs.physical_size();
    let bytes = check_png(&path, w, h).map_err(|e| g.explain(&format!("{shot}: {e}")))?;
    let rgba = g.k.gs.screen_rgba();
    g.ensure(rgba.len() == (w * h * 4) as usize, format!("{name}: {} bytes of pixels for {w}x{h}", rgba.len()))?;
    let (colours, non_black, luma_var, centre_non_black, centre_var, centre_hash) = stats(&rgba, w, h);
    let f = Frame {
        name: name.to_string(),
        bytes,
        colours,
        non_black,
        luma_var,
        centre_non_black,
        centre_var,
        centre_hash,
    };
    g.note(format!("{f:?}"));
    g.ensure(f.bytes > 1024, format!("{shot}: {name} is a {}-byte PNG", f.bytes))?;
    g.ensure(f.colours >= 8, format!("{shot}: {name} has {} colours: a flat frame", f.colours))?;
    g.ensure(f.non_black > 0.01, format!("{shot}: {name} is black ({:.4} of the pixels lit)", f.non_black))?;
    g.ensure(f.luma_var > 1.0, format!("{shot}: {name} is uniform (luma variance {:.3})", f.luma_var))?;
    if gpu() {
        g.ensure(
            f.centre_non_black > 0.5 && f.centre_var > 1.0,
            format!("{shot}: {name}: the 3D view is blank or flat with SC4TEST_GPU=1 ({f:?})"),
        )?;
    }
    Ok(f)
}

/// Presses the zoom key of `zoom` (1..=5) and checks the camera.
fn zoom_to(g: &Game, zoom: u32) -> Result<(i32, i32), String> {
    g.key(&zoom.to_string())?;
    g.frames(3);
    let (z, r) = camera().ok_or_else(|| g.explain("no camera after a zoom key"))?;
    g.ensure((0..=5).contains(&z) && (0..4).contains(&r), format!("camera ({z}, {r}) after zoom key {zoom}"))?;
    Ok((z, r))
}

/// Opens Kensington paused with drawing on.
fn open_kensington(g: &Game) -> Result<(), String> {
    g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
    g.ensure(g.k.city_name().as_deref() == Some("Kensington"), format!("the city is {:?}", g.k.city_name()))?;
    g.set_draw_while_running(true);
    g.frames(10);
    g.check_state()
}

e2e_test!(
    /// Every zoom at every rotation of Kensington, shots at zooms 1, 3 and 5: every PNG valid, every
    /// frame lit and varied; with a GPU the 3D view differs between zoom 1 and zoom 5.
    fn every_zoom_and_rotation_renders_a_valid_frame(g) {
        let cam = original!("cSC4View3DWin::ProcessCommand", "keys 1..5 are Zoom0..4, PageUp RotateCW: the camera steps through five zooms and four rotations");
        open_kensington(g)?;
        let mut frames = Vec::new();
        let mut rotations = std::collections::BTreeSet::new();
        for r in 0..4 {
            let mut zooms = Vec::new();
            for k in 1..=5u32 {
                let (z, rot) = zoom_to(g, k)?;
                zooms.push(z);
                rotations.insert(rot);
                if matches!(k, 1 | 3 | 5) {
                    frames.push((k, capture(g, &format!("rot{r}_zoom{k}"))?));
                }
            }
            g.ensure(zooms.windows(2).all(|w| w[0] <= w[1]) && zooms[4] > zooms[0], format!("{cam}: zooms after keys 1..5 at rotation step {r}: {zooms:?}"))?;
            g.key("pageup")?;
            g.frames(3);
            g.check_state()?;
        }
        g.ensure(rotations.len() == 4, format!("{cam}: four PageUps showed rotations {rotations:?}"))?;
        g.ensure(frames.len() == 12, format!("{} frames captured, want 12", frames.len()))?;
        if gpu() {
            for r in 0..4 {
                let near = frames.iter().find(|(k, f)| *k == 5 && f.name.starts_with(&format!("rot{r}_")));
                let far = frames.iter().find(|(k, f)| *k == 1 && f.name.starts_with(&format!("rot{r}_")));
                if let (Some((_, a)), Some((_, b))) = (near, far) {
                    g.ensure(a.centre_hash != b.centre_hash, format!("{cam}: zoom 1 and zoom 5 draw the same 3D picture at rotation step {r}"))?;
                }
            }
        } else {
            g.note("null GPU: the 3D layer is black, only the GUI is checked (SC4TEST_GPU=1 checks the 3D view)");
        }
        g.finish()
    }
);

e2e_test!(
    /// A storm of zoom and rotation keys with one frame between them while the simulation runs and
    /// draws, then shots at zooms 1, 3 and 5: the camera stays valid, the city stays sound, and the
    /// frames after the storm are valid and lit (B0444's streaming must not leave a blank view).
    fn zoom_and_rotation_storm_while_the_city_runs(g) {
        let stream = original!("cSC4View3DWin::ProcessCommand", "zoom and rotation commands may come every frame; the view redraws with whatever models and textures are loaded");
        open_kensington(g)?;
        let d0 = g.date()?;
        g.k.exec("SimSpeedFast");
        g.resume();
        let keys = ["1", "5", "pageup", "3", "2", "pagedown", "4", "5", "1", "pageup", "pageup", "3"];
        for round in 0..6 {
            for k in keys {
                g.key(k)?;
                g.frames(1);
                let (z, r) = camera().ok_or_else(|| g.explain("no camera during the storm"))?;
                g.ensure((0..=5).contains(&z) && (0..4).contains(&r), format!("{stream}: camera ({z}, {r}) after {k} in round {round}"))?;
            }
            g.check_state()?;
        }
        g.pause();
        let d1 = g.date()?;
        g.note(format!("storm: date {d0:?} -> {d1:?}"));
        g.ensure(d1.day_number >= d0.day_number, format!("the date went back during the storm: {d0:?} -> {d1:?}"))?;
        // A few days with drawing on, then the frames after the storm.
        g.run_days(5)?;
        for k in [1u32, 3, 5] {
            zoom_to(g, k)?;
            g.frames(10);
            capture(g, &format!("after_storm_zoom{k}"))?;
        }
        g.check_state()?;
        g.finish()
    }
);
