//! The Win32 parity switch read from a real process: this test binary starts itself again as a child that runs only
//! [`child_reports_its_launch_mode`], with the real environment variable or the real command-line flag, and the child
//! prints the mode `platform_mode::init_from_process` set. No part of the launch is faked.

use framework::libcxx::{random_shuffle, rs_default_reset, sort, sort_nontrivial, stable_sort};
use framework::platform_mode::{self, CLI_FLAG, ENV_VAR, PlatformMode, with_mode};
use std::process::Command;

/// Set in the child's environment only: the child half of these tests runs when it is there.
const CHILD_MARKER: &str = "AVENUE_PLATFORM_MODE_CHILD";
/// The child half's full test name in this binary (tests/it.rs includes this file as `mod platform_mode`).
const CHILD_TEST: &str = "platform_mode::child_reports_its_launch_mode";
/// The line the child prints its mode on.
const REPORT: &str = "PLATFORM_MODE_REPORT ";

/// The child half: with [`CHILD_MARKER`] set it reads its own launch (`init_from_process`) and prints the mode it
/// returned, the process-wide mode after it, and `is_win32_parity()`. In the ordinary test run, without the
/// marker, it has nothing to read and returns; the parent tests below assert what it prints.
#[test]
fn child_reports_its_launch_mode() {
    if std::env::var_os(CHILD_MARKER).is_none() {
        return;
    }
    let launched = platform_mode::init_from_process();
    println!(
        "{REPORT}launched={} current={} win32_parity={}",
        launched.name(),
        platform_mode::current().name(),
        platform_mode::is_win32_parity()
    );
}

/// Runs this binary again with only [`child_reports_its_launch_mode`]: `env` is the value of [`ENV_VAR`] (`None`:
/// removed from the environment), and `flag` puts [`CLI_FLAG`] on the child's command line (after `--`, where the
/// test harness takes it for one more name filter that matches no test). Returns the child's report line.
fn launch_child(env: Option<&str>, flag: bool) -> String {
    launch_child_with(env, if flag { &[CLI_FLAG] } else { &[] })
}

/// [`launch_child`] with any arguments after `--` on the child's command line.
fn launch_child_with(env: Option<&str>, args: &[&str]) -> String {
    let mut cmd = Command::new(std::env::current_exe().expect("the test binary's path"));
    cmd.args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"]).env(CHILD_MARKER, "1");
    if !args.is_empty() {
        cmd.arg("--").args(args);
    }
    match env {
        Some(value) => cmd.env(ENV_VAR, value),
        None => cmd.env_remove(ENV_VAR),
    };
    let out = cmd.output().expect("the child test process starts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "child failed: {}\n{stdout}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    // The harness prints the test's name on the same line, before the test's own output.
    let reports: Vec<&str> = stdout.lines().filter_map(|l| l.split_once(REPORT).map(|(_, report)| report)).collect();
    assert_eq!(reports.len(), 1, "one report line expected in:\n{stdout}");
    reports[0].to_owned()
}

/// Behaviour: a process started with `AVENUE_WIN32_PARITY=1` and no flag runs in Win32 parity. Why: the launcher
/// turns the mode on through this variable in the engine's environment (a fixed contract).
#[test]
fn a_process_started_with_the_variable_runs_in_win32_parity() {
    assert_eq!(launch_child(Some("1"), false), "launched=win32 current=win32 win32_parity=true");
}

/// Behaviour: a process started with `--win32-parity` on its command line and the variable absent runs in Win32
/// parity. Why: the flag is the command-line spelling of the same switch, for runs started by hand.
#[test]
fn a_process_started_with_the_flag_runs_in_win32_parity() {
    assert_eq!(launch_child(None, true), "launched=win32 current=win32 win32_parity=true");
}

/// Behaviour: a process started with neither, or with `AVENUE_WIN32_PARITY=0`, runs as the Mac release. Why: the
/// Mac release is the reference of every recording; only an explicit request leaves it.
#[test]
fn a_process_started_with_neither_runs_as_the_mac_release() {
    assert_eq!(launch_child(None, false), "launched=mac current=mac win32_parity=false");
    assert_eq!(launch_child(Some("0"), false), "launched=mac current=mac win32_parity=false");
}

/// Behaviour: a process started with `--win32-parity` and `AVENUE_WIN32_PARITY=0` runs in Win32 parity, and so does
/// one started with the flag and the variable at `1`. Why: the flag and the variable are two ways to ask for the same
/// mode and neither turns it off, so a launcher that leaves the variable at `0` cannot undo a flag typed by hand.
#[test]
fn a_process_started_with_the_flag_and_the_variable_at_0_runs_in_win32_parity() {
    assert_eq!(launch_child(Some("0"), true), "launched=win32 current=win32 win32_parity=true");
    assert_eq!(launch_child(Some("1"), true), "launched=win32 current=win32 win32_parity=true");
}

/// Behaviour: a process started with `--win32-parity=1` runs in Win32 parity, and one started with
/// `--win32-parity=0` and `AVENUE_WIN32_PARITY=1` runs as the Mac release. Why: the boolean form of the switch is what
/// scripts write, and the command line overrides the inherited variable.
#[test]
fn a_process_started_with_the_boolean_flag_follows_its_value() {
    assert_eq!(launch_child_with(None, &["--win32-parity=1"]), "launched=win32 current=win32 win32_parity=true");
    assert_eq!(launch_child_with(Some("1"), &["--win32-parity=0"]), "launched=mac current=mac win32_parity=false");
}

/// `len` `(key, tag)` pairs, tags 0 to `len - 1`, with six keys spread over them (`(tag * 37 + 11) % 6`), so every
/// key is shared by many pairs and the order ties end in shows the algorithm.
fn tied_pairs(len: u32) -> Vec<(u32, u32)> {
    (0..len).map(|tag| ((tag * 37 + 11) % 6, tag)).collect()
}

/// A libc++ sort of `(key, tag)` pairs, given a `less` comparator.
type PairSort = fn(&mut [(u32, u32)], fn(&(u32, u32), &(u32, u32)) -> bool);

/// The tags of `pairs` after `sort_with` sorted them by key only.
fn tags_after(sort_with: PairSort, pairs: &[(u32, u32)]) -> Vec<u32> {
    let mut v = pairs.to_vec();
    sort_with(&mut v, |a, b| a.0 < b.0);
    v.iter().map(|p| p.1).collect()
}

/// Behaviour: `std::sort` leaves forty pairs with tied keys in the same order in both modes, for the trivially
/// copyable and the non-trivial element (insertion-sort limits 30 and 6, both exceeded), keys ascending. Why: the
/// order libc++ leaves equal elements in is what the Mac release shows; the Microsoft C++ library's tie order is not
/// known exactly, so Win32 parity keeps libc++'s. A deliberate Win32 change has to edit these literals.
#[test]
fn libcxx_sort_leaves_ties_in_the_same_order_in_both_modes() {
    let pairs = tied_pairs(40);
    let trivial = [
        1, 37, 31, 7, 25, 19, 13, 20, 2, 38, 32, 8, 26, 14, 39, 15, 21, 9, 27, 33, 3, 16, 22, 10, 28, 34, 4, 17, 11,
        23, 29, 5, 35, 18, 12, 24, 30, 6, 36, 0,
    ];
    let nontrivial = [
        7, 1, 19, 25, 37, 13, 31, 32, 8, 26, 38, 2, 14, 20, 39, 15, 3, 33, 27, 9, 21, 16, 22, 34, 4, 10, 28, 35, 11,
        29, 23, 17, 5, 6, 30, 18, 36, 24, 12, 0,
    ];
    for mode in [PlatformMode::Mac, PlatformMode::Win32] {
        assert_eq!(with_mode(mode, || tags_after(sort, &pairs)), trivial, "sort, {}", mode.name());
        assert_eq!(
            with_mode(mode, || tags_after(sort_nontrivial, &pairs)),
            nontrivial,
            "sort_nontrivial, {}",
            mode.name()
        );
    }
}

/// Behaviour: `std::stable_sort` of 150 pairs with tied keys (above the 128 elements where libc++ leaves insertion
/// sort for merge sort) gives, in both modes, the keys ascending with each key's pairs in their input order. Why: a
/// stable sort's result is fixed by its definition; this pins that Win32 parity does not route it elsewhere.
#[test]
fn libcxx_stable_sort_keeps_input_order_of_ties_in_both_modes() {
    let pairs = tied_pairs(150);
    let mut by_key = pairs.clone();
    by_key.sort_by_key(|p| p.0);
    let want: Vec<u32> = by_key.iter().map(|p| p.1).collect();
    assert_eq!(&want[..8], [1, 7, 13, 19, 25, 31, 37, 43]);
    for mode in [PlatformMode::Mac, PlatformMode::Win32] {
        assert_eq!(with_mode(mode, || tags_after(stable_sort, &pairs)), want, "{}", mode.name());
    }
}

/// The calling thread's shuffles from the generator's start state: vectors `0..n` for each length, in a row.
fn shuffles_from_the_start(lengths: &[u32]) -> Vec<Vec<u32>> {
    rs_default_reset();
    lengths
        .iter()
        .map(|&n| {
            let mut v: Vec<u32> = (0..n).collect();
            random_shuffle(&mut v);
            v
        })
        .collect()
}

/// Behaviour: `std::random_shuffle` from the generator's start state draws the same permutations in both modes: for
/// lengths 1, 2, 3, 10 and 7 in a row the ones the Mac release printed (0 / 0 1 / 2 1 0 / 9 6 3 5 7 8 4 1 2 0 /
/// 0 5 3 1 2 6 4), then a fixed permutation of 40. Why: the Mac release shuffles with libc++'s shared Mersenne
/// Twister; the Microsoft C++ library shuffles with `rand()` in a loop that differs between compiler versions, and
/// which one built the Windows release is not known, so Win32 parity keeps libc++'s shuffle.
#[test]
fn libcxx_random_shuffle_draws_the_same_permutations_in_both_modes() {
    let want: [&[u32]; 6] = [
        &[0],
        &[0, 1],
        &[2, 1, 0],
        &[9, 6, 3, 5, 7, 8, 4, 1, 2, 0],
        &[0, 5, 3, 1, 2, 6, 4],
        &[
            18, 25, 27, 31, 32, 0, 13, 15, 20, 35, 1, 11, 17, 10, 2, 21, 22, 19, 3, 33, 34, 39, 12, 30, 16, 14, 26, 6,
            23, 24, 8, 4, 7, 36, 9, 28, 29, 37, 38, 5,
        ],
    ];
    for mode in [PlatformMode::Mac, PlatformMode::Win32] {
        assert_eq!(with_mode(mode, || shuffles_from_the_start(&[1, 2, 3, 10, 7, 40])), want, "{}", mode.name());
    }
}
