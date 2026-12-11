//! Background pre-decode worker of the model loader.
//! On Windows the loader's work runs on a thread of its own; on macOS it runs on the main thread (see the parent module). The port's resource objects (`av_res` lookups, `av_scene3d` models and textures, the `IStream`s their readers take) are `Rc`-based and `!Send`, so the 3D/FSH resources themselves can only be built on the main thread.
//! What is `Send` is the byte work underneath: the QFS/RefPack decompression (`framework::refpack::decompress_like_game`) and the container checks of the 3D (`3DMD`/`HEAD`) and FSH (`SHPI` directory) headers. This module runs that work on one worker thread fed through an `mpsc` queue and hands the results back to the main thread, which takes them with [`PortAsyncPredecode::take`] without waiting.
//! The bytes come either with the request ([`PortPredecodeSource::Bytes`]) or from the reader the host registers at boot ([`set_port_async_reader`]: a `Send + Sync` TGI → raw entry bytes lookup over the DBPF files, independent of the `!Send` resource manager).
//! Determinism: the worker never runs in the test kernel's deterministic mode nor in this crate's unit tests ([`port_predecode_threads_allowed`]); there every request is processed inline on the caller's thread, in request order, with the same function as the worker ([`port_predecode_entry`]), so the results are identical.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// The most workers the pool runs.
pub const PORT_PREDECODE_MAX_WORKERS: usize = 4;

/// How many workers the pool runs on a machine with `cores` logical cores: half of them, at least
/// one and at most [`PORT_PREDECODE_MAX_WORKERS`], so the game thread and the render thread keep
/// their cores.
pub fn port_predecode_pool_size(cores: usize) -> usize {
    (cores / 2).clamp(1, PORT_PREDECODE_MAX_WORKERS)
}

/// [`port_predecode_pool_size`] of this machine.
fn port_predecode_default_pool_size() -> usize {
    port_predecode_pool_size(std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
}

/// A resource key `(type, group, instance)`, the `PersistResourceKey` triple as plain data.
pub type PortTgi = (u32, u32, u32);

/// The host's `Send` raw-entry lookup: the stored (possibly QFS-compressed) bytes of a DBPF entry.
pub type PortAsyncReader = Arc<dyn Fn(PortTgi) -> Option<Vec<u8>> + Send + Sync>;

static PORT_ASYNC_READER: Mutex<Option<PortAsyncReader>> = Mutex::new(None);

/// Registers (or with `None` removes) the host's raw-entry lookup the worker uses for
/// [`PortPredecodeSource::Lookup`] requests. The host (`avenue`) calls it at boot.
pub fn set_port_async_reader(reader: Option<PortAsyncReader>) {
    *PORT_ASYNC_READER.lock().unwrap_or_else(PoisonError::into_inner) = reader;
}

/// The registered raw-entry lookup, if any.
pub fn port_async_reader() -> Option<PortAsyncReader> {
    PORT_ASYNC_READER.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Whether the worker thread may run: never in the deterministic mode, never in unit tests.
pub fn port_predecode_threads_allowed() -> bool {
    !cfg!(test) && !framework::clock::deterministic()
}

/// Where the bytes of a request come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortPredecodeSource {
    /// The stored bytes, handed by the caller.
    Bytes(Vec<u8>),
    /// The bytes the registered reader ([`set_port_async_reader`]) answers for the key.
    Lookup,
}

/// The container a decoded entry holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortPredecodedKind {
    /// An 3D model (`3DMD`, then `HEAD`): its total size field and its version.
    S3d { size: u32, major: u16, minor: u16 },
    /// An FSH shape file (`SHPI`): its directory id and the `(name, offset)` of each entry.
    Fsh { directory_id: [u8; 4], entries: Vec<([u8; 4], u32)> },
    /// Any other content (left as bytes).
    Raw,
}

/// One decoded entry, ready for the main thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortPredecoded {
    pub key: PortTgi,
    /// The entry's bytes, decompressed.
    pub bytes: Arc<[u8]>,
    /// Whether the stored bytes were QFS/RefPack-compressed.
    pub was_compressed: bool,
    pub kind: PortPredecodedKind,
}

/// Why a request produced no payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortPredecodeError {
    /// No reader registered, or the reader does not know the key.
    NotFound,
    /// The stored bytes look compressed but do not decompress.
    Corrupt,
}

/// The result of one request.
pub type PortPredecodeResult = Result<PortPredecoded, PortPredecodeError>;

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn tag(b: &[u8], at: usize) -> Option<[u8; 4]> {
    b.get(at..at + 4)?.try_into().ok()
}

/// The container checks of a decompressed entry: 3D (`3DMD` tag + size, `HEAD` tag + size,
/// `u16` major, `u16` minor, as `ResModel` reads them) or FSH (`SHPI`, size, entry count,
/// directory id, then per entry a 4-byte name and an offset, as `ShapeFile` reads them; the
/// size must not exceed the buffer and every offset must lie inside it). Anything else, or a
/// header that does not hold, is [`PortPredecodedKind::Raw`].
pub fn port_classify(bytes: &[u8]) -> PortPredecodedKind {
    if bytes.starts_with(b"3DMD")
        && tag(bytes, 8) == Some(*b"HEAD")
        && let (Some(size), Some(major), Some(minor)) = (u32_le(bytes, 4), u16_le(bytes, 16), u16_le(bytes, 18))
    {
        return PortPredecodedKind::S3d { size, major, minor };
    }
    if bytes.starts_with(b"SHPI")
        && let (Some(size), Some(count), Some(directory_id)) = (u32_le(bytes, 4), u32_le(bytes, 8), tag(bytes, 12))
        && size as usize <= bytes.len()
        && size >= 16
    {
        let mut entries = Vec::new();
        for i in 0..count as usize {
            let at = 16 + 8 * i;
            let (Some(name), Some(off)) = (tag(bytes, at), u32_le(bytes, at + 4)) else {
                return PortPredecodedKind::Raw;
            };
            if off as usize >= size as usize {
                return PortPredecodedKind::Raw;
            }
            entries.push((name, off));
        }
        return PortPredecodedKind::Fsh { directory_id, entries };
    }
    PortPredecodedKind::Raw
}

/// The work of one request, the same on the worker and inline: the bytes (handed or looked up),
/// decompressed when they carry the `RefPack` header, then classified ([`port_classify`]).
pub fn port_predecode_entry(
    key: PortTgi,
    source: PortPredecodeSource,
    reader: Option<&PortAsyncReader>,
) -> PortPredecodeResult {
    let stored = match source {
        PortPredecodeSource::Bytes(b) => b,
        PortPredecodeSource::Lookup => reader.and_then(|r| r(key)).ok_or(PortPredecodeError::NotFound)?,
    };
    let was_compressed = framework::refpack::is_compressed(&stored);
    let bytes = if was_compressed {
        framework::refpack::decompress_like_game(&stored).ok_or(PortPredecodeError::Corrupt)?
    } else {
        stored
    };
    let kind = port_classify(&bytes);
    Ok(PortPredecoded { key, bytes: bytes.into(), was_compressed, kind })
}

struct Request {
    key: PortTgi,
    source: PortPredecodeSource,
}

struct Worker {
    tx: Sender<Request>,
    rx: Receiver<(PortTgi, PortPredecodeResult)>,
    handles: Vec<JoinHandle<()>>,
}

/// The pre-decode queue: a small pool of worker threads in the game, inline processing in the deterministic
/// mode and the tests (see the module doc).
pub struct PortAsyncPredecode {
    worker: Option<Worker>,
    /// Keys requested and not answered yet (a repeated request is dropped).
    pending: HashSet<PortTgi>,
    /// Answers the main thread has not taken yet.
    ready: HashMap<PortTgi, PortPredecodeResult>,
}

impl Default for PortAsyncPredecode {
    fn default() -> Self {
        Self::new()
    }
}

impl PortAsyncPredecode {
    /// The worker when [`port_predecode_threads_allowed`] (else, or when the thread cannot be
    /// spawned, inline).
    pub fn new() -> Self {
        let worker =
            if port_predecode_threads_allowed() { Self::spawn(port_predecode_default_pool_size()) } else { None };
        Self { worker, pending: HashSet::new(), ready: HashMap::new() }
    }

    /// Always inline (no thread).
    pub fn inline() -> Self {
        Self { worker: None, pending: HashSet::new(), ready: HashMap::new() }
    }

    /// A pool of `workers` threads (ignoring the gate of [`port_predecode_threads_allowed`]; the
    /// unit tests use it to exercise the pool). Without a thread it would be inline.
    pub fn threaded(workers: usize) -> Self {
        Self { worker: Self::spawn(workers), pending: HashSet::new(), ready: HashMap::new() }
    }

    /// `workers` threads (at least one) taking requests from one shared queue. None when no thread
    /// could be spawned.
    fn spawn(workers: usize) -> Option<Worker> {
        let (tx, req_rx) = mpsc::channel::<Request>();
        let (res_tx, rx) = mpsc::channel();
        let req_rx = Arc::new(Mutex::new(req_rx));
        let mut handles = Vec::new();
        for n in 0..workers.max(1) {
            let (req_rx, res_tx) = (req_rx.clone(), res_tx.clone());
            let spawned = std::thread::Builder::new().name(format!("sc4-predecode-{n}")).spawn(move || {
                // Ends when every sender is gone (`shutdown` drops it) or the receiver is. The queue
                // is locked only while taking a request, never while decoding it.
                loop {
                    let req = req_rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
                    let Ok(req) = req else { break };
                    let reader = port_async_reader();
                    let r = port_predecode_entry(req.key, req.source, reader.as_ref());
                    if res_tx.send((req.key, r)).is_err() {
                        break;
                    }
                }
            });
            if let Ok(h) = spawned {
                handles.push(h);
            }
        }
        if handles.is_empty() {
            return None;
        }
        Some(Worker { tx, rx, handles })
    }

    /// How many worker threads run (0 inline).
    pub fn workers(&self) -> usize {
        self.worker.as_ref().map_or(0, |w| w.handles.len())
    }

    /// Whether a worker thread is running.
    pub fn is_threaded(&self) -> bool {
        self.worker.is_some()
    }

    /// Queues `key`. False (nothing queued) when it is already pending or answered and not taken.
    /// Inline, the answer is ready on return.
    pub fn request(&mut self, key: PortTgi, source: PortPredecodeSource) -> bool {
        if self.pending.contains(&key) || self.ready.contains_key(&key) {
            return false;
        }
        if let Some(w) = &self.worker
            && w.tx.send(Request { key, source: source.clone() }).is_ok()
        {
            self.pending.insert(key);
            return true;
        }
        let reader = port_async_reader();
        self.ready.insert(key, port_predecode_entry(key, source, reader.as_ref()));
        true
    }

    /// Moves the worker's finished answers into the ready set without blocking; the number moved.
    pub fn poll(&mut self) -> usize {
        let Some(w) = &self.worker else { return 0 };
        let mut n = 0;
        while let Ok((key, r)) = w.rx.try_recv() {
            self.pending.remove(&key);
            self.ready.insert(key, r);
            n += 1;
        }
        n
    }

    /// Takes the answer for `key` (after a [`Self::poll`]); `None` while pending or never asked.
    pub fn take(&mut self, key: PortTgi) -> Option<PortPredecodeResult> {
        self.ready.remove(&key)
    }

    /// Keys still in flight.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Answers waiting to be taken.
    pub fn ready(&self) -> usize {
        self.ready.len()
    }

    /// Stops the worker: the queue closes, the worker finishes the request it is on and the
    /// thread is joined. Unanswered requests are dropped; the inline mode keeps working after it.
    pub fn shutdown(&mut self) {
        if let Some(Worker { tx, rx, handles }) = self.worker.take() {
            drop(tx);
            drop(rx);
            for h in handles {
                let _ = h.join();
            }
        }
        self.pending.clear();
    }
}

impl Drop for PortAsyncPredecode {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use framework::cast::*;

    /// A `RefPack` stream of `data` made of literal runs only (`0xE0 + n/4 - 1` blocks of 4..=112
    /// bytes, the 0xFC..0xFF stop code with the last 0..=3), as `decoderef` reads them.
    fn refpack_literals(input: &[u8]) -> Vec<u8> {
        let n = input.len();
        let mut out = vec![0x10, 0xFB, (n >> 16).trunc::<u8>(), (n >> 8).trunc::<u8>(), n.trunc::<u8>()];
        let mut i = 0;
        while n - i >= 4 {
            let run = ((n - i) / 4 * 4).min(112);
            out.push(0xE0 + (run / 4 - 1).trunc::<u8>());
            out.extend_from_slice(&input[i..i + run]);
            i += run;
        }
        out.push(0xFC + (n - i).trunc::<u8>());
        out.extend_from_slice(&input[i..]);
        out
    }

    fn s3d() -> Vec<u8> {
        let mut b = b"3DMD".to_vec();
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(b"HEAD");
        b.extend_from_slice(&12u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&5u16.to_le_bytes());
        b.resize(40, 0);
        b
    }

    fn fsh() -> Vec<u8> {
        let mut b = b"SHPI".to_vec();
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(b"G264");
        b.extend_from_slice(b"aaaa");
        b.extend_from_slice(&32u32.to_le_bytes());
        b.extend_from_slice(b"bbbb");
        b.extend_from_slice(&36u32.to_le_bytes());
        b.resize(40, 0);
        b
    }

    #[test]
    fn unit_tests_never_spawn_the_worker() {
        assert!(!port_predecode_threads_allowed());
        let p = PortAsyncPredecode::new();
        assert!(!p.is_threaded(), "the deterministic/test path is inline");
    }

    #[test]
    fn pool_size_is_half_the_cores_between_one_and_four() {
        assert_eq!(port_predecode_pool_size(1), 1);
        assert_eq!(port_predecode_pool_size(2), 1);
        assert_eq!(port_predecode_pool_size(4), 2);
        assert_eq!(port_predecode_pool_size(8), 4);
        assert_eq!(port_predecode_pool_size(64), PORT_PREDECODE_MAX_WORKERS);
    }

    #[test]
    fn the_pool_answers_every_request_once_and_joins_on_shutdown() {
        let mut p = PortAsyncPredecode::threaded(3);
        assert_eq!(p.workers(), 3);
        for i in 0..64u32 {
            assert!(p.request((1, 2, i), PortPredecodeSource::Bytes(s3d())));
        }
        let mut got = 0;
        let t0 = std::time::Instant::now();
        while got < 64 && t0.elapsed() < std::time::Duration::from_secs(10) {
            p.poll();
            for i in 0..64u32 {
                if let Some(r) = p.take((1, 2, i)) {
                    assert!(matches!(r.unwrap().kind, PortPredecodedKind::S3d { .. }));
                    got += 1;
                }
            }
        }
        assert_eq!(got, 64);
        assert_eq!(p.pending(), 0);
        p.shutdown();
        assert_eq!(p.workers(), 0);
    }

    #[test]
    fn compressed_s3d_is_decompressed_and_classified() {
        let raw = s3d();
        let packed = refpack_literals(&raw);
        assert!(framework::refpack::is_compressed(&packed));
        let mut p = PortAsyncPredecode::inline();
        assert!(p.request((0x5ad0_e817, 1, 2), PortPredecodeSource::Bytes(packed)));
        let got = p.take((0x5ad0_e817, 1, 2)).expect("inline answers at once").expect("decodes");
        assert!(got.was_compressed);
        assert_eq!(&*got.bytes, &raw[..]);
        assert_eq!(got.kind, PortPredecodedKind::S3d { size: 40, major: 1, minor: 5 });
    }

    #[test]
    fn fsh_directory_is_read_and_bad_offsets_are_raw() {
        assert_eq!(
            port_classify(&fsh()),
            PortPredecodedKind::Fsh { directory_id: *b"G264", entries: vec![(*b"aaaa", 32), (*b"bbbb", 36)] }
        );
        let mut bad = fsh();
        bad[28..32].copy_from_slice(&64u32.to_le_bytes());
        assert_eq!(port_classify(&bad), PortPredecodedKind::Raw, "an offset past the file");
        assert_eq!(port_classify(b"hello"), PortPredecodedKind::Raw);
    }

    #[test]
    fn lookup_uses_the_registered_reader_and_duplicates_are_dropped() {
        set_port_async_reader(Some(Arc::new(|k: PortTgi| (k.2 == 7).then(fsh))));
        let mut p = PortAsyncPredecode::inline();
        assert!(p.request((1, 2, 7), PortPredecodeSource::Lookup));
        assert!(!p.request((1, 2, 7), PortPredecodeSource::Lookup), "answered and not taken");
        assert!(p.request((1, 2, 8), PortPredecodeSource::Lookup));
        assert_eq!(p.ready(), 2);
        assert!(matches!(p.take((1, 2, 7)), Some(Ok(PortPredecoded { kind: PortPredecodedKind::Fsh { .. }, .. }))));
        assert_eq!(p.take((1, 2, 8)), Some(Err(PortPredecodeError::NotFound)));
        set_port_async_reader(None);
        assert!(p.request((1, 2, 7), PortPredecodeSource::Lookup));
        assert_eq!(p.take((1, 2, 7)), Some(Err(PortPredecodeError::NotFound)), "no reader");
        p.shutdown();
        assert_eq!(p.pending(), 0);
    }

    #[test]
    fn truncated_refpack_decodes_to_the_declared_size_like_the_game() {
        let declared = s3d().len();
        let mut packed = refpack_literals(&s3d());
        packed.truncate(12);
        let r = port_predecode_entry((0, 0, 0), PortPredecodeSource::Bytes(packed), None).unwrap();
        assert!(r.was_compressed);
        assert_eq!(r.bytes.len(), declared, "zero-filled to the declared length");
    }
}
