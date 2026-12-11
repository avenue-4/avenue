//! `crate::libcxx`: the libc++ behaviour the game can see, ported once
//! (R0, docs/reference/rodadas.md).
//! The the original game binary instantiates `std::sort`, `std::stable_sort`, `std::random_shuffle`,
//! `std::unordered_map/set` and `std::deque::erase` from the macOS libc++. Where the game sorts with a
//! comparator that is not a strict total order, shuffles, or iterates a hash container, the result
//! depends on libc++'s exact algorithm: Rust's std does it differently. Everything here follows
//! the libc++ the binary links, step by step, and `tests/libcxx.rs` checks it against the
//! orders the original produced.
//!
//! The libc++ of the binary is the one of its build (2014-era headers): its sort is the quicksort
//! without introsort (an incomplete insertion sort after a swap-free partition, median of 5 from
//! 1000 elements), and its hash table has separate insert functions for unique and multi keys.
//!
//! Differences from the original, all intentional:
//! - The C++ element type decides two thresholds (whether it is trivially copyable); Rust cannot see
//!   that, so each sort has a `_nontrivial` twin. Pick by the C++ type, not the Rust one.
//! - `stable_sort` always has its buffer: the original falls back to an in-place merge only when
//!   getting a temporary buffer fails, and Rust aborts on out-of-memory instead.
//! - The hash containers do not implement `Clone`: the C++ copy re-inserts every element and gets
//!   another bucket order, which a field copy would not reproduce.

use crate::cast::*;
use std::borrow::Borrow;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// std::sort
// ---------------------------------------------------------------------------

/// Ranges up to this many elements are sorted by insertion sort when the element is trivially copy constructible and assignable (pointers, integers, POD structs).
pub const SORT_INSERTION_LIMIT: usize = 30;
/// Other element types (`std::pair`, `EngineString`, classes with a copy constructor or assignment) use a smaller limit.
pub const SORT_INSERTION_LIMIT_NONTRIVIAL: usize = 6;

/// Orders v[x], v[y], v[z]; returns the number of swaps.
fn sort3<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], x: usize, y: usize, z: usize, c: &mut F) -> u32 {
    if !c(&v[y], &v[x]) {
        if !c(&v[z], &v[y]) {
            return 0;
        }
        v.swap(y, z);
        if c(&v[y], &v[x]) {
            v.swap(x, y);
            return 2;
        }
        return 1;
    }
    if c(&v[z], &v[y]) {
        v.swap(x, z);
        return 1;
    }
    v.swap(x, y);
    if c(&v[z], &v[y]) {
        v.swap(y, z);
        return 2;
    }
    1
}

fn sort4<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], x1: usize, x2: usize, x3: usize, x4: usize, c: &mut F) -> u32 {
    let mut r = sort3(v, x1, x2, x3, c);
    if c(&v[x4], &v[x3]) {
        v.swap(x3, x4);
        r += 1;
        if c(&v[x3], &v[x2]) {
            v.swap(x2, x3);
            r += 1;
            if c(&v[x2], &v[x1]) {
                v.swap(x1, x2);
                r += 1;
            }
        }
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn sort5<T, F: FnMut(&T, &T) -> bool>(
    v: &mut [T],
    x1: usize,
    x2: usize,
    x3: usize,
    x4: usize,
    x5: usize,
    c: &mut F,
) -> u32 {
    let mut r = sort4(v, x1, x2, x3, x4, c);
    if c(&v[x5], &v[x4]) {
        v.swap(x4, x5);
        r += 1;
        if c(&v[x4], &v[x3]) {
            v.swap(x3, x4);
            r += 1;
            if c(&v[x3], &v[x2]) {
                v.swap(x2, x3);
                r += 1;
                if c(&v[x2], &v[x1]) {
                    v.swap(x1, x2);
                    r += 1;
                }
            }
        }
    }
    r
}

/// The inner step of `__insertion_sort_3`/`__insertion_sort_incomplete`: v[i] goes down while
/// `comp(t, *--k)`, with the same comparisons (the shifted elements are compared before they
/// move, so finding the slot first and rotating once is the same thing).
fn insert_back<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], first: usize, i: usize, c: &mut F) {
    let mut p = i - 1;
    while p != first && c(&v[i], &v[p - 1]) {
        p -= 1;
    }
    v[p..=i].rotate_right(1);
}

fn insertion_sort_3<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], first: usize, last: usize, c: &mut F) {
    let mut j = first + 2;
    sort3(v, first, first + 1, j, c);
    for i in j + 1..last {
        if c(&v[i], &v[j]) {
            insert_back(v, first, i, c);
        }
        j = i;
    }
}

/// Gives up after 8 moved elements.
fn insertion_sort_incomplete<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], first: usize, last: usize, c: &mut F) -> bool {
    match last - first {
        0 | 1 => return true,
        2 => {
            if c(&v[last - 1], &v[first]) {
                v.swap(first, last - 1);
            }
            return true;
        }
        3 => {
            sort3(v, first, first + 1, last - 1, c);
            return true;
        }
        4 => {
            sort4(v, first, first + 1, first + 2, last - 1, c);
            return true;
        }
        5 => {
            sort5(v, first, first + 1, first + 2, first + 3, last - 1, c);
            return true;
        }
        _ => {}
    }
    let mut j = first + 2;
    sort3(v, first, first + 1, j, c);
    let mut count = 0;
    for i in j + 1..last {
        if c(&v[i], &v[j]) {
            insert_back(v, first, i, c);
            count += 1;
            if count == 8 {
                return i + 1 == last;
            }
        }
        j = i;
    }
    true
}

/// The libc++ quicksort: partitioning and recursion, with the element-type-dependent insertion sort cutoff.
fn sort_range<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], mut first: usize, mut last: usize, c: &mut F, limit: usize) {
    loop {
        let len = last - first;
        match len {
            0 | 1 => return,
            2 => {
                if c(&v[last - 1], &v[first]) {
                    v.swap(first, last - 1);
                }
                return;
            }
            3 => {
                sort3(v, first, first + 1, last - 1, c);
                return;
            }
            4 => {
                sort4(v, first, first + 1, first + 2, last - 1, c);
                return;
            }
            5 => {
                sort5(v, first, first + 1, first + 2, first + 3, last - 1, c);
                return;
            }
            _ => {}
        }
        if len <= limit {
            insertion_sort_3(v, first, last, c);
            return;
        }
        let mut m = first;
        let lm1 = last - 1;
        let mut n_swaps;
        if len >= 1000 {
            let mut delta = len / 2;
            m += delta;
            delta /= 2;
            n_swaps = sort5(v, first, first + delta, m, m + delta, lm1, c);
        } else {
            m += len / 2;
            n_swaps = sort3(v, first, m, lm1, c);
        }
        // *m is the median; partition [first, m) < *m <= [m, last)
        let mut i = first;
        let mut j = lm1;
        if !c(&v[i], &v[m]) {
            // *first == *m: guard the downward j by hand
            let mut restart = false;
            loop {
                j -= 1;
                if i == j {
                    // *m <= everything: partition into [first, i) == *first < [i, last)
                    i += 1;
                    j = last - 1;
                    if !c(&v[first], &v[j]) {
                        loop {
                            if i == j {
                                return; // all equivalent
                            }
                            if c(&v[first], &v[i]) {
                                v.swap(i, j);
                                n_swaps += 1;
                                i += 1;
                                break;
                            }
                            i += 1;
                        }
                    }
                    if i == j {
                        return;
                    }
                    loop {
                        while !c(&v[first], &v[i]) {
                            i += 1;
                        }
                        loop {
                            j -= 1;
                            if !c(&v[first], &v[j]) {
                                break;
                            }
                        }
                        if i >= j {
                            break;
                        }
                        v.swap(i, j);
                        n_swaps += 1;
                        i += 1;
                    }
                    first = i;
                    restart = true;
                    break;
                }
                if c(&v[j], &v[m]) {
                    v.swap(i, j);
                    n_swaps += 1;
                    break;
                }
            }
            if restart {
                continue;
            }
        }
        i += 1;
        if i < j {
            loop {
                while c(&v[i], &v[m]) {
                    i += 1;
                }
                loop {
                    j -= 1;
                    if c(&v[j], &v[m]) {
                        break;
                    }
                }
                if i > j {
                    break;
                }
                v.swap(i, j);
                n_swaps += 1;
                if m == i {
                    m = j;
                }
                i += 1;
            }
        }
        if i != m && c(&v[m], &v[i]) {
            v.swap(i, m);
            n_swaps += 1;
        }
        if n_swaps == 0 {
            let fs = insertion_sort_incomplete(v, first, i, c);
            if insertion_sort_incomplete(v, i + 1, last, c) {
                if fs {
                    return;
                }
                last = i;
                continue;
            } else if fs {
                first = i + 1;
                continue;
            }
        }
        if i - first < last - i {
            sort_range(v, first, i, c, limit);
            first = i + 1;
        } else {
            sort_range(v, i + 1, last, c, limit);
            last = i;
        }
    }
}

/// `std::sort` of libc++ for trivially copyable elements (pointers, integers, POD structs). `less` is the comparator. It makes the same comparisons and swaps as libc++, so equal elements and non-strict comparators end up in the same order. For other element types use [`sort_nontrivial`].
pub fn sort<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], mut less: F) {
    let n = v.len();
    sort_range(v, 0, n, &mut less, SORT_INSERTION_LIMIT);
}

/// `std::sort` for elements with a non-trivial copy (`std::pair`, `EngineString`, ...): the same algorithm, with insertion sort only for ranges up to 6 elements.
pub fn sort_nontrivial<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], mut less: F) {
    let n = v.len();
    sort_range(v, 0, n, &mut less, SORT_INSERTION_LIMIT_NONTRIVIAL);
}

// ---------------------------------------------------------------------------
// std::stable_sort
// ---------------------------------------------------------------------------

/// `__stable_sort_switch<T>::value`: 128 when the C++ element is trivially copy assignable
/// (WinGrid tests `len*4 >= 513` before `get_temporary_buffer`), 0 otherwise.
pub const STABLE_SORT_SWITCH: usize = 128;

// The stable sort runs on element indices (Copy), with the same comparisons in the same order,
// and permutes the slice at the end: T needs neither Clone nor unsafe moves.

fn insertion_sort_idx<C: FnMut(usize, usize) -> bool>(s: &mut [usize], first: usize, last: usize, c: &mut C) {
    if first == last {
        return;
    }
    for i in first + 1..last {
        let t = s[i];
        let mut j = i;
        let mut k = i;
        while k != first && c(t, s[k - 1]) {
            k -= 1;
            s[j] = s[k];
            j -= 1;
        }
        s[j] = t;
    }
}

/// Sorts s[first1..last1) into b[first2..).
fn insertion_sort_move_idx<C: FnMut(usize, usize) -> bool>(
    s: &[usize],
    first1: usize,
    last1: usize,
    b: &mut [usize],
    first2: usize,
    c: &mut C,
) {
    if first1 == last1 {
        return;
    }
    let mut last2 = first2;
    b[last2] = s[first1];
    last2 += 1;
    // The loop bounds are the original's iterator range, not the slice length.
    for &value in &s[first1 + 1..last1] {
        let mut j2 = last2;
        let mut i2 = j2 - 1;
        if c(value, b[i2]) {
            b[j2] = b[i2];
            j2 -= 1;
            while i2 != first2 && c(value, b[i2 - 1]) {
                i2 -= 1;
                b[j2] = b[i2];
                j2 -= 1;
            }
            b[j2] = value;
        } else {
            b[j2] = value;
        }
        last2 += 1;
    }
}

/// Merges s[f1..l1) and s[f2..l2) into b[r..).
#[allow(clippy::too_many_arguments)]
fn merge_move_construct_idx<C: FnMut(usize, usize) -> bool>(
    s: &[usize],
    mut f1: usize,
    l1: usize,
    mut f2: usize,
    l2: usize,
    b: &mut [usize],
    mut r: usize,
    c: &mut C,
) {
    loop {
        if f1 == l1 {
            while f2 != l2 {
                b[r] = s[f2];
                f2 += 1;
                r += 1;
            }
            return;
        }
        if f2 == l2 {
            while f1 != l1 {
                b[r] = s[f1];
                f1 += 1;
                r += 1;
            }
            return;
        }
        if c(s[f2], s[f1]) {
            b[r] = s[f2];
            f2 += 1;
        } else {
            b[r] = s[f1];
            f1 += 1;
        }
        r += 1;
    }
}

/// Merges b[f1..l1) and b[f2..l2) back into s[r..).
#[allow(clippy::too_many_arguments)]
fn merge_move_assign_idx<C: FnMut(usize, usize) -> bool>(
    b: &[usize],
    mut f1: usize,
    l1: usize,
    mut f2: usize,
    l2: usize,
    s: &mut [usize],
    mut r: usize,
    c: &mut C,
) {
    while f1 != l1 {
        if f2 == l2 {
            while f1 != l1 {
                s[r] = b[f1];
                f1 += 1;
                r += 1;
            }
            return;
        }
        if c(b[f2], b[f1]) {
            s[r] = b[f2];
            f2 += 1;
        } else {
            s[r] = b[f1];
            f1 += 1;
        }
        r += 1;
    }
    while f2 != l2 {
        s[r] = b[f2];
        f2 += 1;
        r += 1;
    }
}

/// Sorts s[first1..last1) into b[first2..).
#[allow(clippy::too_many_arguments)]
fn stable_sort_move_idx<C: FnMut(usize, usize) -> bool>(
    s: &mut [usize],
    first1: usize,
    last1: usize,
    c: &mut C,
    len: usize,
    b: &mut [usize],
    first2: usize,
    switch: usize,
) {
    match len {
        0 => return,
        1 => {
            b[first2] = s[first1];
            return;
        }
        2 => {
            if c(s[last1 - 1], s[first1]) {
                b[first2] = s[last1 - 1];
                b[first2 + 1] = s[first1];
            } else {
                b[first2] = s[first1];
                b[first2 + 1] = s[last1 - 1];
            }
            return;
        }
        _ => {}
    }
    if len <= 8 {
        insertion_sort_move_idx(s, first1, last1, b, first2, c);
        return;
    }
    let l2 = len / 2;
    let m = first1 + l2;
    stable_sort_idx(s, first1, m, c, l2, b, first2, l2, switch);
    stable_sort_idx(s, m, last1, c, len - l2, b, first2 + l2, len - l2, switch);
    merge_move_construct_idx(s, first1, m, m, last1, b, first2, c);
}

/// Sorts s[first..last) in place, using b[`buff..buff+buff_size`) as scratch.
#[allow(clippy::too_many_arguments)]
fn stable_sort_idx<C: FnMut(usize, usize) -> bool>(
    s: &mut [usize],
    first: usize,
    last: usize,
    c: &mut C,
    len: usize,
    b: &mut [usize],
    buff: usize,
    buff_size: usize,
    switch: usize,
) {
    match len {
        0 | 1 => return,
        2 => {
            if c(s[last - 1], s[first]) {
                s.swap(first, last - 1);
            }
            return;
        }
        _ => {}
    }
    if len <= switch {
        insertion_sort_idx(s, first, last, c);
        return;
    }
    let l2 = len / 2;
    let m = first + l2;
    // Always true here: the top level requests `len` and every nested call gets exactly its length. The in-place merge fallback, which would only run when the scratch buffer allocation comes up short, is not implemented.
    assert!(len <= buff_size, "stable_sort without buffer (__inplace_merge) is not ported");
    stable_sort_move_idx(s, first, m, c, l2, b, buff, switch);
    stable_sort_move_idx(s, m, last, c, len - l2, b, buff + l2, switch);
    merge_move_assign_idx(b, buff, buff + l2, buff + l2, buff + len, s, first, c);
}

/// Puts `v[idx[k]]` at k for every k, with swaps along the cycles.
fn apply_permutation<T>(v: &mut [T], idx: &mut [usize]) {
    for start in 0..v.len() {
        let mut k = start;
        loop {
            let src = idx[k];
            idx[k] = k;
            if src == start || src == k {
                break;
            }
            v.swap(k, src);
            k = src;
        }
    }
}

fn stable_sort_with<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], less: &mut F, switch: usize) {
    let len = v.len();
    let mut idx: Vec<usize> = (0..len).collect();
    {
        // std::stable_sort: get_temporary_buffer(len) only above the switch.
        let mut buf = if len > switch { vec![0usize; len] } else { Vec::new() };
        let size = buf.len();
        let vr: &[T] = v;
        let mut c = |a: usize, b: usize| less(&vr[a], &vr[b]);
        stable_sort_idx(&mut idx, 0, len, &mut c, len, &mut buf, 0, size, switch);
    }
    apply_permutation(v, &mut idx);
}

/// `std::stable_sort` of libc++ for a trivially copy-assignable element: insertion sort up to 128 elements, merge sort above that. Same comparisons in the same order, so a comparator that is not a strict weak order gives the same result as libc++.
pub fn stable_sort<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], mut less: F) {
    stable_sort_with(v, &mut less, STABLE_SORT_SWITCH);
}

/// `std::stable_sort` for a C++ element whose copy assignment is not trivial (switch 0: merge
/// down to 8 elements, `__insertion_sort_move` below). Same functions as [`stable_sort`].
pub fn stable_sort_nontrivial<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], mut less: F) {
    stable_sort_with(v, &mut less, 0);
}

// ---------------------------------------------------------------------------
// std::random_shuffle
// ---------------------------------------------------------------------------

/// `std::mt19937` of libc++ (`mersenne_twister_engine<uint_fast32_t, 32, 624, 397, 31, ...>`,
/// `uint_fast32_t` is 32 bits on Darwin), one output per call as libc++ computes it.
#[derive(Clone)]
pub struct Mt19937 {
    x: [u32; 624],
    i: usize,
    /// Outputs drawn since the seed. This exists only in Avenue: the per-step trace of the test
    /// kernel logs it for the shared generator (an engine never reseeded is at the same state
    /// whenever this count is the same).
    draws: u64,
}

impl Mt19937 {
    /// `mersenne_twister_engine::default_seed`.
    pub const DEFAULT_SEED: u32 = 5489;

    // const fn: `as` is the only conversion available in a const context (`i` < 624).
    #[allow(clippy::cast_possible_truncation)]
    pub const fn new(seed: u32) -> Self {
        let mut x = [0u32; 624];
        x[0] = seed;
        let mut i = 1;
        while i < 624 {
            x[i] = 1_812_433_253u32.wrapping_mul(x[i - 1] ^ (x[i - 1] >> 30)).wrapping_add(i as u32);
            i += 1;
        }
        Mt19937 { x, i: 0, draws: 0 }
    }

    /// Outputs drawn since the seed.
    pub fn draws(&self) -> u64 {
        self.draws
    }

    /// `operator()()`.
    pub fn next_u32(&mut self) -> u32 {
        self.draws = self.draws.wrapping_add(1);
        let i = self.i;
        let j = (i + 1) % 624;
        let y = (self.x[i] & 0x8000_0000) | (self.x[j] & 0x7fff_ffff);
        let k = (i + 397) % 624;
        self.x[i] = self.x[k] ^ (y >> 1) ^ (0x9908_b0df * (y & 1));
        let mut z = self.x[i] ^ (self.x[i] >> 11);
        self.i = j;
        z ^= (z << 7) & 0x9d2c_5680;
        z ^= (z << 15) & 0xefc6_0000;
        z ^ (z >> 18)
    }
}

/// `static mt19937 __rs_g;` inside `__rs_default::operator()` of the system libc++.dylib (the
/// binary imports `__rs_get`, `__rs_default::operator()` and `~__rs_default`). One per process:
/// every `random_shuffle` of the game consumes it in sequence, from any thread (`__rs_get` holds
/// the libc++ mutex while the shuffle runs, the Mutex here).
static RS_G: Mutex<Mt19937> = Mutex::new(Mt19937::new(Mt19937::DEFAULT_SEED));

thread_local! {
    /// The calling thread's own generator once it called [`rs_default_reset`]; `None`: the shared
    /// one. This exists only in Avenue (tests, see [`rs_default_reset`]).
    static RS_THREAD: std::cell::RefCell<Option<Mt19937>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` on the generator the calling thread draws from (its own after [`rs_default_reset`],
/// else the shared one, locked for the whole call as `__rs_get` holds the libc++ mutex).
fn with_rs<R>(f: impl FnOnce(&mut Mt19937) -> R) -> R {
    RS_THREAD.with(|t| match t.borrow_mut().as_mut() {
        Some(g) => f(g),
        None => f(&mut RS_G.lock().unwrap_or_else(std::sync::PoisonError::into_inner)),
    })
}

/// `__rs_default::operator()()`: the next output of the shared generator.
pub fn rs_default_next() -> u32 {
    with_rs(Mt19937::next_u32)
}

/// Puts the generator back at its start state for the calling thread, which draws from its own
/// copy from then on (tests; the original never reseeds it, and the game never calls this). The
/// tests that assert the generator's outputs run in parallel threads of one process: with one
/// shared engine they drew from each other's sequence and failed at random (B0612).
pub fn rs_default_reset() {
    RS_THREAD.with(|t| *t.borrow_mut() = Some(Mt19937::new(Mt19937::DEFAULT_SEED)));
}

/// A copy of the shared generator's state. The test kernel's worker reset puts it back
/// with [`rs_default_restore`] so a reused worker starts each case where a fresh one does
/// (B0285):
/// the generator is process-wide in the original too and lives on from city to city.
pub fn rs_default_state() -> Mt19937 {
    with_rs(|g| g.clone())
}

/// Puts back a state taken with [`rs_default_state`] (test kernel only).
pub fn rs_default_restore(state: &Mt19937) {
    with_rs(|g| *g = state.clone());
}

/// Outputs drawn from the shared generator since its seed (the per-step trace of the test
/// kernel; the original's test library counts the game's calls of `__rs_default::operator()`).
pub fn rs_default_draws() -> u64 {
    with_rs(|g| g.draws())
}

/// Produces 64-bit values from the 32-bit generator; the engine range is 2^32.
struct IndependentBits {
    w0: u64,
    n: u64,
    n0: u64,
    y0: u64,
    y1: u64,
    mask0: u32,
    mask1: u32,
}

impl IndependentBits {
    const RP: u64 = 1 << 32;
    const M: u64 = 32; // __log2<Rp>
    const WDT: u64 = 64; // digits of unsigned long long
    const EDT: u64 = 32; // digits of the engine result

    fn new(w: u64) -> Self {
        let y_of = |w0: u64| if w0 < Self::WDT { (Self::RP >> w0) << w0 } else { 0 };
        let mut n = w / Self::M + u64::from(!w.is_multiple_of(Self::M));
        let mut w0 = w / n;
        let mut y0 = y_of(w0);
        if Self::RP - y0 > y0 / n {
            n += 1;
            w0 = w / n;
            y0 = y_of(w0);
        }
        let n0 = n - w % n;
        let y1 = if w0 < Self::WDT - 1 { (Self::RP >> (w0 + 1)) << (w0 + 1) } else { 0 };
        let mask0 = if w0 > 0 { u32::MAX >> (Self::EDT - w0) } else { 0 };
        let mask1 = if w0 < Self::EDT - 1 { u32::MAX >> (Self::EDT - (w0 + 1)) } else { u32::MAX };
        IndependentBits { w0, n, n0, y0, y1, mask0, mask1 }
    }

    /// Draws a 64-bit value from the generator.
    fn eval(&self, g: &mut Mt19937) -> u64 {
        let mut s: u64 = 0;
        for _ in 0..self.n0 {
            let u = loop {
                let u = g.next_u32();
                if u64::from(u) < self.y0 {
                    break u;
                }
            };
            s = if self.w0 < Self::WDT { s << self.w0 } else { 0 };
            s = s.wrapping_add(u64::from(u & self.mask0));
        }
        for _ in self.n0..self.n {
            let u = loop {
                let u = g.next_u32();
                if u64::from(u) < self.y1 {
                    break u;
                }
            };
            s = if self.w0 < Self::WDT - 1 { s << (self.w0 + 1) } else { 0 };
            s = s.wrapping_add(u64::from(u & self.mask1));
        }
        s
    }
}

/// Draws a uniform `i64` in [a, b] from the given generator.
fn uniform_int_rs(g: &mut Mt19937, a: i64, b: i64) -> i64 {
    const DT: u64 = 64;
    let rp = (b.cast_unsigned()).wrapping_sub(a.cast_unsigned()).wrapping_add(1);
    if rp == 1 {
        return a;
    }
    if rp == 0 {
        return IndependentBits::new(DT).eval(g).cast_signed();
    }
    let mut w = DT - u64::from(rp.leading_zeros()) - 1;
    if rp & (u64::MAX >> (DT - w)) != 0 {
        w += 1;
    }
    let e = IndependentBits::new(w);
    loop {
        let u = e.eval(g);
        if u < rp {
            return (u.cast_signed()).wrapping_add(a);
        }
    }
}

/// Draws a uniform `i64` in [a, b] from the shared process-wide generator, for callers that use it directly.
pub fn uniform_int_rs_default(a: i64, b: i64) -> i64 {
    with_rs(|g| uniform_int_rs(g, a, b))
}

/// Shuffles like `std::random_shuffle` without a generator: draws from a uniform `i64` distribution over the process-wide generator that all callers share in sequence. The same template covers unsigned int, unsigned short, int and pointer vectors.
pub fn random_shuffle<T>(v: &mut [T]) {
    let len = v.len();
    if len <= 1 {
        return;
    }
    // __rs_get(): holds the lock for the whole shuffle
    with_rs(|g| {
        let mut d = (len - 1).wrap::<i64>();
        for i in 0..len - 1 {
            let k = uniform_int_rs(g, 0, d);
            if k != 0 {
                v.swap(i, i + k.wrap::<usize>());
            }
            d -= 1;
        }
    });
}

/// Same as the slice shuffle, applied to the deque's logical sequence of elements.
pub fn random_shuffle_deque<T>(d: &mut VecDeque<T>) {
    random_shuffle(d.make_contiguous());
}

// ---------------------------------------------------------------------------
// std::deque::erase
// ---------------------------------------------------------------------------

/// Erases position `i` by moving the shorter side: if `i <= (len-1)/2` the front elements shift right, otherwise the back elements shift left, so the remaining elements keep their order. `VecDeque::remove` gives the same sequence. Returns the erased element.
pub fn deque_erase<T>(d: &mut VecDeque<T>, i: usize) -> Option<T> {
    d.remove(i)
}

// ---------------------------------------------------------------------------
// Hashing
// ---------------------------------------------------------------------------

/// The hash libc++ uses for a key (`std::hash`<T>, or the game's own functor).
pub trait LibcxxHash<K: ?Sized> {
    fn hash(key: &K) -> usize;
}

/// `std::hash`<T> of libc++ for the key types the game uses.
pub struct StdHash;

macro_rules! std_hash_identity {
    ($($t:ty)*) => {$(
        /// `std::hash` of an unsigned integral: `static_cast<size_t>(v)`.
        // `as` is the one conversion that covers every listed type, including `bool`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_lossless)]
        impl LibcxxHash<$t> for StdHash {
            #[inline]
            fn hash(key: &$t) -> usize {
                *key as usize
            }
        }
    )*};
}
std_hash_identity!(u8 u16 u32 u64 usize bool);

macro_rules! std_hash_signed {
    ($($t:ty)*) => {$(
        /// `std::hash` of a signed integral: `static_cast<size_t>(v)`, sign-extended.
        // `as` is the one conversion that covers every listed type.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        impl LibcxxHash<$t> for StdHash {
            #[inline]
            fn hash(key: &$t) -> usize {
                *key as isize as usize
            }
        }
    )*};
}
std_hash_signed!(i8 i16 i32 i64 isize);

/// `std::hash`<T*> of libc++: `__murmur2_or_cityhash<size_t>` of the 8 pointer bytes, not the
/// address itself. The order then depends on addresses, as in the original.
fn hash_address(p: *const ()) -> usize {
    murmur2_or_cityhash(&(p as usize as u64).to_le_bytes()).wrap::<usize>()
}

impl<T: ?Sized> LibcxxHash<*const T> for StdHash {
    fn hash(key: &*const T) -> usize {
        hash_address(key.cast::<()>())
    }
}

impl<T: ?Sized> LibcxxHash<*mut T> for StdHash {
    fn hash(key: &*mut T) -> usize {
        hash_address(key.cast::<()>().cast_const())
    }
}

impl<T: Address> LibcxxHash<ByAddress<T>> for StdHash {
    fn hash(key: &ByAddress<T>) -> usize {
        hash_address(key.0.address())
    }
}

/// `std::hash`<std::string> of libc++: `__murmur2_or_cityhash<size_t>` of the bytes (the game
/// keys a dozen tables by `std::string`).
impl LibcxxHash<str> for StdHash {
    fn hash(key: &str) -> usize {
        murmur2_or_cityhash(key.as_bytes()).wrap::<usize>()
    }
}

impl LibcxxHash<String> for StdHash {
    fn hash(key: &String) -> usize {
        murmur2_or_cityhash(key.as_bytes()).wrap::<usize>()
    }
}

impl LibcxxHash<[u8]> for StdHash {
    fn hash(key: &[u8]) -> usize {
        murmur2_or_cityhash(key).wrap::<usize>()
    }
}

const K0: u64 = 0xc3a5_c85c_97cb_3127;
const K1: u64 = 0xb492_b66f_be98_f273;
const K2: u64 = 0x9ae1_6a3b_2f90_404f;
const K3: u64 = 0xc949_d7c7_509e_6557;

fn load64(s: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(s[i..i + 8].try_into().unwrap())
}

fn load32(s: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(s[i..i + 4].try_into().unwrap())
}

fn rotate(v: u64, shift: u32) -> u64 {
    if shift == 0 { v } else { v.rotate_right(shift) }
}

fn shift_mix(v: u64) -> u64 {
    v ^ (v >> 47)
}

fn hash_len_16(u: u64, v: u64) -> u64 {
    const MUL: u64 = 0x9ddf_ea08_eb38_2d69;
    let mut a = (u ^ v).wrapping_mul(MUL);
    a ^= a >> 47;
    let mut b = (v ^ a).wrapping_mul(MUL);
    b ^= b >> 47;
    b.wrapping_mul(MUL)
}

/// Hashes inputs of 0 to 16 bytes (CityHash-style).
fn hash_len_0_to_16(s: &[u8]) -> u64 {
    let len = s.len();
    if len > 8 {
        let a = load64(s, 0);
        let b = load64(s, len - 8);
        return hash_len_16(a, b.wrapping_add(len as u64).rotate_right(len.trunc::<u32>())) ^ b;
    }
    if len >= 4 {
        let a = load32(s, 0);
        let b = load32(s, len - 4);
        // `__a << 3` is a uint32_t shift: it wraps at 32 bits before the add
        return hash_len_16((len as u64).wrapping_add(u64::from(a << 3)), u64::from(b));
    }
    if len > 0 {
        let a = s[0];
        let b = s[len >> 1];
        let c = s[len - 1];
        let y = u32::from(a) + (u32::from(b) << 8);
        let z = (len.trunc::<u32>()).wrapping_add(u32::from(c) << 2);
        return shift_mix(u64::from(y).wrapping_mul(K2) ^ u64::from(z).wrapping_mul(K3)).wrapping_mul(K2);
    }
    K2
}

/// Hashes inputs of 17 to 32 bytes (CityHash-style).
fn hash_len_17_to_32(s: &[u8]) -> u64 {
    let len = s.len();
    let a = load64(s, 0).wrapping_mul(K1);
    let b = load64(s, 8);
    let c = load64(s, len - 8).wrapping_mul(K2);
    let d = load64(s, len - 16).wrapping_mul(K0);
    hash_len_16(
        rotate(a.wrapping_sub(b), 43).wrapping_add(rotate(c, 30)).wrapping_add(d),
        a.wrapping_add(rotate(b ^ K3, 20)).wrapping_sub(c).wrapping_add(len as u64),
    )
}

fn weak_hash_len_32_with_seeds(w: u64, x: u64, y: u64, z: u64, mut a: u64, mut b: u64) -> (u64, u64) {
    a = a.wrapping_add(w);
    b = rotate(b.wrapping_add(a).wrapping_add(z), 21);
    let c = a;
    a = a.wrapping_add(x);
    a = a.wrapping_add(y);
    b = b.wrapping_add(rotate(a, 44));
    (a.wrapping_add(z), b.wrapping_add(c))
}

fn weak32(s: &[u8], i: usize, a: u64, b: u64) -> (u64, u64) {
    weak_hash_len_32_with_seeds(load64(s, i), load64(s, i + 8), load64(s, i + 16), load64(s, i + 24), a, b)
}

/// Hashes inputs of 33 to 64 bytes (CityHash-style).
fn hash_len_33_to_64(s: &[u8]) -> u64 {
    let len = s.len();
    let mut z = load64(s, 24);
    let mut a = load64(s, 0).wrapping_add((len as u64).wrapping_add(load64(s, len - 16)).wrapping_mul(K0));
    let mut b = rotate(a.wrapping_add(z), 52);
    let mut c = rotate(a, 37);
    a = a.wrapping_add(load64(s, 8));
    c = c.wrapping_add(rotate(a, 7));
    a = a.wrapping_add(load64(s, 16));
    let vf = a.wrapping_add(z);
    let vs = b.wrapping_add(rotate(a, 31)).wrapping_add(c);
    a = load64(s, 16).wrapping_add(load64(s, len - 32));
    z = z.wrapping_add(load64(s, len - 8));
    b = rotate(a.wrapping_add(z), 52);
    c = rotate(a, 37);
    a = a.wrapping_add(load64(s, len - 24));
    c = c.wrapping_add(rotate(a, 7));
    a = a.wrapping_add(load64(s, len - 16));
    let wf = a.wrapping_add(z);
    let ws = b.wrapping_add(rotate(a, 31)).wrapping_add(c);
    let r = shift_mix(vf.wrapping_add(ws).wrapping_mul(K2).wrapping_add(wf.wrapping_add(vs).wrapping_mul(K0)));
    shift_mix(r.wrapping_mul(K0).wrapping_add(vs)).wrapping_mul(K2)
}

/// `CityHash64`, the hash behind `std::hash` for strings and pointers.
pub fn murmur2_or_cityhash(s: &[u8]) -> u64 {
    let len = s.len();
    if len <= 32 {
        if len <= 16 {
            return hash_len_0_to_16(s);
        }
        return hash_len_17_to_32(s);
    } else if len <= 64 {
        return hash_len_33_to_64(s);
    }
    let lenu = len as u64;
    let mut x = load64(s, len - 40);
    let mut y = load64(s, len - 16).wrapping_add(load64(s, len - 56));
    let mut z = hash_len_16(load64(s, len - 48).wrapping_add(lenu), load64(s, len - 24));
    let mut v = weak32(s, len - 64, lenu, z);
    let mut w = weak32(s, len - 32, y.wrapping_add(K1), x);
    x = x.wrapping_mul(K1).wrapping_add(load64(s, 0));
    let mut rem = (len - 1) & !63;
    let mut p = 0;
    loop {
        x = rotate(x.wrapping_add(y).wrapping_add(v.0).wrapping_add(load64(s, p + 8)), 37).wrapping_mul(K1);
        y = rotate(y.wrapping_add(v.1).wrapping_add(load64(s, p + 48)), 42).wrapping_mul(K1);
        x ^= w.1;
        y = y.wrapping_add(v.0).wrapping_add(load64(s, p + 40));
        z = rotate(z.wrapping_add(w.0), 33).wrapping_mul(K1);
        v = weak32(s, p, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
        w = weak32(s, p + 32, z.wrapping_add(w.1), y.wrapping_add(load64(s, p + 16)));
        std::mem::swap(&mut z, &mut x);
        p += 64;
        rem -= 64;
        if rem == 0 {
            break;
        }
    }
    hash_len_16(
        hash_len_16(v.0, w.0).wrapping_add(shift_mix(y).wrapping_mul(K1)).wrapping_add(z),
        hash_len_16(v.1, w.1).wrapping_add(x),
    )
}

// ---------------------------------------------------------------------------
// __hash_table
// ---------------------------------------------------------------------------

const NIL: usize = usize::MAX;
/// links[0] is `__p1_.first()`, the before-begin node.
const ANCHOR: usize = 0;

#[derive(Clone, Copy)]
struct Link {
    next: usize,
    hash: usize,
}

/// `__constrain_hash` for one bucket count: `h & (bc-1)` for a power of two, `h % bc` otherwise.
///
/// The remainder by a count that is not a power of two is computed without a division: from the rounded-up
/// 128-bit reciprocal `c = ceil(2^128 / bc)`, the low 128 bits of `c * h` times `bc`, shifted right by 128,
/// is exactly `h % bc` for every hash of up to 64 bits and every count from 2 up (Lemire, Kaser and Kurz,
/// "Faster remainder by direct computation", 2019: the reciprocal needs 64 + log2(bc) bits, and 128 cover
/// every count). Buckets, chains and iteration order are therefore those of the division.
#[derive(Clone, Copy)]
struct BucketReducer {
    /// The bucket count, for a count that is not a power of two.
    bc: u128,
    /// `ceil(2^128 / bc)` for a count that is not a power of two; 0 selects [`Self::mask`].
    reciprocal: u128,
    /// `bc - 1` for a power-of-two count.
    mask: usize,
}

impl BucketReducer {
    /// The reducer of `bc` buckets. A table with no buckets is never asked for a bucket.
    fn new(bc: usize) -> Self {
        if bc.is_power_of_two() || bc == 0 {
            BucketReducer { bc: 0, reciprocal: 0, mask: bc.wrapping_sub(1) }
        } else {
            let wide = bc.wrap::<u128>();
            BucketReducer { bc: wide, reciprocal: u128::MAX / wide + 1, mask: 0 }
        }
    }

    /// The bucket of hash `h`.
    #[inline]
    fn apply(self, h: usize) -> usize {
        if self.reciprocal == 0 {
            return h & self.mask;
        }
        // The fraction `h / bc` lives in the low 128 bits of `c * h`; scaling it by `bc` gives the remainder
        // in the bits above 128. The 256-bit product is taken from two 64-bit halves (no overflow: the sum
        // is below 2^128).
        let fraction = self.reciprocal.wrapping_mul(h.wrap::<u128>());
        let low = (fraction & u128::from(u64::MAX)) * self.bc;
        let high = (fraction >> 64) * self.bc;
        ((high + (low >> 64)) >> 64).trunc::<usize>()
    }
}

/// `__is_hash_power2`.
#[inline]
fn is_hash_power2(bc: usize) -> bool {
    bc > 2 && bc.is_power_of_two()
}

/// `__next_hash_pow2`. The binary's version has no `n < 2` guard (clz(0) is undefined there);
/// that only matters when shrinking a table the game sized by hand.
fn next_hash_pow2(n: usize) -> usize {
    if n < 2 { n } else { 1usize << (n - 1).bit_width() }
}

const SMALL_PRIMES: [usize; 48] = [
    0, 2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97, 101, 103, 107,
    109, 113, 127, 131, 137, 139, 149, 151, 157, 163, 167, 173, 179, 181, 191, 193, 197, 199, 211,
];

/// `std::__next_prime(n)` of the system libc++.dylib (imported by the binary): the smallest
/// prime >= n (0 for 0), from the table up to 211 and trial division above, as its wheel does.
pub fn next_prime(n: usize) -> usize {
    if n <= 211 {
        return SMALL_PRIMES[SMALL_PRIMES.partition_point(|&p| p < n)];
    }
    let mut c = n | 1;
    loop {
        let mut d = 3;
        let mut prime = true;
        while d * d <= c {
            if c.is_multiple_of(d) {
                prime = false;
                break;
            }
            d += 2;
        }
        if prime {
            return c;
        }
        c += 2;
    }
}

/// The libc++ `__hash_table` (singly linked node list + bucket array of "node before"
/// pointers), nodes in an arena. Map and set wrappers below.
struct HashTable<K, V> {
    links: Vec<Link>,
    slots: Vec<Option<(K, V)>>,
    free: Vec<usize>,
    buckets: Vec<usize>,
    /// The bucket of a hash for the current bucket count; replaced with the buckets on every rehash.
    reducer: BucketReducer,
    size: usize,
    mlf: f32,
}

impl<K, V> HashTable<K, V> {
    fn new() -> Self {
        HashTable {
            links: vec![Link { next: NIL, hash: 0 }],
            slots: vec![None],
            free: Vec::new(),
            buckets: Vec::new(),
            reducer: BucketReducer::new(0),
            size: 0,
            mlf: 1.0,
        }
    }

    fn key(&self, i: usize) -> &K {
        &self.slots[i].as_ref().unwrap().0
    }

    fn alloc(&mut self, hash: usize, k: K, v: V) -> usize {
        let link = Link { next: NIL, hash };
        if let Some(i) = self.free.pop() {
            self.links[i] = link;
            self.slots[i] = Some((k, v));
            i
        } else {
            self.links.push(link);
            self.slots.push(Some((k, v)));
            self.links.len() - 1
        }
    }

    fn first(&self) -> usize {
        self.links[ANCHOR].next
    }

    /// Unlinks node `cn` and fixes up the buckets.
    fn unlink(&mut self, cn: usize) -> (K, V) {
        let chash = self.reducer.apply(self.links[cn].hash);
        let mut pn = self.buckets[chash];
        while self.links[pn].next != cn {
            pn = self.links[pn].next;
        }
        let cnext = self.links[cn].next;
        if (pn == ANCHOR || self.reducer.apply(self.links[pn].hash) != chash)
            && (cnext == NIL || self.reducer.apply(self.links[cnext].hash) != chash)
        {
            self.buckets[chash] = NIL;
        }
        if cnext != NIL {
            let nh = self.reducer.apply(self.links[cnext].hash);
            if nh != chash {
                self.buckets[nh] = pn;
            }
        }
        self.links[pn].next = cnext;
        self.links[cn].next = NIL;
        self.size -= 1;
        self.free.push(cn);
        self.slots[cn].take().unwrap()
    }

    /// `clear()`: frees the nodes, keeps the bucket count.
    fn clear(&mut self) {
        if self.size > 0 {
            self.links.truncate(1);
            self.links[ANCHOR].next = NIL;
            self.slots.truncate(1);
            self.free.clear();
            self.buckets.fill(NIL);
            self.size = 0;
        }
    }

    fn iter(&self) -> Iter<'_, K, V> {
        Iter { t: self, cur: self.first(), left: self.size }
    }

    fn order(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.size);
        let mut cur = self.first();
        while cur != NIL {
            out.push(cur);
            cur = self.links[cur].next;
        }
        out
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        let order = self.order();
        let mut refs: Vec<Option<&mut (K, V)>> = self.slots.iter_mut().map(|s| s.as_mut()).collect();
        order.into_iter().map(move |i| {
            let (k, v) = refs[i].take().unwrap();
            let k: &K = k;
            (k, v)
        })
    }

    /// Runs `f` on every entry in list order, with its value mutable, without allocating.
    fn for_each_mut<F: FnMut(&K, &mut V)>(&mut self, mut f: F) {
        let mut cur = self.first();
        while cur != NIL {
            let (k, v) = self.slots[cur].as_mut().unwrap();
            f(k, v);
            cur = self.links[cur].next;
        }
    }

    /// `for (it = begin(); it != end();) it = keep(*it) ? next(it) : erase(it);`
    fn retain<F: FnMut(&K, &mut V) -> bool>(&mut self, mut keep: F) {
        let mut cur = self.first();
        while cur != NIL {
            let nx = self.links[cur].next;
            let (k, v) = self.slots[cur].as_mut().unwrap();
            if !keep(k, v) {
                self.unlink(cur);
            }
            cur = nx;
        }
    }
}

impl<K: Eq, V> HashTable<K, V> {
    /// `find(k)`: the bucket's chain, while the nodes still constrain to the bucket.
    fn find<Q: Eq + ?Sized>(&self, hash: usize, k: &Q) -> usize
    where
        K: Borrow<Q>,
    {
        let bc = self.buckets.len();
        if bc == 0 {
            return NIL;
        }
        let chash = self.reducer.apply(hash);
        let nd = self.buckets[chash];
        if nd == NIL {
            return NIL;
        }
        let mut nd = self.links[nd].next;
        while nd != NIL && self.reducer.apply(self.links[nd].hash) == chash {
            if self.key(nd).borrow() == k {
                return nd;
            }
            nd = self.links[nd].next;
        }
        NIL
    }

    /// The growth step of both inserts: `rehash(max(2*bc + !pow2(bc), ceil((size+1)/mlf)))`.
    fn grow_if_needed(&mut self) {
        let bc = self.buckets.len();
        if (self.size + 1).to_f32_lossy() > bc.to_f32_lossy() * self.mlf || bc == 0 {
            let want = ((self.size + 1).to_f32_lossy() / self.mlf).ceil().trunc_sat::<usize>();
            self.rehash((2 * bc + usize::from(!is_hash_power2(bc))).max(want));
        }
    }

    /// An existing key wins; a new node goes first in its bucket, or first in the list when the bucket was empty.
    fn insert_unique(&mut self, hash: usize, k: K, v: V) -> (usize, bool) {
        let bc = self.buckets.len();
        if bc != 0 {
            let chash = self.reducer.apply(hash);
            let nd = self.buckets[chash];
            if nd != NIL {
                let mut nd = self.links[nd].next;
                while nd != NIL && self.reducer.apply(self.links[nd].hash) == chash {
                    if *self.key(nd) == k {
                        return (nd, false);
                    }
                    nd = self.links[nd].next;
                }
            }
        }
        self.grow_if_needed();
        let chash = self.reducer.apply(hash);
        let nd = self.alloc(hash, k, v);
        let pn = self.buckets[chash];
        if pn == NIL {
            self.links[nd].next = self.links[ANCHOR].next;
            self.links[ANCHOR].next = nd;
            self.buckets[chash] = ANCHOR;
            let nx = self.links[nd].next;
            if nx != NIL {
                let h = self.reducer.apply(self.links[nx].hash);
                self.buckets[h] = nd;
            }
        } else {
            self.links[nd].next = self.links[pn].next;
            self.links[pn].next = nd;
        }
        self.size += 1;
        (nd, true)
    }

    /// Grows first, then the new node goes after the last of a run of equal keys in its bucket, or first in the bucket.
    fn insert_multi(&mut self, hash: usize, k: K, v: V) -> usize {
        self.grow_if_needed();
        let chash = self.reducer.apply(hash);
        let cp = self.alloc(hash, k, v);
        let mut pn = self.buckets[chash];
        if pn == NIL {
            self.links[cp].next = self.links[ANCHOR].next;
            self.links[ANCHOR].next = cp;
            self.buckets[chash] = ANCHOR;
            let nx = self.links[cp].next;
            if nx != NIL {
                let h = self.reducer.apply(self.links[nx].hash);
                self.buckets[h] = cp;
            }
        } else {
            let mut found = false;
            loop {
                let nx = self.links[pn].next;
                if nx == NIL || self.reducer.apply(self.links[nx].hash) != chash {
                    break;
                }
                let eq = self.links[nx].hash == hash && self.key(nx) == self.key(cp);
                if found != eq {
                    if found {
                        break;
                    }
                    found = true;
                }
                pn = nx;
            }
            self.links[cp].next = self.links[pn].next;
            self.links[pn].next = cp;
            let nx = self.links[cp].next;
            if nx != NIL {
                let nh = self.reducer.apply(self.links[nx].hash);
                if nh != chash {
                    self.buckets[nh] = cp;
                }
            }
        }
        self.size += 1;
        cp
    }

    /// `rehash(n)`: 1 becomes 2, other non-powers of two the next prime; grows, or shrinks no
    /// lower than the size needs.
    fn rehash(&mut self, mut n: usize) {
        if n == 1 {
            n = 2;
        } else if n & n.wrapping_sub(1) != 0 {
            n = next_prime(n);
        }
        let bc = self.buckets.len();
        if n > bc {
            self.do_rehash(n);
        } else if n < bc {
            let need = (self.size.to_f32_lossy() / self.mlf).ceil().trunc_sat::<usize>();
            let m = if is_hash_power2(bc) { next_hash_pow2(need) } else { next_prime(need) };
            n = n.max(m);
            if n < bc {
                self.do_rehash(n);
            }
        }
    }

    /// `__rehash(nbc)`: walks the list once; a node whose bucket is already started moves, with
    /// the run of equal keys after it, to the front of that bucket.
    fn do_rehash(&mut self, nbc: usize) {
        self.buckets = vec![NIL; nbc];
        self.reducer = BucketReducer::new(nbc);
        if nbc == 0 {
            return;
        }
        let mut pp = ANCHOR;
        let mut cp = self.links[pp].next;
        if cp == NIL {
            return;
        }
        let mut chash = self.reducer.apply(self.links[cp].hash);
        self.buckets[chash] = pp;
        let mut phash = chash;
        pp = cp;
        cp = self.links[cp].next;
        while cp != NIL {
            chash = self.reducer.apply(self.links[cp].hash);
            if chash == phash {
                pp = cp;
            } else if self.buckets[chash] == NIL {
                self.buckets[chash] = pp;
                pp = cp;
                phash = chash;
            } else {
                let mut np = cp;
                while self.links[np].next != NIL && self.key(cp) == self.key(self.links[np].next) {
                    np = self.links[np].next;
                }
                self.links[pp].next = self.links[np].next;
                let b = self.buckets[chash];
                self.links[np].next = self.links[b].next;
                self.links[b].next = cp;
            }
            cp = self.links[pp].next;
        }
    }

    /// `reserve(n)`: `rehash(ceil(n / max_load_factor))`.
    fn reserve(&mut self, n: usize) {
        self.rehash((n.to_f32_lossy() / self.mlf).ceil().trunc_sat::<usize>());
    }

    /// `__equal_range_multi(k)`: the first node with the key and the run after it.
    fn equal_range<Q: Eq + ?Sized>(&self, hash: usize, k: &Q) -> Vec<usize>
    where
        K: Borrow<Q>,
    {
        let mut out = Vec::new();
        let mut cur = self.find(hash, k);
        while cur != NIL && self.key(cur).borrow() == k {
            out.push(cur);
            cur = self.links[cur].next;
        }
        out
    }
}

/// Iteration in libc++ order: the node list from `__p1_.first().__next_`.
pub struct Iter<'a, K, V> {
    t: &'a HashTable<K, V>,
    cur: usize,
    left: usize,
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        if self.cur == NIL {
            return None;
        }
        let i = self.cur;
        self.cur = self.t.links[i].next;
        self.left -= 1;
        let (k, v) = self.t.slots[i].as_ref().unwrap();
        Some((k, v))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

/// Mirrors libc++'s `std::unordered_map<K, V, H>`: same bucket layout, rehash primes and insertion order, so iteration visits elements in the same order as libc++. The max load factor is 1.0.
pub struct UnorderedMap<K, V, H = StdHash> {
    t: HashTable<K, V>,
    _h: PhantomData<fn() -> H>,
}

impl<'a, K, V, H> IntoIterator for &'a UnorderedMap<K, V, H> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K, V, H> Default for UnorderedMap<K, V, H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V, H> UnorderedMap<K, V, H> {
    pub fn new() -> Self {
        UnorderedMap { t: HashTable::new(), _h: PhantomData }
    }
    pub fn len(&self) -> usize {
        self.t.size
    }
    pub fn is_empty(&self) -> bool {
        self.t.size == 0
    }
    pub fn bucket_count(&self) -> usize {
        self.t.buckets.len()
    }
    pub fn max_load_factor(&self) -> f32 {
        self.t.mlf
    }
    /// `clear()`: the bucket count stays.
    pub fn clear(&mut self) {
        self.t.clear();
    }
    pub fn iter(&self) -> Iter<'_, K, V> {
        self.t.iter()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.t.iter_mut()
    }
    /// Runs `f` on every entry in iteration order (the order of [`Self::iter`]), with its value
    /// mutable. Unlike [`Self::iter_mut`] it allocates nothing.
    pub fn for_each_mut<F: FnMut(&K, &mut V)>(&mut self, f: F) {
        self.t.for_each_mut(f);
    }
    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.t.iter().map(|(k, _)| k)
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.t.iter().map(|(_, v)| v)
    }
    /// The erase-while-iterating loop of the original (`it = erase(it)`), in list order.
    pub fn retain<F: FnMut(&K, &mut V) -> bool>(&mut self, keep: F) {
        self.t.retain(keep);
    }
}

impl<K: Eq, V, H: LibcxxHash<K>> UnorderedMap<K, V, H> {
    /// C++ `insert(pair)`: inserts only when the key is new (an existing value is kept, unlike
    /// `HashMap::insert`); returns whether it inserted.
    pub fn insert(&mut self, k: K, v: V) -> bool {
        let h = H::hash(&k);
        self.t.insert_unique(h, k, v).1
    }
    /// C++ `operator[]`: find, else insert `f()`.
    pub fn get_or_insert_with<F: FnOnce() -> V>(&mut self, k: K, f: F) -> &mut V {
        let h = H::hash(&k);
        let mut i = self.t.find(h, &k);
        if i == NIL {
            i = self.t.insert_unique(h, k, f()).0;
        }
        &mut self.t.slots[i].as_mut().unwrap().1
    }
    pub fn rehash(&mut self, n: usize) {
        self.t.rehash(n);
    }
    pub fn reserve(&mut self, n: usize) {
        self.t.reserve(n);
    }
}

impl<K: Eq, V, H> UnorderedMap<K, V, H> {
    pub fn get<Q: Eq + ?Sized>(&self, k: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let i = self.t.find(H::hash(k), k);
        (i != NIL).then(|| &self.t.slots[i].as_ref().unwrap().1)
    }
    pub fn get_mut<Q: Eq + ?Sized>(&mut self, k: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let i = self.t.find(H::hash(k), k);
        if i == NIL { None } else { Some(&mut self.t.slots[i].as_mut().unwrap().1) }
    }
    pub fn contains<Q: Eq + ?Sized>(&self, k: &Q) -> bool
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        self.t.find(H::hash(k), k) != NIL
    }
    /// C++ `erase(key)` (`__erase_unique`: find, then `remove`); returns the value.
    pub fn remove<Q: Eq + ?Sized>(&mut self, k: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let i = self.t.find(H::hash(k), k);
        if i == NIL { None } else { Some(self.t.unlink(i).1) }
    }
}

/// `std::unordered_set`<T, H> with libc++'s iteration order (see `UnorderedMap`).
pub struct UnorderedSet<T, H = StdHash> {
    t: HashTable<T, ()>,
    _h: PhantomData<fn() -> H>,
}

impl<T, H> Default for UnorderedSet<T, H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, H> UnorderedSet<T, H> {
    pub fn new() -> Self {
        UnorderedSet { t: HashTable::new(), _h: PhantomData }
    }
    pub fn len(&self) -> usize {
        self.t.size
    }
    pub fn is_empty(&self) -> bool {
        self.t.size == 0
    }
    pub fn bucket_count(&self) -> usize {
        self.t.buckets.len()
    }
    pub fn clear(&mut self) {
        self.t.clear();
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.t.iter().map(|(k, ())| k)
    }
    pub fn retain<F: FnMut(&T) -> bool>(&mut self, mut keep: F) {
        self.t.retain(|k, ()| keep(k));
    }
}

impl<T: Eq, H: LibcxxHash<T>> UnorderedSet<T, H> {
    /// C++ `insert(v)`: returns whether it inserted.
    pub fn insert(&mut self, v: T) -> bool {
        let h = H::hash(&v);
        self.t.insert_unique(h, v, ()).1
    }
    pub fn rehash(&mut self, n: usize) {
        self.t.rehash(n);
    }
    pub fn reserve(&mut self, n: usize) {
        self.t.reserve(n);
    }
}

impl<T: Eq, H> UnorderedSet<T, H> {
    pub fn contains<Q: Eq + ?Sized>(&self, v: &Q) -> bool
    where
        T: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        self.t.find(H::hash(v), v) != NIL
    }
    /// C++ `erase(key)`; returns whether it was there.
    pub fn remove<Q: Eq + ?Sized>(&mut self, v: &Q) -> bool
    where
        T: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let i = self.t.find(H::hash(v), v);
        if i == NIL {
            return false;
        }
        self.t.unlink(i);
        true
    }
}

/// `std::unordered_multimap<K, V, H>`: equal keys stay together, and a new one goes after the last of its run.
pub struct UnorderedMultiMap<K, V, H = StdHash> {
    t: HashTable<K, V>,
    _h: PhantomData<fn() -> H>,
}

impl<'a, K, V, H> IntoIterator for &'a UnorderedMultiMap<K, V, H> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K, V, H> Default for UnorderedMultiMap<K, V, H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V, H> UnorderedMultiMap<K, V, H> {
    pub fn new() -> Self {
        UnorderedMultiMap { t: HashTable::new(), _h: PhantomData }
    }
    pub fn len(&self) -> usize {
        self.t.size
    }
    pub fn is_empty(&self) -> bool {
        self.t.size == 0
    }
    pub fn bucket_count(&self) -> usize {
        self.t.buckets.len()
    }
    pub fn clear(&mut self) {
        self.t.clear();
    }
    pub fn iter(&self) -> Iter<'_, K, V> {
        self.t.iter()
    }
    pub fn retain<F: FnMut(&K, &mut V) -> bool>(&mut self, keep: F) {
        self.t.retain(keep);
    }
}

impl<K: Eq, V, H: LibcxxHash<K>> UnorderedMultiMap<K, V, H> {
    /// C++ `insert(pair)`: always inserts.
    pub fn insert(&mut self, k: K, v: V) {
        let h = H::hash(&k);
        self.t.insert_multi(h, k, v);
    }
}

impl<K: Eq, V, H> UnorderedMultiMap<K, V, H> {
    /// `equal_range(k)`, in list order.
    pub fn get_all<Q: Eq + ?Sized>(&self, k: &Q) -> impl Iterator<Item = &V>
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let r = self.t.equal_range(H::hash(k), k);
        r.into_iter().map(move |i| &self.t.slots[i].as_ref().unwrap().1)
    }
    pub fn count<Q: Eq + ?Sized>(&self, k: &Q) -> usize
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        self.t.equal_range(H::hash(k), k).len()
    }
    /// C++ `erase(key)` (`__erase_multi`): every node of the key; returns how many.
    pub fn remove_all<Q: Eq + ?Sized>(&mut self, k: &Q) -> usize
    where
        K: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let r = self.t.equal_range(H::hash(k), k);
        for &i in &r {
            self.t.unlink(i);
        }
        r.len()
    }
}

pub struct UnorderedMultiSet<T, H = StdHash> {
    t: HashTable<T, ()>,
    _h: PhantomData<fn() -> H>,
}

impl<T, H> Default for UnorderedMultiSet<T, H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, H> UnorderedMultiSet<T, H> {
    pub fn new() -> Self {
        UnorderedMultiSet { t: HashTable::new(), _h: PhantomData }
    }
    pub fn len(&self) -> usize {
        self.t.size
    }
    pub fn is_empty(&self) -> bool {
        self.t.size == 0
    }
    pub fn bucket_count(&self) -> usize {
        self.t.buckets.len()
    }
    pub fn clear(&mut self) {
        self.t.clear();
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.t.iter().map(|(k, ())| k)
    }
    pub fn retain<F: FnMut(&T) -> bool>(&mut self, mut keep: F) {
        self.t.retain(|k, ()| keep(k));
    }
}

impl<T: Eq, H: LibcxxHash<T>> UnorderedMultiSet<T, H> {
    /// C++ `insert(v)`: always inserts.
    pub fn insert(&mut self, v: T) {
        let h = H::hash(&v);
        self.t.insert_multi(h, v, ());
    }
}

impl<T: Eq, H> UnorderedMultiSet<T, H> {
    pub fn count<Q: Eq + ?Sized>(&self, v: &Q) -> usize
    where
        T: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        self.t.equal_range(H::hash(v), v).len()
    }
    pub fn contains<Q: Eq + ?Sized>(&self, v: &Q) -> bool
    where
        T: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        self.t.find(H::hash(v), v) != NIL
    }
    /// C++ `erase(find(v))`: the first of the run; returns whether there was one.
    pub fn remove_one<Q: Eq + ?Sized>(&mut self, v: &Q) -> bool
    where
        T: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let i = self.t.find(H::hash(v), v);
        if i == NIL {
            return false;
        }
        self.t.unlink(i);
        true
    }
    /// C++ `erase(key)`: every copy; returns how many.
    pub fn remove_all<Q: Eq + ?Sized>(&mut self, v: &Q) -> usize
    where
        T: Borrow<Q>,
        H: LibcxxHash<Q>,
    {
        let r = self.t.equal_range(H::hash(v), v);
        for &i in &r {
            self.t.unlink(i);
        }
        r.len()
    }
}

// ---------------------------------------------------------------------------
// ByAddress
// ---------------------------------------------------------------------------

/// What [`ByAddress`] compares: the thin address of the object.
pub trait Address {
    fn address(&self) -> *const ();
}

impl<T: ?Sized> Address for Rc<T> {
    fn address(&self) -> *const () {
        Rc::as_ptr(self).cast::<()>()
    }
}

impl<T: ?Sized> Address for Weak<T> {
    fn address(&self) -> *const () {
        self.as_ptr().cast::<()>()
    }
}

impl<T: ?Sized> Address for Arc<T> {
    fn address(&self) -> *const () {
        Arc::as_ptr(self).cast::<()>()
    }
}

impl<T: ?Sized> Address for &T {
    fn address(&self) -> *const () {
        std::ptr::from_ref::<T>(*self).cast::<()>()
    }
}

impl<T: ?Sized> Address for *const T {
    fn address(&self) -> *const () {
        self.cast::<()>()
    }
}

impl<T: ?Sized> Address for *mut T {
    fn address(&self) -> *const () {
        self.cast::<()>().cast_const()
    }
}

/// Orders by address, as `std::less`<T*> does: the key of `std::set/map`<cIFoo*>.
/// The order depends on where objects live, in the original too.
pub struct ByAddress<T>(pub T);

impl<T: Address> ByAddress<T> {
    pub fn address(&self) -> *const () {
        self.0.address()
    }
}

impl<T: Address> PartialEq for ByAddress<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.address() == other.0.address()
    }
}

impl<T: Address> Eq for ByAddress<T> {}

impl<T: Address> PartialOrd for ByAddress<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<T: Address> Ord for ByAddress<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.address().cmp(&other.0.address())
    }
}

impl<T: Address> std::hash::Hash for ByAddress<T> {
    fn hash<S: std::hash::Hasher>(&self, state: &mut S) {
        self.0.address().hash(state);
    }
}

impl<T: Clone> Clone for ByAddress<T> {
    fn clone(&self) -> Self {
        ByAddress(self.0.clone())
    }
}

impl<T: Address> std::fmt::Debug for ByAddress<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ByAddress({:p})", self.0.address())
    }
}

impl<T> Deref for ByAddress<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

// ---------------------------------------------------------------------------
// ByCreation
// ---------------------------------------------------------------------------

static NEXT_CREATION_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A creation serial for a new object: every call returns a larger number than all calls before
/// it, and never 0. Objects whose place in a pointer-ordered container matters take one when they
/// are built, for [`ByCreation`].
pub fn next_creation_serial() -> u64 {
    NEXT_CREATION_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Whether the object a registry entry stands for still has a strong reference.
trait CreationLiveness {
    fn alive(&self) -> bool;
}

impl<T: ?Sized> CreationLiveness for Weak<T> {
    fn alive(&self) -> bool {
        self.strong_count() > 0
    }
}

/// One stamped object: its creation serial and a weak reference to it.
struct CreationStamp {
    serial: u64,
    object: Box<dyn CreationLiveness>,
}

/// The creation serials of the objects built through [`create_stamped`] or [`stamp_creation`],
/// looked up by address and never iterated in an order anything depends on.
///
/// Each entry holds a `Weak` to its object. A `Weak` keeps the `Rc` allocation itself reserved after
/// the object is dropped, so no new object can be placed at a listed address: an address in the map
/// always means the object that was stamped there. A dropped object's entry answers no serial, and the
/// entries of dropped objects are pruned once the map has doubled since the last prune; pruning
/// releases the allocation together with the entry, so a later object at that address is stamped
/// afresh with a new, larger serial.
#[derive(Default)]
struct CreationRegistry {
    by_address: std::collections::BTreeMap<usize, CreationStamp>,
    prune_at: usize,
}

/// The registry size below which dropped entries are never pruned.
const CREATION_REGISTRY_MIN_PRUNE: usize = 256;

impl CreationRegistry {
    fn stamp(&mut self, address: usize, serial: u64, object: Box<dyn CreationLiveness>) {
        if self.by_address.len() >= self.prune_at.max(CREATION_REGISTRY_MIN_PRUNE) {
            self.by_address.retain(|_, s| s.object.alive());
            self.prune_at = self.by_address.len() * 2;
        }
        match self.by_address.get_mut(&address) {
            // The same live object stamped again keeps its first serial.
            Some(s) if s.object.alive() => {}
            Some(s) => *s = CreationStamp { serial, object },
            None => {
                self.by_address.insert(address, CreationStamp { serial, object });
            }
        }
    }

    fn serial_of(&self, address: usize) -> Option<u64> {
        self.by_address.get(&address).filter(|s| s.object.alive()).map(|s| s.serial)
    }
}

thread_local! {
    static CREATION_REGISTRY: std::cell::RefCell<CreationRegistry> =
        std::cell::RefCell::new(CreationRegistry::default());
}

/// Records `serial` as the creation serial of `obj` (see [`creation_serial_of`]). An object that
/// already has a serial keeps it.
pub fn stamp_creation<T: ?Sized + 'static>(obj: &Rc<T>, serial: u64) {
    let address = Rc::as_ptr(obj).cast::<()>() as usize;
    let weak: Box<dyn CreationLiveness> = Box::new(Rc::downgrade(obj));
    CREATION_REGISTRY.with(|r| r.borrow_mut().stamp(address, serial, weak));
}

/// Builds an object with `make` and stamps it with a creation serial taken before `make` runs, so an
/// object counts as created when its construction starts: objects its constructor builds come after it.
pub fn create_stamped<T: ?Sized + 'static>(make: impl FnOnce() -> Rc<T>) -> Rc<T> {
    let serial = next_creation_serial();
    let obj = make();
    stamp_creation(&obj, serial);
    obj
}

/// The creation serial stamped on the live object at `address` (the data address of its `Rc`), or
/// `None` for an object that was never stamped.
pub fn creation_serial_of(address: *const ()) -> Option<u64> {
    CREATION_REGISTRY.with(|r| r.borrow().serial_of(address as usize))
}

/// Orders the objects of a `std::set/map<cIFoo*>` by when they were created. The game compares the
/// raw pointers, and in its reference runs every object is allocated above all the objects before
/// it (the allocator never reuses an address), so its pointer order is creation order. The second
/// field is the object's creation serial ([`next_creation_serial`]), so the order does not depend on
/// where the `Rc` was allocated. Objects with the same serial (0: one that keeps none, such as a
/// test double) fall back to address order. Two keys are equal when they hold the same object.
pub struct ByCreation<T>(pub T, pub u64);

impl<T: Address> ByCreation<T> {
    pub fn address(&self) -> *const () {
        self.0.address()
    }
}

impl<T: Address> PartialEq for ByCreation<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.address() == other.0.address()
    }
}

impl<T: Address> Eq for ByCreation<T> {}

impl<T: Address> PartialOrd for ByCreation<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<T: Address> Ord for ByCreation<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if self.0.address() == other.0.address() {
            return std::cmp::Ordering::Equal;
        }
        self.1.cmp(&other.1).then_with(|| self.0.address().cmp(&other.0.address()))
    }
}

impl<T: Address> std::hash::Hash for ByCreation<T> {
    fn hash<S: std::hash::Hasher>(&self, state: &mut S) {
        self.0.address().hash(state);
    }
}

impl<T: Clone> Clone for ByCreation<T> {
    fn clone(&self) -> Self {
        ByCreation(self.0.clone(), self.1)
    }
}

impl<T: Address> std::fmt::Debug for ByCreation<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ByCreation({:p}, {})", self.0.address(), self.1)
    }
}

impl<T> Deref for ByCreation<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

#[cfg(test)]
mod tests_constrain;
