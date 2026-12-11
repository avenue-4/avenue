//! Measures the Blitz backend on a built-in HUD theme: `cargo run --release -p avenue-ui-blitz --example bench
//! [theme]` (Modern L when no theme is named; the default theme runs on the full sample city of its tests).
//!
//! Prints the cost of a full repaint and of the small updates a running city causes (the date ticking, the
//! funds changing, a speed change, a hover), split into the template render and tree patch, style and layout,
//! and the raster.

use std::time::{Duration, Instant};

use avenue_ui::{
    DEFAULT_THEME, FALLBACK_THEME, Size, ThemeSet, UiBackend, UiInput, UiLayer, UiSession, UiStateSnapshot,
};
use avenue_ui_blitz::BlitzBackend;

/// The state the bench starts from: the console sample for the default theme, a small city for the others.
fn state(theme: &str) -> UiStateSnapshot {
    if ThemeSet::builtin_id(theme) == DEFAULT_THEME {
        return serde_json::from_str(include_str!("../tests/common/console.json")).expect("the console sample parses");
    }
    let mut state = UiStateSnapshot::default();
    state.city.name = "Porto Sereno".into();
    state.city.population = 184_302;
    state.city.mode = "mayor".into();
    state.city.rating = 68;
    state.funds.balance = 1_284_220;
    state.funds.monthly_net = 2_250;
    state.date.label = "Mar 2004".into();
    state.speed = 2;
    state.rci.residential = 0.62;
    state.rci.commercial = 0.28;
    state.rci.industrial = -0.35;
    state.camera.zoom = 4;
    state
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn ms(d: Duration) -> String {
    format!("{:7.3} ms", d.as_secs_f64() * 1000.0)
}

/// Runs `change` then a paint, `rounds` times, and prints the medians.
fn measure(
    name: &str,
    session: &mut UiSession<BlitzBackend>,
    layer: &mut UiLayer,
    rounds: usize,
    mut change: impl FnMut(&mut UiSession<BlitzBackend>, usize),
) {
    let (mut update, mut resolve, mut raster, mut total) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut area = [0; 4];
    for round in 0..rounds {
        // Let any transition of the previous round finish, outside the measurement.
        while session.tick(1.0) {
            session.paint(layer);
        }
        session.paint(layer);
        let started = Instant::now();
        change(session, round);
        let changed = Instant::now();
        session.paint(layer);
        let stats = session.backend().stats();
        update.push(changed - started);
        resolve.push(stats.resolve);
        raster.push(stats.raster);
        total.push(started.elapsed());
        area = stats.area;
    }
    println!(
        "{name:<34} total {}  = update {} + layout {} + raster {}   area {}x{} ({} px)",
        ms(median(total)),
        ms(median(update)),
        ms(median(resolve)),
        ms(median(raster)),
        area[2],
        area[3],
        area[2] * area[3],
    );
}

fn run(theme: &str, width: u32, height: u32, scale: f32) {
    let state = || state(theme);
    println!("\n== {width}x{height} at scale {scale} ==");
    let size = Size { width, height };
    let started = Instant::now();
    let themes = ThemeSet::builtin(theme);
    let loaded = started.elapsed();
    let mut session = UiSession::new(BlitzBackend::new(size, scale), themes, size, scale);
    session.set_state(&state());
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    println!("start: themes {}, first frame in total {}", ms(loaded), ms(started.elapsed()));

    let rounds = 60;
    measure("full repaint, nothing changed", &mut session, &mut layer, rounds, |s, _| s.backend_mut().invalidate());
    measure("status bar: the date ticks", &mut session, &mut layer, rounds, |s, i| {
        let mut next = state();
        next.date.label = format!("{} 20{:02}", ["Jan", "Feb", "Mar", "Apr"][i % 4], i % 90 + 10);
        s.set_state(&next);
    });
    measure("funds change (bar + city pill)", &mut session, &mut layer, rounds, |s, i| {
        let mut next = state();
        next.funds.balance += i as i64 * 137 + 1;
        s.set_state(&next);
    });
    measure("speed change (button states)", &mut session, &mut layer, rounds, |s, i| {
        let mut next = state();
        next.speed = (i % 3) as u8 + (i % 2) as u8;
        s.set_state(&next);
    });
    let buttons = session.backend_mut().query(if ThemeSet::builtin_id(theme) == DEFAULT_THEME {
        "[data-speed]"
    } else {
        ".av-spd"
    });
    measure("hover moves to another button", &mut session, &mut layer, rounds, |s, i| {
        let (x, y) = buttons[i % buttons.len()].rect.center();
        s.input(&UiInput::PointerMove { x, y });
    });
    measure("unchanged state (the common frame)", &mut session, &mut layer, rounds, |s, _| {
        s.set_state(&state());
    });
    session.set_state(&state());
    let (cx, cy) = (width as f32 / scale / 2.0, height as f32 / scale / 2.0);
    let started = Instant::now();
    for i in 0..10_000 {
        let _ = session.input(&UiInput::Wheel { x: cx + (i % 7) as f32, y: cy, dx: 0.0, dy: 1.0 });
    }
    println!("hit test over the city                 {:.3} us each", started.elapsed().as_secs_f64() * 100.0);
}

fn main() {
    let theme = std::env::args().nth(1).unwrap_or_else(|| FALLBACK_THEME.to_owned());
    assert!(ThemeSet::is_builtin(&theme), "{theme} is not a built-in theme");
    println!(
        "backend: {} (Blitz {})",
        BlitzBackend::new(Size { width: 1, height: 1 }, 1.0).name(),
        avenue_ui_blitz::BLITZ_VERSION
    );
    println!("theme: {theme}");
    run(&theme, 2560, 1440, 1.0);
    run(&theme, 2560, 1440, 2.0);
    run(&theme, 1280, 720, 1.0);
}
