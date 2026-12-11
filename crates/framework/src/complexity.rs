//! Operation-count scaling checks for the complexity guardrail tests.
//!
//! A guardrail runs the same workload at two sizes, counts the work the code under test does (list
//! steps, hash writes, interface queries: never wall-clock time), and asserts that the count grew no
//! faster than the size. A quadratic walk hidden in a per-item path then fails at once: growing the
//! workload twenty times grows its count about four hundred times.

/// How much faster than the size a linear count may still grow (fixed overheads, rounding of a
/// count that is linear only on average).
pub const SLACK: f64 = 1.5;

/// The growth of a count from a workload of `n_small` items (`ops_small` operations) to one of
/// `n_large` items (`ops_large` operations), measured against the growth of the workload: 1.0 is
/// exactly linear, about `n_large / n_small` is quadratic.
#[must_use]
pub fn growth_over_linear(n_small: u64, ops_small: u64, n_large: u64, ops_large: u64) -> f64 {
    assert!(n_small > 0 && n_large > n_small, "the workloads must grow: {n_small} -> {n_large}");
    let ops_ratio = ops_large as f64 / ops_small.max(1) as f64;
    let n_ratio = n_large as f64 / n_small as f64;
    ops_ratio / n_ratio
}

/// Whether a count grew at most linearly (within [`SLACK`]) from `n_small` to `n_large` items.
#[must_use]
pub fn grows_linearly(n_small: u64, ops_small: u64, n_large: u64, ops_large: u64) -> bool {
    growth_over_linear(n_small, ops_small, n_large, ops_large) <= SLACK
}

/// Asserts that the count of `what` grew at most linearly from `n_small` to `n_large` items and
/// returns the ratio of the counts, for the guardrail's report.
///
/// # Panics
/// When the count grew faster than linearly (beyond [`SLACK`]).
pub fn assert_linear(what: &str, n_small: u64, ops_small: u64, n_large: u64, ops_large: u64) -> f64 {
    let growth = growth_over_linear(n_small, ops_small, n_large, ops_large);
    assert!(
        growth <= SLACK,
        "{what}: {ops_small} operations for {n_small} items but {ops_large} for {n_large} \
         ({growth:.2}x faster than linear, at most {SLACK} allowed)"
    );
    ops_large as f64 / ops_small.max(1) as f64
}

/// Asserts that the count of `what` grew at most like `n log n` (within [`SLACK`]) from `n_small` to `n_large`
/// items, as a sort or a binary heap does, and returns the ratio of the counts.
///
/// # Panics
/// When the count grew faster than `n log n` (beyond [`SLACK`]).
pub fn assert_n_log_n(what: &str, n_small: u64, ops_small: u64, n_large: u64, ops_large: u64) -> f64 {
    assert!(n_small > 1, "log n needs at least two items");
    let growth = growth_over_linear(n_small, ops_small, n_large, ops_large);
    let log_growth = (n_large as f64).log2() / (n_small as f64).log2();
    assert!(
        growth <= SLACK * log_growth,
        "{what}: {ops_small} operations for {n_small} items but {ops_large} for {n_large} \
         ({growth:.2}x faster than linear, at most {log_growth:.2} x {SLACK} allowed for n log n)"
    );
    ops_large as f64 / ops_small.max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: an exactly linear count passes, and so does one with a fixed overhead.
    /// Why: the guardrails compare counts at 100 and 2000 items, where setup work is not linear.
    #[test]
    fn linear_counts_pass() {
        assert!(grows_linearly(100, 300, 2000, 6000));
        assert!(grows_linearly(100, 310, 2000, 6010));
        assert_eq!(assert_linear("steps", 100, 100, 2000, 2000), 20.0);
    }

    /// Behaviour (negative control): a quadratic count fails.
    /// Why: a guardrail that cannot fail proves nothing.
    #[test]
    fn quadratic_counts_fail() {
        let quad = |n: u64| n * (n - 1) / 2;
        assert!(!grows_linearly(100, quad(100), 2000, quad(2000)));
        let r = std::panic::catch_unwind(|| assert_linear("pairs", 100, quad(100), 2000, quad(2000)));
        assert!(r.is_err());
    }

    /// Behaviour: an `n log n` count passes the `n log n` bound and fails the linear one; a quadratic count
    /// fails both. Why: heap and sort guardrails need the log factor, and only that.
    #[test]
    fn n_log_n_counts_pass_only_the_n_log_n_bound() {
        let nlogn = |n: u64| (n as f64 * (n as f64).log2()) as u64;
        assert!(assert_n_log_n("heap", 100, nlogn(100), 2025, nlogn(2025)) > 20.0);
        assert!(!grows_linearly(100, nlogn(100), 2025, nlogn(2025)));
        let quad = |n: u64| n * n;
        assert!(std::panic::catch_unwind(|| assert_n_log_n("pairs", 100, quad(100), 2025, quad(2025))).is_err());
    }
}
