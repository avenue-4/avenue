//! qsort of the Mac libSystem (Apple Libc stdlib/FreeBSD/qsort.c and
//! heapsort.c: Bentley & `McIlroy`'s "Engineering a Sort Function" with an
//! introsort depth limit), which the game's `FreeType` calls to sort the
//! Unicode map of Type 1 fonts. It is not stable: when two glyph names map
//! to the same character (Arta has both `space` and `uni0020`, with
//! different advances), the order it leaves them in decides which glyph
//! `PS_Lookup_Unicode` finds, so the algorithm is reproduced step by step
//! (checked against the system qsort in the tests below).

use std::cmp::Ordering;

fn med3<T>(v: &[T], a: usize, b: usize, c: usize, cmp: &mut impl FnMut(&T, &T) -> Ordering) -> usize {
    if cmp(&v[a], &v[b]) == Ordering::Less {
        if cmp(&v[b], &v[c]) == Ordering::Less {
            b
        } else if cmp(&v[a], &v[c]) == Ordering::Less {
            c
        } else {
            a
        }
    } else if cmp(&v[b], &v[c]) == Ordering::Greater {
        b
    } else if cmp(&v[a], &v[c]) == Ordering::Less {
        a
    } else {
        c
    }
}

fn vecswap<T>(v: &mut [T], a: usize, b: usize, n: usize) {
    for i in 0..n {
        v.swap(a + i, b + i);
    }
}

/// _isort: false when more than `swap_limit` swaps were needed (0 means
/// no limit).
fn isort<T>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, swap_limit: usize) -> bool {
    let mut swap_cnt = 0;
    for m in 1..v.len() {
        let mut l = m;
        while l > 0 && cmp(&v[l - 1], &v[l]) == Ordering::Greater {
            v.swap(l, l - 1);
            if swap_limit != 0 {
                swap_cnt += 1;
                if swap_cnt > swap_limit {
                    return false;
                }
            }
            l -= 1;
        }
    }
    true
}

/// heapsort (1-based heap over `v`).
fn heapsort<T: Copy>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    let mut nmemb = v.len();
    if nmemb <= 1 {
        return;
    }
    // base[i] = v[i - 1]
    let mut l = nmemb / 2 + 1;
    loop {
        l -= 1;
        if l == 0 {
            break;
        }
        // CREATE
        let mut par_i = l;
        loop {
            let mut child_i = par_i * 2;
            if child_i > nmemb {
                break;
            }
            if child_i < nmemb && cmp(&v[child_i - 1], &v[child_i]) == Ordering::Less {
                child_i += 1;
            }
            if cmp(&v[child_i - 1], &v[par_i - 1]) != Ordering::Greater {
                break;
            }
            v.swap(par_i - 1, child_i - 1);
            par_i = child_i;
        }
    }
    while nmemb > 1 {
        let k = v[nmemb - 1];
        v[nmemb - 1] = v[0];
        nmemb -= 1;
        // SELECT
        let mut par_i = 1;
        loop {
            let mut child_i = par_i * 2;
            if child_i > nmemb {
                break;
            }
            if child_i < nmemb && cmp(&v[child_i - 1], &v[child_i]) == Ordering::Less {
                child_i += 1;
            }
            v[par_i - 1] = v[child_i - 1];
            par_i = child_i;
        }
        loop {
            let child_i = par_i;
            par_i = child_i / 2;
            if child_i == 1 || cmp(&k, &v[par_i - 1]) == Ordering::Less {
                v[child_i - 1] = k;
                break;
            }
            v[child_i - 1] = v[par_i - 1];
        }
    }
}

fn qsort_impl<T: Copy>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, mut depth_limit: i32) {
    let mut a = 0usize;
    let mut n = v.len();
    loop {
        let w = &mut v[a..a + n];
        let mut swap_cnt = false;
        let limit_hit = depth_limit <= 0;
        depth_limit -= 1;
        if limit_hit {
            heapsort(w, cmp);
            return;
        }
        if n <= 7 {
            isort(w, cmp, 0);
            return;
        }
        let mut pl = 0;
        let mut pm = n / 2;
        let mut pn = n - 1;
        if n > 40 {
            let d = n / 8;
            pl = med3(w, pl, pl + d, pl + 2 * d, cmp);
            pm = med3(w, pm - d, pm, pm + d, cmp);
            pn = med3(w, pn - 2 * d, pn - d, pn, cmp);
        }
        pm = med3(w, pl, pm, pn, cmp);
        w.swap(0, pm);
        let (mut pa, mut pb) = (1usize, 1usize);
        let (mut pc, mut pd) = (n.cast_signed() - 1, n.cast_signed() - 1);
        loop {
            while pb.cast_signed() <= pc {
                let r = cmp(&w[pb], &w[0]);
                if r == Ordering::Greater {
                    break;
                }
                if r == Ordering::Equal {
                    swap_cnt = true;
                    w.swap(pa, pb);
                    pa += 1;
                }
                pb += 1;
            }
            while pb.cast_signed() <= pc {
                let r = cmp(&w[pc.cast_unsigned()], &w[0]);
                if r == Ordering::Less {
                    break;
                }
                if r == Ordering::Equal {
                    swap_cnt = true;
                    w.swap(pc.cast_unsigned(), pd.cast_unsigned());
                    pd -= 1;
                }
                pc -= 1;
            }
            if pb.cast_signed() > pc {
                break;
            }
            w.swap(pb, pc.cast_unsigned());
            swap_cnt = true;
            pb += 1;
            pc -= 1;
        }
        let pn = n;
        let d1 = pa.min(pb - pa);
        vecswap(w, 0, pb - d1, d1);
        let d1 = ((pd - pc).cast_unsigned()).min(pn - pd.cast_unsigned() - 1);
        vecswap(w, pb, pn - d1, d1);
        if !swap_cnt && isort(w, cmp, 1 + n / 4) {
            return;
        }
        let d1 = pb - pa;
        let d2 = (pd - pc).cast_unsigned();
        if d1 <= d2 {
            if d1 > 1 {
                qsort_impl(&mut w[..d1], cmp, depth_limit);
            }
            if d2 > 1 {
                a += pn - d2;
                n = d2;
                continue;
            }
        } else {
            if d2 > 1 {
                qsort_impl(&mut w[pn - d2..], cmp, depth_limit);
            }
            if d1 > 1 {
                n = d1;
                continue;
            }
        }
        return;
    }
}

/// qsort(base, n, size, cmp) over `v`.
pub fn qsort<T: Copy>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    // DEPTH(n) = 2 * (flsl(n) - 1)
    let fls = v.len().bit_width();
    qsort_impl(v, cmp, 2 * (fls.cast_signed() - 1));
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use framework::cast::*;

    unsafe extern "C" {
        #[link_name = "qsort"]
        fn sys_qsort(
            base: *mut std::ffi::c_void,
            n: usize,
            size: usize,
            cmp: extern "C" fn(*const std::ffi::c_void, *const std::ffi::c_void) -> i32,
        );
    }

    extern "C" fn by_key(a: *const std::ffi::c_void, b: *const std::ffi::c_void) -> i32 {
        // compare_uni_maps: map1->unicode - map2->unicode.
        // SAFETY: qsort hands the callback pointers to two live 8-byte `(u32, u32)` elements of the sorted slice.
        let (ka, kb) = (unsafe { (*a.cast::<(u32, u32)>()).0 }, unsafe { (*b.cast::<(u32, u32)>()).0 });
        ka.wrapping_sub(kb).cast_signed()
    }

    /// Same permutation as the system qsort, ties included (sizes,
    /// value spreads and presorted runs that exercise every branch).
    #[test]
    fn matches_libsystem_qsort() {
        let mut seed = 0x1234_5678u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 8
        };
        for round in 0..4000 {
            let n = (rnd() % 700) as usize;
            let spread = 1 + rnd() % if round % 3 == 0 { 4 } else { 600 };
            let mut v: Vec<(u32, u32)> = (0..n).map(|i| (rnd() % spread, i.trunc::<u32>())).collect();
            if round % 5 == 0 {
                v.sort_by_key(|p| p.0);
            }
            if round % 7 == 0 {
                v.reverse();
            }
            let mut sys = v.clone();
            // SAFETY: `sys` holds `n` elements of 8 bytes (`(u32, u32)`), the base/count/size passed; `by_key` reads them as such.
            unsafe { sys_qsort(sys.as_mut_ptr().cast(), n, 8, by_key) };
            let mut ours = v.clone();
            qsort(&mut ours, &mut |a: &(u32, u32), b: &(u32, u32)| (a.0.wrapping_sub(b.0).cast_signed()).cmp(&0));
            assert_eq!(ours, sys, "round {round}, n {n}");
        }
    }
}
