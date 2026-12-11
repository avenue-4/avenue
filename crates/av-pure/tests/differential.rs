//! Every helper gives the same result as the `framework` one it was copied from.

use av_pure::cast as pure_cast;
use av_pure::path as pure_path;
use av_pure::rect::Rect as PureRect;
use framework::cast as old_cast;
use framework::math::Rect as OldRect;

const INTS: [i64; 16] = [
    0,
    1,
    -1,
    127,
    128,
    -128,
    -129,
    255,
    256,
    65_535,
    65_536,
    i32::MAX as i64,
    i32::MIN as i64,
    u32::MAX as i64,
    i64::MAX,
    i64::MIN,
];

const FLOATS: [f64; 14] = [
    0.0,
    -0.0,
    0.5,
    -1.5,
    255.5,
    16_777_217.0,
    2_147_483_648.0,
    -2_147_483_649.0,
    4_294_967_296.0,
    1e30,
    -1e30,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
];

#[test]
fn casts_match_framework() {
    macro_rules! ints {
        ($v:expr; $($t:ty)*) => {$(
            assert_eq!(pure_cast::IntCast::trunc::<$t>($v), old_cast::IntCast::trunc::<$t>($v));
            assert_eq!(pure_cast::IntCast::wrap::<$t>($v), old_cast::IntCast::wrap::<$t>($v));
            assert_eq!(pure_cast::IntCast::reinterpret::<$t>($v), old_cast::IntCast::reinterpret::<$t>($v));
        )*};
    }
    macro_rules! floats {
        ($v:expr; $($t:ty)*) => {$(
            assert_eq!(pure_cast::FloatCast::trunc_sat::<$t>($v), old_cast::FloatCast::trunc_sat::<$t>($v));
        )*};
    }
    macro_rules! to_float {
        ($v:expr) => {
            assert_eq!(pure_cast::ToFloat::to_f32_lossy($v).to_bits(), old_cast::ToFloat::to_f32_lossy($v).to_bits());
            assert_eq!(pure_cast::ToFloat::to_f64_lossy($v).to_bits(), old_cast::ToFloat::to_f64_lossy($v).to_bits());
        };
    }
    for v in INTS {
        ints!(v; i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize);
        to_float!(v);
        let narrow = pure_cast::IntCast::trunc::<i32>(v);
        ints!(narrow; u8 u32 u64 usize i64);
        to_float!(narrow);
    }
    for v in FLOATS {
        ints!(0u8; u8);
        floats!(v; i8 i16 i32 i64 u8 u16 u32 u64 usize);
        floats!(old_cast::ToFloat::to_f32_lossy(v); i8 i32 u32 u64);
        to_float!(v);
    }
}

/// Behaviour: the same inserts and removals iterate in the same order as the framework's tables.
#[test]
fn fixed_hasher_tables_iterate_like_framework() {
    let mut pure: av_pure::collections::HashMap<(u32, u32), u32> = av_pure::collections::HashMap::default();
    let mut old: framework::collections::HashMap<(u32, u32), u32> = framework::collections::HashMap::default();
    for i in 0..500u32 {
        let key = (i.wrapping_mul(2_654_435_761), i % 7);
        pure.insert(key, i);
        old.insert(key, i);
        if i % 3 == 0 {
            let gone = ((i / 2).wrapping_mul(2_654_435_761), (i / 2) % 7);
            pure.remove(&gone);
            old.remove(&gone);
        }
    }
    assert!(pure.iter().eq(old.iter()));
    let pure: av_pure::collections::HashSet<u32> = (0..200).map(|i| i * 7919).collect();
    let old: framework::collections::HashSet<u32> = (0..200).map(|i| i * 7919).collect();
    assert!(pure.iter().eq(old.iter()));
}

#[test]
fn rect_matches_framework() {
    let edges = [i32::MIN, -10, -1, 0, 1, 5, 10, i32::MAX];
    let mut rects = Vec::new();
    for (i, &left) in edges.iter().enumerate() {
        for (j, &top) in edges.iter().enumerate() {
            let right = edges[(i + 3) % edges.len()];
            let bottom = edges[(j + 5) % edges.len()];
            rects.push([left, top, right, bottom]);
        }
    }
    let pure_of = |r: [i32; 4]| PureRect::new(r[0], r[1], r[2], r[3]);
    let old_of = |r: [i32; 4]| OldRect::new(r[0], r[1], r[2], r[3]);
    let fields = |r: PureRect| [r.left, r.top, r.right, r.bottom];
    let old_fields = |r: OldRect| [r.left, r.top, r.right, r.bottom];
    for &a in &rects {
        let (p, o) = (pure_of(a), old_of(a));
        assert_eq!(fields(p), old_fields(o));
        assert_eq!(p.right.checked_sub(p.left).map(|_| p.width()), o.right.checked_sub(o.left).map(|_| o.width()));
        assert_eq!(p.bottom.checked_sub(p.top).map(|_| p.height()), o.bottom.checked_sub(o.top).map(|_| o.height()));
        for x in edges {
            for y in edges {
                assert_eq!(p.contains(x, y), o.contains(x, y), "{a:?} contains {x},{y}");
            }
        }
        for &b in &rects {
            assert_eq!(fields(p.union_rect(&pure_of(b))), old_fields(o.union_rect(&old_of(b))));
            assert_eq!(p.intersect(&pure_of(b)).map(fields), o.intersect(&old_of(b)).map(old_fields));
        }
    }
    assert_eq!(fields(PureRect::default()), old_fields(OldRect::default()));
}

fn paths() -> Vec<String> {
    let mut v: Vec<String> = [
        "",
        "/",
        ".",
        "..",
        "file",
        "file.png",
        ".rc",
        "/a/.rc",
        "/a.b/c",
        "x.tar.gz",
        "a\\b\\c.txt",
        "a.b\\c",
        "/dir/",
        "dir//name..ext",
        "nul\0after.dat",
        "a.b\0/c",
        "C:\\Users\\x\\config.bmp",
        "Regions/S\u{e3}o Paulo/City - \u{e9}.sc4",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    // Parts longer than the 255-byte cap, some cut inside a multi-byte character.
    v.push("d".repeat(300) + "/" + &"n".repeat(300) + "." + &"e".repeat(300));
    v.push("\u{e9}".repeat(200) + "/" + &"\u{4e16}".repeat(100) + ".png");
    v
}

#[test]
fn path_splitting_matches_framework() {
    for c in 0..=u8::MAX {
        assert_eq!(pure_path::is_path_separator(c), framework::file::is_path_separator(c), "byte {c}");
    }
    let all = paths();
    for s in &all {
        let p = pure_path::splitpath_c(s.as_bytes());
        let o = framework::path::splitpath_c(s.as_bytes());
        assert_eq!((&p.drive, &p.dir, &p.fname, &p.ext), (&o.drive, &o.dir, &o.fname, &o.ext), "{s:?}");
    }
}

#[test]
fn path_object_matches_framework() {
    macro_rules! same {
        ($p:expr, $o:expr) => {
            assert_eq!(
                ($p.drive(), $p.directory(), $p.filename(), $p.extension(), $p.full_path()),
                ($o.drive(), $o.directory(), $o.filename(), $o.extension(), $o.full_path())
            );
        };
    }
    let all = paths();
    for start in &all {
        let mut p = pure_path::Path::from_path(start);
        let mut o = framework::path::Path::from_path(start);
        same!(p, o);
        for arg in ["", "dat", ".dat", "new.name", "/d/e.f", "rel/dir", "/rooted/"] {
            for split in [false, true] {
                assert_eq!(p.set_filename(arg, split), o.set_filename(arg, split));
                same!(p, o);
                assert_eq!(p.set_extension(arg, split), o.set_extension(arg, split));
                same!(p, o);
            }
            p.set_directory(arg);
            o.set_directory(arg);
            same!(p, o);
        }
    }
    let (p, o) = (pure_path::Path::default(), framework::path::Path::default());
    same!(p, o);
}
