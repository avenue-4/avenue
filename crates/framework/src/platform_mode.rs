//! This exists only in Avenue: which release of the original game a run behaves like.
//!
//! The reference is the Mac release (64-bit, Apple's C library and libc++). Every recording of the Lua
//! `diff` suite comes from it. [`PlatformMode::Win32`] ("Win32 parity", [`CLI_FLAG`] on the command line
//! or [`ENV_VAR`]`=1` in the environment) makes a live run behave like the 32-bit Windows release wherever
//! that behaviour is known exactly. Nothing changes in the default [`PlatformMode::Mac`].
//!
//! What follows the mode, in live play only:
//! - The C library's `rand()`, `srand()` and `RAND_MAX` ([`crate::libc_rand`]): the Microsoft C runtime's
//!   15-bit generator (one state per thread, starting at 1) replaces Apple's 31-bit Park-Miller one. Every
//!   `rand()` caller of the game draws from it: traffic, power, landfill, the cell iterators, Freshness,
//!   SimRadio and the audio event handler. The callers keep the arithmetic both releases compile from the
//!   same source (`rand() % n`, `rand() < threshold`, `rand() * 3000 / 32767`). With 15-bit values the
//!   Freshness probabilities, which were tuned for a `RAND_MAX` of 32767, and the automaton sound interval,
//!   whose `rand() * 3000` no longer wraps, come out as they do on Windows.
//!
//! What does not follow it. These are open gaps: no recording of the Windows release exists to check a
//! reimplementation against, so the Mac behaviour stays in both modes.
//! - `std::random_shuffle`: libc++'s shared Mersenne Twister ([`crate::libcxx::random_shuffle`]). The
//!   Microsoft C++ library builds its shuffle from `rand()` instead, and the exact loop differs between
//!   compiler versions. Which one built the Windows release is not known.
//! - The order `std::sort` and `std::stable_sort` leave equal elements in, and the iteration order of the
//!   hash containers ([`crate::libcxx`]): libc++'s algorithms in both modes.
//! - Lua's `math.random`: the vendored Lua (crates/lua50-sys) has its own generator and does not read the
//!   mode.
//! - The C runtime's text and number conversions (how `printf` rounds a decimal tie, how `strtol` reads a
//!   bare "0x"; the Microsoft runtimes known here differ from Apple's on both), the 32-bit sizes of `long`
//!   and pointers, and the 32-bit build's floating-point code: the Mac results in both modes.
//! - `clock()`: process CPU time in microseconds, as on the Mac, in both modes and on every host
//!   ([`crate::os::process_cpu_time_micros`]; the Microsoft runtime's own `clock()`, wall time since the
//!   process started, is never read).
//!
//! Host plumbing is not a mode. Path separators, the file-name code page, reserved device names,
//! permissions, sockets, the display and the input APIs follow the operating system the port runs on
//! ([`crate::os`]), never this switch. Two Windows behaviours apply on every host already: the plugin load
//! order sorts like NTFS, and 3D sounds roll off with distance as DirectSound does.
//!
//! What the game sees must not follow the host either. Lua's `tostring` writes every NaN as `nan`, as the
//! Mac C library does, on every host (crates/lua50-sys `locale_shim.c`). One host dependence is left open:
//! Lua's `string.format` hands its conversions to the host's C library, so a NaN prints as `-nan(ind)`
//! with the Microsoft runtime and `-nan` with glibc where the Mac prints `nan`. Directory listings come in
//! the order the host's file system gives them, as they do on the Mac.
//!
//! Deterministic runs ([`crate::clock::deterministic`]) never read the mode. There the test kernel replaces
//! `rand()` with the test library's generator on every platform, as the original's test library does, and
//! `RAND_MAX` stays the Mac value that generator's range matches. A `diff` run therefore gives the same
//! results in both modes.

use std::cell::Cell;
use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, Ordering};

/// The command-line switch that turns Win32 parity on, alone or as `--win32-parity=1`; `--win32-parity=0` turns it
/// off ([`cli_flag_value`]). The front end takes it off the command line before the game's own command-line reader
/// sees it.
pub const CLI_FLAG: &str = "--win32-parity";

/// The environment variable that turns Win32 parity on (`1`, `true` or `yes`). The launcher sets it.
pub const ENV_VAR: &str = "AVENUE_WIN32_PARITY";

/// The release of the original game a run behaves like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PlatformMode {
    /// The Mac release, the reference of every recording.
    #[default]
    Mac,
    /// The 32-bit Windows release, where its behaviour is known exactly (module doc).
    Win32,
}

impl PlatformMode {
    /// The mode a launch asks for. The command line decides when it holds the switch ([`cli_flag_value`]: the bare
    /// [`CLI_FLAG`] or `--win32-parity=<boolean>`), the last one winning. Without it, the mode is Win32 when
    /// `env_value` (the value of [`ENV_VAR`]) is `1`, `true` or `yes`, in any case, blanks around it ignored, and Mac
    /// otherwise: the variable absent, empty, `0` or anything else.
    pub fn from_launch<I>(args: I, env_value: Option<&str>) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<OsStr>,
    {
        let flag = args.into_iter().filter_map(|a| a.as_ref().to_str().and_then(cli_flag_value)).last();
        if flag.unwrap_or_else(|| env_value.is_some_and(env_asks_for_win32)) { Self::Win32 } else { Self::Mac }
    }

    /// The mode's name in scripts and logs: `mac` or `win32`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mac => "mac",
            Self::Win32 => "win32",
        }
    }
}

/// What one command-line argument says about Win32 parity: `Some(true)` for [`CLI_FLAG`] alone or with `=1`, `=true`
/// or `=yes`; `Some(false)` for `=0`, `=false` or `=no` (values in any case, blanks around them ignored); `None` for
/// any other argument, including the flag with another value. The front end strips every argument this answers.
pub fn cli_flag_value(arg: &str) -> Option<bool> {
    let rest = arg.strip_prefix(CLI_FLAG)?;
    if rest.is_empty() {
        return Some(true);
    }
    let value = rest.strip_prefix('=')?;
    if is_one_of(value, &["1", "true", "yes"]) {
        Some(true)
    } else if is_one_of(value, &["0", "false", "no"]) {
        Some(false)
    } else {
        None
    }
}

/// Whether `value`, blanks around it ignored, is one of `words` in any case.
fn is_one_of(value: &str, words: &[&str]) -> bool {
    let value = value.trim();
    words.iter().any(|word| value.eq_ignore_ascii_case(word))
}

/// Whether a value of [`ENV_VAR`] asks for Win32 parity.
fn env_asks_for_win32(value: &str) -> bool {
    is_one_of(value, &["1", "true", "yes"])
}

/// The process-wide mode: true for Win32.
static WIN32: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// A test's mode for this thread ([`with_mode`]); `None`: the process-wide mode.
    static OVERRIDE: Cell<Option<PlatformMode>> = const { Cell::new(None) };
}

/// Sets the process-wide mode.
pub fn set(mode: PlatformMode) {
    WIN32.store(mode == PlatformMode::Win32, Ordering::Relaxed);
}

/// The mode of the calling thread: its [`with_mode`] override, else the process-wide mode.
pub fn current() -> PlatformMode {
    OVERRIDE
        .with(Cell::get)
        .unwrap_or_else(|| if WIN32.load(Ordering::Relaxed) { PlatformMode::Win32 } else { PlatformMode::Mac })
}

/// Whether the calling thread runs in Win32 parity mode ([`current`]).
pub fn is_win32_parity() -> bool {
    current() == PlatformMode::Win32
}

/// Reads the process's command line and [`ENV_VAR`] ([`PlatformMode::from_launch`]), sets the process-wide mode
/// to the result and returns it. The game binary and the scenario workers call it once at startup, before any game
/// code draws a random number.
pub fn init_from_process() -> PlatformMode {
    let env = std::env::var(ENV_VAR).ok();
    let mode = PlatformMode::from_launch(std::env::args_os(), env.as_deref());
    set(mode);
    mode
}

/// Runs `f` with `mode` as the calling thread's mode, over the process-wide one, and puts the thread's previous
/// mode back afterwards, also when `f` panics. Other threads keep theirs, so tests of both modes run in parallel.
pub fn with_mode<R>(mode: PlatformMode, f: impl FnOnce() -> R) -> R {
    /// Puts the thread's previous override back when dropped.
    struct Restore(Option<PlatformMode>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|c| c.replace(Some(mode))));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mode a fresh thread sees, with no override (the process-wide mode).
    fn fresh_thread_mode() -> PlatformMode {
        std::thread::spawn(current).join().unwrap()
    }

    /// Behaviour: with nothing asked for, the mode is Mac: the enum's default, a thread without an override, and a
    /// launch with neither the flag nor the variable. Why: the Mac release is the reference every recording comes
    /// from, so the default run must stay it.
    #[test]
    fn the_default_mode_is_the_mac_release() {
        assert_eq!(PlatformMode::default(), PlatformMode::Mac);
        assert_eq!(fresh_thread_mode(), PlatformMode::Mac);
        assert!(!std::thread::spawn(is_win32_parity).join().unwrap());
        assert_eq!(PlatformMode::from_launch(["avenue", "-w"], None), PlatformMode::Mac);
        assert_eq!(PlatformMode::from_launch(Vec::<String>::new(), None), PlatformMode::Mac);
    }

    /// Behaviour: `--win32-parity` anywhere on the command line asks for Win32; a near spelling does not. Why: the
    /// switch is the front end's own, matched exactly like `--vanilla`, so a game switch that merely looks like it
    /// is never taken for it.
    #[test]
    fn the_flag_anywhere_on_the_command_line_asks_for_win32() {
        assert_eq!(PlatformMode::from_launch(["avenue", "--win32-parity"], None), PlatformMode::Win32);
        assert_eq!(
            PlatformMode::from_launch(["avenue", "--win32-parity", "-w", "-r1024x768x32"], None),
            PlatformMode::Win32
        );
        assert_eq!(PlatformMode::from_launch(["avenue", "-w", "--win32-parity"], None), PlatformMode::Win32);
        for near in
            ["-win32-parity", "--WIN32-PARITY", "--win32", "win32-parity", "--win32-parityx", "--win32-parity:1"]
        {
            assert_eq!(PlatformMode::from_launch(["avenue", near], None), PlatformMode::Mac, "{near}");
        }
    }

    /// Behaviour: `--win32-parity=<value>` asks for Win32 with `1`, `true` or `yes` and for Mac with `0`, `false` or
    /// `no` (any case, blanks ignored); the command line overrides the variable both ways, the last flag wins, and a
    /// value that is neither (`--win32-parity=maybe`, `--win32-parity=`) is not the switch at all. Why: scripts and
    /// the launcher's "extra arguments" field write the boolean form (`--win32-parity=1`), which used to be ignored,
    /// and an explicit `=0` must be able to turn off a variable inherited from the environment.
    #[test]
    fn the_flag_takes_an_explicit_boolean_value() {
        for on in ["--win32-parity=1", "--win32-parity=true", "--win32-parity=YES", "--win32-parity= yes "] {
            assert_eq!(PlatformMode::from_launch(["avenue", on], None), PlatformMode::Win32, "{on}");
            assert_eq!(PlatformMode::from_launch(["avenue", on], Some("0")), PlatformMode::Win32, "{on}");
        }
        for off in ["--win32-parity=0", "--win32-parity=false", "--win32-parity=No"] {
            assert_eq!(PlatformMode::from_launch(["avenue", off], None), PlatformMode::Mac, "{off}");
            assert_eq!(PlatformMode::from_launch(["avenue", off], Some("1")), PlatformMode::Mac, "{off}");
        }
        for neither in ["--win32-parity=maybe", "--win32-parity=", "--win32-parity=2"] {
            assert_eq!(PlatformMode::from_launch(["avenue", neither], None), PlatformMode::Mac, "{neither}");
            assert_eq!(PlatformMode::from_launch(["avenue", neither], Some("1")), PlatformMode::Win32, "{neither}");
        }
        let last = |line: [&str; 3]| PlatformMode::from_launch(line, Some("1"));
        assert_eq!(last(["avenue", "--win32-parity", "--win32-parity=0"]), PlatformMode::Mac);
        assert_eq!(last(["avenue", "--win32-parity=0", "--win32-parity"]), PlatformMode::Win32);
        assert_eq!(last(["avenue", "--win32-parity=false", "--win32-parity=maybe"]), PlatformMode::Mac);
        assert_eq!(cli_flag_value("--win32-parity"), Some(true));
        assert_eq!(cli_flag_value("--win32-parity=1"), Some(true));
        assert_eq!(cli_flag_value("--win32-parity=0"), Some(false));
        assert_eq!(cli_flag_value("--win32-parity=off"), None);
        assert_eq!(cli_flag_value("--vanilla"), None);
    }

    /// Behaviour: the variable asks for Win32 with `1`, `true` or `yes` in any case, blanks around it ignored;
    /// absent, empty, `0` or any other value leaves Mac. Why: the launcher passes `AVENUE_WIN32_PARITY=1`, and the
    /// accepted values are the ones `AVENUE_VANILLA` takes.
    #[test]
    fn the_variable_asks_for_win32_with_1_true_or_yes() {
        for on in ["1", "true", "TRUE", "True", "yes", "YES", " 1 ", "\tyes\n"] {
            assert_eq!(PlatformMode::from_launch(["avenue"], Some(on)), PlatformMode::Win32, "{on:?}");
        }
        for off in ["0", "", " ", "false", "no", "on", "2", "win32", "1 1"] {
            assert_eq!(PlatformMode::from_launch(["avenue"], Some(off)), PlatformMode::Mac, "{off:?}");
        }
        assert_eq!(PlatformMode::from_launch(["avenue"], None), PlatformMode::Mac);
    }

    /// Behaviour: either source alone asks for Win32, both together too, and a variable set to `0` does not undo
    /// the flag. Why: the two sources are alternatives (the launcher uses the variable, a shell the flag); only an
    /// explicit `--win32-parity=0` on the command line turns the mode off.
    #[test]
    fn the_flag_and_the_variable_together() {
        let line = ["avenue", "--win32-parity"];
        assert_eq!(PlatformMode::from_launch(line, Some("1")), PlatformMode::Win32);
        assert_eq!(PlatformMode::from_launch(line, Some("0")), PlatformMode::Win32);
        assert_eq!(PlatformMode::from_launch(line, Some("")), PlatformMode::Win32);
        assert_eq!(PlatformMode::from_launch(["avenue"], Some("yes")), PlatformMode::Win32);
    }

    /// Behaviour: `with_mode` sets the mode of the calling thread only, nests, and puts the previous mode back on
    /// return and on a panic; a thread started inside it sees the process-wide mode. Why: tests of both modes run in
    /// parallel threads of one process and must never see each other's mode.
    #[test]
    fn with_mode_overrides_only_the_calling_thread() {
        assert_eq!(current(), PlatformMode::Mac);
        let inside = with_mode(PlatformMode::Win32, || {
            let here = current();
            let other = fresh_thread_mode();
            let nested = with_mode(PlatformMode::Mac, current);
            (here, other, nested, current(), is_win32_parity())
        });
        assert_eq!(inside, (PlatformMode::Win32, PlatformMode::Mac, PlatformMode::Mac, PlatformMode::Win32, true));
        assert_eq!(current(), PlatformMode::Mac);
        let unwound = std::panic::catch_unwind(|| with_mode(PlatformMode::Win32, || panic!("inside")));
        assert!(unwound.is_err());
        assert_eq!(current(), PlatformMode::Mac);
    }

    /// Behaviour: a panic inside a nested `with_mode` puts back the enclosing override, not the process-wide mode, and
    /// the enclosing override goes in turn when it returns. Why: a test that catches a panic while running in one mode
    /// must go on in that mode.
    #[test]
    fn a_panic_in_a_nested_override_restores_the_enclosing_one() {
        let after_the_panic = with_mode(PlatformMode::Win32, || {
            let caught = std::panic::catch_unwind(|| with_mode(PlatformMode::Mac, || panic!("inside")));
            let message = caught.expect_err("the nested call panicked").downcast_ref::<&str>().copied();
            (message, current())
        });
        assert_eq!(after_the_panic, (Some("inside"), PlatformMode::Win32));
        assert_eq!(current(), PlatformMode::Mac);
    }

    /// Behaviour: the names scripts and logs see are `mac` and `win32`. Why: the Lua `platform_mode()` query
    /// answers them and scenarios compare against these exact strings.
    #[test]
    fn the_names_are_mac_and_win32() {
        assert_eq!(PlatformMode::Mac.name(), "mac");
        assert_eq!(PlatformMode::Win32.name(), "win32");
    }
}
