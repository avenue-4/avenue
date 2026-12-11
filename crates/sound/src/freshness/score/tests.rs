use super::*;

const SCORE: &[u8] = b"version 7\r\n#\tvol\tpri\r\n\t714\t0\t2\t4\t2\t3\t218\t2\t2\t16\t2\t0\t0\t0\r\n#\tcells\r\n\
\t1024\t0\t512\t512\t0\t0\t0\t0\t0\t8\t0\t0\t13\t5\t8\t0\t1\t0\tam_a_bec82bdc.xa\r\n\
\t565\t1\t500\t510\t1\t10\t20\t30\t1\t9\t1\t2\t1\t-1\t3\t1\t2\t1\tam_b_dec82bdd.xa\t(0,1)\t(2,0)\r\n\
\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\tNONE\r\n\
\t875\t1\t512\t512\t0\t0\t0\t0\t0\t8\t0\t0\t9\t8\t10\t0\t0\tam_c_1ee77135.xa\t(3,1)\r\n\
\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\tnone\r\n\
\t2\t0\t512\t512\t0\t0\t0\t0\t0\t8\t0\t0\t20\t0\t0\t0\t0\t0\tlast_00000001.xa\r\n";

#[test]
fn an_oversized_grid_stops_at_the_array_end() {
    // rows = -2147483649 is stored as 2147483647: the original stores
    // past its 64x64 array and crashes; here parsing stops there.
    let text = b"version 7\n#\n\t714\t0\t2\t4\t-2147483649\t64\t218\t2\t2\t16\t2\t0\t0\t0\n#\n";
    let s = FreshScore::new();
    assert!(s.load_score_data(text));
    let h = s.header();
    assert_eq!((h.rows, h.cols), (64, 64));
    let wide = b"version 7\n#\n\t714\t0\t2\t4\t3\t5000\t218\t2\t2\t16\t2\t0\t0\t0\n#\n";
    let s = FreshScore::new();
    assert!(s.load_score_data(wide));
    let h = s.header();
    assert_eq!((h.rows, h.cols), (1, 4096));
}

#[test]
fn parses_header_and_cells() {
    let s = FreshScore::new();
    assert!(s.load_score_data(SCORE));
    let h = s.header();
    assert_eq!((h.volume, h.pri, h.min_cells, h.max_cells, h.rows, h.cols), (714, 0, 2, 4, 2, 3));
    assert_eq!(
        (h.tempo, h.beats_per_bar, h.sel_x, h.sel_y, h.quan_x, h.quan_y, h.dif_x, h.dif_y),
        (218, 2, 2, 16, 2, 0, 0, 0)
    );
    let a = s.get_cell(0, 0, 0).unwrap();
    assert_eq!(a.get_filename(), b"am_a_bec82bdc.xa");
    assert_eq!(
        (a.get_volume(), a.get_probability(), a.get_rand_pitch_shift_low(), a.get_rand_pitch_shift_high()),
        (1024, 13, 5, 8)
    );
    assert_eq!(a.get_group_id(), 1);
    let b = s.get_cell(0, 1, 0).unwrap();
    assert_eq!(
        (b.get_volume(), b.get_vol_is_random(), b.get_pan_x(), b.get_pan_z(), b.get_pan_is_random()),
        (565, true, 500, 510, true)
    );
    assert_eq!(
        (b.get_fade_in_time(), b.get_fade_out_time(), b.get_start_delay(), b.get_delay_is_random()),
        (10, 20, 30, true)
    );
    assert_eq!((b.get_loop_length(), b.get_sample_looped(), b.get_quantize(), b.get_probability()), (9, true, 2, 1));
    assert_eq!(
        (
            b.get_rand_pitch_shift_low(),
            b.get_rand_pitch_shift_high(),
            b.get_use_fast_timer(),
            b.get_group_id(),
            b.get_stereo_sample()
        ),
        (-1, 3, true, 2, true)
    );
    assert_eq!(b.exclusions(), [CellPoint { x: 0, y: 1 }, CellPoint { x: 2, y: 0 }]);
    assert!(s.get_cell(0, 2, 0).is_none(), "NONE");
    // 17 ints: the 18th %d fails, %s is never reached: empty name, the
    // stereo temporary keeps the previous cell's value (0 from NONE).
    let c = s.get_cell(1, 0, 0).unwrap();
    assert_eq!(c.get_filename(), b"");
    assert_eq!((c.get_probability(), c.get_rand_pitch_shift_low(), c.get_rand_pitch_shift_high()), (9, 8, 10));
    assert!(!c.get_stereo_sample());
    assert_eq!(c.exclusions(), [CellPoint { x: 3, y: 1 }]);
    assert!(s.get_cell(1, 1, 0).is_none(), "lower-case none is NONE too");
    assert_eq!(s.get_cell(1, 2, 0).unwrap().get_filename(), b"last_00000001.xa");
    assert_eq!(s.num_cells(), 4);
}

#[test]
fn version_5_and_6_read_17_ints_and_others_nothing() {
    let v6_data = b"version 6\n#\n\t1000\t0\t1\t2\t1\t1\t60\t4\t1\t1\t1\t1\t0\t0\n#\n\t900\t0\t512\t512\t0\t0\t0\t0\t0\t8\t1\t0\t5\t0\t0\t0\t3\tsix_12345678.xa\n";
    let s = FreshScore::new();
    assert!(s.load_score_data(v6_data));
    let c = s.get_cell(0, 0, 0).unwrap();
    assert_eq!((c.get_volume(), c.get_group_id(), c.get_stereo_sample()), (900, 3, false));
    assert_eq!(c.get_filename(), b"six_12345678.xa");
    let s = FreshScore::new();
    s.parse_score(b"version 8\n#\n\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\t1\n");
    assert_eq!(s.header(), ScoreHeader::default());
    s.parse_score(b"Version 7\n");
    assert_eq!(s.header(), ScoreHeader::default());
    assert!(!FreshScore::new().load_score_data(b""));
}

#[test]
fn grid_is_flat_64_wide() {
    assert_eq!(grid_index(1, 2), Some(66));
    assert_eq!(grid_index(0, 65), Some(65), "column 65 aliases row 1 column 1, as in the original");
    assert_eq!(grid_index(64, 0), None);
    assert_eq!(grid_index(-1, 0), None);
}
