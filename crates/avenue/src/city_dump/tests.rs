use super::*;

#[test]
fn fnv_known_vectors() {
    // FNV-1a 64 reference values (empty and "a").
    assert_eq!(fnv(FNV_INIT, b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv(FNV_INIT, b"a"), 0xaf63_dc4c_8601_ec8c);
}

#[test]
fn g9_matches_c_printf() {
    // Values printf("%.9g") gives on macOS.
    assert_eq!(fmt_g9(0.0), "0");
    assert_eq!(fmt_g9(1.0), "1");
    assert_eq!(fmt_g9(0.1), "0.100000001");
    assert_eq!(fmt_g9(-2.5), "-2.5");
    assert_eq!(fmt_g9(123456792.0), "123456792");
    assert_eq!(fmt_g9(1e10), "1e+10");
    assert_eq!(fmt_g9(1.5e-5), "1.49999996e-05");
}

#[test]
fn built_grid_hash_is_row_major_x_outer() {
    let g = grid_line_of::<u8>("t", 2, 2, |x, z| (x * 2 + z).trunc::<u8>());
    let h = fnv(fnv(FNV_INIT, &[0, 1]), &[2, 3]);
    assert_eq!(g, format!("grid t u8 2x2 {h:016x}"));
}

const A: &str = "month 0\ndate 2006-03-31 day=732401\nfunds 100000\nbudget ytd_income 0\n\
grid zone i8 4x4 0123456789abcdef\noccupants 0a0b0c0d 3\noccupants total 3\ncell 1 1 zone=1 net=0000 occ=0\nend 0\n";

#[test]
fn parse_and_same() {
    let a = parse_dump(A);
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].funds(), Some(100000));
    assert_eq!(a[0].day_number(), Some(732401));
    // The same state dumped under another index is the same.
    let b = parse_dump(&A.replace("month 0", "month 5").replace("end 0", "end 5"));
    assert!(check_same(&a[0], &b[0]).is_ok());
    let c = parse_dump(&A.replace("funds 100000", "funds 99000"));
    let e = check_same(&a[0], &c[0]).unwrap_err();
    assert!(e.contains("funds"), "{e}");
}

#[test]
fn invariants() {
    let a = &parse_dump(A)[0];
    let b = &parse_dump(&A.replace("funds 100000", "funds 99000"))[0];
    assert!(check_cost(a, b, 1000).is_ok());
    assert!(check_cost(a, b, 10).is_err());
    assert!(check_date(a, b, true).is_ok());
    let later = &parse_dump(&A.replace("day=732401", "day=732402"))[0];
    assert!(check_date(a, later, false).is_ok());
    assert!(check_date(a, later, true).is_err());
    assert!(check_date(later, a, false).is_err());
    assert!(check_demolished(a, 2, 2, 3, 3).is_ok());
    assert!(check_demolished(a, 0, 0, 1, 1).is_err());
    let n = &parse_dump(&A.replace("net=0000", "net=0001"))[0];
    assert!(check_network_cells(n, 0, &[(1, 1)]).is_ok());
    assert!(check_network_cells(a, 0, &[(1, 1)]).is_err());
    assert!(check_network_cells(a, 0, &[(2, 2)]).is_err());
}

/// A dump's `net=` field holds 16 network bits: ids 0 and 15 are its ends, each its own bit, and an id past them is
/// reported as outside the field, never a shift overflow (a panic in a debug build) or another network's bit.
#[test]
fn network_ids_at_and_past_the_sixteen_bits() {
    let with = |bits: &str| parse_dump(&A.replace("net=0000", &format!("net={bits}"))).remove(0);
    let (low, high, all) = (with("0001"), with("8000"), with("ffff"));
    assert!(check_network_cells(&low, 0, &[(1, 1)]).is_ok());
    assert!(check_network_cells(&low, 15, &[(1, 1)]).is_err());
    assert!(check_network_cells(&high, 15, &[(1, 1)]).is_ok());
    assert!(check_network_cells(&high, 0, &[(1, 1)]).is_err());
    assert!(check_network_cells(&all, 15, &[(1, 1)]).is_ok());
    for net in [16, 17, 31, 32, u32::MAX] {
        let e = check_network_cells(&all, net, &[(1, 1)]).unwrap_err();
        assert!(e.contains("outside the dump's 16 network bits"), "network {net}: {e}");
        assert!(check_network_cells(&all, net, &[]).is_err(), "network {net} with no cells");
    }
}

#[test]
fn repeated_keys_stay_distinct() {
    let b = &parse_dump("month 0\nwarn x\nwarn x\nend 0\n")[0];
    assert!(b.records.contains_key("warn#2"));
}
