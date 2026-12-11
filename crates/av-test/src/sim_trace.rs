//! Whole-run traces of the growth and residential decisions, in the format of the original's recordings
//! (`scenarios/evidence/original-growth/`, `scenarios/evidence/original-residential/`), so a scenario can require
//! the port's run to make the same decisions call for call.
//!
//! The original's lines come from entry hooks on its functions (the runner's test library, `SC4E2E_GROWLOG=1` and
//! `SC4E2E_RESLOG=1`); the port's come from the observation points of `av_sim::sim_trace`, formatted here the same
//! way (`%.9g` floats, `%08x` ids, `%.3f` positions, FNV-1a 64 grid hashes):
//! - growth: `GROW+`/`GROW-` around each `Grow`, `GL` per `IsLotSuitable`, `GS` and one `GC` per candidate after
//!   `ScoreCandidateLots`, `GO` (the candidate order the sort leaves, at the first pick or build after the scoring),
//!   `GP` per `PickBuilding`, `GB`/`GF` per `Build`/`BuildFarm`;
//! - residential: `RP` per `DoPopulationChange` that touches a tract with population, EQ or HQ, `RC` per
//!   `UpdateCoverageMap`, `RG` per `ComputeOccupantGrade`, `RS` per `GetPopulationServed`.
//!
//! [`evidence_lines`] turns those raw lines into the recordings' text (month headers, dates after the day numbers,
//! `IsLotSuitable` calls grouped and run-length coded) and [`compare_with_original`] names the first line, field or
//! call where the port's run leaves the original's.
//!
//! Lua entries (port only, `crate::lua`):
//! - `sim_trace(kind[, path])` -> path: from now on the `kind` (`"grow"` or `"res"`) lines go to `path` (default
//!   `<kind>.trace.txt` in the dump directory), the file emptied first;
//! - `sim_trace_check(kind, original[, last day])` -> true, lines | nil, first difference: stops that trace and
//!   compares it with the recording `original`, both cut after `last day` (0: no cut).

use std::cell::RefCell;
use std::ffi::c_int;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{LotInterface, OccupantInterface, SimGridInterface};
use av_sim::residential_simulator::ResidentialSimulator;
use av_sim::sim_trace::{GrowthEvent, ResidentialEvent};
use av_sim::tract_developer::{CandidateLot, TractDeveloper};
use avenue::city_dump::{FNV_INIT, fmt_g9, fnv};
use framework::cast::*;
use lua50_sys::*;

use crate::lua::{Ret, arg_num, arg_str, guarded, nil_msg};

/// Which trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The tract developers' growth passes.
    Growth,
    /// The residential simulator's population, coverage and grade passes.
    Residential,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        match s {
            "grow" => Some(Kind::Growth),
            "res" => Some(Kind::Residential),
            _ => None,
        }
    }
}

/// The day number of the city's simulator date (-1 without a city).
fn day() -> i32 {
    ctx().try_city().and_then(|c| c.get_simulator()).map_or(-1, |s| s.get_sim_date_number())
}

/// The cell (x, z) of a grid's `GetGridData` rows, None outside it.
fn cell<T: Copy + 'static>(g: &dyn SimGridInterface<T>, x: usize, z: usize) -> Option<T> {
    g.get_grid_data().get(x).and_then(|row| row.get(z)).map(std::cell::Cell::get)
}

/// The number of rows of a grid and the length of its first row.
fn dims<T: Copy + 'static>(g: &dyn SimGridInterface<T>) -> (usize, usize) {
    let rows = g.get_grid_data();
    (rows.len(), rows.first().map_or(0, Vec::len))
}

/// FNV-1a 64 over the bytes of each `GetGridData` row in turn, 0 without a grid (the recordings' grid hash).
fn grid_fnv(g: Option<&dyn SimGridInterface<f32>>) -> u64 {
    g.map_or(0, |g| rows_fnv(&g.get_grid_data()))
}

/// FNV-1a 64 over the little-endian bytes of each row in turn.
fn rows_fnv(rows: &[Vec<std::cell::Cell<f32>>]) -> u64 {
    let mut h = FNV_INIT;
    let mut bytes = Vec::new();
    for row in rows {
        bytes.clear();
        for v in row {
            bytes.extend_from_slice(&v.get().to_le_bytes());
        }
        h = fnv(h, &bytes);
    }
    h
}

/// `%.3f` of C for a float.
fn f3(v: f32) -> String {
    format!("{:.3}", f64::from(v))
}

fn position(occ: &dyn OccupantInterface) -> [f32; 3] {
    let mut p = [0f32; 3];
    occ.get_position(&mut p);
    p
}

// ---------------------------------------------------------------------------------------------
// Growth.

struct GrowthLog {
    out: std::io::BufWriter<std::fs::File>,
    /// The candidate list the last scoring left, by address (the indices of the `GC` lines).
    scored: Vec<*const CandidateLot>,
    /// Whether the order after that scoring was written.
    sorted_logged: bool,
}

/// The recordings keep at most this many scored candidates per pass.
const MAX_SCORED: usize = 4096;

impl GrowthLog {
    fn index(&self, c: &CandidateLot) -> i64 {
        let p = std::ptr::from_ref(c);
        self.scored.iter().position(|&s| s == p).map_or(-1, IntCast::wrap::<i64>)
    }

    fn line(&mut self, l: &str) {
        let _ = writeln!(self.out, "{l}");
    }

    fn on(&mut self, dev: &TractDeveloper, event: &GrowthEvent<'_>) {
        match event {
            GrowthEvent::GrowBegin(p) => {
                let purpose = p.developer.as_ref().map_or(-1, |d| d.get_purpose());
                self.line(&format!(
                    "GROW+ d={} tract={},{} stage={} purpose={purpose}",
                    day(),
                    p.value_8,
                    p.density_type,
                    p.min_level
                ));
                self.scored.clear();
            }
            GrowthEvent::GrowEnd { built, any_built } => {
                let [a, b, c, d] = dev.construction_info.get();
                self.line(&format!(
                    "GROW- d={} ret={built} any={} construction={a},{b},{c},{d}",
                    day(),
                    i32::from(*any_built)
                ));
            }
            GrowthEvent::LotSuitable { lot, remember, outcome } => {
                let l = lot_line(*lot, *remember, *outcome);
                self.line(&l);
            }
            GrowthEvent::Scored => {
                let cands: Vec<_> = dev.candidates.borrow().clone();
                self.scored = cands.iter().take(MAX_SCORED).map(|c| c.as_ptr().cast_const()).collect();
                self.sorted_logged = false;
                self.line(&format!("GS d={} candidates={}", day(), cands.len()));
                for (i, c) in cands.iter().enumerate() {
                    let l = format!("GC {i} {}", candidate(&c.borrow()));
                    self.line(&l);
                }
            }
            GrowthEvent::BuildStart => {
                if self.sorted_logged {
                    return;
                }
                self.sorted_logged = true;
                let mut l = String::from("GO sorted");
                let cands: Vec<*const CandidateLot> =
                    dev.candidates.borrow().iter().map(|c| c.as_ptr().cast_const()).collect();
                for p in cands {
                    if l.len() - "GO sorted".len() >= 8192 - 16 {
                        break;
                    }
                    let i = self.scored.iter().position(|&s| s == p).map_or(-1, IntCast::wrap::<i64>);
                    let _ = write!(l, " {i}");
                }
                self.line(&l);
            }
            GrowthEvent::Picked { candidate: c, outcome } => {
                let cfg = dev.picked_configuration.borrow().as_ref().map_or(0, |c| c.get_id().cast_unsigned());
                let l = format!(
                    "GP cand={} ret={outcome} cfg={cfg:08x} type={:08x} {}",
                    self.index(c),
                    dev.picked_building_type.get().cast_unsigned(),
                    candidate(c)
                );
                self.line(&l);
            }
            GrowthEvent::Built { candidate: c, outcome, farm } => {
                let l = format!(
                    "{} cand={} ret={outcome} type={:08x}",
                    if *farm { "GF" } else { "GB" },
                    self.index(c),
                    dev.picked_building_type.get().cast_unsigned()
                );
                self.line(&l);
            }
        }
    }
}

fn lot_line(lot: &dyn LotInterface, remember: bool, outcome: i32) -> String {
    let (mut x, mut z) = (0i32, 0i32);
    let (mut sx, mut sz) = (0u8, 0u8);
    lot.get_location(&mut x, &mut z);
    lot.get_size(&mut sx, &mut sz);
    format!("GL lot={x},{z} size={sx},{sz} remember={} outcome={outcome}", i32::from(remember))
}

/// A candidate as the recordings write it.
fn candidate(c: &CandidateLot) -> String {
    format!(
        "kind={} x={} z={} size={},{} face={} lots={} cap={} cap4={} stage={} wealth={} score={} rect={},{},{},{}",
        c.kind,
        c.x,
        c.z,
        c.size_x,
        c.size_z,
        c.facing,
        c.lots.len(),
        c.capacity,
        c.state4_capacity,
        c.max_growth_stage,
        c.max_building_wealth,
        fmt_g9(c.score),
        c.rect.x1,
        c.rect.y1,
        c.rect.x2,
        c.rect.y2
    )
}

// ---------------------------------------------------------------------------------------------
// Residential.

/// A tract's population (R$, R$$, R$$$), EQ and HQ (per wealth) and average age.
#[derive(Clone, Copy, Default)]
struct Tract {
    pop: [u16; 3],
    eq: [f32; 3],
    hq: [f32; 3],
    age: u8,
}

impl Tract {
    fn read(sim: &ResidentialSimulator, x: usize, z: usize) -> Tract {
        let mut t = Tract::default();
        for i in 0..3 {
            t.pop[i] = sim.population_grids[i].borrow().as_ref().and_then(|g| cell(&**g, x, z)).unwrap_or(0);
            t.eq[i] = sim.eq_grids[i].borrow().as_ref().and_then(|g| cell(&**g, x, z)).unwrap_or(0.0);
            t.hq[i] = sim.hq_grids[i].borrow().as_ref().and_then(|g| cell(&**g, x, z)).unwrap_or(0.0);
        }
        t.age = sim.average_age_map.borrow().as_ref().and_then(|g| cell(&**g, x, z)).unwrap_or(0);
        t
    }

    fn any(&self) -> bool {
        (0..3).any(|i| self.pop[i] != 0 || self.eq[i] != 0.0 || self.hq[i] != 0.0)
    }
}

fn g9x3(v: [f32; 3]) -> String {
    format!("{},{},{}", fmt_g9(v[0]), fmt_g9(v[1]), fmt_g9(v[2]))
}

struct ResidentialLog {
    out: std::io::BufWriter<std::fs::File>,
    /// The tract before the running `DoPopulationChange`.
    tract: Tract,
    /// The grade grid (rows of cells) and the total before the running `ComputeOccupantGrade`.
    grade: (Vec<Vec<f32>>, f32),
}

impl ResidentialLog {
    fn line(&mut self, l: &str) {
        let _ = writeln!(self.out, "{l}");
    }

    fn on(&mut self, sim: &ResidentialSimulator, event: &ResidentialEvent<'_>) {
        match event {
            ResidentialEvent::PopulationChangeBegin { x, z } => {
                self.tract = Tract::read(sim, x.wrap::<usize>(), z.wrap::<usize>());
            }
            ResidentialEvent::PopulationChangeEnd { x, z } => {
                let (a, b) = (self.tract, Tract::read(sim, x.wrap::<usize>(), z.wrap::<usize>()));
                if !a.any() && !b.any() {
                    return;
                }
                let l = format!(
                    "RP d={} x={} z={} pop={},{},{}>{},{},{} eq={}>{} hq={}>{} age={}>{}",
                    day(),
                    x.cast_signed(),
                    z.cast_signed(),
                    a.pop[0],
                    a.pop[1],
                    a.pop[2],
                    b.pop[0],
                    b.pop[1],
                    b.pop[2],
                    g9x3(a.eq),
                    g9x3(b.eq),
                    g9x3(a.hq),
                    g9x3(b.hq),
                    a.age,
                    b.age
                );
                self.line(&l);
            }
            ResidentialEvent::CoverageUpdated { grids, index, school } => {
                let g = grids.get(index.wrap::<usize>()).and_then(Option::as_ref);
                let (nx, nz) = g.map_or((0, 0), |g| dims(&**g));
                let mut cells = String::new();
                let mut nonzero = 0i64;
                if let Some(g) = g {
                    for x in 0..nx {
                        for z in 0..nz {
                            let v = cell(&**g, x, z).unwrap_or(0);
                            if v == 0 {
                                continue;
                            }
                            nonzero += 1;
                            if cells.len() < 8192 - 32 {
                                let _ = write!(cells, " {x},{z}={v}");
                            }
                        }
                    }
                }
                let total = if *school { sim.school_coverage_total.get() } else { sim.hospital_coverage_total.get() };
                let l = format!(
                    "RC d={} school={} idx={index} total={total} grid={nx}x{nz} nonzero={nonzero}{cells}",
                    day(),
                    i32::from(*school)
                );
                self.line(&l);
            }
            ResidentialEvent::GradeBegin { grade, total } => {
                let rows = grade.get_grid_data().iter().map(|r| r.iter().map(std::cell::Cell::get).collect()).collect();
                self.grade = (rows, *total);
            }
            ResidentialEvent::GradeEnd { occupant, divisor, max_value, school, total, grade, maps } => {
                let (before, t0) = std::mem::take(&mut self.grade);
                let mut cells = String::new();
                let mut changed = 0i64;
                for (x, row) in before.iter().enumerate() {
                    for (z, old) in row.iter().enumerate() {
                        let v = cell(*grade, x, z).unwrap_or(0.0);
                        if v.to_bits() == old.to_bits() {
                            continue;
                        }
                        changed += 1;
                        if cells.len() < 8192 - 48 {
                            let _ = write!(cells, " {x},{z}={}", fmt_g9(v));
                        }
                    }
                }
                let map = |i: usize| grid_fnv(maps.get(i).and_then(Option::as_ref).map(|g| &**g));
                let p = position(*occupant);
                let l = format!(
                    "RG d={} school={} occ={},{} div={divisor} max={} total={}>{} maps={:016x},{:016x},{:016x} grade={:016x} changed={changed}{cells}",
                    day(),
                    i32::from(*school),
                    f3(p[0]),
                    f3(p[2]),
                    fmt_g9(*max_value),
                    fmt_g9(t0),
                    fmt_g9(*total),
                    map(0),
                    map(1),
                    map(2),
                    grid_fnv(Some(*grade))
                );
                self.line(&l);
            }
            ResidentialEvent::PopulationServed { occupant, radius, capacity, divisor, tracts, served } => {
                let p = position(*occupant);
                let l = format!(
                    "RS d={} occ={},{} radius={} cap={capacity} div={divisor} tracts={tracts} served={served}",
                    day(),
                    f3(p[0]),
                    f3(p[2]),
                    fmt_g9(*radius)
                );
                self.line(&l);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Starting and stopping.

thread_local! {
    /// The files the running traces write to.
    static FILES: RefCell<[Option<PathBuf>; 2]> = const { RefCell::new([None, None]) };
    static GROWTH: RefCell<Option<Rc<RefCell<GrowthLog>>>> = const { RefCell::new(None) };
    static RESIDENTIAL: RefCell<Option<Rc<RefCell<ResidentialLog>>>> = const { RefCell::new(None) };
}

fn slot(kind: Kind) -> usize {
    match kind {
        Kind::Growth => 0,
        Kind::Residential => 1,
    }
}

/// Starts the `kind` trace into `path` (emptied first).
pub fn start(kind: Kind, path: &Path) -> Result<(), String> {
    stop(kind);
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let out = std::io::BufWriter::new(file);
    match kind {
        Kind::Growth => {
            let log = Rc::new(RefCell::new(GrowthLog { out, scored: Vec::new(), sorted_logged: false }));
            GROWTH.with(|g| *g.borrow_mut() = Some(log.clone()));
            av_sim::sim_trace::set_growth_observer(Some(Rc::new(move |dev: &TractDeveloper, e: &GrowthEvent<'_>| {
                log.borrow_mut().on(dev, e);
            })));
        }
        Kind::Residential => {
            let log = Rc::new(RefCell::new(ResidentialLog { out, tract: Tract::default(), grade: (Vec::new(), 0.0) }));
            RESIDENTIAL.with(|g| *g.borrow_mut() = Some(log.clone()));
            av_sim::sim_trace::set_residential_observer(Some(Rc::new(
                move |sim: &ResidentialSimulator, e: &ResidentialEvent<'_>| {
                    log.borrow_mut().on(sim, e);
                },
            )));
        }
    }
    FILES.with(|f| f.borrow_mut()[slot(kind)] = Some(path.to_path_buf()));
    Ok(())
}

/// Stops the `kind` trace and returns its file (None when it was not running).
pub fn stop(kind: Kind) -> Option<PathBuf> {
    match kind {
        Kind::Growth => {
            av_sim::sim_trace::set_growth_observer(None);
            if let Some(log) = GROWTH.with(|g| g.borrow_mut().take()) {
                let _ = log.borrow_mut().out.flush();
            }
        }
        Kind::Residential => {
            av_sim::sim_trace::set_residential_observer(None);
            if let Some(log) = RESIDENTIAL.with(|g| g.borrow_mut().take()) {
                let _ = log.borrow_mut().out.flush();
            }
        }
    }
    FILES.with(|f| f.borrow_mut()[slot(kind)].take())
}

// ---------------------------------------------------------------------------------------------
// The recordings' text.

/// The day number of 2000-01-01.
const DAY_2000_01_01: i64 = 2_451_545;

/// The ISO date of a day number (the recordings print `d=<day>(<date>)`).
pub fn iso_date(day: i64) -> String {
    // Days since 1970-01-01, then the civil date (proleptic Gregorian).
    let z = day - DAY_2000_01_01 + 10_957 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The monthly snapshots of the recipe: name, first and last snapshot date.
const MONTHS: [(&str, &str, &str); 4] = [
    ("m01", "2000-01-05", "2000-02-10"),
    ("m02", "2000-02-10", "2000-03-10"),
    ("m03", "2000-03-10", "2000-04-10"),
    ("m04", "2000-04-10", "2000-05-10"),
];

fn month_header(day: i64) -> String {
    let date = iso_date(day);
    let (m, a, b) = MONTHS.iter().find(|(_, _, b)| date.as_str() < *b).copied().unwrap_or(("after", MONTHS[3].2, ""));
    format!("== {m} (snapshots {a} .. {b})")
}

/// The first `d=<number>` of a line (at a word start): its byte range and value.
fn day_field(l: &str) -> Option<(usize, usize, i64)> {
    let bytes = l.as_bytes();
    let mut from = 0;
    while let Some(k) = l[from..].find("d=") {
        let at = from + k;
        let starts_word = at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        let digits = l[at + 2..].bytes().take_while(u8::is_ascii_digit).count();
        if starts_word && digits > 0 {
            let end = at + 2 + digits;
            return l[at + 2..end].parse().ok().map(|d| (at + 2, end, d));
        }
        from = at + 2;
    }
    None
}

/// The line with `(<date>)` after its first day number.
fn stamp(l: &str) -> String {
    match day_field(l) {
        Some((_, end, d)) => format!("{}({}){}", &l[..end], iso_date(d), &l[end..]),
        None => l.to_string(),
    }
}

/// The recording's text of the port's raw `kind` lines, cut at the first pass after day `last` (0: no cut): month
/// headers, dates after the day numbers, and for growth each run of `IsLotSuitable` calls with the same remember
/// flag on one `GL r=<flag>` line, a lot as `x,z` (`x,z/w,d` when not 1x1) `=outcome`, `*n` for n equal calls in a
/// row.
pub fn evidence_lines(kind: Kind, raw: &str, last: i64) -> Vec<String> {
    let mut out = Vec::new();
    let mut month = String::new();
    let mut header = |out: &mut Vec<String>, d: i64| {
        let h = month_header(d);
        if h != month {
            month.clone_from(&h);
            out.push(h);
        }
    };
    match kind {
        Kind::Residential => {
            for l in raw.lines().filter(|l| l.starts_with('R')) {
                let d = day_field(l).map_or(0, |f| f.2);
                if last != 0 && d > last {
                    break;
                }
                header(&mut out, d);
                out.push(stamp(l));
            }
        }
        Kind::Growth => {
            let mut calls: Vec<String> = Vec::new();
            let mut flag = String::new();
            let flush = |out: &mut Vec<String>, calls: &mut Vec<String>, flag: &str| {
                if calls.is_empty() {
                    return;
                }
                let mut runs: Vec<(String, usize)> = Vec::new();
                for c in calls.drain(..) {
                    match runs.last_mut() {
                        Some((t, n)) if *t == c => *n += 1,
                        _ => runs.push((c, 1)),
                    }
                }
                let body: Vec<String> =
                    runs.into_iter().map(|(t, n)| if n == 1 { t } else { format!("{t}*{n}") }).collect();
                out.push(format!("GL r={flag} {}", body.join(" ")));
            };
            for l in raw.lines().filter(|l| l.starts_with('G')) {
                if let Some(rest) = l.strip_prefix("GL ") {
                    let field = |k: &str| rest.split(' ').find_map(|w| w.strip_prefix(k)).unwrap_or("");
                    let (lot, size, remember, outcome) =
                        (field("lot="), field("size="), field("remember="), field("outcome="));
                    if remember != flag {
                        flush(&mut out, &mut calls, &flag);
                        flag = remember.to_string();
                    }
                    let size = if size == "1,1" { String::new() } else { format!("/{size}") };
                    calls.push(format!("{lot}{size}={outcome}"));
                    continue;
                }
                flush(&mut out, &mut calls, &flag);
                flag.clear();
                if l.starts_with("GROW+") {
                    let d = day_field(l).map_or(0, |f| f.2);
                    if last != 0 && d > last {
                        break;
                    }
                    header(&mut out, d);
                }
                out.push(if l.starts_with("GROW") || l.starts_with("GS") { stamp(l) } else { l.to_string() });
            }
            flush(&mut out, &mut calls, &flag);
        }
    }
    out
}

/// At most `n` characters of `s` from byte `from` (on a char boundary), with `...` when cut.
fn excerpt(s: &str, from: usize, n: usize) -> String {
    let from = (0..=from.min(s.len())).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
    let tail = &s[from..];
    let cut: String = tail.chars().take(n).collect();
    let pre = if from > 0 { "..." } else { "" };
    let post = if cut.len() < tail.len() { "..." } else { "" };
    format!("{pre}{cut}{post}")
}

/// Where two lines part: the first differing word, its index and (for a `GL` line) the call count before it.
fn first_word_difference(port: &str, original: &str) -> String {
    let (p, o): (Vec<&str>, Vec<&str>) = (port.split(' ').collect(), original.split(' ').collect());
    let k = p.iter().zip(&o).position(|(a, b)| a != b).unwrap_or(p.len().min(o.len()));
    let calls = if port.starts_with("GL ") {
        let n: usize = o[..k.min(o.len())]
            .iter()
            .skip(2)
            .map(|w| w.rsplit_once('*').and_then(|(_, n)| n.parse().ok()).unwrap_or(1))
            .sum();
        format!(" (after {n} IsLotSuitable calls of this run)")
    } else {
        String::new()
    };
    format!(
        "word {k}{calls}: port `{}`, original `{}`",
        p.get(k).copied().unwrap_or("<end>"),
        o.get(k).copied().unwrap_or("<end>")
    )
}

/// Compares the port's recording text with the original's (its `#` lines left out): the number of lines when they
/// are the same, else the first line that differs with the pass it belongs to (the last `GROW+`, or the month).
pub fn compare_with_original(port: &[String], original: &str) -> Result<usize, String> {
    let orig: Vec<&str> = original.lines().filter(|l| !l.starts_with('#')).collect();
    let mut context = "";
    for (i, (p, o)) in port.iter().zip(&orig).enumerate() {
        if p != o {
            let at = p.bytes().zip(o.bytes()).position(|(a, b)| a != b).unwrap_or(p.len().min(o.len()));
            return Err(format!(
                "line {} of {} (in `{}`): {}\n  port     {}\n  original {}",
                i + 1,
                orig.len(),
                excerpt(context, 0, 120),
                first_word_difference(p, o),
                excerpt(p, at.saturating_sub(80), 240),
                excerpt(o, at.saturating_sub(80), 240)
            ));
        }
        if o.starts_with("GROW+") || o.starts_with("== ") {
            context = o;
        }
    }
    if port.len() != orig.len() {
        let next = |v: &[&str]| v.get(port.len().min(orig.len())).map_or("<end>".to_string(), |l| excerpt(l, 0, 160));
        let port_refs: Vec<&str> = port.iter().map(String::as_str).collect();
        return Err(format!(
            "the port wrote {} lines, the original {}; first unmatched: port `{}`, original `{}`",
            port.len(),
            orig.len(),
            next(&port_refs),
            next(&orig)
        ));
    }
    Ok(port.len())
}

/// Stops the `kind` trace and compares it with the recording at `original`, both cut after day `last`.
pub fn check(kind: Kind, original: &Path, last: i64) -> Result<usize, String> {
    let file = stop(kind).ok_or("the trace was not started")?;
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let raw = read(&file)?;
    let orig = read(original)?;
    compare_with_original(&evidence_lines(kind, &raw, last), &orig)
}

// ---------------------------------------------------------------------------------------------
// Lua.

/// `sim_trace(kind[, path])`: see the module doc.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_sim_trace(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let kind = unsafe { arg_str(l, 1) };
    // SAFETY: as above.
    let path = unsafe { arg_str(l, 2) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(k) = kind.as_deref().and_then(Kind::parse) else { return nil_msg("sim_trace(\"grow\"|\"res\")") };
            let path = path.map_or_else(
                || crate::lua::dump_dir().join(format!("{}.trace.txt", kind.unwrap_or_default())),
                PathBuf::from,
            );
            match start(k, &path) {
                Ok(()) => vec![Ret::Str(path.display().to_string())],
                Err(e) => nil_msg(e),
            }
        })
    }
}

/// `sim_trace_check(kind, original[, last])`: see the module doc.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_sim_trace_check(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let kind = unsafe { arg_str(l, 1) };
    // SAFETY: as above.
    let original = unsafe { arg_str(l, 2) };
    // SAFETY: as above.
    let last = unsafe { arg_num(l, 3) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(k) = kind.as_deref().and_then(Kind::parse) else {
                return nil_msg("sim_trace_check(\"grow\"|\"res\", original[, last])");
            };
            let Some(original) = original else { return nil_msg("sim_trace_check(kind, original[, last])") };
            match check(k, Path::new(&original), last.map_or(0, FloatCast::trunc_sat::<i64>)) {
                Ok(n) => vec![Ret::Bool(true), Ret::Num(n.to_f64_lossy())],
                Err(e) => nil_msg(e),
            }
        })
    }
}

#[cfg(test)]
mod tests;
