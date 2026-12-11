use super::*;

fn burn_cpu(micros: u64) {
    let start = c_clock();
    let mut x = 0u64;
    while c_clock().wrapping_sub(start) < micros {
        for i in 0..1000u64 {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i));
        }
    }
    std::hint::black_box(x);
}

#[test]
fn c_clock_advances_with_cpu_work() {
    let c1 = c_clock();
    burn_cpu(5_000);
    let c2 = c_clock();
    assert!(c2 >= c1 + 5_000, "c1={c1} c2={c2}");
}

/// Returns the millisecondsystem time by taking `clock()` and dividing it by 1000, using the same source as `c_clock` but reporting milliseconds.
#[test]
fn millisecond_system_time_is_clock_over_1000() {
    let before = c_clock() / 1000;
    let t = u64::from(Time::get_millisecond_system_time());
    let after = c_clock() / 1000;
    assert!(
        u64::from(before.trunc::<u32>()) <= t && t <= u64::from(after.trunc::<u32>()),
        "before={before} t={t} after={after}"
    );
}

#[test]
fn millisecond_system_time_is_monotonic() {
    let t1 = Time::get_millisecond_system_time();
    burn_cpu(3_000);
    let t2 = Time::get_millisecond_system_time();
    assert!(t2 >= t1 + 3, "t1={t1} t2={t2}");
}

/// Set in the environment of the child process that [`clock_stands_still_while_the_process_sleeps`] starts.
const SLEEP_CHILD: &str = "AVENUE_CLOCK_SLEEP_CHILD";
/// The line the child prints its `clock()` reading on.
const SLEEP_REPORT: &str = "CLOCK_DURING_SLEEP_US ";

/// The child half of [`clock_stands_still_while_the_process_sleeps`]: with [`SLEEP_CHILD`] set it sleeps 400 ms and
/// prints how far `c_clock()` moved meanwhile. In the ordinary test run, without the variable, it returns at once.
#[test]
fn child_sleeps_and_reports_its_clock() {
    if std::env::var_os(SLEEP_CHILD).is_none() {
        return;
    }
    let before = c_clock();
    std::thread::sleep(std::time::Duration::from_millis(400));
    println!("{SLEEP_REPORT}{}", c_clock().wrapping_sub(before));
}

/// Behaviour: `clock()` stands still while the process sleeps: a process that only sleeps for 400 ms sees it move by
/// less than 100 ms. Why: the Mac release's `clock()` is the CPU time the process used, and the UI fades and the
/// network tool time themselves with it; the Microsoft C runtime's `clock()` counts wall time instead, so a Windows
/// host must not answer with it. The sleep runs in a child process of its own, where no other test burns CPU.
#[test]
fn clock_stands_still_while_the_process_sleeps() {
    let out = std::process::Command::new(std::env::current_exe().expect("the test binary's path"))
        .args(["--exact", "time::tests::child_sleeps_and_reports_its_clock", "--nocapture", "--test-threads=1"])
        .env(SLEEP_CHILD, "1")
        .output()
        .expect("the child test process starts");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "child failed: {}\n{stdout}", out.status);
    // The harness prints the test's name on the same line, before the test's own output.
    let moved: Vec<u64> = stdout
        .lines()
        .filter_map(|l| l.split_once(SLEEP_REPORT))
        .map(|(_, us)| us.trim().parse().expect("a number of microseconds"))
        .collect();
    assert_eq!(moved.len(), 1, "one report line expected in:\n{stdout}");
    assert!(moved[0] < 100_000, "clock() moved {} us during a 400 ms sleep", moved[0]);
}
