//! Benchmark reports: JSON export and import, and the side-by-side comparison with a baseline.

use std::fmt::Write as _;

use crate::harness::{Config, Measurement, Stats};
use crate::json::{self, Json};

/// The format tag written into every report; a report with another tag is refused.
pub const SCHEMA: &str = "av-bench/1";

/// A whole run: how it was measured and one entry per benchmark, in suite order.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// `release` or `debug`: debug numbers are not comparable with release ones.
    pub profile: String,
    pub os: String,
    pub arch: String,
    pub config: Config,
    pub benchmarks: Vec<Measurement>,
}

impl Report {
    /// A report for measurements taken by this binary on this machine.
    pub fn new(config: Config, benchmarks: Vec<Measurement>) -> Self {
        Self {
            profile: if cfg!(debug_assertions) { "debug" } else { "release" }.to_owned(),
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            config,
            benchmarks,
        }
    }

    pub fn to_json(&self) -> Json {
        let config = Json::Obj(vec![
            ("warmup_iters".into(), Json::Num(f64::from(self.config.warmup_iters))),
            ("samples".into(), Json::Num(f64::from(self.config.samples))),
            ("min_sample_us".into(), Json::Num(duration_us(self.config.min_sample_time))),
        ]);
        let benchmarks = self.benchmarks.iter().map(measurement_to_json).collect();
        Json::Obj(vec![
            ("schema".into(), Json::Str(SCHEMA.into())),
            ("unit".into(), Json::Str("ns/op".into())),
            ("profile".into(), Json::Str(self.profile.clone())),
            ("os".into(), Json::Str(self.os.clone())),
            ("arch".into(), Json::Str(self.arch.clone())),
            ("config".into(), config),
            ("benchmarks".into(), Json::Arr(benchmarks)),
        ])
    }

    pub fn from_json(v: &Json) -> Result<Self, ReportError> {
        let schema = str_field(v, "schema")?;
        if schema != SCHEMA {
            return Err(ReportError::Schema(schema.to_owned()));
        }
        let config = v.get("config").ok_or(ReportError::Missing("config"))?;
        let config = Config {
            warmup_iters: u32_field(config, "warmup_iters")?,
            samples: u32_field(config, "samples")?,
            min_sample_time: std::time::Duration::from_nanos(u64_of(num_field(config, "min_sample_us")? * 1000.0)),
        };
        let benchmarks = v
            .get("benchmarks")
            .and_then(Json::as_array)
            .ok_or(ReportError::Missing("benchmarks"))?
            .iter()
            .map(measurement_from_json)
            .collect::<Result<_, _>>()?;
        Ok(Self {
            profile: str_field(v, "profile")?.to_owned(),
            os: str_field(v, "os")?.to_owned(),
            arch: str_field(v, "arch")?.to_owned(),
            config,
            benchmarks,
        })
    }

    pub fn parse(text: &str) -> Result<Self, ReportError> {
        Self::from_json(&json::parse(text).map_err(ReportError::Json)?)
    }

    /// The report as a human-readable table, one row per benchmark.
    pub fn render_table(&self) -> String {
        let width = name_width(self.benchmarks.iter().map(|m| m.name.as_str()));
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{:<width$} | {:>12} | {:>12} | {:>12} | {:>10} | {:>18}",
            "benchmark", "p50 ns/op", "p95 ns/op", "mean ns/op", "ops/iter", "checksum"
        );
        let _ = writeln!(out, "{}", rule(width, &[12, 12, 12, 10, 18]));
        for m in &self.benchmarks {
            let mark = if m.deterministic { "" } else { "  NONDETERMINISTIC" };
            let _ = writeln!(
                out,
                "{:<width$} | {:>12} | {:>12} | {:>12} | {:>10} | {:>18}{mark}",
                m.name,
                ns(m.stats.p50),
                ns(m.stats.p95),
                ns(m.stats.mean),
                m.ops_per_iter,
                checksum_text(m.checksum)
            );
        }
        out
    }
}

/// Why a report could not be read.
#[derive(Debug, PartialEq)]
pub enum ReportError {
    Json(json::ParseError),
    Schema(String),
    Missing(&'static str),
    Invalid(&'static str),
}

impl std::fmt::Display for ReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "{e}"),
            Self::Schema(s) => write!(f, "unsupported report schema {s:?} (expected {SCHEMA:?})"),
            Self::Missing(field) => write!(f, "report field {field:?} is missing or has the wrong type"),
            Self::Invalid(field) => write!(f, "report field {field:?} has an invalid value"),
        }
    }
}

impl std::error::Error for ReportError {}

fn measurement_to_json(m: &Measurement) -> Json {
    Json::Obj(vec![
        ("name".into(), Json::Str(m.name.clone())),
        ("ops_per_iter".into(), Json::Num(f64_of(m.ops_per_iter))),
        ("iters_per_sample".into(), Json::Num(f64_of(m.iters_per_sample))),
        ("samples".into(), Json::Num(f64::from(m.samples))),
        ("mean_ns".into(), Json::Num(round3(m.stats.mean))),
        ("p50_ns".into(), Json::Num(round3(m.stats.p50))),
        ("p95_ns".into(), Json::Num(round3(m.stats.p95))),
        ("min_ns".into(), Json::Num(round3(m.stats.min))),
        ("max_ns".into(), Json::Num(round3(m.stats.max))),
        ("checksum".into(), Json::Str(checksum_text(m.checksum))),
        ("deterministic".into(), Json::Bool(m.deterministic)),
    ])
}

fn measurement_from_json(v: &Json) -> Result<Measurement, ReportError> {
    let checksum = str_field(v, "checksum")?;
    let checksum =
        u64::from_str_radix(checksum.trim_start_matches("0x"), 16).map_err(|_| ReportError::Invalid("checksum"))?;
    Ok(Measurement {
        name: str_field(v, "name")?.to_owned(),
        ops_per_iter: u64_of(num_field(v, "ops_per_iter")?),
        iters_per_sample: u64_of(num_field(v, "iters_per_sample")?),
        samples: u32_field(v, "samples")?,
        stats: Stats {
            mean: num_field(v, "mean_ns")?,
            p50: num_field(v, "p50_ns")?,
            p95: num_field(v, "p95_ns")?,
            min: num_field(v, "min_ns")?,
            max: num_field(v, "max_ns")?,
        },
        checksum,
        deterministic: v.get("deterministic").and_then(Json::as_bool).ok_or(ReportError::Missing("deterministic"))?,
    })
}

fn str_field<'a>(v: &'a Json, key: &'static str) -> Result<&'a str, ReportError> {
    v.get(key).and_then(Json::as_str).ok_or(ReportError::Missing(key))
}

fn num_field(v: &Json, key: &'static str) -> Result<f64, ReportError> {
    v.get(key).and_then(Json::as_f64).ok_or(ReportError::Missing(key))
}

fn u32_field(v: &Json, key: &'static str) -> Result<u32, ReportError> {
    let n = num_field(v, key)?;
    if n >= 0.0 && n <= f64::from(u32::MAX) && n.fract() == 0.0 {
        Ok(u32_of(n))
    } else {
        Err(ReportError::Invalid(key))
    }
}

/// Checksums are written as 16 hex digits: JSON numbers cannot carry all 64 bits.
pub fn checksum_text(c: u64) -> String {
    format!("0x{c:016x}")
}

/// Rounds to thousandths of a nanosecond: finer digits are noise and only bloat the file.
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn duration_us(d: std::time::Duration) -> f64 {
    f64_of(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)) / 1000.0
}

/// The verdict of one benchmark in a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Faster by more than the noise threshold.
    Faster,
    /// Within the noise threshold.
    Same,
    /// Slower by more than the noise threshold.
    Slower,
    /// Only in the current report.
    New,
    /// Only in the baseline.
    Missing,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Self::Faster => "faster",
            Self::Same => "~",
            Self::Slower => "SLOWER",
            Self::New => "new",
            Self::Missing => "MISSING",
        }
    }
}

/// One line of a comparison, on median (p50) nanoseconds per operation.
#[derive(Clone, Debug, PartialEq)]
pub struct CompareRow {
    pub name: String,
    pub baseline_ns: Option<f64>,
    pub current_ns: Option<f64>,
    /// `(current - baseline) / baseline * 100`; negative is faster. `None` unless both sides exist.
    pub delta_pct: Option<f64>,
    pub verdict: Verdict,
    /// Both sides exist and their checksums differ: the workload computed something else.
    pub checksum_changed: bool,
}

/// Compares two reports benchmark by benchmark: the current report's order first, then the baseline
/// benchmarks the current run did not have. A change within `noise_pct` percent counts as the same.
pub fn compare(baseline: &Report, current: &Report, noise_pct: f64) -> Vec<CompareRow> {
    let mut rows: Vec<CompareRow> = current
        .benchmarks
        .iter()
        .map(|cur| match baseline.benchmarks.iter().find(|b| b.name == cur.name) {
            Some(base) => {
                let delta = delta_pct(base.stats.p50, cur.stats.p50);
                let verdict = match delta {
                    Some(d) if d < -noise_pct => Verdict::Faster,
                    Some(d) if d > noise_pct => Verdict::Slower,
                    _ => Verdict::Same,
                };
                CompareRow {
                    name: cur.name.clone(),
                    baseline_ns: Some(base.stats.p50),
                    current_ns: Some(cur.stats.p50),
                    delta_pct: delta,
                    verdict,
                    checksum_changed: base.checksum != cur.checksum,
                }
            }
            None => CompareRow {
                name: cur.name.clone(),
                baseline_ns: None,
                current_ns: Some(cur.stats.p50),
                delta_pct: None,
                verdict: Verdict::New,
                checksum_changed: false,
            },
        })
        .collect();
    rows.extend(baseline.benchmarks.iter().filter(|b| !current.benchmarks.iter().any(|c| c.name == b.name)).map(|b| {
        CompareRow {
            name: b.name.clone(),
            baseline_ns: Some(b.stats.p50),
            current_ns: None,
            delta_pct: None,
            verdict: Verdict::Missing,
            checksum_changed: false,
        }
    }));
    rows
}

/// The relative change from `baseline` to `current` in percent; `None` for a zero or non-finite baseline.
pub fn delta_pct(baseline: f64, current: f64) -> Option<f64> {
    (baseline.is_finite() && baseline > 0.0 && current.is_finite()).then(|| (current - baseline) / baseline * 100.0)
}

/// The comparison as a table: `benchmark | baseline ns | current ns | delta % | verdict`.
pub fn render_compare(rows: &[CompareRow]) -> String {
    let width = name_width(rows.iter().map(|r| r.name.as_str()));
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<width$} | {:>12} | {:>12} | {:>9} | verdict",
        "benchmark", "baseline ns", "current ns", "delta %"
    );
    let _ = writeln!(out, "{}", rule(width, &[12, 12, 9, 7]));
    for r in rows {
        let opt = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), ns);
        let delta = r.delta_pct.map_or_else(|| "-".to_owned(), |d| format!("{d:+.2}%"));
        let checksum = if r.checksum_changed { "  CHECKSUM CHANGED" } else { "" };
        let _ = writeln!(
            out,
            "{:<width$} | {:>12} | {:>12} | {:>9} | {}{checksum}",
            r.name,
            opt(r.baseline_ns),
            opt(r.current_ns),
            delta,
            r.verdict.label()
        );
    }
    let slower = rows.iter().filter(|r| r.verdict == Verdict::Slower).count();
    let faster = rows.iter().filter(|r| r.verdict == Verdict::Faster).count();
    let changed = rows.iter().filter(|r| r.checksum_changed).count();
    let _ = writeln!(out, "{faster} faster, {slower} slower, {changed} checksum changes, {} compared", rows.len());
    out
}

/// The rows that fail a gate: slower than `max_regression_pct`, missing from the current run, or with
/// a changed checksum.
pub fn failures(rows: &[CompareRow], max_regression_pct: f64) -> Vec<&CompareRow> {
    rows.iter()
        .filter(|r| {
            r.checksum_changed || r.verdict == Verdict::Missing || r.delta_pct.is_some_and(|d| d > max_regression_pct)
        })
        .collect()
}

fn name_width<'a>(names: impl Iterator<Item = &'a str>) -> usize {
    names.map(str::len).max().unwrap_or(0).max("benchmark".len())
}

fn rule(name_width: usize, columns: &[usize]) -> String {
    let mut out = "-".repeat(name_width);
    for &c in columns {
        out.push_str("-+-");
        out.push_str(&"-".repeat(c));
    }
    out
}

/// Nanoseconds with three decimals below 1000 and none above.
fn ns(v: f64) -> String {
    if v < 1000.0 { format!("{v:.3}") } else { format!("{v:.0}") }
}

// Counts and iteration totals are far below 2^52, where the conversion is exact.
#[allow(clippy::cast_precision_loss)]
fn f64_of(v: u64) -> f64 {
    v as f64
}

// Values come from this crate's own reports: non-negative whole numbers that fit (saturating otherwise).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn u64_of(v: f64) -> u64 {
    v as u64
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn u32_of(v: f64) -> u32 {
    v as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn m(name: &str, p50: f64, checksum: u64) -> Measurement {
        Measurement {
            name: name.into(),
            ops_per_iter: 4096,
            iters_per_sample: 3,
            samples: 60,
            stats: Stats { mean: p50 + 0.25, p50, p95: p50 * 1.5, min: p50 * 0.5, max: p50 * 2.0 },
            checksum,
            deterministic: true,
        }
    }

    fn report(benchmarks: Vec<Measurement>) -> Report {
        Report {
            profile: "release".into(),
            os: "macos".into(),
            arch: "aarch64".into(),
            config: Config::STANDARD,
            benchmarks,
        }
    }

    /// Behaviour: a report survives the JSON round trip exactly, including a checksum above 2^53.
    /// Why: `--compare` reads the baseline JSON back, and checksums must not lose bits.
    #[test]
    fn report_round_trips_through_json() {
        let r = report(vec![m("a/one", 12.5, 0xffff_ffff_ffff_fff1), m("b/two", 0.5, 7)]);
        let text = r.to_json().to_pretty();
        assert_eq!(Report::parse(&text), Ok(r));
        assert!(text.contains("\"checksum\": \"0xfffffffffffffff1\""));
        assert!(text.contains("\"schema\": \"av-bench/1\""));
    }

    /// Behaviour: the exported JSON carries the agreed field names and the per-op unit.
    /// Why: other tools read the baseline file, so the names are part of the format.
    #[test]
    fn exported_json_has_the_documented_fields() {
        let v = report(vec![m("a/one", 1.0, 1)]).to_json();
        assert_eq!(v.get("unit").and_then(Json::as_str), Some("ns/op"));
        let b = &v.get("benchmarks").and_then(Json::as_array).unwrap()[0];
        for key in [
            "name",
            "ops_per_iter",
            "iters_per_sample",
            "samples",
            "mean_ns",
            "p50_ns",
            "p95_ns",
            "min_ns",
            "max_ns",
            "checksum",
            "deterministic",
        ] {
            assert!(b.get(key).is_some(), "missing {key}");
        }
        let c = v.get("config").unwrap();
        assert_eq!(c.get("min_sample_us").and_then(Json::as_f64), Some(5000.0));
    }

    /// Behaviour: a report with another schema tag or a missing field is refused.
    /// Why: comparing against a file of another format would print meaningless deltas.
    #[test]
    fn foreign_or_incomplete_reports_are_refused() {
        let mut v = report(vec![]).to_json();
        if let Json::Obj(members) = &mut v {
            members[0].1 = Json::Str("other/9".into());
        }
        assert_eq!(Report::from_json(&v), Err(ReportError::Schema("other/9".into())));
        assert_eq!(Report::parse("{\"schema\": \"av-bench/1\"}"), Err(ReportError::Missing("config")));
        assert!(matches!(Report::parse("{"), Err(ReportError::Json(_))));
    }

    /// Behaviour: the delta is relative to the baseline, negative when faster; a zero baseline has none.
    /// Why: the table reports percent change, and a division by zero must not print `inf`.
    #[test]
    fn delta_is_relative_to_the_baseline() {
        assert_eq!(delta_pct(100.0, 90.0), Some(-10.0));
        assert_eq!(delta_pct(100.0, 125.0), Some(25.0));
        assert_eq!(delta_pct(0.0, 5.0), None);
        assert_eq!(delta_pct(f64::NAN, 5.0), None);
    }

    /// Behaviour: rows follow the current report, then baseline-only rows; verdicts apply the noise
    /// threshold; a checksum difference is flagged.
    /// Why: this is the table every wave uses to show it did not regress or change results.
    #[test]
    fn compare_matches_by_name_and_classifies() {
        let base = report(vec![m("a", 100.0, 1), m("b", 100.0, 2), m("c", 100.0, 3), m("gone", 5.0, 4)]);
        let cur = report(vec![m("c", 104.0, 3), m("a", 80.0, 1), m("b", 120.0, 9), m("fresh", 1.0, 5)]);
        let rows = compare(&base, &cur, 5.0);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b", "fresh", "gone"]);
        let verdicts: Vec<Verdict> = rows.iter().map(|r| r.verdict).collect();
        assert_eq!(verdicts, [Verdict::Same, Verdict::Faster, Verdict::Slower, Verdict::New, Verdict::Missing]);
        assert_eq!(rows[1].delta_pct, Some(-20.0));
        assert_eq!((rows[2].baseline_ns, rows[2].current_ns), (Some(100.0), Some(120.0)));
        let changed: Vec<bool> = rows.iter().map(|r| r.checksum_changed).collect();
        assert_eq!(changed, [false, false, true, false, false]);
    }

    /// Behaviour: the gate fails rows slower than the limit, missing rows and changed checksums, and
    /// passes speedups and new benchmarks.
    /// Why: `--fail-above` must catch regressions and behaviour changes without punishing new coverage.
    #[test]
    fn failures_apply_the_regression_limit() {
        let base = report(vec![m("a", 100.0, 1), m("b", 100.0, 2), m("c", 100.0, 3), m("gone", 5.0, 4)]);
        let cur = report(vec![m("a", 109.0, 1), m("b", 50.0, 9), m("c", 111.0, 3), m("fresh", 1.0, 5)]);
        let rows = compare(&base, &cur, 5.0);
        let failed: Vec<&str> = failures(&rows, 10.0).iter().map(|r| r.name.as_str()).collect();
        assert_eq!(failed, ["b", "c", "gone"]);
    }

    /// Behaviour: the comparison table has the agreed header, one line per row and a summary.
    /// Why: people read it after every wave; the columns are the contract.
    #[test]
    fn compare_table_layout() {
        let base = report(vec![m("grid/64", 2.0, 1)]);
        let cur = report(vec![m("grid/64", 1.5, 2)]);
        let text = render_compare(&compare(&base, &cur, 5.0));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(
            lines[0].starts_with("benchmark | ") && lines[0].contains("baseline ns") && lines[0].contains("delta %")
        );
        assert!(lines[2].contains("2.000") && lines[2].contains("1.500") && lines[2].contains("-25.00%"));
        assert!(lines[2].contains("faster") && lines[2].ends_with("CHECKSUM CHANGED"));
        assert_eq!(lines[3], "1 faster, 0 slower, 1 checksum changes, 1 compared");
    }

    /// Behaviour: the run table flags a non-deterministic benchmark.
    /// Why: its numbers must not be trusted in a comparison.
    #[test]
    fn run_table_flags_nondeterminism() {
        let mut flaky = m("flaky", 3.0, 1);
        flaky.deterministic = false;
        let text = report(vec![m("steady", 3.0, 1), flaky]).render_table();
        assert!(!text.lines().nth(2).unwrap().contains("NONDETERMINISTIC"));
        assert!(text.lines().nth(3).unwrap().ends_with("NONDETERMINISTIC"));
    }

    /// Behaviour: the minimum sample time is stored in microseconds and read back unchanged.
    /// Why: a comparison prints both runs' settings, which must match what was measured.
    #[test]
    fn config_duration_round_trips_in_microseconds() {
        let mut r = report(vec![]);
        r.config.min_sample_time = Duration::from_micros(250);
        assert_eq!(Report::parse(&r.to_json().to_pretty()).unwrap().config, r.config);
    }
}
