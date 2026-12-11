use super::*;

fn cc(t: i32, x: i32, z: i32, added: bool) -> ConnectionChange {
    ConnectionChange { conn_type: t, x, z, flag: added }
}

/// The last of each (type, cell) stays, the bool not compared, the order kept.
#[test]
fn dedup_keeps_the_last_of_each() {
    let mut v = vec![cc(1, 0, 5, false), cc(2, 0, 5, false), cc(1, 0, 5, true), cc(1, 0, 6, false), cc(1, 0, 5, false)];
    dedup_connection_changes(&mut v);
    assert_eq!(v, vec![cc(2, 0, 5, false), cc(1, 0, 6, false), cc(1, 0, 5, false)]);
    let mut e: Vec<ConnectionChange> = Vec::new();
    dedup_connection_changes(&mut e);
    assert!(e.is_empty());
}

/// The four edges.
#[test]
fn edge_cells_per_side() {
    assert_eq!(connection_edge_cells(&cc(1, -1, 7, true), 64, 32), ([0, 2, 7, 7], 0));
    assert_eq!(connection_edge_cells(&cc(1, 9, -1, true), 64, 32), ([9, 9, 0, 2], 8));
    assert_eq!(connection_edge_cells(&cc(1, 9, 32, true), 64, 32), ([9, 9, 31, 29], 24));
    assert_eq!(connection_edge_cells(&cc(1, 64, 5, true), 64, 32), ([63, 61, 5, 5], 16));
}

/// Only flagged changes of types 3, 8 and 12 count; the odd ones lose `remove`; `flag`
/// alternates, flips with the z test when x >= 0 and with the tuning parameter at offset 0x17d.
#[test]
fn first_pass_bits() {
    let v = [
        cc(3, -1, 4, true),
        cc(3, -1, 5, true),
        cc(1, -1, 6, true),
        cc(8, 4, 2, true),
        cc(12, 4, 40, false),
        cc(13, 0, 0, true),
    ];
    let (remove, flag) = symmetric_connection_bits(&v, 32, 0);
    assert_eq!(remove, vec![false, true, true, false, true, true]);
    // count 1 (odd): even = false -> flag = true ^ false; count 2: even -> true ^ true = false;
    // count 3 at x >= 0: (false ^ (2 < 32)) = true -> true ^ true = false.
    assert_eq!(flag, vec![true, false, false, false, false, false]);
    let (_, flag) = symmetric_connection_bits(&v, 32, 1);
    assert_eq!(flag, vec![false, true, false, true, false, false]);
}
