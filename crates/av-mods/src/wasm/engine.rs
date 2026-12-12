//! The wasmtime engine with the limits the game needs, and the thread that ticks its epoch.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use wasmtime::{Config, Linker, OptLevel};

use super::aot::{AotCache, CacheOutcome};
use super::imports::{self, State};
use super::instance::Module;
use crate::error::WasmError;
use crate::runtime::limits::{EPOCH_TICK_US, Timing};

/// The most native stack, in bytes, a guest's wasm frames may use before the call traps. A fixed number keeps the
/// depth a guest can reach the same on every platform, and keeping it well below the host thread's native stack
/// makes runaway recursion trap instead of overflowing the native stack and taking the game down.
pub(super) const GUEST_STACK_BYTES: usize = 256 * 1024;

/// Whether play code also counts fuel. Fuel is a deterministic run's clock and limit; in play the epoch deadline is
/// the only hang guard, so play code carries no fuel decrement and host code neither gives nor reads fuel there.
const PLAY_COUNTS_FUEL: bool = false;

/// Whether an engine of `timing` counts fuel.
const fn meters_fuel(timing: Timing) -> bool {
    match timing {
        Timing::Play => PLAY_COUNTS_FUEL,
        Timing::Deterministic => true,
    }
}

/// The compiler, the host functions every guest links against, and the epoch ticker. Made once, on the first wasm
/// mod.
pub(crate) struct Engine {
    inner: wasmtime::Engine,
    timing: Timing,
    /// The host imports, linked once and shared by every module this engine compiles.
    linker: Linker<State>,
    /// The on-disk cache of compiled modules; play only.
    aot: Option<AotCache>,
    /// Play only; held for its drop, which stops the thread.
    _ticker: Option<EpochTicker>,
}

impl Engine {
    /// The engine of `timing` ([`Engine::config`]) with no compile cache. The ticker thread starts only for
    /// `Timing::Play`.
    #[cfg(test)]
    pub(crate) fn new(timing: Timing) -> Result<Engine, WasmError> {
        Self::with_aot(timing, None)
    }

    /// [`Engine::new`] reading and filling `aot`, the on-disk cache of compiled modules, in play. A deterministic
    /// engine ignores the cache and compiles every module as it always did.
    pub(crate) fn with_aot(timing: Timing, aot: Option<AotCache>) -> Result<Engine, WasmError> {
        let config = Self::config(timing);
        let inner = wasmtime::Engine::new(&config).map_err(|e| WasmError::Compile(e.to_string()))?;
        let linker = build_linker(&inner).map_err(|e| WasmError::Compile(e.to_string()))?;
        let ticker = match timing {
            Timing::Play => Some(EpochTicker::start(inner.clone())?),
            Timing::Deterministic => None,
        };
        let aot = aot.filter(|_| timing == Timing::Play);
        Ok(Engine { inner, timing, linker, aot, _ticker: ticker })
    }

    /// Whether this engine counts fuel, so a store of it may be given fuel and asked how much is left.
    pub(crate) fn metered(&self) -> bool {
        meters_fuel(self.timing)
    }

    /// The wasmtime settings a runtime engine of `timing` is built with: Cranelift at `speed`, NaN canonicalization
    /// on, threads and relaxed SIMD off, fuel when [`meters_fuel`] says so, and epoch checks in play only (a
    /// deterministic run never ticks the epoch). Play compiles on several threads; a deterministic run on one.
    pub(super) fn config(timing: Timing) -> Config {
        let play = timing == Timing::Play;
        let mut config = Config::new();
        config.max_wasm_stack(GUEST_STACK_BYTES);
        config.cranelift_opt_level(OptLevel::Speed);
        config.parallel_compilation(play);
        config.consume_fuel(meters_fuel(timing));
        config.epoch_interruption(play);
        config.cranelift_nan_canonicalization(true);
        config.wasm_relaxed_simd(false);
        // Core threads (`wasm_threads`) are compiled out of this wasmtime (its `threads` feature is off), so shared
        // memories cannot exist; the shared-everything proposal is switched off explicitly.
        config.wasm_shared_everything_threads(false);
        config
    }

    /// The wasmtime settings of a provider engine (the persistent route instance of contract section 6): the
    /// settings of [`Engine::config`] with fuel counted in both timings, because a store flag alone cannot add the
    /// compiler's fuel instrumentation and a provider call is bounded by fuel in play too. Play keeps the epoch
    /// checks as the live watchdog; a deterministic run has none. The settings differ from the hook engine's, so
    /// compiled provider code never shares a compile-cache folder with hook code.
    pub(crate) fn provider_config(timing: Timing) -> Config {
        let mut config = Self::config(timing);
        config.consume_fuel(true);
        config
    }

    /// Whether this engine reads and fills a compile cache.
    pub(crate) fn has_aot(&self) -> bool {
        self.aot.is_some()
    }

    /// Makes a play engine read and fill `aot` from now on; the modules it compiled before stay as they are. A
    /// deterministic engine ignores it.
    pub(crate) fn use_aot(&mut self, aot: AotCache) {
        if self.timing == Timing::Play {
            self.aot = Some(aot);
        }
    }

    /// Compiles a module and checks that every import it asks for is one the host provides.
    pub(crate) fn compile(&self, bytes: &[u8]) -> Result<Module, WasmError> {
        self.compile_cached(bytes).map(|(module, _)| module)
    }

    /// [`Engine::compile`], loading the compiled code from the cache when it is there, and saying what the cache did
    /// (`None` without one).
    pub(crate) fn compile_cached(&self, bytes: &[u8]) -> Result<(Module, Option<CacheOutcome>), WasmError> {
        let compile = |e: wasmtime::Error| WasmError::Compile(e.to_string());
        let (module, outcome) = match &self.aot {
            Some(cache) => {
                let (module, outcome) = cache.load_or_compile(&self.inner, bytes).map_err(compile)?;
                (module, Some(outcome))
            }
            None => (jit(&self.inner, bytes).map_err(compile)?, None),
        };
        let pre = self.linker.instantiate_pre(&module).map_err(compile)?;
        Ok((Module::new(self.inner.clone(), self.timing, self.metered(), pre), outcome))
    }
}

/// Compiles a module from wasm without the cache. Every such compile of the runtime goes through here.
fn jit(engine: &wasmtime::Engine, bytes: &[u8]) -> wasmtime::Result<wasmtime::Module> {
    #[cfg(test)]
    super::aot::probe::JIT_COMPILES.with(|count| count.set(count.get() + 1));
    wasmtime::Module::from_binary(engine, bytes)
}

/// Fills the compile cache from any thread, with an engine configured like the game's play engine, so the game's
/// own load of the same bytes is a cache hit and compiles nothing. No ticker and no linker: it never runs a guest.
pub(crate) struct Precompiler {
    engine: wasmtime::Engine,
    cache: AotCache,
}

impl Precompiler {
    pub(crate) fn new(cache: AotCache) -> Result<Precompiler, WasmError> {
        let engine =
            wasmtime::Engine::new(&Engine::config(Timing::Play)).map_err(|e| WasmError::Compile(e.to_string()))?;
        Ok(Precompiler { engine, cache })
    }

    /// Compiles `wasm` into the cache on this thread, unless a valid entry is already there.
    pub(crate) fn precompile(&self, wasm: &[u8]) -> Result<CacheOutcome, WasmError> {
        self.cache.precompile(&self.engine, wasm).map_err(|e| WasmError::Compile(e.to_string()))
    }
}

/// The host functions every guest may import, linked once.
fn build_linker(engine: &wasmtime::Engine) -> wasmtime::Result<Linker<State>> {
    #[cfg(test)]
    tests::LINKERS_BUILT.with(|count| count.set(count.get() + 1));
    let mut linker = Linker::new(engine);
    imports::link(&mut linker)?;
    Ok(linker)
}

/// A thread that advances an engine's epoch once for every [`EPOCH_TICK_US`] of wall time, until it is dropped. It
/// counts elapsed time, not sleeps: a sleep wakes a little late every time, and counting sleeps would stretch every
/// deadline by the sum of those delays.
pub(super) struct EpochTicker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl EpochTicker {
    pub(super) fn start(engine: wasmtime::Engine) -> Result<EpochTicker, WasmError> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("mod-epoch".to_owned())
            .spawn({
                let stop = stop.clone();
                move || {
                    let started = Instant::now();
                    let mut ticked: u128 = 0;
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_micros(EPOCH_TICK_US));
                        let due = started.elapsed().as_micros() / u128::from(EPOCH_TICK_US);
                        while ticked < due {
                            engine.increment_epoch();
                            ticked += 1;
                        }
                    }
                }
            })
            .map_err(|e| WasmError::Start(format!("the epoch ticker did not start: {e}")))?;
        Ok(EpochTicker { stop, thread: Some(thread) })
    }
}

/// What a store does when its epoch deadline passes, given the wall-clock instant the running call must end by:
/// interrupt the call once that instant is reached, and otherwise wait the ticks still left (at least one). The
/// epoch is only the alarm: a ticker that ran late catches up with several ticks at once, and without this check
/// that burst cut a call that had started just before it long before its time. With no instant (a deterministic
/// run never sets one) the call is interrupted, as with no callback.
pub(super) fn wall_clock_guard(ends: Option<Instant>) -> wasmtime::UpdateDeadline {
    let Some(ends) = ends else { return wasmtime::UpdateDeadline::Interrupt };
    let left = ends.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return wasmtime::UpdateDeadline::Interrupt;
    }
    let ticks = left.as_micros().div_ceil(u128::from(EPOCH_TICK_US));
    wasmtime::UpdateDeadline::Continue(u64::try_from(ticks).unwrap_or(u64::MAX).max(1))
}

impl Drop for EpochTicker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            // A ticker that panicked has nothing left to report.
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use wasmtime::{Instance, OptLevel, Store, Trap};

    use super::*;

    thread_local! {
        /// How many host-function linkers this thread built.
        pub(super) static LINKERS_BUILT: Cell<usize> = const { Cell::new(0) };
    }

    /// A raw wasmtime engine with the settings of `timing`.
    fn raw(timing: Timing) -> wasmtime::Engine {
        wasmtime::Engine::new(&Engine::config(timing)).expect("the engine is made")
    }

    /// Instantiates `text` (a module with no imports) in a fresh store with its epoch deadline out of reach and
    /// plenty of fuel when the engine counts it.
    fn instantiate(engine: &wasmtime::Engine, text: &str) -> (Store<()>, Instance) {
        let module =
            wasmtime::Module::from_binary(engine, &wat::parse_str(text).expect("valid text")).expect("compiles");
        let mut store = Store::new(engine, ());
        store.set_epoch_deadline(u64::MAX / 2);
        // Fails on an engine that does not count fuel; nothing to give then.
        let _ = store.set_fuel(u64::MAX / 2);
        let instance = Instance::new(&mut store, &module, &[]).expect("instantiates");
        (store, instance)
    }

    /// Behaviour: both engines compile with Cranelift's `speed` level, pinned rather than left to wasmtime's default.
    /// Why: the level is part of the AOT cache key, and a silent change of the default would change the code mods run.
    #[test]
    fn the_engine_compiles_for_speed() {
        for timing in [Timing::Play, Timing::Deterministic] {
            assert_eq!(raw(timing).get_cranelift_opt_level(), Some(OptLevel::Speed), "{timing:?}");
        }
    }

    /// Behaviour: a NaN carrying a payload comes out of float arithmetic as the canonical quiet NaN in both
    /// timings. Why: a guest must see the same float bits on every CPU and in play as in a deterministic run.
    #[test]
    fn nan_canonicalization_stays_on_in_both_timings() {
        let text = r#"(module (func (export "nan") (result i32)
            (i32.reinterpret_f32 (f32.add (f32.reinterpret_i32 (i32.const 0x7fc00001)) (f32.const 1)))))"#;
        for timing in [Timing::Play, Timing::Deterministic] {
            let (mut store, instance) = instantiate(&raw(timing), text);
            let nan = instance.get_typed_func::<(), i32>(&mut store, "nan").expect("exported");
            assert_eq!(nan.call(&mut store, ()).expect("runs"), 0x7fc0_0000, "{timing:?}");
        }
    }

    /// A loop of `n` turns, so a check at its back edge runs.
    const COUNT: &str = r#"(module (func (export "count") (param $n i32) (result i32)
        (loop $on (local.set $n (i32.sub (local.get $n) (i32.const 1))) (br_if $on (local.get $n)))
        (local.get $n)))"#;

    /// Runs `count(1000)` with the epoch already past the store's deadline.
    fn count_past_the_deadline(timing: Timing) -> wasmtime::Result<i32> {
        let engine = raw(timing);
        let (mut store, instance) = instantiate(&engine, COUNT);
        store.set_epoch_deadline(1);
        engine.increment_epoch();
        engine.increment_epoch();
        let count = instance.get_typed_func::<i32, i32>(&mut store, "count").expect("exported");
        count.call(&mut store, 1000)
    }

    /// Behaviour: play code checks the epoch (a call past its deadline traps with an interrupt); deterministic code
    /// has no epoch check at all. Why: in play the epoch is the hang guard; a deterministic run never ticks the epoch
    /// (fuel is its clock and its limit), so the checks there were dead weight on every function entry and loop.
    #[test]
    fn only_a_play_engine_checks_the_epoch() {
        let error = count_past_the_deadline(Timing::Play).expect_err("the deadline is past");
        assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
        assert_eq!(count_past_the_deadline(Timing::Deterministic).expect("no epoch check"), 0);
    }

    /// Fuel `count(n)` uses on a raw engine of `config`.
    fn fuel_of_count(config: &Config, n: i32) -> u64 {
        let engine = wasmtime::Engine::new(config).expect("the engine is made");
        let (mut store, instance) = instantiate(&engine, COUNT);
        let given = store.get_fuel().expect("the engine counts fuel");
        let count = instance.get_typed_func::<i32, i32>(&mut store, "count").expect("exported");
        assert_eq!(count.call(&mut store, n).expect("runs"), 0);
        given - store.get_fuel().expect("the engine counts fuel")
    }

    /// Behaviour: a deterministic engine without epoch checks spends exactly the fuel one with them did, call for
    /// call. Why: fuel is a deterministic run's clock, so dropping the epoch checks must not move a single unit.
    #[test]
    fn deterministic_fuel_does_not_depend_on_epoch_checks() {
        let now = Engine::config(Timing::Deterministic);
        let mut with_epoch = Engine::config(Timing::Deterministic);
        with_epoch.epoch_interruption(true);
        for n in [1, 2, 1000] {
            assert_eq!(fuel_of_count(&now, n), fuel_of_count(&with_epoch, n), "count({n})");
        }
    }

    /// Behaviour: `metered` says whether a store of the engine takes fuel. Why: host code gives and reads fuel only on
    /// an engine that counts it; on one that does not, wasmtime refuses both.
    #[test]
    fn metered_says_whether_the_engine_counts_fuel() {
        for timing in [Timing::Play, Timing::Deterministic] {
            let engine = Engine::new(timing).expect("the engine is made");
            let mut store = Store::new(&engine.inner, ());
            assert_eq!(store.set_fuel(1).is_ok(), engine.metered(), "{timing:?}");
        }
        assert!(Engine::new(Timing::Deterministic).expect("the engine is made").metered());
    }

    /// Behaviour: a play engine has no fuel instrumentation (`metered` is false and a store refuses fuel), while a
    /// deterministic one counts fuel. Why: in play the epoch is the only hang guard, so every function entry and loop
    /// back edge skips the fuel decrement; a deterministic run keeps fuel as its clock and limit.
    #[test]
    fn a_play_engine_has_no_fuel_instrumentation() {
        let play = Engine::new(Timing::Play).expect("the engine is made");
        assert!(!play.metered());
        assert!(Store::new(&play.inner, ()).get_fuel().is_err(), "a play store has no fuel to read");
        let deterministic = Engine::new(Timing::Deterministic).expect("the engine is made");
        assert!(deterministic.metered());
        assert!(Store::new(&deterministic.inner, ()).get_fuel().is_ok());
    }

    /// Behaviour: a play engine's epoch keeps to the wall clock: a store whose deadline is 101 ticks (500 ms) is cut
    /// after 500 ms and within one tick and some scheduling slack of it, not later by every tick's oversleep. Why:
    /// a sleeping thread wakes late by a little on every tick, and counting sleeps instead of elapsed time stretched
    /// every deadline by that much (a quarter-second deadline ran past 320 ms, which over 500 ms is 140 ms late). The
    /// slack is for a busy machine that holds the ticker thread back now and then; it does not grow with the length.
    #[test]
    fn the_epoch_ticker_keeps_to_the_wall_clock() {
        let engine = Engine::new(Timing::Play).expect("the engine is made");
        let (mut store, instance) = instantiate(&engine.inner, r#"(module (func (export "spin") (loop (br 0))))"#);
        let spin = instance.get_typed_func::<(), ()>(&mut store, "spin").expect("exported");
        let ticks = 101;
        store.set_epoch_deadline(ticks);
        let started = Instant::now();
        let error = spin.call(&mut store, ()).expect_err("cut");
        let took = started.elapsed();
        assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
        let deadline = Duration::from_micros((ticks - 1) * EPOCH_TICK_US);
        let late = Duration::from_micros(EPOCH_TICK_US) + Duration::from_millis(80);
        assert!(took >= deadline && took <= deadline + late, "cut after {took:?}");
    }

    /// Behaviour: a provider engine counts fuel in both timings, only its play engine checks the epoch, and its
    /// settings land in a compile-cache folder of their own, apart from the play hook engine's. Why: a provider call
    /// is bounded by fuel in play as well (contract section 6), which compiler instrumentation alone provides; the
    /// epoch stays the live watchdog; and code compiled without fuel checks must never be loaded for a provider.
    #[test]
    fn provider_engine_meters_fuel_in_both_timings() {
        for timing in [Timing::Play, Timing::Deterministic] {
            let engine = wasmtime::Engine::new(&Engine::provider_config(timing)).expect("the engine is made");
            let (mut store, instance) = instantiate(&engine, COUNT);
            let given = store.get_fuel().expect("a provider store counts fuel");
            let count = instance.get_typed_func::<i32, i32>(&mut store, "count").expect("exported");
            assert_eq!(count.call(&mut store, 100).expect("runs"), 0);
            assert!(store.get_fuel().expect("still counted") < given, "{timing:?}: the loop spent no fuel");
        }
        let play = wasmtime::Engine::new(&Engine::provider_config(Timing::Play)).expect("the engine is made");
        let (mut store, instance) = instantiate(&play, COUNT);
        store.set_epoch_deadline(1);
        play.increment_epoch();
        play.increment_epoch();
        let count = instance.get_typed_func::<i32, i32>(&mut store, "count").expect("exported");
        let error = count.call(&mut store, 1000).expect_err("the play provider engine checks the epoch");
        assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
        let deterministic =
            wasmtime::Engine::new(&Engine::provider_config(Timing::Deterministic)).expect("the engine is made");
        let (mut store, instance) = instantiate(&deterministic, COUNT);
        store.set_epoch_deadline(1);
        deterministic.increment_epoch();
        deterministic.increment_epoch();
        let count = instance.get_typed_func::<i32, i32>(&mut store, "count").expect("exported");
        assert_eq!(count.call(&mut store, 1000).expect("no epoch check"), 0);
        // The compile cache names its folder after this hash (`aot::compat_dir_name`).
        let settings = |engine: &wasmtime::Engine| {
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&engine.precompile_compatibility_hash(), &mut hasher);
            std::hash::Hasher::finish(&hasher)
        };
        assert_ne!(
            settings(&play),
            settings(&raw(Timing::Play)),
            "provider code and play hook code share a cache folder"
        );
    }

    /// Behaviour: a burst of epoch ticks does not cut a call before its wall-clock deadline; the call is cut once the
    /// deadline has passed. Why: a ticker the OS held back catches up with several ticks at once, and a call that had
    /// started just before such a burst was cut after 14 ms of its 25 ms.
    #[test]
    fn a_burst_of_ticks_does_not_cut_a_call_early() {
        let engine = Engine::new(Timing::Play).expect("the engine is made");
        let (mut store, instance) = instantiate(&engine.inner, r#"(module (func (export "spin") (loop (br 0))))"#);
        let spin = instance.get_typed_func::<(), ()>(&mut store, "spin").expect("exported");
        let wall = Duration::from_millis(25);
        let started = Instant::now();
        let ends = started + wall;
        store.epoch_deadline_callback(move |_| Ok(wall_clock_guard(Some(ends))));
        store.set_epoch_deadline(1);
        let burst = std::thread::spawn({
            let engine = engine.inner.clone();
            move || {
                for _ in 0..1000 {
                    engine.increment_epoch();
                }
            }
        });
        let error = spin.call(&mut store, ()).expect_err("cut");
        let took = started.elapsed();
        burst.join().expect("the burst ends");
        assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
        assert!(took >= wall, "cut after {took:?}");
    }

    /// Behaviour: the guard interrupts once the instant has passed (or when there is none) and otherwise waits the
    /// ticks left, rounded up and at least one. Why: rounding down would end a call up to a tick early.
    #[test]
    fn the_wall_clock_guard_waits_the_ticks_left() {
        use wasmtime::UpdateDeadline;
        assert!(matches!(wall_clock_guard(None), UpdateDeadline::Interrupt));
        assert!(matches!(wall_clock_guard(Some(Instant::now())), UpdateDeadline::Interrupt));
        let ends = Instant::now() + Duration::from_secs(10);
        let UpdateDeadline::Continue(ticks) = wall_clock_guard(Some(ends)) else { panic!("ten seconds are left") };
        // A few microseconds under ten seconds are left: rounded up, that is the whole ten seconds of ticks.
        assert_eq!(ticks, 10_000_000 / EPOCH_TICK_US);
    }

    /// Behaviour: the host functions are linked once per engine, not once per compiled module. Why: every live enable
    /// or reload compiles, and relinking the whole import surface each time was wasted work on the game thread.
    #[test]
    fn the_linker_is_built_once() {
        let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
        let before = LINKERS_BUILT.with(Cell::get);
        let bytes = wat::parse_file("tests/fixtures/echo.wat").expect("the fixture is valid text format");
        for _ in 0..2 {
            engine.compile(&bytes).expect("the fixture compiles");
        }
        let built = LINKERS_BUILT.with(Cell::get) - before;
        assert!(built <= 1, "{built} linkers for two compiles");
    }
}
