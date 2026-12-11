use super::*;
use crate::clock::deterministic_on_this_thread;
use crate::platform_mode::{PlatformMode, with_mode};

/// The Mac generator's state is process-wide: the tests that set and draw it take turns.
static MAC_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn mac_turn() -> std::sync::MutexGuard<'static, ()> {
    MAC_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn matches_the_mac_libc() {
    let _turn = mac_turn();
    let _live = deterministic_on_this_thread(false);
    with_mode(PlatformMode::Mac, matches_the_mac_libc_in_mac_mode);
}

fn matches_the_mac_libc_in_mac_mode() {
    set_state(1);
    let v: Vec<i32> = (0..5).map(|_| rand()).collect();
    assert_eq!(v, [16807, 282475249, 1622650073, 984943658, 1144108930]);
    srand(12345);
    assert_eq!([rand(), rand(), rand()], [207482415, 1790989824, 2035175616]);
    srand(0);
    assert_eq!([rand(), rand(), rand()], [520932930, 28925691, 822784415]);
    srand(0x7fff_ffff);
    assert_eq!([rand(), rand(), rand()], [0, 520932930, 28925691]);
    srand(0xffff_ffff);
    assert_eq!([rand(), rand(), rand()], [16807, 282475249, 1622650073]);
    srand(0x8000_0000);
    assert_eq!(rand(), 16807);
    set_state(1);
}

/// The e2e generator is process-wide: the tests that reset and draw it take turns.
static E2E_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn e2e_turn() -> std::sync::MutexGuard<'static, ()> {
    E2E_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// av_e2e.c `g_rand` from state 1: x = 2 -> 33614 - 1 = 33613, and so on.
#[test]
fn e2e_rand_is_the_dylib_generator() {
    let _turn = e2e_turn();
    e2e_takeover_reset();
    let v: Vec<i32> = (0..3).map(|_| e2e_rand()).collect();
    let mut s: u64 = 1;
    let mut want = Vec::new();
    for _ in 0..3 {
        let x = (s % 0x7ffffffe).cast_signed() + 1;
        let mut y = 16807 * (x % 127773) - 2836 * (x / 127773);
        if y < 0 {
            y += 0x7fffffff;
        }
        s = (y - 1).cast_unsigned();
        want.push((y - 1).trunc::<i32>());
    }
    assert_eq!(v[0], 33613);
    assert_eq!(v, want);
    e2e_takeover_reset();
}

/// Behaviour: the per-step trace reads the e2e generator's state and its calls since the takeover;
/// the takeover puts both back (state 1, no call). Why: the original's test library resets its
/// `g_rand_state` to 1 at the takeover, and its trace counts the game's `rand()` calls from there,
/// so the two traces show the first step where the calls differ (B0524).
#[test]
fn e2e_trace_state_counts_the_calls_since_the_takeover() {
    let _turn = e2e_turn();
    e2e_takeover_reset();
    assert_eq!(e2e_trace_state(), (1, 0));
    e2e_rand();
    e2e_rand();
    assert_eq!(e2e_trace_state().1, 2);
    e2e_takeover_reset();
    assert_eq!(e2e_trace_state(), (1, 0));
}

/// `srand(1)` of the Microsoft C runtime, and its first draws from a thread's initial state.
const WIN32_SEED_1: [i32; 10] = [41, 18467, 6334, 26500, 19169, 15724, 11478, 29358, 26962, 24464];

/// Behaviour: in a live Win32 parity run the first ten `rand()` of a new thread, and the ten after `srand(1)`, are
/// 41, 18467, 6334, 26500, 19169, 15724, 11478, 29358, 26962, 24464; after `srand(0)` they are 38, 7719, 21238,
/// 2437, 8855, 11797, 8365, 32285, 10450, 30612. Why: the Windows game's `rand()` is the Microsoft C runtime's
/// (state * 214013 + 2531011, bits 16 to 30, each thread starting at 1); these are the sequences that runtime
/// prints for those seeds.
#[test]
fn win32_parity_rand_is_the_microsoft_runtime_generator() {
    let draw_ten = || (0..10).map(|_| rand()).collect::<Vec<_>>();
    let fresh = std::thread::spawn(move || {
        let _live = deterministic_on_this_thread(false);
        with_mode(PlatformMode::Win32, draw_ten)
    })
    .join()
    .unwrap();
    assert_eq!(fresh, WIN32_SEED_1);
    let _live = deterministic_on_this_thread(false);
    with_mode(PlatformMode::Win32, || {
        srand(1);
        assert_eq!(draw_ten(), WIN32_SEED_1);
        srand(0);
        assert_eq!(draw_ten(), [38, 7719, 21238, 2437, 8855, 11797, 8365, 32285, 10450, 30612]);
    });
}

/// Behaviour: each thread has its own Win32 state: draws on one thread do not move another's, and a new thread
/// starts at the runtime's initial state. Why: the Microsoft runtime's multithreaded form, which the Windows game
/// links, keeps the `rand()` state in each thread's own data.
#[test]
fn win32_parity_rand_has_one_state_per_thread() {
    let _live = deterministic_on_this_thread(false);
    with_mode(PlatformMode::Win32, || {
        srand(0);
        assert_eq!(rand(), 38);
        let other = std::thread::spawn(|| {
            let _live = deterministic_on_this_thread(false);
            with_mode(PlatformMode::Win32, || [rand(), rand()])
        })
        .join()
        .unwrap();
        assert_eq!(other, [41, 18467]);
        assert_eq!(rand(), 7719, "the other thread's draws left this thread's state alone");
    });
}

/// Behaviour: `rand_max()` is 0x7fffffff on the Mac and 0x7fff in a live Win32 parity run; in deterministic mode it
/// is 0x7fffffff in both modes. Why: the two C libraries define `RAND_MAX` so, and the deterministic e2e generator
/// replaces `rand()` on every platform with values up to 2^31 - 3, the Mac range.
#[test]
fn rand_max_follows_the_mode_in_live_play_only() {
    {
        let _live = deterministic_on_this_thread(false);
        assert_eq!(with_mode(PlatformMode::Mac, rand_max), 0x7fff_ffff);
        assert_eq!(with_mode(PlatformMode::Win32, rand_max), 0x7fff);
    }
    let _det = deterministic_on_this_thread(true);
    assert_eq!(with_mode(PlatformMode::Mac, rand_max), 0x7fff_ffff);
    assert_eq!(with_mode(PlatformMode::Win32, rand_max), 0x7fff_ffff);
}

/// Behaviour: `srand` seeds only the generator of the current mode: a Win32 `srand` leaves the Mac state alone,
/// and a Mac `srand` leaves this thread's Win32 state alone. Why: the two modes stand for two different C
/// libraries; switching modes must not carry one library's seed into the other.
#[test]
fn srand_seeds_only_the_generator_of_the_current_mode() {
    let _turn = mac_turn();
    let _live = deterministic_on_this_thread(false);
    with_mode(PlatformMode::Mac, || srand(5));
    with_mode(PlatformMode::Win32, || srand(12345));
    assert_eq!(state(), 5, "a Win32 srand changed the Mac state");
    with_mode(PlatformMode::Mac, || srand(77));
    assert_eq!(state(), 77);
    assert_eq!(with_mode(PlatformMode::Win32, || [rand(), rand(), rand()]), [7584, 19164, 25795]);
    set_state(1);
}

/// Behaviour: in deterministic mode `rand()` draws the e2e generator in both modes (33613, 564950497, 1097816498
/// after the takeover), and `srand` seeds that generator in both modes, leaving the thread's Win32 state alone.
/// Why: the original's test library replaces the game's `rand()` on any platform, so a deterministic `diff` run
/// must give the Mac recordings' values whatever the platform mode.
#[test]
fn deterministic_mode_draws_the_e2e_generator_in_both_modes() {
    let _turn = e2e_turn();
    {
        let _live = deterministic_on_this_thread(false);
        with_mode(PlatformMode::Win32, || srand(1));
    }
    let det = deterministic_on_this_thread(true);
    let after_takeover = |mode| {
        with_mode(mode, || {
            e2e_takeover_reset();
            [rand(), rand(), rand()]
        })
    };
    assert_eq!(after_takeover(PlatformMode::Mac), [33613, 564950497, 1097816498]);
    assert_eq!(after_takeover(PlatformMode::Win32), [33613, 564950497, 1097816498]);
    with_mode(PlatformMode::Win32, || {
        srand(0);
        assert_eq!(e2e_trace_state().0, 0, "srand seeds the e2e generator in Win32 parity mode too");
    });
    e2e_takeover_reset();
    drop(det);
    let _live = deterministic_on_this_thread(false);
    assert_eq!(with_mode(PlatformMode::Win32, rand), 41, "the deterministic srand left the Win32 state alone");
}

/// Behaviour: in a live run `srand(s)` followed by ten `rand()` gives the same ten values each time it is repeated,
/// in each mode, and the two modes give different ones: on the Mac seed 1 gives 16807, 282475249, ... and seed 12345
/// gives 207482415, 1790989824, ...; in Win32 parity seed 1 gives 41, 18467, ... and seed 12345 gives 7584, 19164,
/// .... Why: the Mac C library's `rand()` is Park-Miller (16807 * x mod 2^31 - 1, results up to 0x7fffffff) and the
/// Microsoft runtime's is the 214013 / 2531011 generator returning bits 16 to 30 (up to 0x7fff); a seeded run must
/// replay its draws, and these are the values each library prints for those seeds.
#[test]
fn srand_then_rand_replays_the_known_sequence_in_each_mode() {
    let _turn = mac_turn();
    let _live = deterministic_on_this_thread(false);
    let seeded = |mode, seed| {
        with_mode(mode, || {
            srand(seed);
            (0..10).map(|_| rand()).collect::<Vec<_>>()
        })
    };
    let known: [(PlatformMode, u32, [i32; 10]); 4] = [
        (
            PlatformMode::Mac,
            1,
            [
                16807, 282475249, 1622650073, 984943658, 1144108930, 470211272, 101027544, 1457850878, 1458777923,
                2007237709,
            ],
        ),
        (
            PlatformMode::Mac,
            12345,
            [
                207482415, 1790989824, 2035175616, 77048696, 24794531, 109854999, 1644515420, 1256127050, 1963079340,
                1683198519,
            ],
        ),
        (PlatformMode::Win32, 1, WIN32_SEED_1),
        (PlatformMode::Win32, 12345, [7584, 19164, 25795, 22125, 5828, 23405, 27477, 5413, 29072, 23404]),
    ];
    for (mode, seed, want) in known {
        assert_eq!(seeded(mode, seed), want, "{} seed {seed}", mode.name());
        assert_eq!(seeded(mode, seed), want, "{} seed {seed}, replayed", mode.name());
    }
    set_state(1);
}
