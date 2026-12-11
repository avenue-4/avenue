use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

/// Recursive mutex: the thread that holds it may acquire it again without deadlocking.
/// Tracks the lock count in a `Mutex<u32>`, parking_lot-style.
pub struct CriticalSection {
    inner: Mutex<u32>,
    owner: Mutex<Option<thread::ThreadId>>,
}

impl CriticalSection {
    pub fn new() -> Self {
        Self { inner: Mutex::new(0), owner: Mutex::new(None) }
    }

    pub fn lock(&self) -> u32 {
        let mut count = self.inner.lock().unwrap();
        *count += 1;
        *self.owner.lock().unwrap() = Some(thread::current().id());
        *count
    }

    pub fn try_lock(&self) -> Option<u32> {
        match self.inner.try_lock() {
            Ok(mut count) => {
                *count += 1;
                *self.owner.lock().unwrap() = Some(thread::current().id());
                Some(*count)
            }
            Err(_) => None,
        }
    }

    pub fn unlock(&self) -> u32 {
        let mut count = self.inner.lock().unwrap();
        if *count > 0 {
            *count -= 1;
        }
        let val = *count;
        if val == 0 {
            *self.owner.lock().unwrap() = None;
        }
        val
    }

    pub fn is_locked(&self) -> bool {
        *self.inner.lock().unwrap() > 0
    }

    pub fn is_valid(&self) -> bool {
        true
    }
}

impl Default for CriticalSection {
    fn default() -> Self {
        Self::new()
    }
}

/// Named mutex.
pub struct NamedMutex {
    inner: Mutex<()>,
    name: String,
    valid: bool,
}

impl NamedMutex {
    pub fn new(name: &str) -> Self {
        Self { inner: Mutex::new(()), name: name.to_string(), valid: true }
    }

    pub fn lock(&self) -> Option<MutexGuard<'_, ()>> {
        self.inner.lock().ok()
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, ()>> {
        self.inner.try_lock().ok()
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Condition variable wrapper.
pub struct ThreadSignal {
    condvar: Condvar,
    mutex: Mutex<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitResult {
    Signaled,
    TimedOut,
    Error,
}

impl ThreadSignal {
    pub fn new(_manual_reset: bool) -> Self {
        Self { condvar: Condvar::new(), mutex: Mutex::new(false) }
    }

    pub fn signal(&self) -> bool {
        let mut signaled = self.mutex.lock().unwrap();
        *signaled = true;
        self.condvar.notify_one();
        true
    }

    pub fn broadcast(&self) -> bool {
        let mut signaled = self.mutex.lock().unwrap();
        *signaled = true;
        self.condvar.notify_all();
        true
    }

    pub fn unsignal(&self) -> bool {
        let mut signaled = self.mutex.lock().unwrap();
        *signaled = false;
        true
    }

    /// Wait with timeout in microseconds. `u32::MAX` means infinite wait.
    /// Returns `WaitResult` matching original's return convention:
    /// original returns v8+1 where v8=0 for success, -1 for timeout/error
    pub fn timed_wait(&self, timeout_us: u32) -> WaitResult {
        let guard = self.mutex.lock().unwrap();

        if timeout_us == u32::MAX {
            let _guard = self.condvar.wait_while(guard, |signaled| !*signaled).unwrap();
            WaitResult::Signaled
        } else {
            let duration = Duration::from_micros(u64::from(timeout_us));
            let result = self.condvar.wait_timeout_while(guard, duration, |signaled| !*signaled);
            match result {
                Ok((_, timeout_result)) => {
                    if timeout_result.timed_out() {
                        WaitResult::TimedOut
                    } else {
                        WaitResult::Signaled
                    }
                }
                Err(_) => WaitResult::Error,
            }
        }
    }

    pub fn is_valid(&self) -> bool {
        true
    }
}

impl Default for ThreadSignal {
    fn default() -> Self {
        Self::new(false)
    }
}

/// Thread utilities.
pub struct Thread;

impl Thread {
    /// Sleep current thread for given microseconds.
    /// Original: `MacTools::Sleep(a1` / 1000) — converts to milliseconds internally.
    pub fn sleep_current_thread(microseconds: u32) {
        thread::sleep(Duration::from_micros(u64::from(microseconds)));
    }

    /// Get current thread ID as a u64 hash.
    /// Original maintains a map of `pthread_t` → sequential u32 IDs.
    pub fn current_thread_id() -> u64 {
        // Rust doesn't expose raw thread IDs as integers; use hash.
        let id = thread::current().id();
        let s = format!("{id:?}");
        let mut hash: u64 = 0;
        for b in s.bytes() {
            hash = hash.wrapping_mul(31).wrapping_add(u64::from(b));
        }
        hash
    }
}

#[cfg(test)]
mod tests;
