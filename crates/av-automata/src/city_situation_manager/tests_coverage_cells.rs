use super::*;

/// Checks that inserting into an empty multi-set table behaves like the reference model, and that `assign_cell_set`'s rebuild reproduces the model's ordering using unique inserts.
#[test]
fn assign_cell_set_matches_multi_insert() {
    let mut seq: Vec<(u16, u16)> = Vec::new();
    let mut s = 0x2468_ace1u32;
    for _ in 0..300 {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let k = ((s >> 16) as u16 % 97, (s >> 8).trunc::<u16>() % 61);
        if !seq.contains(&k) {
            seq.push(k);
        }
    }
    for n in [0usize, 1, 2, 3, 5, 6, 11, 12, 40, seq.len()] {
        let mut multi: framework::libcxx::UnorderedMultiSet<(u16, u16), HashCellPoint> =
            framework::libcxx::UnorderedMultiSet::default();
        let mut m = CellMultiInsertModel::new(0);
        for k in &seq[..n] {
            multi.insert(*k);
            m.insert_multi(*k);
        }
        assert_eq!(m.buckets.len(), multi.bucket_count(), "bucket count, n={n}");
        assert!(m.order().iter().eq(multi.iter()), "order, n={n}");
        let mut src = CellSet::new();
        for k in &seq[..n] {
            src.insert(*k);
        }
        let mut dst = CellSet::new();
        assign_cell_set(&mut dst, &src);
        let mut m2 = CellMultiInsertModel::new(0);
        for k in src.iter() {
            m2.insert_multi(*k);
        }
        assert_eq!(dst.bucket_count(), m2.buckets.len());
        assert!(dst.iter().eq(m2.order().iter()), "rebuild, n={n}");
    }
}
