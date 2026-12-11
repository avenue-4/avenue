//! A stand-in for the game's `host` import module, so the guest side of `export!` runs in a native unit test.
//!
//! It answers the calls the way `av_mods::wasm::imports` does: a `view` returns the length of the staged answer
//! and `view_read` copies it; `view_into` writes the answer straight into the guest's buffer when it fits. An
//! answer is looked up by the query number and the argument bytes a test seeded; a query with no seeded answer gets
//! no bytes, as a host that was lent no view. Everything else the guest sends is recorded for the test to read.

use std::cell::RefCell;

/// What the guest sent, and the answers it will get.
#[derive(Default)]
pub(super) struct FakeHost {
    /// `(query number, argument bytes, answer bytes)`.
    answers: Vec<(u32, Vec<u8>, Vec<u8>)>,
    /// The answer of the last `view` or `view_into`, for `view_read`.
    staged: Vec<u8>,
    pub(super) asked: Vec<u32>,
    pub(super) commands: Vec<Vec<u8>>,
    pub(super) logs: Vec<String>,
    pub(super) subscribed: Vec<u32>,
    pub(super) declared: Vec<(u32, Vec<u8>)>,
}

impl FakeHost {
    /// Makes `answer` the reply to the query `number` asked with `argument`.
    pub(super) fn answer(&mut self, number: u32, argument: Vec<u8>, answer: Vec<u8>) {
        self.answers.push((number, argument, answer));
    }

    /// The commands the guest sent, decoded; a command that does not decode fails the test.
    pub(super) fn decoded_commands(&self) -> Vec<crate::command::Command> {
        self.commands
            .iter()
            .map(|bytes| crate::wire::from_bytes(bytes).expect("the guest sends commands that decode"))
            .collect()
    }

    /// The rules the guest's commands leave, folded as the game folds them.
    pub(super) fn rules(&self) -> crate::rules::RuleSet {
        let mut rules = crate::rules::RuleSet::new();
        for command in self.decoded_commands() {
            if let crate::command::Command::Rules(rule) = command {
                rules.apply(&rule);
            }
        }
        rules
    }

    fn stage(&mut self, number: u32, argument: &[u8]) -> u32 {
        self.asked.push(number);
        self.staged = self
            .answers
            .iter()
            .find(|(n, a, _)| *n == number && a == argument)
            .map(|(_, _, answer)| answer.clone())
            .unwrap_or_default();
        u32::try_from(self.staged.len()).expect("a test answer fits")
    }
}

thread_local! {
    static HOST: RefCell<FakeHost> = RefCell::new(FakeHost::default());
}

/// Runs `f` on this thread's fake host.
pub(super) fn with<R>(f: impl FnOnce(&mut FakeHost) -> R) -> R {
    HOST.with(|host| f(&mut host.borrow_mut()))
}

/// The `length` bytes the guest passed at `pointer`.
///
/// # Safety
/// `pointer` points to `length` readable bytes that live for the call.
unsafe fn read<'a>(pointer: *const u8, length: u32) -> &'a [u8] {
    if length == 0 {
        return &[];
    }
    // SAFETY: the caller's contract.
    unsafe { std::slice::from_raw_parts(pointer, length as usize) }
}

/// Copies `bytes` to `out`.
///
/// # Safety
/// `out` points to at least `bytes.len()` writable bytes.
unsafe fn write(out: *mut u8, bytes: &[u8]) {
    // SAFETY: the caller's contract; the staged answer and the guest's buffer never overlap.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) }
}

pub(super) unsafe fn host_command(pointer: *const u8, length: u32) {
    // SAFETY: the guest passes `length` bytes it owns for the call.
    let bytes = unsafe { read(pointer, length) }.to_vec();
    with(|host| host.commands.push(bytes));
}

pub(super) unsafe fn host_log(pointer: *const u8, length: u32) {
    // SAFETY: the guest passes `length` bytes it owns for the call.
    let line = String::from_utf8_lossy(unsafe { read(pointer, length) }).into_owned();
    with(|host| host.logs.push(line));
}

pub(super) fn host_rand() -> u32 {
    4
}

pub(super) unsafe fn host_spawn_job(_kind: u32, _pointer: *const u8, _length: u32, _join_after_ticks: u32) -> u32 {
    1
}

pub(super) unsafe fn host_view(query: u32, pointer: *const u8, length: u32) -> u32 {
    // SAFETY: the guest passes `length` bytes it owns for the call.
    let argument = unsafe { read(pointer, length) };
    with(|host| host.stage(query, argument))
}

pub(super) unsafe fn host_view_read(pointer: *mut u8) {
    let staged = with(|host| std::mem::take(&mut host.staged));
    // SAFETY: the guest made room for the length `view` returned, which is the staged answer's.
    unsafe { write(pointer, &staged) }
}

pub(super) unsafe fn host_view_into(query: u32, pointer: *const u8, length: u32, out: *mut u8, capacity: u32) -> u32 {
    // SAFETY: the guest passes `length` bytes it owns for the call.
    let argument = unsafe { read(pointer, length) };
    let needed = with(|host| host.stage(query, argument));
    if needed <= capacity {
        let staged = with(|host| std::mem::take(&mut host.staged));
        // SAFETY: the guest's buffer has `capacity` bytes, and the answer is not longer.
        unsafe { write(out, &staged) }
    }
    needed
}

pub(super) unsafe fn host_car(_pointer: *const u8, _length: u32) {}

pub(super) unsafe fn host_job_output(_pointer: *const u8, _length: u32) {}

pub(super) fn host_subscribe(hook: u32) {
    with(|host| host.subscribed.push(hook));
}

pub(super) fn host_share(_fraction: f32) {}

pub(super) unsafe fn host_declare(what: u32, pointer: *const u8, length: u32) {
    // SAFETY: the guest passes `length` bytes it owns for the call.
    let payload = unsafe { read(pointer, length) }.to_vec();
    with(|host| host.declared.push((what, payload)));
}
