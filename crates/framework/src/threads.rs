//! Runs data-only work on plain slices across a job pool (see docs/ARCHITECTURE, "Multithreading"). Jobs never call `ctx()` or touch `Rc`.
//! The game itself is single-threaded, so this pool is a deliberate departure from it. It must not change any result.
//! `AVENUE_THREADS=1` runs every job inline on the caller, in order. Any other value, or no value (sized by `available_parallelism`), uses one global rayon pool.
//! Callers reduce the returned results in band order on the game thread, which preserves the order of operations.
//! `AVENUE_THREADS_JITTER=1` (a test switch) delays each band of a parallel run the longer the earlier it is, so the
//! bands finish in reverse order: a result that depends on the finishing order shows up as a difference.

use std::ops::Range;
use std::sync::OnceLock;

/// Thread count from the `AVENUE_THREADS` text and the machine's parallelism. Unset, empty, unparsable or 0 fall
/// back to `available`; the result is at least 1.
fn parse_count(env: Option<&str>, available: usize) -> usize {
    match env.and_then(|s| s.trim().parse::<usize>().ok()) {
        Some(n) if n >= 1 => n,
        _ => available.max(1),
    }
}

/// Worker count: `AVENUE_THREADS` (1 = sequential) else `available_parallelism`. Read once.
pub fn count() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        let available = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        parse_count(std::env::var("AVENUE_THREADS").ok().as_deref(), available)
    })
}

/// The global pool, built once; `None` when sequential (`count() == 1`) or if the OS refuses threads
/// (then everything runs inline, same results).
fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = count();
        if n <= 1 {
            return None;
        }
        rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("sc4-job-{i}")).build().ok()
    })
    .as_ref()
}

/// Builds the job pool and rayon's global pool now, on the calling thread, instead of on the first parallel job.
/// Building a pool allocates per worker (its job queues, sleep states and thread handles), so a pool built by the
/// game thread on its first parallel job (the boot reads the plugin files in parallel) made what the game thread
/// allocated depend on the worker count. The test kernel calls this before its game thread starts allocating from
/// the deterministic arena. Calling it again does nothing.
pub fn start_pools() {
    let _ = pool();
    // Rayon's parallel iterators run on its global pool, sized by `RAYON_NUM_THREADS` (else the machine's
    // parallelism); this is the pool rayon would build on first use. It fails when that pool already exists, which
    // keeps it, or when the system refuses threads, and rayon then falls back on its own at the first job.
    let _ = rayon::ThreadPoolBuilder::new().build_global();
}

/// Splits `0..len` into at most `bands` contiguous, non-empty ranges of near-equal size (the first
/// `len % bands` ranges get one extra item). Empty for `len == 0`.
pub fn split(len: usize, bands: usize) -> Vec<Range<usize>> {
    let bands = bands.clamp(1, len.max(1));
    if len == 0 {
        return Vec::new();
    }
    let (base, extra) = (len / bands, len % bands);
    let mut out = Vec::with_capacity(bands);
    let mut start = 0;
    for i in 0..bands {
        let end = start + base + usize::from(i < extra);
        out.push(start..end);
        start = end;
    }
    out
}

/// Whether `AVENUE_THREADS_JITTER` is set to anything but empty or `0`. Read once.
fn jitter() -> bool {
    static JITTER: OnceLock<bool> = OnceLock::new();
    *JITTER
        .get_or_init(|| std::env::var("AVENUE_THREADS_JITTER").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0"))
}

/// The delay of band `index` of `bands` under the jitter switch: the first band waits longest.
fn jitter_delay(index: usize, bands: usize) -> std::time::Duration {
    std::time::Duration::from_millis(u64::try_from(bands.saturating_sub(index)).unwrap_or(0) * 2)
}

/// Runs `f` over `split(len, bands)` and returns the results in band order, whatever order they finished in.
pub fn bands_with<T, F>(threads: usize, len: usize, f: F) -> Vec<T>
where
    T: Send,
    F: Fn(Range<usize>) -> T + Sync,
{
    run_bands(threads, len, f, jitter())
}

/// [`bands_with`] with the jitter switch given (`jitter`: delay the bands of a parallel run, see the module doc).
fn run_bands<T, F>(threads: usize, len: usize, f: F, jitter: bool) -> Vec<T>
where
    T: Send,
    F: Fn(Range<usize>) -> T + Sync,
{
    use rayon::prelude::*;
    let ranges = split(len, threads);
    let n = ranges.len();
    match pool() {
        Some(pool) if threads > 1 && n > 1 => pool.install(|| {
            ranges
                .into_par_iter()
                .enumerate()
                .map(|(i, r)| {
                    if jitter {
                        std::thread::sleep(jitter_delay(i, n));
                    }
                    f(r)
                })
                .collect()
        }),
        _ => ranges.into_iter().map(f).collect(),
    }
}

/// `bands_with(count(), len, f)`: one band per worker. With `AVENUE_THREADS=1` that is a single call `f(0..len)`.
/// `f` must give a result that does not depend on where the band edges fall (or the caller must reduce so that
/// it does), otherwise `AVENUE_THREADS=1` and N would differ.
pub fn bands<T, F>(len: usize, f: F) -> Vec<T>
where
    T: Send,
    F: Fn(Range<usize>) -> T + Sync,
{
    bands_with(count(), len, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `AVENUE_THREADS=1` is sequential, a bad value falls back to the machine's parallelism (port-only policy).
    #[test]
    fn env_parsing() {
        assert_eq!(parse_count(Some("1"), 8), 1);
        assert_eq!(parse_count(Some(" 3 "), 8), 3);
        assert_eq!(parse_count(Some("0"), 8), 8);
        assert_eq!(parse_count(Some("x"), 8), 8);
        assert_eq!(parse_count(None, 0), 1);
    }

    /// Bands tile 0..len exactly, in order, none empty.
    #[test]
    fn split_tiles_the_range() {
        for len in 0..40 {
            for bands in 1..9 {
                let r = split(len, bands);
                assert_eq!(r.iter().map(std::iter::ExactSizeIterator::len).sum::<usize>(), len);
                assert!(r.iter().all(|r| !r.is_empty()));
                assert!(r.windows(2).all(|w| w[0].end == w[1].start));
                assert!(r.len() <= bands);
            }
        }
    }

    /// One thread = one inline band over the whole range, so a sequential run is exactly the plain loop.
    #[test]
    fn one_thread_is_one_inline_band() {
        let main = std::thread::current().id();
        let got = bands_with(1, 10, |r| (r, std::thread::current().id()));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, 0..10);
        assert_eq!(got[0].1, main);
    }

    /// Behaviour: with the jitter switch, the earlier a band the longer it waits, and the results still come back
    /// in band order for any thread count. Why: the switch only reorders when the bands finish (the game is
    /// single-threaded, so no thread count may change a result); a band-order reduce must not see it.
    #[test]
    fn jittered_bands_finish_out_of_order_but_return_in_band_order() {
        assert!(jitter_delay(0, 4) > jitter_delay(3, 4));
        assert!(jitter_delay(3, 4) > std::time::Duration::ZERO);
        let data: Vec<u64> = (0..1000).map(|i| i * 7 + 1).collect();
        for t in [1, 2, 3, 8] {
            let parts = run_bands(t, data.len(), |r| data[r].to_vec(), true);
            assert_eq!(parts.concat(), data, "threads={t}");
        }
    }

    /// Results come back in band order for any thread count, so a band-order reduce equals the sequential one.
    #[test]
    fn results_in_band_order() {
        let data: Vec<u64> = (0..1000).map(|i| i * 7 + 1).collect();
        let seq: Vec<u64> = data.clone();
        for t in [1, 2, 3, 8] {
            let parts = bands_with(t, data.len(), |r| data[r].to_vec());
            assert_eq!(parts.concat(), seq, "threads={t}");
        }
    }
}
