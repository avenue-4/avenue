//! Adversarial Freshness scores: degenerate and oversized headers, unknown versions, missing and
//! NONE cell lines, and the flat 64 x 64 grid indexing of `GetCell`.

use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use sound::freshness::score::{GRID, grid_index};
use sound::freshness::{FreshCell, FreshScore, ScoreHeader};

/// A version 7 score: the 14 header ints (volume pri min max rows cols tempo bpb selX selY quanX
/// quanY difX difY), then one cell line per entry.
fn score_text(header: [i32; 14], cells: &[&str]) -> Vec<u8> {
    let mut s = String::from("version 7\r\n#\theader\r\n");
    for v in header {
        s.push('\t');
        s.push_str(&v.to_string());
    }
    s.push_str("\r\n#\tcells\r\n");
    for c in cells {
        s.push('\t');
        s.push_str(&c.split_whitespace().collect::<Vec<_>>().join("\t"));
        s.push_str("\r\n");
    }
    s.into_bytes()
}

fn header(rows: i32, cols: i32) -> [i32; 14] {
    [1024, 0, 0, 4, rows, cols, 120, 8, 2, 2, 1, 1, 0, 0]
}

/// A wide-format cell line playing `name`.
fn cell(name: &str) -> String {
    format!("100 0 512 512 0 0 0 0 0 8 0 0 100 0 0 0 0 0 {name}")
}

/// The grid's row count as a header value.
fn grid_rows() -> i32 {
    i32::try_from(GRID).unwrap()
}

/// Parses `text` on a bounded thread and returns the header and the number of cells inside it.
fn parse(text: Vec<u8>) -> (ScoreHeader, usize) {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let s = FreshScore::new();
        assert!(s.load_score_data(&text));
        let _ = tx.send((s.header(), s.num_cells()));
    });
    rx.recv_timeout(Duration::from_secs(10)).expect("parsing did not return within 10 s")
}

/// With no columns the cell loop never reaches the slot past the grid, so a huge row count used
/// to survive and every rows x cols loop (the parser's, the player's on each beat) spun through
/// about 2^31 empty rows. Rows past the grid are dropped as they are when columns exist.
#[test]
fn a_huge_row_count_without_columns_is_cut_to_the_grid() {
    for cols in [0, -5, i32::MIN] {
        let (h, n) = parse(score_text(header(i32::MAX, cols), &[]));
        assert_eq!((h.rows, h.cols, n), (grid_rows(), cols, 0), "cols {cols}");
    }
    // With columns the same header was already cut at the first row past the grid.
    let (h, n) = parse(score_text(header(i32::MAX, 1), &[]));
    assert_eq!((h.rows, h.cols, n), (grid_rows(), 1, GRID));
}

/// Empty or negative grids store nothing and keep the header as written (a small row count with
/// no columns is harmless and is not touched).
#[test]
fn degenerate_dimensions_store_nothing() {
    for (rows, cols) in [(0, 7), (-3, 4), (4, 0), (64, -1), (i32::MIN, i32::MAX)] {
        let (h, n) = parse(score_text(header(rows, cols), &[&cell("a.wav")]));
        assert_eq!((h.rows, h.cols, n), (rows, cols, 0), "{rows} x {cols}");
    }
}

/// A grid larger than 64 x 64 is cut where the first cell would fall outside the 4096 slots: at
/// row 64, or to one row of 4096 when row 0 already overflows.
#[test]
fn an_oversized_grid_shrinks_to_what_was_stored() {
    let (h, n) = parse(score_text(header(100, 64), &[]));
    assert_eq!((h.rows, h.cols, n), (64, 64, 4096));
    let (h, _) = parse(score_text(header(3, 5000), &[]));
    assert_eq!((h.rows, h.cols), (1, 4096));
}

/// Cell lines past the end of the text read as unnamed cells (the name buffer stays empty, which
/// is not "NONE"); NONE in any case is an empty slot, a name merely starting with it is not.
#[test]
fn missing_and_none_cell_lines() {
    let s = FreshScore::new();
    let none = ["NONE", "none", "NoNe", "NONE.wav"].map(cell);
    let lines: Vec<&str> = none.iter().map(String::as_str).collect();
    assert!(s.load_score_data(&score_text(header(2, 3), &lines)));
    let names: Vec<Option<String>> = (0..6).map(|i| s.get_cell(i / 3, i % 3, 0).map(|c| c.filename_lossy())).collect();
    assert_eq!(names, vec![None, None, None, Some("NONE.wav".to_string()), Some(String::new()), Some(String::new())]);
}

/// Only versions 5, 6 and 7 are parsed, and only after a leading "version"; anything else leaves
/// the default header. An empty buffer is refused.
#[test]
fn unknown_versions_parse_nothing() {
    let body = String::from_utf8(score_text(header(1, 1), &[&cell("a.wav")])).unwrap();
    let body = body.strip_prefix("version 7").unwrap();
    for v in ["version 8", "version 4", "version 0", "Version 7", " version 7", "versio 7", "version -1"] {
        let s = FreshScore::new();
        assert!(s.load_score_data(format!("{v}{body}").as_bytes()), "{v}");
        assert_eq!(s.header(), ScoreHeader::default(), "{v}");
        assert!(s.get_cell(0, 0, 0).is_none(), "{v}");
    }
    for v in ["version 5", "version 6", "version 7"] {
        let s = FreshScore::new();
        assert!(s.load_score_data(format!("{v}{body}").as_bytes()));
        assert_eq!((s.header().rows, s.header().cols), (1, 1), "{v}");
    }
    assert!(!FreshScore::new().load_score_data(&[]));
}

/// The grid is one flat array of 4096 slots with a row stride of 64.
#[test]
fn grid_index_is_flat_and_bounded() {
    assert_eq!(grid_index(0, 0), Some(0));
    assert_eq!(grid_index(63, 63), Some(4095));
    assert_eq!(grid_index(1, -1), Some(63));
    assert_eq!(grid_index(-1, 64), Some(0));
    assert_eq!(grid_index(0, 64), Some(64));
    assert_eq!(grid_index(64, 0), None);
    assert_eq!(grid_index(0, -1), None);
    assert_eq!(grid_index(0, 4096), None);
    assert_eq!(grid_index(i64::MAX, i64::MAX), None);
    assert_eq!(grid_index(i64::MIN, 0), Some(0), "the stride multiplication wraps");
}

/// Cells outside the slots are ignored; a column past 63 lands in the next row's slots.
#[test]
fn cells_outside_the_grid() {
    let s = FreshScore::new();
    let c = FreshCell::new();
    s.set_cell(64, 0, Some(c.clone()));
    s.set_cell(u32::MAX, u32::MAX, Some(c.clone()));
    assert!((0..64).all(|r| (0..64).all(|col| s.get_cell(r, col, 0).is_none())));
    assert!(s.get_cell(u32::MAX, 0, 0).is_none());
    s.set_cell(0, 64, Some(c.clone()));
    assert!(Rc::ptr_eq(&s.get_cell(1, 0, 0).unwrap(), &c));
    s.set_cell(1, 0, None);
    assert!(s.get_cell(0, 64, 0).is_none());
}
