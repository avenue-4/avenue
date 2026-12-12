//! The metered engine provider code is compiled with, and the compiled provider module.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::instance::{self, PState};
use super::session::ProviderFault;
use crate::runtime::limits::{EPOCH_TICK_US, Timing};
use crate::wasm::Engine;

/// The compiler of provider code: [`Engine::provider_config`] (fuel counted in both timings, epoch checks in play),
/// and in play the thread that ticks its epoch. Epochs are per engine, so a play provider engine has its own ticker.
pub struct ProviderEngine {
    inner: wasmtime::Engine,
    timing: Timing,
    _ticker: Option<Ticker>,
}

impl ProviderEngine {
    /// A provider engine of `timing`.
    ///
    /// # Errors
    /// [`ProviderFault::Start`] when wasmtime refuses the settings or the play ticker does not start.
    pub fn new(timing: Timing) -> Result<Arc<ProviderEngine>, ProviderFault> {
        let inner = wasmtime::Engine::new(&Engine::provider_config(timing))
            .map_err(|e| ProviderFault::Start(format!("the provider engine was not made: {e}")))?;
        let ticker = match timing {
            Timing::Play => Some(Ticker::start(inner.clone())?),
            Timing::Deterministic => None,
        };
        Ok(Arc::new(ProviderEngine { inner, timing, _ticker: ticker }))
    }

    /// Compiles `wasm` for providers and links it against the provider imports.
    ///
    /// # Errors
    /// [`ProviderFault::Start`] when the bytes do not compile, or import a function the host does not have or with
    /// another signature.
    pub(crate) fn compile(self: &Arc<Self>, wasm: &[u8]) -> Result<ProviderModule, ProviderFault> {
        let refused = |e: wasmtime::Error| ProviderFault::Start(format!("the provider module was refused: {e}"));
        let module = wasmtime::Module::from_binary(&self.inner, wasm).map_err(refused)?;
        let linker = instance::linker(&self.inner, &module).map_err(refused)?;
        let pre = linker.instantiate_pre(&module).map_err(refused)?;
        Ok(ProviderModule { engine: Arc::clone(self), pre: Arc::new(pre), digest: Sha256::digest(wasm).into() })
    }

    pub(super) fn wasmtime(&self) -> &wasmtime::Engine {
        &self.inner
    }

    pub(super) fn timing(&self) -> Timing {
        self.timing
    }
}

/// Provider code compiled by a [`ProviderEngine`], ready to be instantiated. Cheap to clone.
#[derive(Clone)]
pub(crate) struct ProviderModule {
    pub(super) engine: Arc<ProviderEngine>,
    pub(super) pre: Arc<wasmtime::InstancePre<PState>>,
    /// SHA-256 of the module's bytes: part of the cache key.
    pub(super) digest: [u8; 32],
}

/// A thread that advances an engine's epoch once for every [`EPOCH_TICK_US`] of wall time, until it is dropped. It
/// counts elapsed time rather than sleeps, as the hook engine's ticker does.
struct Ticker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Ticker {
    fn start(engine: wasmtime::Engine) -> Result<Ticker, ProviderFault> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("provider-epoch".to_owned())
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
            .map_err(|e| ProviderFault::Start(format!("the provider epoch ticker did not start: {e}")))?;
        Ok(Ticker { stop, thread: Some(thread) })
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            // A ticker that panicked has nothing left to report.
            let _ = handle.join();
        }
    }
}
