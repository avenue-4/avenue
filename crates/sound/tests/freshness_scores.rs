//! Every Freshness score shipped in Sound.dat (records of type 0x2026960B
//! whose text starts with "version"): parsed with `cFreshScore::ParseScore`,
//! summarised, and every file name resolved to a sound id the way
//! `cFreshCellPlayer::Start` does, checked against the sound records.

use std::collections::{BTreeMap, BTreeSet};

use framework::cast::*;
use persist::PersistResourceManager;
use sound::freshness::cell_player::{filename_has_guid, resolve_sound_id};
use sound::freshness::{FreshPlayer, FreshScore};
use sound::{com, ids, testdata};

struct Loaded {
    mgr: PersistResourceManager,
    scores: Vec<(persist::ResourceKey, Vec<u8>)>,
    sound_ids: BTreeSet<u32>,
}

fn load() -> Option<Loaded> {
    let dat = testdata::game_file("Sound.dat").or_else(|| testdata::skip("Sound.dat"))?;
    let mut mgr = PersistResourceManager::new();
    mgr.load_archive_from_path(&dat).unwrap();
    let keys: Vec<_> = mgr.keys_by_type(ids::TYPE_SOUND).copied().collect();
    let mut scores = Vec::new();
    let mut sound_ids = BTreeSet::new();
    for k in keys {
        sound_ids.insert(k.instance_id);
        let data = mgr.get_resource(&k).unwrap();
        if data.starts_with(b"version") {
            scores.push((k, data));
        }
    }
    scores.sort_by_key(|(k, _)| (k.group_id, k.instance_id));
    Some(Loaded { mgr, scores, sound_ids })
}

#[test]
fn parse_all_shipped_scores() {
    let Some(l) = load() else { return };
    assert_eq!(l.scores.len(), 71, "Freshness score records in Sound.dat");

    let mut names: BTreeMap<Vec<u8>, u32> = BTreeMap::new();
    let mut malformed = Vec::new();
    let mut total_cells = 0;
    let mut never_in_area = Vec::new();
    com::reset_thread_registries();
    println!("group    instance  rows x cols tempo bpb  sel(x,y) min max pri  cells none empty  in-area(x,y)");
    for (k, data) in &l.scores {
        let s = FreshScore::new();
        assert!(s.load_score_data(data));
        let h = s.header();
        assert!(h.rows > 0 && h.cols > 0 && h.rows <= 64 && h.cols <= 64);
        assert!(h.tempo > 0 && h.beats_per_bar > 0);
        let mut cells = 0;
        let mut empty = 0;
        for r in 0..h.rows.cast_unsigned() {
            for c in 0..h.cols.cast_unsigned() {
                if let Some(cell) = s.get_cell(r, c, 0) {
                    cells += 1;
                    let n = cell.get_filename();
                    if n.is_empty() {
                        empty += 1;
                        malformed.push((k.instance_id, r, c));
                    } else {
                        names.insert(n, k.instance_id);
                    }
                    assert!((0..=20).contains(&cell.get_probability()));
                }
            }
        }
        total_cells += cells;
        let none = (h.rows * h.cols).wrap::<usize>() - cells;
        // The selection area Play() gives (the game never moves it).
        let p = FreshPlayer::new();
        p.init_score(s.clone(), "");
        p.play();
        let in_area = (0..h.rows)
            .flat_map(|r| (0..h.cols).map(move |c| (r, c)))
            .filter(|&(r, c)| {
                s.get_cell(r.cast_unsigned(), c.cast_unsigned(), 0).is_some() && p.cell_is_in_selection_area(r, c)
            })
            .count();
        if in_area == 0 {
            never_in_area.push(k.instance_id);
        }
        println!(
            "{:08x} {:08x}  {:>3} x {:<3}  {:>4} {:>3}  ({:>2},{:>2})  {:>3} {:>3} {:>3}  {:>5} {:>4} {:>5}  {:>3} ({},{})",
            k.group_id,
            k.instance_id,
            h.rows,
            h.cols,
            h.tempo,
            h.beats_per_bar,
            h.sel_x,
            h.sel_y,
            h.min_cells,
            h.max_cells,
            h.pri,
            cells,
            none,
            empty,
            in_area,
            p.get_x_pos(),
            p.get_y_pos()
        );
        p.shutdown();
        // pri is 0 everywhere: GetCellToSubtract never runs in the game.
        assert_eq!(h.pri, 0);
    }
    println!("{} scores, {} cells, {} distinct file names", l.scores.len(), total_cells, names.len());

    // Malformed lines: one score has 11 cells with 17 ints in a version 7
    // file, so the original reads no file name for them.
    let bad: BTreeSet<u32> = malformed.iter().map(|m| m.0).collect();
    println!("cells with an empty name (17-int lines): {malformed:x?}");
    assert_eq!(malformed.len(), 11);
    assert_eq!(bad.into_iter().collect::<Vec<_>>(), [0x6B96_7359]);

    // The farm scores (SelX = 0, sounds only in column 1) never have a cell
    // inside the selection area Play() leaves them with.
    println!("scores with no cell in the initial selection area: {never_in_area:08x?}");
    assert_eq!(never_in_area.len(), 3);

    // Every non-empty name carries a GUID that is a sound record.
    let mut missing = Vec::new();
    for n in names.keys() {
        assert!(filename_has_guid(n), "{}", String::from_utf8_lossy(n));
        let id = resolve_sound_id(n);
        if !l.sound_ids.contains(&id) {
            missing.push((String::from_utf8_lossy(n).into_owned(), id));
        }
    }
    assert!(missing.is_empty(), "names whose sound is not in Sound.dat: {missing:x?}");
    // 526 distinct names (one GUID each); the names on the 11 malformed
    // lines are not read but also appear in the two sibling scores.
    assert_eq!(names.len(), 526);
    // The empty names resolve to CRC24("") | 0xFF000000, which is no sound:
    // those cells can be chosen but their Start always fails.
    let empty_id = resolve_sound_id(b"");
    println!("empty name -> sound id {empty_id:08x}");
    assert!(!l.sound_ids.contains(&empty_id));
    drop(l.mgr);
}
