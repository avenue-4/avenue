//! This exists only in Avenue: the frame-rate readout, a small panel in the window's top left corner.
//!
//! The window's presenter draws it on the window's surface after the compositor's pass, outside the game's
//! interface: neither the classic `Window` screens nor the HTML HUD know of it, so it looks and costs the same in
//! vanilla mode and with every UI theme.
//!
//! Four modes ([`HudMode`]): off (the default), the frame rate alone, the frame rate with the frame time, and an
//! advanced panel with the frame-time percentiles, the GPU, the resolution, the process's memory and CPU use and
//! the game thread's own costs. `AVENUE_FPS_HUD=<mode>` or `--fps-hud <mode>` picks the mode at start, and
//! Ctrl+Shift+F cycles through the modes while the game runs (F1 to F12 are all game shortcuts).
//!
//! Cost: off, the presenter makes one comparison per frame and nothing is allocated or kept. On, each present adds
//! one sample to a fixed ring. Four times a second the text is formatted into a reused string and drawn with the
//! built-in 5x7 bitmap font into a fixed RGBA panel, which is then uploaded. Every present draws the panel as one
//! scissored triangle over the composed frame.
//!
//! It is never shown in a deterministic or automated run. It is drawn on the window's surface only, so
//! screenshots (the compositor's readback, [`crate::platform::frame::shot`]) never contain it.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use framework::cast::*;

/// What the readout shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum HudMode {
    /// Nothing is measured, drawn or allocated.
    #[default]
    Off = 0,
    /// `144 FPS`.
    Fps = 1,
    /// `144 FPS | 6.9 ms (p99 9.2 ms)`.
    FpsTime = 2,
    /// Frame-time percentiles, GPU, resolution, memory, CPU, the present thread's and the game thread's costs.
    Advanced = 3,
}

impl HudMode {
    /// The environment variable that picks the mode at start.
    pub const ENV: &'static str = "AVENUE_FPS_HUD";
    /// The front end's command-line switch that picks the mode at start (it wins over [`HudMode::ENV`]).
    pub const FLAG: &'static str = "--fps-hud";

    /// The mode a name gives (case-insensitive, surrounding blanks ignored); `None` for an unknown name.
    pub fn parse(name: &str) -> Option<HudMode> {
        let name = name.trim();
        let is = |aliases: &[&str]| aliases.iter().any(|a| name.eq_ignore_ascii_case(a));
        if is(&["off", "0", "none", "false", "no"]) {
            Some(HudMode::Off)
        } else if is(&["fps", "1", "on", "true", "yes"]) {
            Some(HudMode::Fps)
        } else if is(&["fps_time", "fps-time", "time", "frame_time", "frame-time", "frametime", "2"]) {
            Some(HudMode::FpsTime)
        } else if is(&["advanced", "full", "3"]) {
            Some(HudMode::Advanced)
        } else {
            None
        }
    }

    /// The mode for the run: the command line's value when there is one, else the environment's. An unknown name
    /// is [`HudMode::Off`].
    pub fn from_sources(arg: Option<&str>, env: Option<&str>) -> HudMode {
        arg.or(env).and_then(HudMode::parse).unwrap_or_default()
    }

    /// The next mode of the hotkey's cycle: off, fps, fps and time, advanced, off.
    pub fn next(self) -> HudMode {
        match self {
            HudMode::Off => HudMode::Fps,
            HudMode::Fps => HudMode::FpsTime,
            HudMode::FpsTime => HudMode::Advanced,
            HudMode::Advanced => HudMode::Off,
        }
    }

    /// The mode's canonical name (what [`HudMode::parse`] reads back).
    pub fn name(self) -> &'static str {
        match self {
            HudMode::Off => "off",
            HudMode::Fps => "fps",
            HudMode::FpsTime => "fps_time",
            HudMode::Advanced => "advanced",
        }
    }
}

/// Whether the readout may show in this process: not in an automated run (`AVENUE_BACKGROUND`,
/// `AVENUE_AUTOMATED`), a test-kernel run (any `SC4TEST_*` variable) or a deterministic one.
pub fn allowed() -> bool {
    allowed_in(std::env::vars_os().map(|(k, _)| k), framework::clock::deterministic())
}

/// [`allowed`] with the environment's variable names and the deterministic switch given.
pub fn allowed_in<K: AsRef<std::ffi::OsStr>>(names: impl IntoIterator<Item = K>, deterministic: bool) -> bool {
    let names: Vec<K> = names.into_iter().collect();
    let automated = crate::platform::automated_run_in(|k| names.iter().any(|n| n.as_ref() == k).then(Default::default));
    let test_kernel = names.iter().any(|n| n.as_ref().to_string_lossy().starts_with("SC4TEST_"));
    !deterministic && !automated && !test_kernel
}

/// The mode the window thread shows, read by the game thread to decide whether it times its frames.
static MODE: AtomicU8 = AtomicU8::new(HudMode::Off as u8);

/// The game thread's costs since the window thread last read them (nanoseconds and counts).
struct GameStats {
    cpu_ns: AtomicU64,
    wait_ns: AtomicU64,
    frames: AtomicU32,
    render_ns: AtomicU64,
    renders: AtomicU32,
}

static GAME: GameStats = GameStats::new();

impl GameStats {
    const fn new() -> GameStats {
        GameStats {
            cpu_ns: AtomicU64::new(0),
            wait_ns: AtomicU64::new(0),
            frames: AtomicU32::new(0),
            render_ns: AtomicU64::new(0),
            renders: AtomicU32::new(0),
        }
    }

    fn note_frame(&self, cpu: Duration, wait: Duration) {
        self.cpu_ns.fetch_add(nanos(cpu), Ordering::Relaxed);
        self.wait_ns.fetch_add(nanos(wait), Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
    }

    fn note_render(&self, cost: Duration) {
        self.render_ns.fetch_add(nanos(cost), Ordering::Relaxed);
        self.renders.fetch_add(1, Ordering::Relaxed);
    }

    /// The means since the last call, which empties the sums.
    fn take(&self) -> GameMeans {
        let mean = |ns: &AtomicU64, n: &AtomicU32| {
            let (ns, n) = (ns.swap(0, Ordering::Relaxed), n.swap(0, Ordering::Relaxed));
            (n > 0).then(|| ns.to_f32_lossy() / 1.0e6 / n.to_f32_lossy())
        };
        let frames = self.frames.swap(0, Ordering::Relaxed);
        let per_frame = |ns: &AtomicU64| {
            let ns = ns.swap(0, Ordering::Relaxed);
            (frames > 0).then(|| ns.to_f32_lossy() / 1.0e6 / frames.to_f32_lossy())
        };
        GameMeans {
            cpu: per_frame(&self.cpu_ns),
            wait: per_frame(&self.wait_ns),
            render: mean(&self.render_ns, &self.renders),
        }
    }
}

/// Whether the game thread should time its frames for the advanced panel: one relaxed load.
pub fn game_stats_wanted() -> bool {
    MODE.load(Ordering::Relaxed) == HudMode::Advanced as u8
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// The game thread, once per frame while [`game_stats_wanted`]: its CPU time over the frame and the time it waited
/// for the window to take the previous frame.
pub fn note_game_frame(cpu: Duration, wait: Duration) {
    GAME.note_frame(cpu, wait);
}

/// The game thread, once per frame with a 3D view while [`game_stats_wanted`]: the frame's hand-off from the 3D
/// staging to the end of the commit (`crate::platform::frame`).
pub fn note_render(cost: Duration) {
    GAME.note_render(cost);
}

/// The game thread's means since the last call, in milliseconds; `None` for a figure with no sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct GameMeans {
    /// CPU time per frame.
    cpu: Option<f32>,
    /// Pacing wait per frame.
    wait: Option<f32>,
    /// Render hand-off per frame with a 3D view.
    render: Option<f32>,
}

fn take_game_means() -> GameMeans {
    GAME.take()
}

/// The calling thread's CPU time (user and system); `None` where the OS gives none.
pub fn thread_cpu_time() -> Option<Duration> {
    sys::thread_cpu_time()
}

/// Samples kept for the frame-time figures.
pub const RING: usize = 512;

/// The frame-time figures over a window of the newest samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSummary {
    pub frames: usize,
    pub fps: f32,
    pub mean_ms: f32,
    pub p50_ms: f32,
    pub p95_ms: f32,
    pub p99_ms: f32,
    pub max_ms: f32,
}

/// The newest frame intervals (milliseconds) in a fixed ring: pushing never allocates.
pub struct FrameTimes {
    ms: [f32; RING],
    next: usize,
    len: usize,
    scratch: [f32; RING],
}

impl Default for FrameTimes {
    fn default() -> Self {
        FrameTimes::new()
    }
}

impl FrameTimes {
    pub const fn new() -> FrameTimes {
        FrameTimes { ms: [0.0; RING], next: 0, len: 0, scratch: [0.0; RING] }
    }

    /// Adds one interval; a negative or non-finite one is no frame and is dropped.
    pub fn push(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        self.ms[self.next] = ms;
        self.next = (self.next + 1) % RING;
        self.len = (self.len + 1).min(RING);
    }

    pub fn clear(&mut self) {
        self.next = 0;
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The figures over the newest samples whose sum stays within `window_ms` (the newest one always counts).
    /// The percentiles take the sample at `round((n - 1) * p)` of the sorted window, as the frame log does
    /// ([`crate::platform::frame::percentiles`]).
    pub fn summary(&mut self, window_ms: f32) -> Option<FrameSummary> {
        let mut n = 0;
        // Summed in f64 with one microsecond of slack: 144 intervals of 1000/144 ms (an f32 each) still make one
        // second.
        let mut sum = 0.0f64;
        while n < self.len {
            let v = self.ms[(self.next + RING - 1 - n) % RING];
            if n > 0 && sum + f64::from(v) > f64::from(window_ms) + 0.001 {
                break;
            }
            sum += f64::from(v);
            self.scratch[n] = v;
            n += 1;
        }
        if n == 0 {
            return None;
        }
        let v = &mut self.scratch[..n];
        v.sort_unstable_by(f32::total_cmp);
        let pct = |p: f32| v[((n - 1).to_f32_lossy() * p).round().trunc_sat::<usize>().min(n - 1)];
        let count = f64::from(n.to_u32_sat());
        let mean_ms = (sum / count).to_f32_lossy();
        Some(FrameSummary {
            frames: n,
            fps: if sum > 0.0 { (count * 1000.0 / sum).to_f32_lossy() } else { 0.0 },
            mean_ms,
            p50_ms: pct(0.5),
            p95_ms: pct(0.95),
            p99_ms: pct(0.99),
            max_ms: v[n - 1],
        })
    }
}

/// The panel's size in texels: one texel is one pixel of the 5x7 font.
pub const PANEL_W: u32 = 408;
pub const PANEL_H: u32 = 72;
/// A glyph's columns and rows (7 above the baseline, 2 for descenders).
const GLYPH_W: u32 = 5;
const GLYPH_ROWS: u32 = 9;
/// The pen's step from one character to the next, and from one line to the next.
const ADVANCE: u32 = 6;
const LINE_H: u32 = 11;
/// The backdrop's margin around the text.
const PAD: u32 = 4;
/// The most lines and characters per line the panel holds.
pub const MAX_LINES: usize = ((PANEL_H - 2 * PAD - GLYPH_ROWS) / LINE_H + 1) as usize;
pub const MAX_CHARS: usize = ((PANEL_W - 2 * PAD + 1) / ADVANCE) as usize;

/// Premultiplied RGBA of the backdrop, the text's shadow, and the text colours.
const BACKDROP: [u8; 4] = [0, 0, 0, 160];
const SHADOW: [u8; 4] = [0, 0, 0, 235];
pub const TEXT_GOOD: [u8; 3] = [96, 232, 128];
pub const TEXT_FAIR: [u8; 3] = [240, 204, 72];
pub const TEXT_POOR: [u8; 3] = [244, 88, 72];
pub const TEXT_PLAIN: [u8; 3] = [228, 228, 228];

/// The colour of the frame-rate line: green from 55 fps, yellow from 30, red below.
pub fn fps_color(fps: f32) -> [u8; 3] {
    if fps >= 55.0 {
        TEXT_GOOD
    } else if fps >= 30.0 {
        TEXT_FAIR
    } else {
        TEXT_POOR
    }
}

/// The rows of a 5x7 glyph (bit 4 is the leftmost column; rows 7 and 8 hold descenders). Every printable ASCII
/// character has one; anything else draws as `?`.
#[allow(clippy::unreadable_literal)]
pub fn glyph(c: char) -> [u8; 9] {
    match c {
        ' ' => [0; 9],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100, 0, 0],
        '"' => [0b01010, 0b01010, 0b01010, 0, 0, 0, 0, 0, 0],
        '#' => [0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010, 0, 0],
        '$' => [0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100, 0, 0],
        '%' => [0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011, 0, 0],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101, 0, 0],
        '\'' => [0b01100, 0b00100, 0b01000, 0, 0, 0, 0, 0, 0],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010, 0, 0],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000, 0, 0],
        '*' => [0, 0b00100, 0b10101, 0b01110, 0b10101, 0b00100, 0, 0, 0],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0, 0, 0],
        ',' => [0, 0, 0, 0, 0, 0b01100, 0b00100, 0b01000, 0],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100, 0, 0],
        '/' => [0, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0, 0, 0],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110, 0, 0],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110, 0, 0],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111, 0, 0],
        '3' => [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110, 0, 0],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010, 0, 0],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110, 0, 0],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110, 0, 0],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0, 0],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110, 0, 0],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100, 0, 0],
        ':' => [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0, 0, 0],
        ';' => [0, 0b01100, 0b01100, 0, 0b01100, 0b00100, 0b01000, 0, 0],
        '<' => [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010, 0, 0],
        '=' => [0, 0, 0b11111, 0, 0b11111, 0, 0, 0, 0],
        '>' => [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000, 0, 0],
        '?' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100, 0, 0],
        '@' => [0b01110, 0b10001, 0b00001, 0b01101, 0b10101, 0b10101, 0b01110, 0, 0],
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001, 0, 0],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110, 0, 0],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110, 0, 0],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100, 0, 0],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111, 0, 0],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000, 0, 0],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111, 0, 0],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001, 0, 0],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110, 0, 0],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100, 0, 0],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001, 0, 0],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111, 0, 0],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001, 0, 0],
        'N' => [0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0, 0],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110, 0, 0],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000, 0, 0],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101, 0, 0],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001, 0, 0],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110, 0, 0],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110, 0, 0],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0, 0],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010, 0, 0],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001, 0, 0],
        'Y' => [0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0, 0],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111, 0, 0],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110, 0, 0],
        '\\' => [0, 0b10000, 0b01000, 0b00100, 0b00010, 0b00001, 0, 0, 0],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110, 0, 0],
        '^' => [0b00100, 0b01010, 0b10001, 0, 0, 0, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 0, 0b11111, 0],
        '`' => [0b01000, 0b00100, 0b00010, 0, 0, 0, 0, 0, 0],
        'a' => [0, 0, 0b01110, 0b00001, 0b01111, 0b10001, 0b01111, 0, 0],
        'b' => [0b10000, 0b10000, 0b10110, 0b11001, 0b10001, 0b10001, 0b11110, 0, 0],
        'c' => [0, 0, 0b01110, 0b10000, 0b10000, 0b10001, 0b01110, 0, 0],
        'd' => [0b00001, 0b00001, 0b01101, 0b10011, 0b10001, 0b10001, 0b01111, 0, 0],
        'e' => [0, 0, 0b01110, 0b10001, 0b11111, 0b10000, 0b01110, 0, 0],
        'f' => [0b00110, 0b01001, 0b01000, 0b11100, 0b01000, 0b01000, 0b01000, 0, 0],
        'g' => [0, 0, 0b01111, 0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b01110],
        'h' => [0b10000, 0b10000, 0b10110, 0b11001, 0b10001, 0b10001, 0b10001, 0, 0],
        'i' => [0b00100, 0, 0b01100, 0b00100, 0b00100, 0b00100, 0b01110, 0, 0],
        'j' => [0b00010, 0, 0b00110, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'k' => [0b10000, 0b10000, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0, 0],
        'l' => [0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110, 0, 0],
        'm' => [0, 0, 0b11010, 0b10101, 0b10101, 0b10001, 0b10001, 0, 0],
        'n' => [0, 0, 0b10110, 0b11001, 0b10001, 0b10001, 0b10001, 0, 0],
        'o' => [0, 0, 0b01110, 0b10001, 0b10001, 0b10001, 0b01110, 0, 0],
        'p' => [0, 0, 0b11110, 0b10001, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000],
        'q' => [0, 0, 0b01111, 0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001],
        'r' => [0, 0, 0b10110, 0b11001, 0b10000, 0b10000, 0b10000, 0, 0],
        's' => [0, 0, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110, 0, 0],
        't' => [0b01000, 0b01000, 0b11100, 0b01000, 0b01000, 0b01001, 0b00110, 0, 0],
        'u' => [0, 0, 0b10001, 0b10001, 0b10001, 0b10011, 0b01101, 0, 0],
        'v' => [0, 0, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100, 0, 0],
        'w' => [0, 0, 0b10001, 0b10001, 0b10101, 0b10101, 0b01010, 0, 0],
        'x' => [0, 0, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0, 0],
        'y' => [0, 0, 0b10001, 0b10001, 0b10001, 0b10001, 0b01111, 0b00001, 0b01110],
        'z' => [0, 0, 0b11111, 0b00010, 0b00100, 0b01000, 0b11111, 0, 0],
        '{' => [0b00010, 0b00100, 0b00100, 0b01000, 0b00100, 0b00100, 0b00010, 0, 0],
        '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0],
        '}' => [0b01000, 0b00100, 0b00100, 0b00010, 0b00100, 0b00100, 0b01000, 0, 0],
        '~' => [0, 0, 0b01000, 0b10101, 0b00010, 0, 0, 0, 0],
        _ => glyph('?'),
    }
}

/// The panel's pixels: premultiplied RGBA, `PANEL_W` x `PANEL_H`, allocated once. The text and its backdrop sit in
/// a box anchored at the top left corner; everything outside the box is transparent.
pub struct Panel {
    px: Vec<u8>,
    used: (u32, u32),
}

impl Default for Panel {
    fn default() -> Self {
        Panel::new()
    }
}

impl Panel {
    pub fn new() -> Panel {
        Panel { px: vec![0; (PANEL_W * PANEL_H * 4) as usize], used: (0, 0) }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.px
    }

    /// The box the last [`Panel::draw`] filled, in texels from the top left corner.
    pub fn used(&self) -> (u32, u32) {
        self.used
    }

    fn put(&mut self, x: u32, y: u32, c: [u8; 4]) {
        if x < PANEL_W && y < PANEL_H {
            let i = ((y * PANEL_W + x) * 4) as usize;
            self.px[i..i + 4].copy_from_slice(&c);
        }
    }

    /// Draws `text` (lines split on `\n`, at most [`MAX_LINES`] of [`MAX_CHARS`] characters) over a dark backdrop,
    /// line `i` in `colors[i]` (the last colour for the lines past the list). Returns the rows that changed (the
    /// taller of the old and the new box), which are what must be uploaded.
    pub fn draw(&mut self, text: &str, colors: &[[u8; 3]]) -> u32 {
        let old = self.used;
        for y in 0..old.1 {
            let row = ((y * PANEL_W) * 4) as usize;
            self.px[row..row + (old.0 * 4) as usize].fill(0);
        }
        let lines = || text.split('\n').take(MAX_LINES);
        let n = lines().count().to_u32_sat();
        let chars = lines().map(|l| l.chars().take(MAX_CHARS).count()).max().unwrap_or(0).to_u32_sat();
        if n == 0 || chars == 0 {
            self.used = (0, 0);
            return old.1;
        }
        let used = (2 * PAD + chars * ADVANCE - 1, 2 * PAD + (n - 1) * LINE_H + GLYPH_ROWS);
        for y in 0..used.1 {
            for x in 0..used.0 {
                self.put(x, y, BACKDROP);
            }
        }
        // The shadows first, so a glyph's shadow never covers its neighbour's lit pixels.
        for shadow in [true, false] {
            for (i, line) in lines().enumerate() {
                let rgb = colors.get(i).or(colors.last()).copied().unwrap_or(TEXT_PLAIN);
                let color = if shadow { SHADOW } else { [rgb[0], rgb[1], rgb[2], 255] };
                let top = PAD + i.to_u32_sat() * LINE_H;
                for (k, c) in line.chars().take(MAX_CHARS).enumerate() {
                    let left = PAD + k.to_u32_sat() * ADVANCE;
                    for (r, bits) in (0..).zip(glyph(c)) {
                        for col in 0..GLYPH_W {
                            if bits & (1 << (GLYPH_W - 1 - col)) != 0 {
                                let (x, y) = (left + col, top + r);
                                if shadow {
                                    self.put(x + 1, y + 1, color);
                                } else {
                                    self.put(x, y, color);
                                }
                            }
                        }
                    }
                }
            }
        }
        self.used = used;
        old.1.max(used.1)
    }
}

/// Saturating `usize` to `u32` (counts that are small by construction).
trait ToU32Sat {
    fn to_u32_sat(self) -> u32;
}

impl ToU32Sat for usize {
    fn to_u32_sat(self) -> u32 {
        u32::try_from(self).unwrap_or(u32::MAX)
    }
}

/// What the advanced panel says about the window: the game's screen, the surface it is stretched over, and the
/// window's scale factor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewInfo {
    pub canvas: (u32, u32),
    pub surface: (u32, u32),
    pub scale: f64,
}

/// Surface pixels per panel texel: the window's scale factor rounded, at least 2, so the text is the same crisp
/// size on standard and Retina displays.
pub fn zoom_for(scale: f64) -> u32 {
    if scale.is_finite() { scale.round().trunc_sat::<u32>().clamp(2, 8) } else { 2 }
}

/// The panel's top left corner on the surface: a 4-texel margin.
fn origin_for(zoom: u32) -> (u32, u32) {
    (4 * zoom, 4 * zoom)
}

/// How often the text is formatted and drawn again.
pub const TEXT_PERIOD: Duration = Duration::from_millis(250);
/// How often the process's memory and CPU time are read.
const SYS_PERIOD: Duration = Duration::from_secs(1);
/// The frame-time window of the figures.
pub const WINDOW_MS: f32 = 1000.0;

/// The process's memory and CPU use, read at most once a second.
#[derive(Default)]
struct SysSample {
    at: Option<Instant>,
    cpu_time: Option<Duration>,
    rss: Option<u64>,
    cpu_pct: Option<f32>,
}

impl SysSample {
    fn refresh(&mut self, now: Instant) {
        if self.at.is_some_and(|t| now.saturating_duration_since(t) < SYS_PERIOD) {
            return;
        }
        let cpu = sys::process_cpu_time();
        self.cpu_pct = match (self.at, self.cpu_time, cpu) {
            (Some(at), Some(before), Some(after)) => {
                let wall = now.saturating_duration_since(at).as_secs_f32();
                (wall > 0.0).then(|| after.saturating_sub(before).as_secs_f32() / wall * 100.0)
            }
            _ => None,
        };
        self.at = Some(now);
        self.cpu_time = cpu;
        self.rss = sys::resident_bytes();
    }
}

/// The present thread's phase sums since the last text (advanced panel only), in nanoseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PresentMeans {
    acquire_ns: u64,
    composite_ns: u64,
    n: u32,
}

impl PresentMeans {
    /// The mean drawable wait and composite in milliseconds since the last call, which starts the sums over.
    fn take(&mut self) -> (Option<f32>, Option<f32>) {
        let m = std::mem::take(self);
        let mean = |ns: u64| (m.n > 0).then(|| ns.to_f32_lossy() / 1.0e6 / m.n.to_f32_lossy());
        (mean(m.acquire_ns), mean(m.composite_ns))
    }
}

/// The readout's state, owned by the window thread. See the module doc.
pub struct FpsHud {
    mode: HudMode,
    allowed: bool,
    times: FrameTimes,
    last_present: Option<Instant>,
    last_text: Option<Instant>,
    text: String,
    colors: [[u8; 3]; MAX_LINES],
    panel: Option<Panel>,
    /// Panel rows changed since the last upload (0: none).
    upload_rows: u32,
    zoom: u32,
    gpu: Option<HudGpu>,
    adapter: Option<(String, &'static str)>,
    sys: SysSample,
    cores: Option<usize>,
    present: PresentMeans,
}

impl FpsHud {
    /// The readout in `mode`; `allowed` false (an automated run) keeps it off whatever is asked. Allocates nothing.
    pub fn new(mode: HudMode, allowed: bool) -> FpsHud {
        let mut hud = FpsHud {
            mode: HudMode::Off,
            allowed,
            times: FrameTimes::new(),
            last_present: None,
            last_text: None,
            text: String::new(),
            colors: [TEXT_PLAIN; MAX_LINES],
            panel: None,
            upload_rows: 0,
            zoom: 2,
            gpu: None,
            adapter: None,
            sys: SysSample::default(),
            cores: None,
            present: PresentMeans::default(),
        };
        hud.set_mode(mode);
        hud
    }

    pub fn mode(&self) -> HudMode {
        self.mode
    }

    /// Whether the readout may show at all (not in an automated run).
    pub fn allowed(&self) -> bool {
        self.allowed
    }

    /// Shows `mode` from the next present on. Off drops the panel and its GPU objects, so nothing is kept.
    pub fn set_mode(&mut self, mode: HudMode) {
        let mode = if self.allowed { mode } else { HudMode::Off };
        self.mode = mode;
        MODE.store(mode as u8, Ordering::Relaxed);
        self.times.clear();
        self.last_present = None;
        self.last_text = None;
        self.present = PresentMeans::default();
        let _ = take_game_means();
        // The GPU's pass time is read back only while the advanced panel shows it.
        graphic::wgpu_driver::render::set_gpu_timing_wanted(mode == HudMode::Advanced);
        if mode == HudMode::Off {
            self.panel = None;
            self.gpu = None;
            self.upload_rows = 0;
        }
    }

    /// The hotkey: the next mode of the cycle ([`HudMode::next`]).
    pub fn cycle(&mut self) -> HudMode {
        self.set_mode(self.mode.next());
        self.mode
    }

    /// Whether the advanced panel still needs the GPU's name ([`FpsHud::set_adapter`]).
    pub fn wants_adapter(&self) -> bool {
        self.mode == HudMode::Advanced && self.adapter.is_none()
    }

    pub fn set_adapter(&mut self, name: String, backend: &'static str) {
        self.adapter = Some((name, backend));
    }

    /// The text last drawn.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The panel last drawn, if any.
    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }

    /// The present thread, after each shown present while the advanced panel shows: how long it waited for the
    /// surface's texture (`acquire`) and drew and submitted the frame (`composite`). Nothing in the other modes.
    pub fn note_present(&mut self, acquire: Duration, composite: Duration) {
        if self.mode != HudMode::Advanced {
            return;
        }
        self.present.acquire_ns = self.present.acquire_ns.saturating_add(nanos(acquire));
        self.present.composite_ns = self.present.composite_ns.saturating_add(nanos(composite));
        self.present.n = self.present.n.saturating_add(1);
    }

    /// The window thread, once per present before it draws: counts the frame and, every [`TEXT_PERIOD`], formats
    /// and draws the text again. False, with nothing done, when the readout is off, not allowed, or the run is
    /// deterministic.
    pub fn begin_frame(&mut self, now: Instant, view: ViewInfo) -> bool {
        if self.mode == HudMode::Off || !self.allowed || framework::clock::deterministic() {
            return false;
        }
        if let Some(prev) = self.last_present.replace(now) {
            self.times.push(now.saturating_duration_since(prev).as_secs_f32() * 1000.0);
        }
        self.zoom = zoom_for(view.scale);
        if self.last_text.is_none_or(|t| now.saturating_duration_since(t) >= TEXT_PERIOD) {
            self.last_text = Some(now);
            self.refresh_text(now, view);
        }
        true
    }

    fn refresh_text(&mut self, now: Instant, view: ViewInfo) {
        if self.text.capacity() == 0 {
            self.text.reserve(320);
        }
        self.text.clear();
        let s = self.times.summary(WINDOW_MS);
        self.colors = [TEXT_PLAIN; MAX_LINES];
        self.colors[0] = s.map_or(TEXT_PLAIN, |s| fps_color(s.fps));
        let t = &mut self.text;
        match (self.mode, s) {
            (HudMode::Off, _) => return,
            (HudMode::Fps, Some(s)) => {
                let _ = write!(t, "{:.0} FPS", s.fps);
            }
            (HudMode::FpsTime, Some(s)) => {
                let _ = write!(t, "{:.0} FPS | {:.1} ms (p99 {:.1} ms)", s.fps, s.mean_ms, s.p99_ms);
            }
            (HudMode::Advanced, Some(s)) => {
                let _ = write!(
                    t,
                    "{:.0} FPS | {:.1} ms  p50 {:.1}  p95 {:.1}  p99 {:.1}  max {:.1}",
                    s.fps, s.mean_ms, s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms
                );
            }
            (HudMode::Fps, None) => t.push_str("-- FPS"),
            (HudMode::FpsTime | HudMode::Advanced, None) => t.push_str("-- FPS | -- ms"),
        }
        if self.mode == HudMode::Advanced {
            self.sys.refresh(now);
            let cores = *self.cores.get_or_insert_with(|| std::thread::available_parallelism().map_or(0, usize::from));
            let (name, backend) = self.adapter.as_ref().map_or(("--", "--"), |(n, b)| (n.as_str(), *b));
            // The name is cut so the backend always fits on the line.
            let room = MAX_CHARS.saturating_sub("GPU  ()".len() + backend.len());
            let name = name.char_indices().nth(room).map_or(name, |(i, _)| &name[..i]);
            let _ = write!(t, "\nGPU {name} ({backend})");
            let (cw, ch) = view.canvas;
            let (sw, sh) = view.surface;
            let _ = write!(t, "\nScreen {cw}x{ch} -> {sw}x{sh} px @");
            if (view.scale - view.scale.round()).abs() < 0.01 {
                let _ = write!(t, "{:.0}x", view.scale);
            } else {
                let _ = write!(t, "{:.2}x", view.scale);
            }
            match self.sys.rss {
                Some(b) => {
                    let _ = write!(t, "\nRAM {} MB", b / (1024 * 1024));
                }
                None => t.push_str("\nRAM -- MB"),
            }
            match self.sys.cpu_pct {
                Some(p) => {
                    let _ = write!(t, "  CPU {p:.0}%");
                }
                None => t.push_str("  CPU --%"),
            }
            let _ = write!(t, "  {cores} cores");
            let ms = |t: &mut String, label: &str, v: Option<f32>| {
                let _ = match v {
                    Some(v) => write!(t, "{label} {v:.1} ms"),
                    None => write!(t, "{label} -- ms"),
                };
            };
            // The present thread: its drawable wait and composite (means since the last text), and the GPU's pass.
            let (acquire, composite) = self.present.take();
            ms(t, "\npresent acq", acquire);
            ms(t, "  comp", composite);
            ms(t, "  gpu", graphic::wgpu_driver::render::latest_gpu_pass_ms());
            let g = take_game_means();
            ms(t, "\ngame cpu", g.cpu);
            ms(t, "  render", g.render);
            ms(t, "  wait", g.wait);
        }
        let panel = self.panel.get_or_insert_with(Panel::new);
        self.upload_rows = self.upload_rows.max(panel.draw(&self.text, &self.colors));
    }

    /// The window thread, after the compositor encoded the frame into `view` (a `format` target of `target` pixels)
    /// and before it is submitted and presented: the panel, uploaded where it changed, over the frame's top left
    /// corner, encoded into the frame's own encoder `enc` (the caller submits it once).
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        target: (u32, u32),
    ) {
        if self.mode == HudMode::Off {
            return;
        }
        let Some(panel) = &self.panel else { return };
        if self.gpu.as_ref().is_none_or(|g| g.device != *device) {
            // A device made anew after a loss gets new objects, and the whole panel again.
            self.gpu = Some(HudGpu::new(device));
            self.upload_rows = PANEL_H;
        }
        let Some(gpu) = self.gpu.as_mut() else { return };
        if self.upload_rows > 0 {
            gpu.upload(queue, panel, self.upload_rows.min(PANEL_H));
            self.upload_rows = 0;
        }
        gpu.draw(queue, enc, view, format, target, origin_for(self.zoom), self.zoom, panel.used());
    }
}

/// The panel's shader: a triangle covering the target, cut down to the panel's box by the scissor; each surface
/// pixel shows the panel texel under it (`zoom` pixels per texel, nearest), blended over the frame as
/// premultiplied alpha.
const SHADER: &str = r"
struct P { origin: vec2<f32>, zoom: f32, pad: f32 };
@group(0) @binding(0) var panel: texture_2d<f32>;
@group(0) @binding(1) var<uniform> p: P;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var c = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    return vec4<f32>(c[i], 0.0, 1.0);
}
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let n = vec2<i32>(textureDimensions(panel));
    let t = vec2<i32>(floor((pos.xy - p.origin) / p.zoom));
    return textureLoad(panel, clamp(t, vec2<i32>(0), n - vec2<i32>(1)), 0);
}
";

/// The panel's GPU objects, made on the device the presenter draws with.
struct HudGpu {
    device: wgpu::Device,
    texture: wgpu::Texture,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    /// The origin and zoom last written to the uniform.
    placed: Option<((u32, u32), u32)>,
}

impl HudGpu {
    fn new(device: &wgpu::Device) -> HudGpu {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fps hud"),
            size: wgpu::Extent3d { width: PANEL_W, height: PANEL_H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fps hud"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fps hud"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fps hud"),
            layout: &bind_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: uniform.as_entire_binding() },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fps hud"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fps hud"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        HudGpu { device: device.clone(), texture, uniform, bind, layout, shader, pipelines: Vec::new(), placed: None }
    }

    fn pipeline(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some((_, p)) = self.pipelines.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let p = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fps hud"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                // The frame stays opaque: only the colour channels are blended.
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.push((format, p.clone()));
        p
    }

    /// The panel's first `rows` rows into the texture.
    fn upload(&self, queue: &wgpu::Queue, panel: &Panel, rows: u32) {
        if rows == 0 {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &panel.pixels()[..(rows * PANEL_W * 4) as usize],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(PANEL_W * 4), rows_per_image: None },
            wgpu::Extent3d { width: PANEL_W, height: rows, depth_or_array_layers: 1 },
        );
    }

    /// The panel's `used` box at `origin`, `zoom` surface pixels per texel, over what `view` holds, encoded into
    /// `enc` (its uniforms and texels are queue writes, which land before the caller's submission).
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        target: (u32, u32),
        origin: (u32, u32),
        zoom: u32,
        used: (u32, u32),
    ) {
        let Some(scissor) = scissor_rect(target, origin, zoom, used) else { return };
        if self.placed != Some((origin, zoom)) {
            let mut u = [0u8; 16];
            u[0..4].copy_from_slice(&origin.0.to_f32_lossy().to_le_bytes());
            u[4..8].copy_from_slice(&origin.1.to_f32_lossy().to_le_bytes());
            u[8..12].copy_from_slice(&zoom.to_f32_lossy().to_le_bytes());
            queue.write_buffer(&self.uniform, 0, &u);
            self.placed = Some((origin, zoom));
        }
        let pipeline = self.pipeline(format);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fps hud"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// The surface rectangle (x, y, width, height) the panel's `used` box covers at `origin` and `zoom`, cut to the
/// `target`; `None` when nothing of it is on the target.
pub fn scissor_rect(target: (u32, u32), origin: (u32, u32), zoom: u32, used: (u32, u32)) -> Option<[u32; 4]> {
    let w = used.0.saturating_mul(zoom).min(target.0.saturating_sub(origin.0));
    let h = used.1.saturating_mul(zoom).min(target.1.saturating_sub(origin.1));
    (w > 0 && h > 0).then_some([origin.0, origin.1, w, h])
}

/// The OS's process and thread figures.
#[cfg(unix)]
mod sys {
    use std::mem::MaybeUninit;
    use std::time::Duration;

    /// Seconds and a fraction of `unit` nanoseconds as a duration; `None` for a negative field. The fields' C
    /// types differ between systems (`time_t`, `long`, `suseconds_t`), hence the generic conversions.
    fn duration(sec: impl TryInto<u64>, frac: impl TryInto<u64>, unit: u64) -> Option<Duration> {
        let frac = frac.try_into().ok()?.checked_mul(unit)?;
        Some(Duration::from_secs(sec.try_into().ok()?) + Duration::from_nanos(frac))
    }

    pub fn thread_cpu_time() -> Option<Duration> {
        let mut ts = MaybeUninit::<libc::timespec>::zeroed();
        // SAFETY: `ts` points to a writable timespec the call fills; the clock id is a constant the OS defines.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: the successful call above filled the struct (and it started zeroed, a valid value of plain integers).
        let ts = unsafe { ts.assume_init() };
        duration(ts.tv_sec, ts.tv_nsec, 1)
    }

    pub fn process_cpu_time() -> Option<Duration> {
        let mut ru = MaybeUninit::<libc::rusage>::zeroed();
        // SAFETY: `ru` points to a writable rusage the call fills.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, ru.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: the successful call above filled the struct (and it started zeroed, a valid value of plain integers).
        let ru = unsafe { ru.assume_init() };
        let tv = |t: libc::timeval| duration(t.tv_sec, t.tv_usec, 1000);
        Some(tv(ru.ru_utime)? + tv(ru.ru_stime)?)
    }

    #[cfg(target_os = "macos")]
    pub fn resident_bytes() -> Option<u64> {
        let size = libc::c_int::try_from(size_of::<libc::proc_taskinfo>()).ok()?;
        let pid = libc::c_int::try_from(std::process::id()).ok()?;
        let mut info = MaybeUninit::<libc::proc_taskinfo>::zeroed();
        // SAFETY: `info` is a writable proc_taskinfo of `size` bytes, the buffer the PROC_PIDTASKINFO flavour fills.
        let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, info.as_mut_ptr().cast(), size) };
        if n != size {
            return None;
        }
        // SAFETY: the call filled all `size` bytes (and the struct started zeroed, a valid value of plain integers).
        Some(unsafe { info.assume_init() }.pti_resident_size)
    }

    #[cfg(target_os = "linux")]
    pub fn resident_bytes() -> Option<u64> {
        use std::io::Read;
        let mut buf = [0u8; 128];
        let n = std::fs::File::open("/proc/self/statm").ok()?.read(&mut buf).ok()?;
        let pages: u64 = std::str::from_utf8(&buf[..n]).ok()?.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        pages.checked_mul(u64::try_from(page).ok()?)
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub fn resident_bytes() -> Option<u64> {
        None
    }
}

/// The OS's process and thread figures.
#[cfg(windows)]
mod sys {
    use std::ffi::c_void;
    use std::time::Duration;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    // SAFETY: the declarations match the Win32 prototypes; the pseudo-handle getters take no arguments and have no
    // preconditions, so they are declared `safe`.
    unsafe extern "system" {
        safe fn GetCurrentProcess() -> *mut c_void;
        safe fn GetCurrentThread() -> *mut c_void;
        fn GetThreadTimes(
            thread: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
    }

    /// A FILETIME span (100 ns units) as a duration.
    fn span(t: FileTime) -> Duration {
        Duration::from_nanos(((u64::from(t.high) << 32) | u64::from(t.low)).saturating_mul(100))
    }

    pub fn thread_cpu_time() -> Option<Duration> {
        let (mut c, mut e, mut k, mut u) = Default::default();
        // SAFETY: the four FILETIMEs are writable and the pseudo-handle names the calling thread.
        let ok = unsafe { GetThreadTimes(GetCurrentThread(), &raw mut c, &raw mut e, &raw mut k, &raw mut u) } != 0;
        ok.then(|| span(k) + span(u))
    }

    pub fn process_cpu_time() -> Option<Duration> {
        let (mut c, mut e, mut k, mut u) = Default::default();
        // SAFETY: the four FILETIMEs are writable and the pseudo-handle names the calling process.
        let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &raw mut c, &raw mut e, &raw mut k, &raw mut u) } != 0;
        ok.then(|| span(k) + span(u))
    }

    pub fn resident_bytes() -> Option<u64> {
        let cb = u32::try_from(size_of::<ProcessMemoryCounters>()).ok()?;
        let mut m = ProcessMemoryCounters { cb, ..Default::default() };
        // SAFETY: `m` is a writable PROCESS_MEMORY_COUNTERS of `cb` bytes and the pseudo-handle names this process.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut m, cb) } != 0;
        ok.then(|| u64::try_from(m.working_set_size).unwrap_or(u64::MAX))
    }
}

/// No process figures on this OS.
#[cfg(not(any(unix, windows)))]
mod sys {
    use std::time::Duration;

    pub fn thread_cpu_time() -> Option<Duration> {
        None
    }

    pub fn process_cpu_time() -> Option<Duration> {
        None
    }

    pub fn resident_bytes() -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: every mode name and alias parses, in any case and with blanks around it; anything else is no mode,
    /// and the run's mode then falls back to off. Why: `AVENUE_FPS_HUD` / `--fps-hud` are typed by hand.
    #[test]
    fn mode_names_and_aliases_parse() {
        for (name, mode) in [
            ("off", HudMode::Off),
            ("OFF", HudMode::Off),
            ("0", HudMode::Off),
            ("fps", HudMode::Fps),
            (" FPS ", HudMode::Fps),
            ("on", HudMode::Fps),
            ("1", HudMode::Fps),
            ("fps_time", HudMode::FpsTime),
            ("fps-time", HudMode::FpsTime),
            ("Time", HudMode::FpsTime),
            ("frame_time", HudMode::FpsTime),
            ("FRAME-TIME", HudMode::FpsTime),
            ("advanced", HudMode::Advanced),
            ("Full", HudMode::Advanced),
        ] {
            assert_eq!(HudMode::parse(name), Some(mode), "{name:?}");
        }
        for bad in ["", "fast", "fps time", "4", "advance"] {
            assert_eq!(HudMode::parse(bad), None, "{bad:?}");
        }
        for mode in [HudMode::Off, HudMode::Fps, HudMode::FpsTime, HudMode::Advanced] {
            assert_eq!(HudMode::parse(mode.name()), Some(mode));
        }
    }

    /// Behaviour: the command line's value wins over the environment's, an unknown name gives off, and nothing asked
    /// gives off (the default).
    #[test]
    fn the_command_line_wins_and_unknown_names_give_off() {
        assert_eq!(HudMode::from_sources(None, None), HudMode::Off);
        assert_eq!(HudMode::from_sources(None, Some("time")), HudMode::FpsTime);
        assert_eq!(HudMode::from_sources(Some("full"), Some("fps")), HudMode::Advanced);
        assert_eq!(HudMode::from_sources(Some("bogus"), Some("fps")), HudMode::Off);
        assert_eq!(HudMode::from_sources(None, Some("bogus")), HudMode::Off);
    }

    /// Behaviour: an automated run, a test-kernel run or a deterministic run never shows the readout; a plain
    /// player's run (any other variables) may.
    #[test]
    fn automated_and_test_runs_are_not_allowed() {
        assert!(allowed_in(["HOME", "AVENUE_FPS_HUD", "AVENUE_MUTE"], false));
        assert!(!allowed_in(["HOME", "AVENUE_BACKGROUND"], false));
        assert!(!allowed_in(["AVENUE_AUTOMATED"], false));
        assert!(!allowed_in(["SC4TEST_GPU"], false));
        assert!(!allowed_in(["HOME"], true));
    }

    /// Behaviour: the hotkey cycles off, fps, fps and time, advanced, and back to off.
    #[test]
    fn the_hotkey_cycles_the_four_modes() {
        let mut hud = FpsHud::new(HudMode::Off, true);
        let seen: Vec<HudMode> = (0..4).map(|_| hud.cycle()).collect();
        assert_eq!(seen, [HudMode::Fps, HudMode::FpsTime, HudMode::Advanced, HudMode::Off]);
    }

    /// Behaviour: 200 frames of 1000/144 ms read as 144 fps, with every percentile at that interval.
    #[test]
    fn a_steady_frame_rate_reads_back_exactly() {
        let mut t = FrameTimes::new();
        for _ in 0..200 {
            t.push(1000.0 / 144.0);
        }
        let s = t.summary(WINDOW_MS).unwrap();
        assert_eq!(s.frames, 144, "a one-second window holds 144 frames");
        assert!((s.fps - 144.0).abs() < 0.01, "{s:?}");
        assert!((s.p50_ms - 6.944).abs() < 0.01 && (s.p99_ms - 6.944).abs() < 0.01, "{s:?}");
        assert!((s.p95_ms - 6.944).abs() < 0.01, "{s:?}");
    }

    /// Behaviour: the p95 is the sorted window's sample at `round((n - 1) * 0.95)`: with 90 frames of 5 ms, 8 of
    /// 10 ms and 2 of 30 ms it is 10 ms, between the p50 (5 ms) and the p99 (30 ms).
    /// Why: the W401 audit's honest gate reads the p95 next to the p50 and p99; the tail between them was hidden.
    #[test]
    fn the_p95_sits_between_the_median_and_the_p99() {
        let mut t = FrameTimes::new();
        for ms in [5.0; 90].into_iter().chain([10.0; 8]).chain([30.0; 2]) {
            t.push(ms);
        }
        let s = t.summary(WINDOW_MS).unwrap();
        assert_eq!((s.frames, s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms), (100, 5.0, 10.0, 30.0, 30.0), "{s:?}");
    }

    /// Behaviour: the advanced panel's present line shows the present thread's mean drawable wait (`acq`) and
    /// composite with its submission (`comp`) since the last text, then the GPU's pass time (`--` before one was
    /// read); the means start over at each text. Other modes keep nothing.
    /// Why: the game thread's figures hid where the present thread's time went (W401 audit: `nextDrawable`).
    #[test]
    fn the_present_line_shows_the_present_thread_means() {
        let _det = framework::clock::deterministic_on_this_thread(false);
        let mut hud = FpsHud::new(HudMode::Advanced, true);
        let t0 = Instant::now();
        hud.begin_frame(t0, view());
        hud.note_present(Duration::from_millis(3), Duration::from_millis(1));
        hud.note_present(Duration::from_millis(5), Duration::from_micros(1500));
        hud.begin_frame(t0 + TEXT_PERIOD, view());
        assert_eq!(hud.text().lines().next(), Some("4 FPS | 250.0 ms  p50 250.0  p95 250.0  p99 250.0  max 250.0"));
        let line = hud.text().lines().find(|l| l.starts_with("present ")).expect("a present line").to_owned();
        assert!(line.starts_with("present acq 4.0 ms  comp 1.2 ms  gpu "), "{line}");
        assert!(line.ends_with(" ms"), "{line}");
        hud.begin_frame(t0 + 2 * TEXT_PERIOD, view());
        let line = hud.text().lines().find(|l| l.starts_with("present ")).unwrap().to_owned();
        assert!(line.starts_with("present acq -- ms  comp -- ms  gpu "), "the means start over: {line}");
        let mut fps = FpsHud::new(HudMode::Fps, true);
        fps.note_present(Duration::from_millis(3), Duration::from_millis(1));
        assert_eq!(fps.present, PresentMeans::default(), "only the advanced panel keeps them");
    }

    /// Behaviour: the p99 picks up the slow frames and the p50 does not; the window keeps only the newest second.
    #[test]
    fn percentiles_and_the_window_follow_the_newest_second() {
        let mut t = FrameTimes::new();
        // An older second at 20 ms falls out of the window once a newer second fills it.
        for _ in 0..50 {
            t.push(20.0);
        }
        for i in 0..98 {
            t.push(if i % 49 == 0 { 30.0 } else { 9.0 });
        }
        let s = t.summary(WINDOW_MS).unwrap();
        // 96 frames of 9 ms and 2 of 30 ms are 924 ms; one 20 ms frame more fits (944 ms), a fourth would not.
        assert_eq!(s.frames, 101, "{s:?}");
        assert_eq!(s.p50_ms, 9.0);
        assert_eq!(s.p99_ms, 30.0);
        assert_eq!(s.max_ms, 30.0);
        assert!((s.fps - 101.0 * 1000.0 / (96.0 * 9.0 + 60.0 + 60.0)).abs() < 0.01, "{s:?}");
    }

    /// Behaviour: the ring keeps the newest [`RING`] samples and drops what is no frame (negative, not finite).
    #[test]
    fn the_ring_keeps_the_newest_samples() {
        let mut t = FrameTimes::new();
        assert!(t.summary(WINDOW_MS).is_none());
        for _ in 0..RING + 100 {
            t.push(1.0);
        }
        t.push(-1.0);
        t.push(f32::NAN);
        t.push(f32::INFINITY);
        assert_eq!(t.len(), RING);
        assert_eq!(t.summary(1.0e9).unwrap().frames, RING);
    }

    /// Behaviour: every printable ASCII character has its own glyph inside the 5-column cell (only `?` and the space
    /// look like the fallback), and the digits are all different.
    #[test]
    fn every_printable_character_has_a_glyph() {
        let fallback = glyph('?');
        for c in (0x20u8..0x7f).map(char::from) {
            let g = glyph(c);
            assert!(g.iter().all(|&r| r < 32), "{c:?} is wider than 5 columns");
            if c != ' ' {
                assert!(g.iter().any(|&r| r != 0), "{c:?} is blank");
            }
            if c != '?' {
                assert_ne!(g, fallback, "{c:?} draws as the fallback");
            }
        }
        let digits: std::collections::BTreeSet<[u8; 9]> = ('0'..='9').map(glyph).collect();
        assert_eq!(digits.len(), 10);
        assert_eq!(glyph('é'), fallback);
    }

    fn lit(panel: &Panel) -> Vec<(u32, u32)> {
        let px = panel.pixels();
        let mut out = Vec::new();
        for y in 0..PANEL_H {
            for x in 0..PANEL_W {
                let i = ((y * PANEL_W + x) * 4) as usize;
                if px[i + 3] == 255 {
                    out.push((x, y));
                }
            }
        }
        out
    }

    /// Behaviour: the text is drawn as opaque pixels inside a backdrop box at the top left corner, nothing lies
    /// outside the box, and a shorter text clears what the longer one left. Why: the panel is uploaded by rows and
    /// blended as premultiplied alpha, so a stale or stray pixel would show on the frame.
    #[test]
    fn the_panel_draws_crisp_text_inside_its_box() {
        let mut p = Panel::new();
        let rows = p.draw("144 FPS | 6.9 ms (p99 9.2 ms)", &[TEXT_GOOD]);
        let (w, h) = p.used();
        assert_eq!((w, h), (2 * PAD + 29 * ADVANCE - 1, 2 * PAD + GLYPH_ROWS));
        assert_eq!(rows, h);
        let text = lit(&p);
        assert!(text.len() > 100, "{} lit pixels", text.len());
        assert!(text.iter().all(|&(x, y)| x >= PAD && x < w - PAD && y >= PAD && y < h - PAD));
        // The first glyph is the digit 1 in the line's colour, pixel-exact: its top row is the one bit 0b00100.
        let at = |p: &Panel, x: u32, y: u32| {
            let i = ((y * PANEL_W + x) * 4) as usize;
            [p.pixels()[i], p.pixels()[i + 1], p.pixels()[i + 2], p.pixels()[i + 3]]
        };
        assert_eq!(at(&p, PAD + 2, PAD), [TEXT_GOOD[0], TEXT_GOOD[1], TEXT_GOOD[2], 255]);
        assert_eq!(at(&p, PAD + 1, PAD), BACKDROP);
        assert_eq!(at(&p, PAD + 3, PAD + 1), SHADOW, "the glyph's shadow, one texel down and right");
        for y in 0..PANEL_H {
            for x in 0..PANEL_W {
                if x >= w || y >= h {
                    assert_eq!(at(&p, x, y), [0; 4], "({x}, {y}) outside the box");
                }
            }
        }
        let rows = p.draw("60 FPS", &[TEXT_FAIR]);
        assert_eq!(rows, h, "the old box's rows are uploaded again");
        let (w2, _) = p.used();
        for y in 0..PANEL_H {
            for x in w2..PANEL_W {
                assert_eq!(at(&p, x, y), [0; 4], "({x}, {y}) kept a stale pixel");
            }
        }
    }

    /// Behaviour: lines past the panel's size are cut, never drawn out of bounds.
    #[test]
    fn long_text_is_cut_to_the_panel() {
        let mut p = Panel::new();
        let long = "W".repeat(500);
        let text = format!("{long}\n{long}\n{long}\n{long}\n{long}\n{long}\n{long}");
        p.draw(&text, &[TEXT_PLAIN]);
        let (w, h) = p.used();
        assert!(w <= PANEL_W && h <= PANEL_H, "{w}x{h}");
        assert_eq!(w, 2 * PAD + MAX_CHARS.to_u32_sat() * ADVANCE - 1);
        assert_eq!(h, 2 * PAD + (MAX_LINES.to_u32_sat() - 1) * LINE_H + GLYPH_ROWS);
    }

    fn view() -> ViewInfo {
        ViewInfo { canvas: (1512, 982), surface: (3024, 1900), scale: 2.0 }
    }

    /// Feeds `frames` presents 1000/120 ms apart through the readout and returns it.
    fn run(mode: HudMode, frames: u32) -> FpsHud {
        let mut hud = FpsHud::new(mode, true);
        let t0 = Instant::now();
        for i in 0..frames {
            let now = t0 + Duration::from_micros(u64::from(i) * 8333);
            hud.begin_frame(now, view());
        }
        hud
    }

    /// Behaviour: each of the three active modes draws a non-empty panel with its own text, and the frame-rate line
    /// is green at 120 fps; the advanced panel holds its five lines.
    #[test]
    fn every_active_mode_draws_its_panel() {
        let _det = framework::clock::deterministic_on_this_thread(false);
        let fps = run(HudMode::Fps, 200);
        assert_eq!(fps.text(), "120 FPS");
        let fps_time = run(HudMode::FpsTime, 200);
        assert_eq!(fps_time.text(), "120 FPS | 8.3 ms (p99 8.3 ms)");
        let mut adv = run(HudMode::Advanced, 200);
        adv.set_adapter("Test GPU".into(), "Metal");
        adv.begin_frame(Instant::now() + Duration::from_secs(5), view());
        let lines: Vec<&str> = adv.text().lines().collect();
        assert_eq!(lines.len(), 6, "{lines:?}");
        let order = [" FPS | ", " ms  p50 ", "  p95 ", "  p99 ", "  max "].map(|k| lines[0].find(k));
        assert!(order.iter().all(Option::is_some) && order.is_sorted(), "{lines:?}");
        assert_eq!(lines[1], "GPU Test GPU (Metal)");
        assert_eq!(lines[2], "Screen 1512x982 -> 3024x1900 px @2x");
        assert!(lines[3].starts_with("RAM ") && lines[3].ends_with(" cores"), "{lines:?}");
        assert!(lines[4].starts_with("present acq ") && lines[4].contains("  gpu "), "{lines:?}");
        assert!(lines[5].starts_with("game cpu ") && lines[5].contains("  render ") && lines[5].contains("  wait "));
        for hud in [&fps, &fps_time, &adv] {
            let panel = hud.panel().expect("a panel");
            assert!(!lit(panel).is_empty());
            let (w, h) = panel.used();
            assert!(w > 0 && h > 0 && w <= PANEL_W && h <= PANEL_H);
        }
        assert_eq!(fps.colors[0], TEXT_GOOD);
        assert_eq!(adv.panel().unwrap().used().1, 2 * PAD + 5 * LINE_H + GLYPH_ROWS);
        assert!(lines.iter().all(|l| l.len() <= MAX_CHARS), "every line fits the panel: {lines:?}");
    }

    /// Behaviour: off does nothing at all (no sample, no text, no panel); a readout that is not allowed (an
    /// automated run) or a deterministic run stays off whatever is asked. Why: zero cost when off, and no frame of a
    /// recorded run may differ.
    #[test]
    fn off_and_automated_and_deterministic_runs_do_no_work() {
        let mut off = run(HudMode::Off, 50);
        assert!(!off.begin_frame(Instant::now(), view()));
        assert!(off.times.is_empty() && off.text().is_empty() && off.panel().is_none());
        assert_eq!(off.text.capacity(), 0, "off allocates nothing");
        let mut blocked = FpsHud::new(HudMode::Advanced, false);
        assert_eq!(blocked.mode(), HudMode::Off);
        assert_eq!(blocked.cycle(), HudMode::Off);
        assert!(!blocked.begin_frame(Instant::now(), view()));
        let _det = framework::clock::deterministic_on_this_thread(true);
        let mut det = FpsHud::new(HudMode::Fps, true);
        assert!(!det.begin_frame(Instant::now(), view()));
        assert!(det.panel().is_none());
    }

    /// Behaviour: going back to off drops the panel, so an off readout keeps nothing.
    #[test]
    fn switching_off_frees_the_panel() {
        let _det = framework::clock::deterministic_on_this_thread(false);
        let mut hud = run(HudMode::Fps, 10);
        assert!(hud.panel().is_some());
        hud.set_mode(HudMode::Off);
        assert!(hud.panel().is_none() && hud.gpu.is_none());
    }

    /// Behaviour: the text is redrawn at most four times a second, however fast the frames come.
    #[test]
    fn the_text_is_redrawn_four_times_a_second() {
        let _det = framework::clock::deterministic_on_this_thread(false);
        let mut hud = FpsHud::new(HudMode::Fps, true);
        let t0 = Instant::now();
        let mut redraws = 0;
        for i in 0..1000u64 {
            let before = hud.last_text;
            hud.begin_frame(t0 + Duration::from_millis(i), view());
            if hud.last_text != before {
                redraws += 1;
            }
        }
        assert_eq!(redraws, 4, "one second at 1000 fps");
    }

    /// Behaviour: the panel is magnified by the window's scale factor rounded (at least 2) and cut to the surface.
    #[test]
    fn the_panel_is_scaled_and_cut_to_the_surface() {
        assert_eq!(zoom_for(1.0), 2);
        assert_eq!(zoom_for(1.5), 2);
        assert_eq!(zoom_for(2.0), 2);
        assert_eq!(zoom_for(3.0), 3);
        assert_eq!(zoom_for(f64::NAN), 2);
        assert_eq!(scissor_rect((3024, 1900), (8, 8), 2, (100, 20)), Some([8, 8, 200, 40]));
        assert_eq!(scissor_rect((100, 30), (8, 8), 2, (100, 20)), Some([8, 8, 92, 22]));
        assert_eq!(scissor_rect((4, 4), (8, 8), 2, (100, 20)), None);
        assert_eq!(scissor_rect((3024, 1900), (8, 8), 2, (0, 0)), None);
    }

    /// Behaviour: the game thread's figures are means per frame since the last read, and a read empties them.
    #[test]
    fn game_figures_are_means_since_the_last_read() {
        // Sums of their own: the process-wide ones are emptied by every readout another test makes.
        let game = GameStats::new();
        game.note_frame(Duration::from_millis(4), Duration::from_millis(2));
        game.note_frame(Duration::from_millis(6), Duration::from_millis(0));
        game.note_render(Duration::from_millis(1));
        let g = game.take();
        assert_eq!(g.cpu, Some(5.0));
        assert_eq!(g.wait, Some(1.0));
        assert_eq!(g.render, Some(1.0));
        assert_eq!(game.take(), GameMeans::default());
    }

    /// Behaviour: the OS gives this process's memory and CPU time and this thread's CPU time, and a busy loop moves
    /// the thread's CPU time forward.
    #[test]
    fn the_os_figures_are_read() {
        if cfg!(any(target_os = "macos", target_os = "linux", windows)) {
            assert!(sys::resident_bytes().is_some_and(|b| b > 1024 * 1024));
        }
        assert!(sys::process_cpu_time().is_some());
        let before = thread_cpu_time().expect("thread CPU time");
        // Longer than Windows' 15.6 ms accounting tick, so the busy thread is charged at least one.
        let start = Instant::now();
        let mut x = 0u64;
        while thread_cpu_time().unwrap() <= before && start.elapsed() < Duration::from_secs(2) {
            x = std::hint::black_box(x.wrapping_add(1));
        }
        assert!(thread_cpu_time().unwrap() > before, "no CPU time charged after {:?}", start.elapsed());
    }

    /// Behaviour: on a real GPU the panel is blended over the top left corner of the frame and leaves every other
    /// pixel as the compositor drew it, encoded after the frame into the frame's own command encoder (the window
    /// submits the frame and the panel once). Skipped where no adapter exists.
    #[test]
    fn the_gpu_pass_draws_only_the_panel() {
        let _det = framework::clock::deterministic_on_this_thread(false);
        let Some(gpu) = graphic::wgpu_driver::compositor::SharedGpu::headless() else { return };
        let (w, h) = (320u32, 120u32);
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fps hud test"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        // The compositor's frame: opaque mid grey.
        let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        // The panel goes into the frame's own encoder: one submission for the frame and the panel.
        let mut hud = run(HudMode::Fps, 20);
        hud.draw(&gpu.device, &gpu.queue, &mut enc, &view, wgpu::TextureFormat::Rgba8Unorm, (w, h));
        gpu.queue.submit([enc.finish()]);
        let px = graphic::wgpu_driver::compositor::read_texture(&gpu.device, &gpu.queue, &target, w, h);
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let grey = at(w - 1, h - 1);
        assert!(grey[0].abs_diff(128) <= 1 && grey[3] == 255, "{grey:?}");
        let (bw, bh) = hud.panel().unwrap().used();
        let (zoom, (ox, oy)) = (2, origin_for(2));
        let mut text = 0;
        for y in 0..h {
            for x in 0..w {
                let inside = x >= ox && y >= oy && x < ox + bw * zoom && y < oy + bh * zoom;
                let c = at(x, y);
                assert_eq!(c[3], 255, "({x}, {y}) the frame stays opaque");
                if !inside {
                    assert_eq!(c, grey, "({x}, {y}) outside the panel");
                } else if c[0] > 200 && c[1] > 200 {
                    text += 1;
                } else {
                    assert!(c[0] < grey[0], "({x}, {y}) the backdrop darkens the frame: {c:?}");
                }
            }
        }
        assert!(text > 50, "{text} text pixels");
    }
}
