use super::*;

/// B0334: the original itself does not keep the prop count or the watered-building count
/// across a save and reload (`scenarios/diff/reload_props.lua` on the original, the mayor's
/// month-12 city: occupants a823821e 4851 -> 4833, total 7504 -> 7487, sim plumbing
/// watered 333 -> 0), so the invariant compares those only by presence; every other field
/// of the plumbing record, and the other occupant types, still count.
#[test]
fn save_reload_ignores_what_the_original_changes_on_reload() {
    let a = "month 12\noccupants a823821e 4851\noccupants total 7504\noccupants 278128a0 120\n\
                 sim plumbing capacity=19997 consumed=1936 demand=1978 pipes=347 watered=333 unwatered=0\nend\n";
    let b = "month 12\noccupants a823821e 4833\noccupants total 7487\noccupants 278128a0 120\n\
                 sim plumbing capacity=19997 consumed=1936 demand=1978 pipes=347 watered=0 unwatered=0\nend\n";
    let (mut ba, mut bb) = (parse_dump(a), parse_dump(b));
    normalize_reload(&mut ba);
    normalize_reload(&mut bb);
    assert_eq!(check_same(&ba[0], &bb[0]), Ok(()));
    // A building occupant lost, or the plumbing capacity changed, still fails.
    let c = b.replace("278128a0 120", "278128a0 119");
    let d = b.replace("capacity=19997", "capacity=20000");
    for other in [c, d] {
        let mut bo = parse_dump(&other);
        normalize_reload(&mut bo);
        assert!(check_same(&ba[0], &bo[0]).is_err(), "{other}");
    }
}

/// B0495: the original's own save, quit and load of the big city (scenarios/evidence/original-reload/srs_big.A_vs_B.diff)
/// changes only `active=` in the demand rows that differ (for example 124.492188 -> 124.459625). So the invariant
/// leaves `active=` free and compares the supply and demand of a row the region does not feed (local row 0x1010)
/// exactly.
#[test]
fn save_reload_keeps_demand_and_supply_exact_but_not_the_active_demand() {
    let a = "month 1\ndemand 00001010 supply=16715 demand=16490.1504 active=124.492188\nend\n";
    let moved = a.replace("active=124.492188", "active=124.459625");
    let (mut ba, mut bb) = (parse_dump(a), parse_dump(&moved));
    normalize_reload(&mut ba);
    normalize_reload(&mut bb);
    assert_eq!(check_same(&ba[0], &bb[0]), Ok(()));
    for other in [a.replace("supply=16715", "supply=16714"), a.replace("demand=16490.1504", "demand=16490.2")] {
        let mut bo = parse_dump(&other);
        normalize_reload(&mut bo);
        assert!(check_same(&ba[0], &bo[0]).is_err(), "{other}");
    }
}

/// Behaviour: only the region-fed field of a regional demand row may come back with another value (here the
/// `demand=` of 0x12000); its other field and a `demand=` the region does not feed (0x21011) still count.
/// The rows and fields the region feeds are covered in `tests_regional.rs`.
/// Why: the original's demand simulator calls `ResetRegionalDemands(1)` right after reading a save,
/// so the region-fed fields are recomputed from the neighbour cities on every load.
#[test]
fn save_reload_leaves_the_regional_demand_value_free() {
    let a = "month 1\ndemand 00012000 supply=0 demand=14729.9062 active=1\n\
             demand 00021011 supply=16715 demand=16490.1504 active=1\nend\n";
    let b = a.replace("demand=14729.9062", "demand=14729");
    let (mut ba, mut bb) = (parse_dump(a), parse_dump(&b));
    normalize_reload(&mut ba);
    normalize_reload(&mut bb);
    assert_eq!(check_same(&ba[0], &bb[0]), Ok(()));
    for other in [b.replace("supply=0", "supply=1"), b.replace("demand=16490.1504", "demand=16490")] {
        let mut bo = parse_dump(&other);
        normalize_reload(&mut bo);
        assert!(check_same(&ba[0], &bo[0]).is_err(), "{other}");
    }
}

/// Pedestrians are view automata: the reloaded city runs unpaused until its view is up and more of
/// them walk in around a close camera (the big city saved zoomed in: 125 -> 140), so their count
/// is compared by presence only. The vehicles and every other occupant type still count.
#[test]
fn save_reload_ignores_the_pedestrian_count() {
    let a = "month 1\noccupants 496e5783 125\noccupants c7cc75f1 12\noccupants total 9000\nend\n";
    let b = "month 1\noccupants 496e5783 140\noccupants c7cc75f1 12\noccupants total 9015\nend\n";
    let (mut ba, mut bb) = (parse_dump(a), parse_dump(b));
    normalize_reload(&mut ba);
    normalize_reload(&mut bb);
    assert_eq!(check_same(&ba[0], &bb[0]), Ok(()));
    let mut bo = parse_dump(&b.replace("c7cc75f1 12", "c7cc75f1 13"));
    normalize_reload(&mut bo);
    assert!(check_same(&ba[0], &bo[0]).is_err());
}

/// The save and reload comparison of dump `a` (before the save) and dump `b` (after the reload),
/// with community fix B0602 (`advices_kept`) on or off.
fn reload_check(a: &str, b: &str, advices_kept: bool) -> Result<(), String> {
    let (mut ba, mut bb) = (parse_dump(a), parse_dump(b));
    normalize_reload_pair(&mut ba, &mut bb, advices_kept);
    check_same(&ba[0], &bb[0])
}

/// Behaviour: with community fix B0602 off, an advice active before the save may be gone after
/// the reload, and the reload may hold advices that were not active before; an advice that comes
/// back keeps its priority, and the mayor rating, the rewards' presence and the histories next to
/// them still count. With the fix on, every saved advice must come back (extra ones are allowed).
/// Why: the original's load clears the advisors' active advices: the advisor's init empties the
/// active map that its read of the save just filled (B0455); the fix keeps them (B0602). The
/// loaded city's new advisor system runs every advisor's month pass as the city starts, which
/// raises a fresh set of advices.
#[test]
fn save_reload_lets_the_load_drop_advices_only_with_the_fix_off() {
    let a = "month 2\ndate 2000-03-01 day=2451605\nmayor rating=12 max=40 min=-20\n\
             advice 00000015 8a5e13df priority=20\nadvice 00000017 0a5a6ae9 priority=45\n\
             reward 4a5e8ef6 state=1\nhistory aa662693 count=3 day=2451604 value=88\nend\n";
    let b = a.replace("advice 00000017 0a5a6ae9 priority=45\n", "");
    assert_eq!(reload_check(a, &b, false), Ok(()));
    assert_eq!(reload_check(a, a, true), Ok(()));
    assert!(reload_check(a, &b, true).is_err(), "the fix keeps the advices");
    for other in [
        b.replace("rating=12", "rating=11"),
        b.replace("reward 4a5e8ef6 state=1\n", ""),
        b.replace("value=88", "value=87"),
        b.replace("priority=20", "priority=21"),
    ] {
        assert!(reload_check(a, &other, false).is_err(), "{other}");
    }
    let extra = b.replace("reward ", "advice 00000017 aa355e8d priority=45\nreward ");
    assert_eq!(reload_check(a, &extra, false), Ok(()), "an advice raised by the start pass");
    let kept_plus_extra = a.replace("reward ", "advice 00000017 aa355e8d priority=45\nreward ");
    assert_eq!(reload_check(a, &kept_plus_extra, true), Ok(()), "the start pass adds to the kept set");
    assert!(reload_check(a, &extra, true).is_err(), "the fix keeps the saved advice that is missing");
}

/// Behaviour: a history may come back from a save and reload unchanged, or with one more record
/// at the save day, its last value unchanged; a lost record, a record at another day, a changed
/// value or one record too many still count, as does the histories' set.
/// Why: as a loaded city starts, the safety advisor's variable update (`update_variables`
/// records the crime history) and the demand simulator's census (`DoIdle` state 2 records its
/// supply and job histories) each store a value at the current day, and
/// `HistoryWarehouse::Store` appends a record when that day is later than the last one's;
/// the dump after the reload may be taken before that store.
#[test]
fn save_reload_lets_a_history_gain_the_load_days_record() {
    let a = "month 0\ndate 2003-01-30 day=2452655\nhistory aa662693 count=37 day=2452637 value=0\n\
             history 2a5e1f00 count=36 day=2452643 value=17000\nend\n";
    let b = "month 0\ndate 2003-01-30 day=2452655\nhistory aa662693 count=38 day=2452655 value=0\n\
             history 2a5e1f00 count=37 day=2452655 value=17000\nend\n";
    assert_eq!(reload_check(a, b, false), Ok(()));
    // The census may not have recorded yet, so a history comes back as it was before the save.
    let unchanged = b.replace("count=37 day=2452655", "count=36 day=2452643");
    assert_eq!(reload_check(a, &unchanged, false), Ok(()));
    let lost = "month 0\ndate 2003-01-30 day=2452655\nhistory aa662693 count=38 day=2452655 value=0\nend\n";
    for other in [
        b.replace("value=17000", "value=16999"),
        lost.to_string(),
        b.replace("count=37 day=2452655", "count=37 day=2452654"),
        b.replace("count=37 day=2452655", "count=38 day=2452655"),
    ] {
        assert!(reload_check(a, &other, false).is_err(), "{other}");
    }
}

/// Behaviour (B0629): the dumps of `regress/sys_06` and `regress/edge_15` around their save and
/// reload compare equal: the nine histories that gain a record at the save day (count + 1, last
/// day 2451582 -> 2451585), the commodity histories' save-day value recomputed, and the advices
/// the load dropped (fix B0602 off). A history that loses a record, or a changed value in a record
/// older than the save day, still fails.
/// Why: the original's own save and reload of Fulham paused at a month end
/// (`scenarios/evidence/original-hist/`, two runs) appends a `4b54f333` record at the save day
/// (count 38 -> 39, value kept) and the reloaded city's value of that record is 2000 instead of
/// 15624: the save rebuilds the regional city cache, which stores the commodity statistics at the
/// current day, and the reloaded city stores them again. Its load clears the active advices (B0455).
#[test]
fn save_reload_allows_exactly_the_originals_save_day_records_and_dropped_advices() {
    let commodity = ["0a14ebb5", "4b54f333", "aa11f837", "aa11f83a", "ca14ebc6", "ea11017b", "ea11017e", "eb54f32e"];
    let mut a = String::from(
        "month 1\ndate 2000-02-10 day=2451585\nadvice 00000017 aa355e8d priority=45\n\
         advice 0000001d 8c151efd priority=30\nadvice 0000001d ac1726c8 priority=50\n\
         history aa662693 count=2 day=2451582 value=0\n",
    );
    let mut b = String::from("month 1\ndate 2000-02-10 day=2451585\nhistory aa662693 count=3 day=2451585 value=0\n");
    for (i, id) in commodity.iter().enumerate() {
        a += &format!("history {id} count=2 day=2451582 value={}\n", 15624 + i);
        b += &format!("history {id} count=3 day=2451585 value={}\n", 2000 + i);
    }
    a += "history 6a931184 count=5 day=2451585 value=4287\nhistory 2a5e1f00 count=4 day=2451560 value=17000\nend\n";
    b += "history 6a931184 count=5 day=2451585 value=4602\nhistory 2a5e1f00 count=4 day=2451560 value=17000\nend\n";
    assert_eq!(reload_check(&a, &b, false), Ok(()));
    for other in [
        // A history lost its last record.
        b.replace("history 0a14ebb5 count=3 day=2451585", "history 0a14ebb5 count=1 day=2451580"),
        // A recomputed history's record older than the save day changed value.
        b.replace("count=3 day=2451585 value=2001", "count=2 day=2451582 value=2001"),
        // Another history's value changed.
        b.replace("value=17000", "value=17001"),
        // The crime history's new record does not keep the last value.
        b.replace("count=3 day=2451585 value=0", "count=3 day=2451585 value=1"),
        // Two records appended.
        b.replace("history eb54f32e count=3", "history eb54f32e count=4"),
    ] {
        assert!(reload_check(&a, &other, false).is_err(), "{other}");
    }
}

/// Behaviour: a reward's state and the last values of the commodity and census histories may
/// change across a save and reload when their last record is at the save day; the records must
/// still be there, and other histories' values still count.
/// Why: the save rebuilds the regional city cache, which updates the neighbour simulator's
/// commodity statistics and stores them in their histories at the current day; the reloaded
/// city's census stores new census values at the current day (the original's own mid-month round
/// trip adds them while paused, `scenarios/evidence/original-roundtrip/1y-midmonth.history.txt`);
/// and the advisors' month pass at city start runs every reward trigger again, rewriting the
/// reward's state from its condition script (6 becomes 5 when the condition is no longer met).
/// The e2e cities showed exactly these: 4b54f333 199998 -> 49999, 6a931184 54 -> -471,
/// 4a4e206b 185 -> 182, reward 031e0000 state 6 -> 5.
#[test]
fn save_reload_lets_rewards_and_recomputed_histories_change_value() {
    let a = "month 6\ndate 2000-07-01 day=2451730\nreward 031e0000 state=6\n\
             history 4b54f333 count=7 day=2451730 value=199998\n\
             history 6a931184 count=7 day=2451730 value=54\nhistory 4a4e206b count=7 day=2451730 value=185\n\
             history aa662693 count=7 day=2451730 value=3\nend\n";
    let b = "month 6\ndate 2000-07-01 day=2451730\nreward 031e0000 state=5\n\
             history 4b54f333 count=7 day=2451730 value=49999\n\
             history 6a931184 count=7 day=2451730 value=-471\nhistory 4a4e206b count=7 day=2451730 value=182\n\
             history aa662693 count=7 day=2451730 value=3\nend\n";
    assert_eq!(reload_check(a, b, false), Ok(()));
    for other in [
        b.replace("value=3", "value=4"),
        b.replace("reward 031e0000 state=5\n", ""),
        b.replace("history 4b54f333 count=7 day=2451730 value=49999\n", ""),
    ] {
        assert!(reload_check(a, &other, false).is_err(), "{other}");
    }
}

/// A bare Lua 5.0 state (base, io/os, string, table) with `sc4test` installed; no game.
fn state() -> *mut lua_State {
    // SAFETY: `lua_open` returns a fresh state that this function owns.
    let l = unsafe { lua_open() };
    // SAFETY: `l` is the live state opened above.
    unsafe { luaopen_base(l) };
    // SAFETY: `l` is the live state opened above.
    unsafe { luaopen_io(l) };
    // SAFETY: `l` is the live state opened above.
    unsafe { luaopen_string(l) };
    // SAFETY: `l` is the live state opened above.
    unsafe { luaopen_table(l) };
    // SAFETY: `l` is the live state opened above.
    unsafe { lua_settop(l, 0) };
    // SAFETY: `l` is the live state opened above, with the base libraries loaded.
    unsafe { install_into(l) };
    l
}

/// Runs `src`, then returns the global `r` as a string (tostring).
fn run(l: *mut lua_State, src: &str) -> String {
    let src = std::ffi::CString::new(format!("{src}\nr = tostring(r)")).unwrap();
    // SAFETY: `l` is a live state from `state()` and `src` is a NUL-terminated string that outlives the call.
    let status = unsafe { lua_dostring(l, src.as_ptr()) };
    assert_eq!(status, 0, "chunk failed");
    // SAFETY: `l` is live and the pushed string is a static C string.
    unsafe { lua_pushstring(l, c"r".as_ptr()) };
    // SAFETY: `l` is live; the key was pushed just above.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: `l` is live and index -1 holds the value `lua_gettable` just pushed.
    let s = unsafe { arg_str(l, -1) }.unwrap_or_default();
    // SAFETY: `l` is live; this only clears the stack.
    unsafe { lua_settop(l, 0) };
    s
}

#[test]
fn table_has_the_contract() {
    let l = state();
    let names = ENTRIES.iter().map(|(n, _)| n.to_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "funds",
            "dump",
            "save_reload_same",
            "invariants",
            "city_file",
            "save_records_diff",
            "cell",
            "tool",
            "lot_ids",
            "not_ported",
            "power",
            "shot",
            "tax",
            "set_tax",
            "deposit",
            "bond",
            "set_funding",
            "ordinance",
            "set_ordinance",
            "ui_tree",
            "ui_find",
            "click",
            "drag",
            "key",
            "map_click",
            "map_drag",
            "map_center",
            "mouse",
            "input_pending",
            "catalog",
            "click_item",
            "map_point",
            "scroll_item",
            "altitude",
            "click_at",
            "text",
            "clock_reads",
            "grid",
            "grid_stat",
            "draws",
            "rss",
            "wall",
            "disaster",
            "plant",
            "automata",
            "csi",
            "invoke_disaster",
            "effects",
            "disaster_state",
            "anim",
            "net_cells",
            "checkpoint",
            "mayor_begin",
            "mayor_plan",
            "mayor_done",
            "mayor_map",
            "mayor_metrics",
            "mayor_site",
            "mayor_districts",
            "mayor_notes",
            "mayor_conns",
            "automata_running",
            "trace_steps",
            "trace_steps_check",
            "agents",
            "tie_neighbors",
            "tie_deals_accept",
            "tie_create_connection",
            "sim_trace",
            "sim_trace_check",
            "platform_mode",
            "transport_map"
        ]
    );
    let got = run(
        l,
        "r = '' for _, n in ipairs({'funds','dump','save_reload_same','cell','tool','lot_ids','not_ported'}) do r = r .. type(sc4test[n]) .. ' ' end",
    );
    assert_eq!(got, "function function function function function function function ");
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
}

/// Behaviour: `sc4test.platform_mode()` answers `"mac"` by default and `"win32"` while the thread runs in Win32
/// parity mode. Why: a scenario needs to know which release the run behaves like (`framework::platform_mode`) to
/// pick its expectations; the entry reads the mode of the thread the script runs on.
#[test]
fn platform_mode_answers_the_mode_of_the_running_thread() {
    use framework::platform_mode::{PlatformMode, with_mode};
    let l = state();
    assert_eq!(with_mode(PlatformMode::Mac, || run(l, "r = sc4test.platform_mode()")), "mac");
    assert_eq!(with_mode(PlatformMode::Win32, || run(l, "r = sc4test.platform_mode()")), "win32");
    assert_eq!(run(l, "r = sc4test.platform_mode()"), "mac");
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
}

#[test]
fn without_a_city_the_entries_answer_nil_and_a_reason() {
    let l = state();
    assert_eq!(run(l, "local f, m = sc4test.funds() r = tostring(f) .. '|' .. m"), "nil|no city");
    assert_eq!(run(l, "local f, m = sc4test.dump('/nonexistent/x') r = tostring(f) .. '|' .. m"), "nil|no city");
    assert_eq!(run(l, "local k, m = sc4test.cell(1, 2) r = tostring(k) .. '|' .. m"), "nil|no city");
    assert_eq!(run(l, "r = sc4test.binary"), "port");
    assert_eq!(run(l, "local k, m = sc4test.cell('a') r = tostring(k) .. '|' .. m"), "nil|cell(x, z): two numbers");
    assert_eq!(run(l, "r = sc4test.tool()"), "nil");
    assert_eq!(run(l, "local ok, m = sc4test.save_reload_same() r = tostring(ok) .. '|' .. m"), "false|no kernel");
    assert_eq!(run(l, "r = sc4test.not_ported()"), avenue::not_ported::reported().len().to_string());
    assert_eq!(run(l, "local v, m = sc4test.grid('fire', 1, 2) r = tostring(v) .. '|' .. m"), "nil|outside the city");
    assert_eq!(run(l, "local v, m = sc4test.grid_stat('fire') r = tostring(v) .. '|' .. m"), "nil|no city");
    assert_eq!(run(l, "local v, m = sc4test.draws() r = tostring(v) .. '|' .. m"), "nil|not the null driver");
    assert_eq!(run(l, "local v, m = sc4test.disaster(1, 2, 3) r = tostring(v) .. '|' .. m"), "nil|no city");
    assert_eq!(run(l, "local v, m = sc4test.plant(1, 2) r = tostring(v) .. '|' .. m"), "nil|no city");
    assert_eq!(run(l, "local v, m = sc4test.automata() r = tostring(v) .. '|' .. m"), "nil|no city");
    // `rss` reads the resident size where the host has a reader (macOS `proc_pid_rusage`, Linux
    // `/proc/self/status`, Windows `K32GetProcessMemoryInfo`); elsewhere it answers 0
    // (`crate::rss_bytes`).
    let rss_known = if cfg!(any(target_os = "macos", target_os = "linux", windows)) { "true" } else { "false" };
    assert_eq!(
        run(l, "r = tostring(sc4test.rss() > 0) .. ' ' .. tostring(sc4test.wall() > 1.7e9)"),
        format!("{rss_known} true")
    );
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
}

#[test]
fn os_exit_records_the_code_and_yields() {
    let l = state();
    let _ = take_exit();
    let got = run(
        l,
        "local co = coroutine.create(function() os.exit(3) r = 'after' end) local ok = coroutine.resume(co) r = tostring(ok) .. ' ' .. coroutine.status(co)",
    );
    assert_eq!(got, "true suspended");
    assert_eq!(take_exit(), Some(3));
    assert_eq!(take_exit(), None);
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
}

#[test]
fn cell_records_classify_network_first() {
    assert_eq!(classify_cell(None), ("empty", None));
    assert_eq!(classify_cell(Some("cell 1 1 zone=0 net=0000 occ=0")), ("empty", None));
    assert_eq!(classify_cell(Some("cell 1 1 zone=1 net=0000 occ=0")), ("zone", Some("1".into())));
    assert_eq!(classify_cell(Some("cell 1 1 zone=0 net=0000 occ=2")), ("building", Some("2".into())));
    // Bit 0 Road, bit 5 PowerLine (NETWORK_NAMES): the lowest bit names it.
    assert_eq!(classify_cell(Some("cell 1 1 zone=3 net=0021 occ=4")), ("network", Some("Road".into())));
    assert_eq!(classify_cell(Some("cell 1 1 zone=0 net=0020 occ=1")), ("network", Some("PowerLine".into())));
}

#[test]
fn lot_ids_keep_the_lot_configuration_group() {
    let g = avenue::lot_configuration_manager::LOT_CONFIGURATION_GROUP;
    let keys = [
        (0x6534284a, g, 0x0200_0002),
        (0x6534284a, 0x1234, 7),
        (0x6534284a, g, 0x0100_0003),
        (0x6534284a, g, 0x0200_0002),
    ];
    assert_eq!(lot_ids_of(keys), vec![0x0100_0003, 0x0200_0002]);
}

#[test]
fn control_names_come_from_the_concrete_type() {
    assert_eq!(control_class_name(&3u32), None);
    // `tool()` answers the original game's class name, so a Lua scenario compares the same string on both sides.
    let base = av_lib::view_input_control::ViewInputControl::default();
    assert_eq!(control_class_name(&base), Some("cSC4ViewInputControl"));
}

/// `sc4e2e_scenario.c`: `"%s/dump-%03d.txt"`, numbered per run.
#[test]
fn shot_names_are_sanitized() {
    assert_eq!(shot_file("kensington"), "shot-kensington.png");
    assert_eq!(shot_file("a b/../c"), "shot-a_b____c.png");
    assert_eq!(shot_file("zone-tint_1"), "shot-zone-tint_1.png");
    assert_eq!(shot_file(""), "shot.png");
}

#[test]
fn shot_answers_the_file_and_leaves_one_pending() {
    let l = state();
    let _ = take_pending_shot();
    set_dump_dir(Path::new("/tmp/av-test-shot-dir"));
    assert_eq!(run(l, "local ok, f = sc4test.shot('x y'); r = tostring(ok) .. ' ' .. f"), "true shot-x_y.png");
    assert_eq!(take_pending_shot(), Some(PathBuf::from("/tmp/av-test-shot-dir/shot-x_y.png")));
    assert_eq!(take_pending_shot(), None);
}

/// Two `shot()` calls before the kernel drains them keep both files, in call order.
#[test]
fn two_shots_in_one_step_are_both_pending_in_order() {
    let l = state();
    let _ = take_pending_shots();
    set_dump_dir(Path::new("/tmp/av-test-shot-dir"));
    run(l, "sc4test.shot('a'); sc4test.shot('b'); r = ''");
    let dir = Path::new("/tmp/av-test-shot-dir");
    assert_eq!(take_pending_shots(), vec![dir.join("shot-a.png"), dir.join("shot-b.png")]);
    assert!(take_pending_shots().is_empty());
}

#[test]
fn png_round_trip() {
    let p = std::env::temp_dir().join(format!("av-test-png-{}/s.png", std::process::id()));
    let px: Vec<u8> = (0..2 * 3 * 4).map(framework::cast::IntCast::trunc::<u8>).collect();
    write_png(&p, 2, 3, &px).unwrap();
    let dec = png::Decoder::new(std::fs::File::open(&p).unwrap());
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (2, 3));
    assert_eq!(&buf[..info.buffer_size()], &px[..]);
    let _ = std::fs::remove_dir_all(p.parent().unwrap());
}

#[test]
fn numbered_dump_paths() {
    set_dump_dir(Path::new("/d"));
    assert_eq!(next_dump(), (1, PathBuf::from("/d/dump-001.txt")));
    assert_eq!(next_dump(), (2, PathBuf::from("/d/dump-002.txt")));
    set_dump_dir(Path::new("/e"));
    assert_eq!(next_dump(), (1, PathBuf::from("/e/dump-001.txt")));
}

/// `scenarios/lua/invariants.lua` run with stand-ins for the prelude and a `sc4test` table per case; returns, per
/// case, the check's result and the fail lines it wrote (`result|count|first`).
fn check_invariants_with(cases: &[(&str, &str)]) -> Vec<(String, String)> {
    // The runtime CARGO_MANIFEST_DIR (cargo sets it for test processes): no compile-time path (build_hygiene).
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set for tests");
    let file = Path::new(&manifest).join("../../scenarios/lua/invariants.lua");
    let l = state();
    let prelude = format!(
        "fails = {{}}\n\
         function fail_at(level, msg) table.insert(fails, msg) end\n\
         function port_has(name) return sc4test ~= nil and sc4test[name] ~= nil end\n\
         function port(name) if not port_has(name) then return nil end return sc4test[name]() end\n\
         dofile({:?})\n\
         r = 'loaded'",
        file.display().to_string()
    );
    assert_eq!(run(l, &prelude), "loaded");
    let out = cases
        .iter()
        .map(|(label, table)| {
            let got = run(
                l,
                &format!(
                    "fails = {{}} sc4test = {table}\n\
                     local ok = check_invariants()\n\
                     r = tostring(ok) .. '|' .. table.getn(fails) .. '|' .. (fails[1] or '')"
                ),
            );
            (label.to_string(), got)
        })
        .collect();
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
    out
}

/// Behaviour: on the original (its test dylib's `sc4test` says `binary = "original"` and has none of the port's
/// probes) and without any test kernel, `check_invariants` returns nil and writes no fail line; on a port kernel
/// without the `invariants` probe it fails. Why: the original's recordings of the 100 regress scenarios that call it
/// must not carry a failure the port cannot have, and a port that lost the probe must not pass silently.
#[test]
fn check_invariants_is_a_no_op_on_the_original_and_fails_on_a_port_without_the_probe() {
    let got = check_invariants_with(&[
        ("no kernel", "nil"),
        ("original", "{ binary = 'original', funds = function() return 1 end }"),
        ("port without the probe", "{ binary = 'port' }"),
        ("unlabelled without the probe", "{}"),
        ("port, consistent", "{ binary = 'port', invariants = function() return true end }"),
        ("port, inconsistent", "{ binary = 'port', invariants = function() return false, 'bad funds' end }"),
    ]);
    let want = [
        ("no kernel", "nil|0|"),
        ("original", "nil|0|"),
        ("port without the probe", "false|1|invariant: the port kernel has no sc4test.invariants probe"),
        ("unlabelled without the probe", "false|1|invariant: the port kernel has no sc4test.invariants probe"),
        ("port, consistent", "true|0|"),
        ("port, inconsistent", "false|1|invariant: bad funds"),
    ];
    let want: Vec<(String, String)> = want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(got, want);
}

/// Runs the real `scenarios/lua/prelude.lua` on a port kernel stand-in (`sc4test.binary = "port"`) with the gated cases `a` and `b`,
/// `only:b` on the command line, and recordings in a temp dir: `whole/a.txt` and `whole/b.txt` (the original's whole-script run: `x`
/// is 1) and, when `alone` is given, `alone/b.txt` with `x` = `alone`. Case `b` writes `x` = `value`. Returns the result file.
fn gate_only_b(value: &str, alone: Option<&str>) -> String {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set for tests");
    let lua_dir = Path::new(&manifest).join("../../scenarios/lua");
    let dir = std::env::temp_dir().join(format!("av-test-gate-{}-{}", std::process::id(), alone.unwrap_or("none")));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["whole", "alone"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    for case in ["a", "b"] {
        std::fs::write(dir.join("whole").join(format!("{case}.txt")), "value x 1\n").unwrap();
    }
    if let Some(v) = alone {
        std::fs::write(dir.join("alone/b.txt"), format!("value x {v}\n")).unwrap();
    }
    let result = dir.join("result.txt");
    let l = state();
    // Each argument is a Lua string literal quoted the Rust way (`{:?}`): a Windows path's
    // backslashes are escaped, so Lua does not read `\U`, `\t`, `\a`... in it as escapes.
    let quoted = |key: &str, path: &Path| {
        let arg = format!("{key}:{}", path.display());
        format!("{arg:?}")
    };
    let src = format!(
        "arg = {{ [0] = 'gate.lua', count = 6, 'only:b', {}, {}, {}, {} }}\n\
         dofile({:?})\n\
         sc4test = {{ binary = 'port' }}\n\
         original_gate({{ 'a', 'b' }})\n\
         case('a', function() value('x', '1') end)\n\
         case('b', function() value('x', '{value}') end)\n\
         r = 'done'",
        quoted("result", &result),
        quoted("original_snapshots", &dir.join("whole")),
        quoted("original_snapshots_alone", &dir.join("alone")),
        quoted("lualib", &lua_dir),
        lua_dir.join("prelude.lua").display().to_string()
    );
    assert_eq!(run(l, &src), "done");
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
    let text = std::fs::read_to_string(&result).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    text
}

/// Behaviour: a gated case that runs alone under `only:` although a case comes before it in the file is compared with the original's own recording of it run alone (`original-snapshots-alone/<case>.txt`), and passes or fails on that, not on the whole-script recording.
/// Why: the whole-script recording of a later case starts from the clock state the earlier cases leave (B0017/B0275), so it cannot judge a case run alone; the original's run of the case alone can (B0605).
#[test]
fn gate_compares_a_case_run_alone_with_the_original_run_alone() {
    let ok = gate_only_b("2", Some("2"));
    assert!(ok.contains("note original comparison b: 0 of 1 differ"), "{ok}");
    assert!(!ok.contains("fail "), "{ok}");
    // The value matches the whole-script recording (1) but not the alone one (2): the alone recording decides.
    let bad = gate_only_b("1", Some("2"));
    assert!(bad.contains("fail b") && bad.contains("differs from the original: x"), "{bad}");
}

/// Behaviour: a gated case run alone with no recording of the original run alone is only noted as not compared, as before (B0598): it is not compared with the whole-script recording and does not fail.
/// Why: without the original's run alone there is no clean reference for the case.
#[test]
fn gate_only_notes_a_later_case_without_an_alone_recording() {
    let text = gate_only_b("2", None);
    assert!(text.contains("note original gate: b not compared"), "{text}");
    assert!(!text.contains("fail "), "{text}");
}

/// Runs `play_new_city` (or `play_open_city` for `"open"`) of the real `scenarios/lua/play.lua` through the real
/// `scenarios/lua/mock_host.lua`, and returns `pauses|days moved during the settle|running afterwards`: how many
/// times it called `SimSpeedPause`, how many game days went by while the popups were on, and whether the date still
/// moves once it returned.
fn play_city_on_the_mock(how: &str) -> String {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set for tests");
    let lua_dir = Path::new(&manifest).join("../../scenarios/lua");
    let dir = std::env::temp_dir().join(format!("av-test-play-mock-{}-{how}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let opening = if how == "open" { "play_open_city('Mock', 'Somewhere')" } else { "play_new_city('Mock', 'small')" };
    let scenario = dir.join("play_mock.lua");
    std::fs::write(
        &scenario,
        format!(
            "dofile(arg.prelude)\n\
             use('play')\n\
             sc4test = nil\n\
             local pauses, from, moved = 0, nil, nil\n\
             local real_call = call\n\
             call = function(name, ...)\n\
               if name == 'SimSpeedPause' then pauses = pauses + 1 end\n\
               if name == 'SetPopupModalDialogsEnabled' then\n\
                 if arg[1] then from = sim_day() else moved = sim_day() - from end\n\
               end\n\
               return real_call(name, unpack(arg))\n\
             end\n\
             local opened = {opening}\n\
             call = real_call\n\
             local d0 = sim_day()\n\
             frames(20)\n\
             OUT = tostring(opened) .. '|' .. pauses .. '|' .. tostring(moved) .. '|' .. tostring(sim_day() > d0)\n"
        ),
    )
    .unwrap();
    let quoted = |text: String| format!("{text:?}");
    let l = state();
    // SAFETY: `l` is the live state `state()` opened; the mock host reads `math.floor` and `math.mod`.
    unsafe { luaopen_math(l) };
    // SAFETY: `l` is live; this only clears what the opener left on the stack.
    unsafe { lua_settop(l, 0) };
    let src = format!(
        "arg = {{ [0] = 'mock_host.lua', {}, {}, {}, {}, 'settle:30' }}\n\
         dofile({})\n\
         r = OUT",
        quoted(scenario.display().to_string()),
        quoted(format!("prelude:{}", lua_dir.join("prelude.lua").display())),
        quoted(format!("lualib:{}", lua_dir.display())),
        quoted(format!("result:{}", dir.join("result.txt").display())),
        quoted(lua_dir.join("mock_host.lua").display().to_string()),
    );
    let out = run(l, &src);
    // SAFETY: `l` came from `state()` and is not used after this call.
    unsafe { lua_close(l) };
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Behaviour: `play_new_city` and `play_open_city` call `SimSpeedPause` twice: the settle with popups on runs paused
/// (no game day goes by), and the city runs again once they return. Why: `SimSpeedPause` toggles the game's pause and
/// a city runs from its first frame, so the first call pauses for the settle and the second resumes; scenarios
/// rely on a running city afterwards (`econ_16`, `edge_14`, and diff scenarios recorded on the original that toggle
/// once more to pause). The mock host has to pause and resume the same way, or it reports a paused city.
#[test]
fn play_city_pauses_for_the_settle_and_leaves_the_city_running() {
    assert_eq!(play_city_on_the_mock("new"), "true|2|0|true");
    assert_eq!(play_city_on_the_mock("open"), "true|2|0|true");
}
