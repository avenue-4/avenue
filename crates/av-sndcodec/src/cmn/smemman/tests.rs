use super::*;

fn heap(size: i32) -> (Snd, SndPtr) {
    let mut s = Snd::new();
    let h = s.alloc(size.wrap::<usize>(), "heap");
    sndmemi_init(&mut s, h, size);
    (s, h)
}
fn table(s: &Snd) -> Vec<(u64, i32)> {
    let h = hdr(s);
    let c = i64::from(s.ri32(h + 0x1c));
    (c + 1..=0)
        .rev()
        .map(|i| {
            let e = s.r64(h + 8).wrapping_add((i * 16).cast_unsigned());
            (s.r64(e), s.ri32(e + 8))
        })
        .collect()
}

#[test]
fn init_header() {
    let (s, h) = heap(1000);
    assert_eq!(s.r64(SNDGS + sndgs::MEMHDR), h);
    assert_eq!(s.r64(h), (h + 0x2f) & !0xf);
    assert_eq!(s.r64(h + 8), h + 1000 - 16);
    assert_eq!((s.ri32(h + 0x10), s.ri32(h + 0x14), s.ri32(h + 0x18), s.ri32(h + 0x1c)), (1000, 937, 985, 0));
    let mut l = 2000;
    sndmemi_constrain(&s, 10, &mut l);
    assert_eq!(l, 927);
    let mut l = 5;
    sndmemi_constrain(&s, 10, &mut l);
    assert_eq!(l, 5);
}

#[test]
fn first_fit_reuse_and_exhaustion() {
    let (mut s, h) = heap(1000);
    let base = s.r64(h);
    let a = sndmemi_allocz(&mut s, 100);
    let b = sndmemi_allocz(&mut s, 1);
    let c = sndmemi_allocz(&mut s, 200);
    assert_eq!((a - base, b - base, c - base), (0, 112, 128));
    assert_eq!(table(&s), vec![(0, 112), (112, 16), (128, 208)]);
    assert_eq!((s.ri32(h + 0x14), s.ri32(h + 0x18)), (937 - 48, 937 - 48 - 336));
    sndmemi_free(&mut s, b);
    assert_eq!(table(&s), vec![(0, 112), (128, 208)]);
    // a 16-byte request fits in the freed gap (first fit)
    let d = sndmemi_allocz(&mut s, 16);
    assert_eq!(d - base, 112);
    assert_eq!(table(&s), vec![(0, 112), (112, 16), (128, 208)]);
    sndmemi_free(&mut s, a);
    let e = sndmemi_allocz(&mut s, 100);
    assert_eq!(e - base, 0);
    // exhaustion: what is left above 336 is below 1000
    assert_eq!(sndmemi_allocz(&mut s, 900), 0);
    sndmemi_free(&mut s, 0x1234); // unknown: ignored
    assert_eq!(table(&s).len(), 3);
    for p in [c, d, e] {
        sndmemi_free(&mut s, p);
    }
    assert_eq!(table(&s), vec![]);
    assert_eq!(s.ri32(h + 0x14), 937);
    assert_eq!(sndmemi_allocz(&mut s, 937), 0, "rounded to 944 > 937");
    assert_eq!(sndmemi_allocz(&mut s, 928), base);
    s.w8(SNDGS + sndgs::INITED, 1);
    assert_eq!(sndmemi_restore(&s), (1000 - s.ri32(h + 0x18)) * 100 / 1000);
}

#[test]
fn virtual_alloc_map() {
    let mut s = Snd::new();
    assert_eq!(virtual_alloc(&mut s, 0, 0, 0x3000, 4), 0);
    assert_eq!(virtual_alloc(&mut s, 0, -1, 0x3000, 4), 0);
    assert!(s.va_region_map.is_empty());
    // MAP_ANON alone: Darwin's mmap fails, so every allocation is 0 (the original's result).
    assert_eq!(virtual_alloc(&mut s, 0, 100, 0x3000, 4), 0);
    assert!(s.va_region_map.is_empty());
    assert!(
        mmap_anon(100, MAP_ANON | MAP_PRIVATE) && !mmap_anon(0, MAP_ANON | MAP_PRIVATE) && !mmap_anon(100, MAP_ANON)
    );
    // The free side over a block of the map (the success path the original never reaches).
    let b = s.mem.alloc(100, "VirtualAlloc");
    *va_region_map_index(&mut s, b) = 100;
    assert_eq!(virtual_free(&mut s, b + 1, 0, 0x8000), 0);
    assert_eq!(virtual_free(&mut s, b, 0, 0x8000), 1);
    assert_eq!(va_region_map_find(&s, b), None);
    assert_eq!(virtual_free(&mut s, b, 0, 0x8000), 0);
    *va_region_map_index(&mut s, 5) += 2;
    assert_eq!(va_region_map_find(&s, 5), Some(2));
    va_region_map_destroy(&mut s);
    assert!(s.va_region_map.is_empty());
}
