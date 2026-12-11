//! Timing: warmup, batch calibration, samples and their statistics.

use std::hint::black_box;
use std::time::{Duration, Instant};

/// One iteration of a benchmark's workload. It returns a checksum of what it computed; the same
/// state must give the same checksum on every call.
pub type Iteration = Box<dyn FnMut() -> u64>;

/// A benchmark: its name, how many operations one iteration performs, and how to build its state.
/// Building is not timed, so expensive setup (filling a grid, writing an archive) belongs there.
pub struct BenchSpec {
    /// `workload/variant`, unique across the suite.
    pub name: &'static str,
    /// The operations one iteration performs; times are reported per operation.
    pub ops_per_iter: u64,
    /// Builds the benchmark's state and returns its iteration.
    pub build: fn() -> Iteration,
}

/// How long and how often to measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Untimed iterations run before measuring; they also calibrate the batch size.
    pub warmup_iters: u32,
    /// Timed samples per benchmark.
    pub samples: u32,
    /// Each sample repeats the iteration until it lasts at least this long, so short iterations are
    /// not dominated by the clock's resolution.
    pub min_sample_time: Duration,
}

impl Config {
    /// Settings for a baseline: enough samples for a stable median.
    pub const STANDARD: Self = Self { warmup_iters: 10, samples: 60, min_sample_time: Duration::from_millis(5) };
    /// Settings for a smoke run: every benchmark runs, the numbers are rough.
    pub const QUICK: Self = Self { warmup_iters: 2, samples: 8, min_sample_time: Duration::from_millis(1) };
}

impl Default for Config {
    fn default() -> Self {
        Self::STANDARD
    }
}

/// Summary statistics of a set of samples, in nanoseconds per operation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub min: f64,
    pub max: f64,
}

impl Stats {
    /// The statistics of `samples` (sorted in place). Percentiles use the nearest-rank method, so
    /// every reported value is one of the samples. No samples give all zeros.
    pub fn from_samples(samples: &mut [f64]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        samples.sort_by(f64::total_cmp);
        let mean = samples.iter().sum::<f64>() / to_f64(samples.len());
        Self {
            mean,
            p50: percentile(samples, 50.0),
            p95: percentile(samples, 95.0),
            min: samples[0],
            max: samples[samples.len() - 1],
        }
    }
}

/// Nearest-rank percentile of already sorted, non-empty samples: the smallest sample with at
/// least `p` percent of the samples at or below it.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    assert!(!sorted.is_empty(), "percentile of no samples");
    let rank = (p / 100.0 * to_f64(sorted.len())).ceil();
    let index = if rank <= 1.0 { 0 } else { to_usize(rank) - 1 };
    sorted[index.min(sorted.len() - 1)]
}

/// What measuring one benchmark produced.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    pub name: String,
    pub ops_per_iter: u64,
    /// Iterations timed together in each sample.
    pub iters_per_sample: u64,
    pub samples: u32,
    pub stats: Stats,
    /// The checksum of the first iteration.
    pub checksum: u64,
    /// False when a later iteration returned a different checksum: the workload is not repeatable,
    /// so its numbers and its checksum cannot be compared across runs.
    pub deterministic: bool,
}

/// Builds the benchmark, runs its warmup, then times `config.samples` samples.
pub fn measure(spec: &BenchSpec, config: &Config) -> Measurement {
    let mut iteration = (spec.build)();
    let checksum = black_box(iteration());
    let mut deterministic = true;
    let mut run = |n: u64| {
        for _ in 0..n {
            deterministic &= black_box(iteration()) == checksum;
        }
    };

    let warmup = u64::from(config.warmup_iters.max(1));
    let start = Instant::now();
    run(warmup);
    let per_iter_ns = (start.elapsed().as_nanos() / u128::from(warmup)).max(1);
    let iters_per_sample =
        u64::try_from(config.min_sample_time.as_nanos().div_ceil(per_iter_ns)).unwrap_or(u64::MAX).max(1);

    let ops_per_sample = to_f64_u64(iters_per_sample) * to_f64_u64(spec.ops_per_iter.max(1));
    let mut samples = Vec::with_capacity(config.samples as usize);
    for _ in 0..config.samples {
        let start = Instant::now();
        run(iters_per_sample);
        samples.push(to_f64_u128(start.elapsed().as_nanos()) / ops_per_sample);
    }

    Measurement {
        name: spec.name.to_owned(),
        ops_per_iter: spec.ops_per_iter,
        iters_per_sample,
        samples: config.samples,
        stats: Stats::from_samples(&mut samples),
        checksum,
        deterministic,
    }
}

/// Folds `value` into a running checksum (FNV-1a over the value's eight bytes): order-sensitive, so
/// a workload that returns the same values in a different order gets a different checksum.
pub fn fold(hash: u64, value: u64) -> u64 {
    value.to_le_bytes().iter().fold(hash, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The starting value of [`fold`].
pub const FOLD_SEED: u64 = 0xcbf2_9ce4_8422_2325;

// Sample counts and nanosecond totals stay far below 2^52, where the conversion to f64 is exact.
#[allow(clippy::cast_precision_loss)]
fn to_f64(v: usize) -> f64 {
    v as f64
}

#[allow(clippy::cast_precision_loss)]
fn to_f64_u64(v: u64) -> f64 {
    v as f64
}

#[allow(clippy::cast_precision_loss)]
fn to_f64_u128(v: u128) -> f64 {
    v as f64
}

// A rank is a positive whole number no larger than the sample count.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_usize(v: f64) -> usize {
    v as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: mean, min and max are exact; p50 and p95 are nearest-rank samples.
    /// Why: reporting only real samples keeps the median stable against a single outlier.
    #[test]
    fn stats_use_nearest_rank_percentiles() {
        let mut s: Vec<f64> = (1..=20).rev().map(f64::from).collect();
        let st = Stats::from_samples(&mut s);
        assert_eq!(st.min, 1.0);
        assert_eq!(st.max, 20.0);
        assert_eq!(st.mean, 10.5);
        assert_eq!(st.p50, 10.0);
        assert_eq!(st.p95, 19.0);
    }

    /// Behaviour: one sample is every statistic; no samples are all zeros.
    /// Why: a filtered or interrupted run must still produce a well-formed report.
    #[test]
    fn stats_of_one_or_no_samples() {
        let st = Stats::from_samples(&mut [7.5]);
        assert_eq!((st.mean, st.p50, st.p95, st.min, st.max), (7.5, 7.5, 7.5, 7.5, 7.5));
        assert_eq!(Stats::from_samples(&mut []), Stats::default());
    }

    /// Behaviour: the 0th and 100th percentiles are the first and last samples.
    /// Why: the rank formula must stay inside the slice at both ends.
    #[test]
    fn percentile_bounds() {
        let s = [1.0, 2.0, 3.0];
        assert_eq!(percentile(&s, 0.0), 1.0);
        assert_eq!(percentile(&s, 100.0), 3.0);
        assert_eq!(percentile(&s, 50.0), 2.0);
    }

    /// Behaviour: the fold depends on the order of the values.
    /// Why: a refactor that reorders results (for example a query's output) must change the checksum.
    #[test]
    fn fold_is_order_sensitive() {
        let ab = fold(fold(FOLD_SEED, 1), 2);
        let ba = fold(fold(FOLD_SEED, 2), 1);
        assert_ne!(ab, ba);
        assert_eq!(ab, fold(fold(FOLD_SEED, 1), 2));
    }

    fn counting() -> Iteration {
        let mut n = 0u64;
        Box::new(move || {
            n += 1;
            n
        })
    }

    fn constant() -> Iteration {
        Box::new(|| black_box(41) + 1)
    }

    /// Behaviour: a repeatable workload is reported deterministic with its first checksum and the
    /// requested number of samples.
    /// Why: the checksum is what the comparison uses to detect a behaviour change.
    #[test]
    fn measure_reports_checksum_and_samples() {
        let spec = BenchSpec { name: "unit/constant", ops_per_iter: 4, build: constant };
        let m = measure(&spec, &Config { warmup_iters: 1, samples: 3, min_sample_time: Duration::from_micros(10) });
        assert_eq!(m.name, "unit/constant");
        assert_eq!(m.checksum, 42);
        assert!(m.deterministic);
        assert_eq!(m.samples, 3);
        assert!(m.iters_per_sample >= 1);
        assert!(m.stats.min <= m.stats.p50 && m.stats.p50 <= m.stats.p95 && m.stats.p95 <= m.stats.max);
    }

    /// Behaviour: a workload whose checksum changes between iterations is flagged non-deterministic.
    /// Why: its numbers are not comparable across runs, and the report must say so.
    #[test]
    fn measure_flags_a_changing_checksum() {
        let spec = BenchSpec { name: "unit/counting", ops_per_iter: 1, build: counting };
        let m = measure(&spec, &Config { warmup_iters: 1, samples: 1, min_sample_time: Duration::ZERO });
        assert_eq!(m.checksum, 1);
        assert!(!m.deterministic);
    }
}
