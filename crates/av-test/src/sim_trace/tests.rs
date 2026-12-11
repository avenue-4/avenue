use super::*;

/// The `IsLotSuitable` lines of one pass of the original's recording: (lot x, z, remember, outcome), all 1x3.
fn gl(calls: &[(i32, i32, i32, i32)]) -> String {
    let mut out = String::new();
    for (x, z, r, o) in calls {
        let _ = writeln!(out, "GL lot={x},{z} size=1,3 remember={r} outcome={o}");
    }
    out
}

/// Behaviour: the growth trace's raw lines become the recording's text: a month header before the first pass of
/// each month, `(date)` after the day number of `GROW+`, `GROW-` and `GS` lines, each run of `IsLotSuitable` calls
/// on one `GL r=<remember>` line (`x,z/w,d=outcome`, `*n` for n equal calls in a row), `GC`/`GO`/`GP`/`GB` lines as
/// they are, and nothing from the first pass after the last day.
/// Why: the original's recording (scenarios/evidence/original-growth/sim_d4_mixed.steady.months1-3.txt) was written
/// that way from the original's raw probe lines; these raw lines are the original's own (its second pass on
/// 2000-01-19, the first pass of month 2, and the first scoring on 2000-01-20), the expected text the recording's.
#[test]
fn growth_lines_become_the_recordings_text() {
    let lap: Vec<(i32, i32, i32, i32)> =
        [(12, 31), (12, 29), (13, 31), (13, 29), (14, 31), (14, 29), (15, 31), (15, 29)]
            .map(|(x, z)| (x, z, 1, 21))
            .into();
    let raw = format!(
        "GROW+ d=2451563 tract=3,7 stage=1 purpose=1\n{}{}GROW- d=2451563 ret=0 any=1 construction=1,0,1,1\n\
         GROW+ d=2451564 tract=2,7 stage=1 purpose=6\n\
         GS d=2451564 candidates=2\n\
         GC 0 kind=2 x=10 z=28 size=1,1 face=1 lots=0 cap=0 cap4=0 stage=0 wealth=0 score=-1 rect=10,28,10,28\n\
         GC 1 kind=3 x=10 z=30 size=3,3 face=1 lots=9 cap=0 cap4=0 stage=0 wealth=0 score=77 rect=8,28,10,30\n\
         GO sorted 0 1\n\
         GP cand=0 ret=0 cfg=00000000 type=00000000 kind=2 x=10 z=28 size=1,1 face=1 lots=0 cap=0 cap4=0 stage=0 wealth=0 score=-1 rect=10,28,10,28\n\
         GB cand=0 ret=0 type=00000000\n\
         GROW- d=2451564 ret=9 any=1 construction=8,0,2,6\n\
         GROW+ d=2451585 tract=3,9 stage=1 purpose=1\n{}GROW- d=2451585 ret=0 any=1 construction=1,0,2,1\n\
         GROW+ d=2451645 tract=3,9 stage=1 purpose=1\nGROW- d=2451645 ret=0 any=1 construction=1,0,2,1\n",
        gl(&lap),
        gl(&lap),
        gl(&[(12, 38, 1, 21), (12, 36, 1, 21), (12, 38, 1, 21), (12, 38, 1, 21), (12, 38, 1, 21), (8, 28, 0, 27)])
    );
    let lap_text =
        "12,31/1,3=21 12,29/1,3=21 13,31/1,3=21 13,29/1,3=21 14,31/1,3=21 14,29/1,3=21 15,31/1,3=21 15,29/1,3=21";
    let want = [
        "== m01 (snapshots 2000-01-05 .. 2000-02-10)".to_string(),
        "GROW+ d=2451563(2000-01-19) tract=3,7 stage=1 purpose=1".to_string(),
        format!("GL r=1 {lap_text} {lap_text}"),
        "GROW- d=2451563(2000-01-19) ret=0 any=1 construction=1,0,1,1".to_string(),
        "GROW+ d=2451564(2000-01-20) tract=2,7 stage=1 purpose=6".to_string(),
        "GS d=2451564(2000-01-20) candidates=2".to_string(),
        "GC 0 kind=2 x=10 z=28 size=1,1 face=1 lots=0 cap=0 cap4=0 stage=0 wealth=0 score=-1 rect=10,28,10,28".to_string(),
        "GC 1 kind=3 x=10 z=30 size=3,3 face=1 lots=9 cap=0 cap4=0 stage=0 wealth=0 score=77 rect=8,28,10,30".to_string(),
        "GO sorted 0 1".to_string(),
        "GP cand=0 ret=0 cfg=00000000 type=00000000 kind=2 x=10 z=28 size=1,1 face=1 lots=0 cap=0 cap4=0 stage=0 wealth=0 score=-1 rect=10,28,10,28".to_string(),
        "GB cand=0 ret=0 type=00000000".to_string(),
        "GROW- d=2451564(2000-01-20) ret=9 any=1 construction=8,0,2,6".to_string(),
        "== m02 (snapshots 2000-02-10 .. 2000-03-10)".to_string(),
        "GROW+ d=2451585(2000-02-10) tract=3,9 stage=1 purpose=1".to_string(),
        "GL r=1 12,38/1,3=21 12,36/1,3=21 12,38/1,3=21*3".to_string(),
        "GL r=0 8,28/1,3=27".to_string(),
        "GROW- d=2451585(2000-02-10) ret=0 any=1 construction=1,0,2,1".to_string(),
    ];
    assert_eq!(evidence_lines(Kind::Growth, &raw, 2_451_644), want);
}

/// Behaviour: the residential trace keeps the `R` lines, puts `(date)` after their day number and a month header
/// before each month's first line (`after` past the last snapshot), and stops at the first line after the last day.
/// Why: the original's recording (scenarios/evidence/original-residential/sim_d4_mixed.steady.months1-4.txt) was
/// written that way from these raw lines of the original's run (its first coverage pass on 2000-01-14 and its last
/// population change on 2000-05-10).
#[test]
fn residential_lines_become_the_recordings_text() {
    let raw = "RC d=2451558 school=1 idx=1 total=0 grid=16x16 nonzero=0\n\
               GROW+ d=2451558 tract=3,7 stage=1 purpose=1\n\
               RS d=2451559 occ=321.950,190.050 radius=384 cap=500 div=500 tracts=101 served=0\n\
               RP d=2451675 x=3 z=10 pop=0,0,0>3,2,0 eq=0,0,0>20,40,0 hq=0,0,0>20,40,0 age=0>27\n";
    let want = [
        "== m01 (snapshots 2000-01-05 .. 2000-02-10)",
        "RC d=2451558(2000-01-14) school=1 idx=1 total=0 grid=16x16 nonzero=0",
        "RS d=2451559(2000-01-15) occ=321.950,190.050 radius=384 cap=500 div=500 tracts=101 served=0",
        "== after (snapshots 2000-05-10 .. )",
        "RP d=2451675(2000-05-10) x=3 z=10 pop=0,0,0>3,2,0 eq=0,0,0>20,40,0 hq=0,0,0>20,40,0 age=0>27",
    ];
    assert_eq!(evidence_lines(Kind::Residential, raw, 0), want);
    assert_eq!(evidence_lines(Kind::Residential, raw, 2_451_644), want[..3]);
}

/// Behaviour: day numbers turn into civil dates, leap day included.
/// Why: the recordings print each day number with its date (day 2451545 is 2000-01-01).
#[test]
fn day_numbers_turn_into_dates() {
    assert_eq!(iso_date(2_451_545), "2000-01-01");
    assert_eq!(iso_date(2_451_563), "2000-01-19");
    assert_eq!(iso_date(2_451_603), "2000-02-28");
    assert_eq!(iso_date(2_451_604), "2000-02-29");
    assert_eq!(iso_date(2_451_605), "2000-03-01");
    assert_eq!(iso_date(2_451_675), "2000-05-10");
    assert_eq!(iso_date(2_451_910), "2000-12-31");
    assert_eq!(iso_date(2_451_911), "2001-01-01");
}

/// Behaviour: the comparison skips the recording's `#` lines, counts equal lines, and on the first different line
/// names the line, the pass it is in, the first different word and how many `IsLotSuitable` calls of the run came
/// before it; a shorter run names the first line the other side has more.
/// Why: the gate has to say where the port's decisions leave the original's (date, tract, call) without a diff tool.
#[test]
fn comparison_names_the_first_difference() {
    let original = "# header\n== m01 (snapshots 2000-01-05 .. 2000-02-10)\nGROW+ d=2451563(2000-01-19) tract=3,7 stage=1 purpose=1\n\
                    GL r=1 12,31/1,3=21*3 12,29/1,3=21\nGROW- d=2451563(2000-01-19) ret=0 any=1 construction=1,0,1,1\n";
    let same: Vec<String> = original.lines().skip(1).map(str::to_string).collect();
    assert_eq!(compare_with_original(&same, original), Ok(4));

    let mut port = same.clone();
    port[2] = "GL r=1 12,31/1,3=21*3 12,29/1,3=27".to_string();
    let e = compare_with_original(&port, original).unwrap_err();
    assert!(e.starts_with("line 3 of 4 (in `GROW+ d=2451563(2000-01-19) tract=3,7"), "{e}");
    assert!(
        e.contains("word 3 (after 3 IsLotSuitable calls of this run): port `12,29/1,3=27`, original `12,29/1,3=21`"),
        "{e}"
    );

    let e = compare_with_original(&same[..3], original).unwrap_err();
    assert!(e.contains("the port wrote 3 lines, the original 4"), "{e}");
    assert!(e.contains("original `GROW- d=2451563"), "{e}");
}

/// Behaviour: the grid hash of an untouched 16x16 float map is 51d88627df287325.
/// Why: the original's recording prints that hash for the EQ maps of its first school grade on 2000-01-15
/// (`RG ... maps=51d88627df287325,...`): FNV-1a 64 over the little-endian bytes of the rows, row after row.
#[test]
fn grid_hash_of_an_empty_map_is_the_recordings() {
    let rows: Vec<Vec<std::cell::Cell<f32>>> =
        (0..16).map(|_| (0..16).map(|_| std::cell::Cell::new(0.0)).collect()).collect();
    assert_eq!(rows_fnv(&rows), 0x51d8_8627_df28_7325);
}

/// Behaviour: a candidate prints as the recording's `GC` lines do (`%.9g` score, rect x1,y1,x2,y2).
/// Why: the original's first scoring on 2000-01-20 lists `GC 0 kind=2 x=10 z=28 size=1,1 face=1 lots=0 cap=0
/// cap4=0 stage=0 wealth=0 score=-1 rect=10,28,10,28`.
#[test]
fn candidate_prints_as_the_recording() {
    let c = CandidateLot {
        kind: 2,
        x: 10,
        z: 28,
        size_x: 1,
        size_z: 1,
        facing: 1,
        capacity: 0,
        state4_capacity: 0,
        score: -1.0,
        rect: av_iface::GridRect { x1: 10, y1: 28, x2: 10, y2: 28 },
        ..CandidateLot::default()
    };
    assert_eq!(
        candidate(&c),
        "kind=2 x=10 z=28 size=1,1 face=1 lots=0 cap=0 cap4=0 stage=0 wealth=0 score=-1 rect=10,28,10,28"
    );
}
