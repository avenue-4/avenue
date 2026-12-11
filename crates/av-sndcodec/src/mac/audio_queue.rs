//! The `AudioQueue` stand-in (the agreed departure from the original in the Mac shim).
//!
//! The original renders each `DirectSound` buffer through a `CoreAudio` output `AudioQueue`
//! (the buffer allocation routine creates it with a buffer callback, which copies the next chunk of
//! the buffer's ring into the `AudioQueueBuffer` that just played and enqueues it again). Here the
//! queue is a callback voice of the port's process-wide cpal mixer
//! (`sound::backend::Mixer::create_callback_voice`); the `AudioQueue` functions the shim imports
//! keep their contract over the library's address space:
//! - a queue reference is a synthetic handle (never dereferenced, like `AudioQueueRef`);
//! - `AudioQueueAllocateBuffer` maps an `AudioQueueBuffer` (its capacity, audio data pointer, byte
//!   size and user data in the `x86_64` layout) and its data block in [`crate::Mem`];
//! - the queue plays its enqueued buffers in order; when one has been played the voice calls the
//!   queue's callback with it ([`pull`]), which is when `CoreAudio` calls it;
//! - rate conversion and gain are the mixer's (linear resampling, `kAudioQueueParam_Volume` 1 ->
//!   voice volume, `kAudioQueueParam_Pan` 13 -> voice pan); the samples are LPCM as the queue's
//!   `AudioStreamBasicDescription` says (the shim always says signed integer, so 8-bit data is read
//!   as signed, as `CoreAudio` would).
//!
//! Without a [`Sink`] (tests, offline sessions, `AVENUE_MUTE=1`) a queue is never pulled and
//! nothing waits for it. The voice's closure runs on the cpal thread and takes the library lock
//! (`state::SND`) only for [`pull`]; the mixer never holds its own lock while calling it, and the
//! shim never waits for the mixer, so the lock order cannot cycle.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use crate::Snd;
use crate::mem::{IMAGE_BASE, SndPtr};
use framework::cast::*;

/// Audio queue buffer callback, and the only callback this module registers.
pub const AUDIO_BUFFER_CALLBACK: u64 = IMAGE_BASE + 0x47_7c9c;
/// Size of an `AudioQueueBuffer` (`x86_64`).
pub const AQ_BUFFER_SIZE: usize = 0x38;
/// `kAudioQueueParam_Volume`.
pub const PARAM_VOLUME: u32 = 1;
/// `kAudioQueueParam_Pan`.
pub const PARAM_PAN: u32 = 13;
/// First synthetic queue reference.
const QUEUE_BASE: u64 = 0x0000_7a00_0000_0000;

/// The `AudioStreamBasicDescription` a queue was created with (`x86_64` layout, 40 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Asbd {
    pub sample_rate: f64,
    pub format_id: u32,
    pub format_flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels_per_frame: u32,
    pub bits_per_channel: u32,
}

impl Asbd {
    pub fn read(s: &Snd, a: SndPtr) -> Asbd {
        Asbd {
            sample_rate: f64::from_bits(s.r64(a)),
            format_id: s.r32(a + 8),
            format_flags: s.r32(a + 12),
            bytes_per_packet: s.r32(a + 16),
            frames_per_packet: s.r32(a + 20),
            bytes_per_frame: s.r32(a + 24),
            channels_per_frame: s.r32(a + 28),
            bits_per_channel: s.r32(a + 32),
        }
    }
}

/// One `AudioQueue`.
#[derive(Clone, Debug)]
pub struct Queue {
    /// Creation order (`q<n>` in the log).
    pub index: usize,
    pub format: Asbd,
    pub callback: u64,
    pub user: SndPtr,
    /// Buffers waiting to be played, in order.
    pub enqueued: VecDeque<SndPtr>,
    /// The buffer being played (handed to the callback once played).
    pub playing: Option<SndPtr>,
    pub started: bool,
    pub volume: f32,
    pub pan: f32,
    /// The mixer voice, when a [`Sink`] is attached.
    pub voice: Option<u64>,
}

/// The function a mixer voice calls for the next chunk of a queue.
type PullFn = dyn Fn(u64, &mut Vec<i16>) -> bool + Send + Sync;

/// Where queues play: a mixer and the function its voices call for the next chunk of a queue
/// (`|queue, out| -> bool`, normally [`pull`] on the process-wide instance).
#[derive(Clone)]
pub struct Sink {
    pub mixer: sound::backend::Mixer,
    pub pull: Arc<PullFn>,
}

/// Every `AudioQueue` of the process (part of [`Snd`]).
#[derive(Clone, Default)]
pub struct AudioQueues {
    pub queues: BTreeMap<u64, Queue>,
    created: usize,
    /// `AudioQueueBuffer` -> allocation order (`b<n>` in the log).
    pub buffers: BTreeMap<SndPtr, usize>,
    /// When set, every `AudioQueue` call appends one line (compared with the original's hooked
    /// imports in `tests/dsound_orig.rs`).
    pub log: Option<Vec<String>>,
    pub sink: Option<Sink>,
}

impl std::fmt::Debug for AudioQueues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioQueues")
            .field("queues", &self.queues)
            .field("sink", &self.sink.is_some())
            .finish_non_exhaustive()
    }
}

impl AudioQueues {
    fn note(&mut self, line: String) {
        if let Some(l) = &mut self.log {
            l.push(line);
        }
    }

    fn qname(&self, q: u64) -> String {
        self.queues.get(&q).map_or_else(|| "q?".into(), |x| format!("q{}", x.index))
    }

    fn bname(&self, b: SndPtr) -> String {
        self.buffers.get(&b).map_or_else(|| "b?".into(), |n| format!("b{n}"))
    }
}

/// The creation index of the queue whose reference is `q` (`q<n>` in the log).
pub fn queue_index(q: u64) -> Option<usize> {
    (q >= QUEUE_BASE && (q - QUEUE_BASE).is_multiple_of(0x100)).then(|| ((q - QUEUE_BASE) / 0x100) as usize)
}

/// FNV-1a 64 of `b` (the log's digest of enqueued bytes; same as `oracle_fnv1a`).
pub fn fnv1a(b: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &c in b {
        h ^= u64::from(c);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// `AudioQueueNewOutput(format, callback, user, runloop, mode, flags, &queue)`: a new queue,
/// its reference written to `out_queue`. Returns 0 (noErr).
pub fn new_output(s: &mut Snd, format: SndPtr, callback: u64, user: SndPtr, out_queue: SndPtr) -> i32 {
    let asbd = Asbd::read(s, format);
    let aq = &mut s.aq;
    let index = aq.created;
    aq.created += 1;
    let q = QUEUE_BASE + 0x100 * index as u64;
    let voice = aq.sink.as_ref().map(|k| {
        let pull = k.pull.clone();
        k.mixer.create_callback_voice(
            asbd.channels_per_frame.trunc::<u16>(),
            asbd.sample_rate,
            Box::new(move |out: &mut Vec<i16>| pull(q, out)),
        )
    });
    aq.queues.insert(
        q,
        Queue {
            index,
            format: asbd,
            callback,
            user,
            enqueued: VecDeque::new(),
            playing: None,
            started: false,
            volume: 1.0,
            pan: 0.0,
            voice,
        },
    );
    aq.note(format!(
        "AudioQueueNewOutput q{index} rate={:?} id={:08x} flags={} bpp={} fpp={} bpf={} ch={} bits={} cb={callback:#x}",
        asbd.sample_rate,
        asbd.format_id,
        asbd.format_flags,
        asbd.bytes_per_packet,
        asbd.frames_per_packet,
        asbd.bytes_per_frame,
        asbd.channels_per_frame,
        asbd.bits_per_channel
    ));
    s.w64(out_queue, q);
    0
}

/// `AudioQueueSetProperty(queue, id, &value, size)`: recorded only (the shim sets
/// `kAudioQueueProperty_EnableTimePitch` '`q_tp`' = 1, which changes nothing at rate 1). The
/// value comes by value: the shim's only caller passes a 4-byte local.
pub fn set_property(s: &mut Snd, q: u64, id: u32, v: u32, size: u32) -> i32 {
    let n = s.aq.qname(q);
    s.aq.note(format!("AudioQueueSetProperty {n} id={id:08x} size={size} v={v}"));
    0
}

/// `AudioQueueAllocateBuffer(queue, capacity, &buffer)`: an `AudioQueueBuffer` with a data
/// block of `capacity` bytes (byte size 0). Returns the status and the buffer (the original's
/// out parameter is a local of the caller).
pub fn allocate_buffer(s: &mut Snd, q: u64, capacity: u32) -> (i32, SndPtr) {
    let b = s.alloc(AQ_BUFFER_SIZE, "AudioQueueBuffer");
    let d = s.alloc(capacity as usize, "AudioQueueBuffer data");
    s.w32(b, capacity);
    s.w64(b + 8, d);
    s.w32(b + 0x10, 0);
    let n = s.aq.buffers.len();
    s.aq.buffers.insert(b, n);
    let qn = s.aq.qname(q);
    s.aq.note(format!("AudioQueueAllocateBuffer {qn} b{n} size={capacity}"));
    (0, b)
}

/// `AudioQueueEnqueueBuffer(queue, buffer, 0, NULL)`: queued behind the others.
pub fn enqueue_buffer(s: &mut Snd, q: u64, b: SndPtr) -> i32 {
    let len = s.r32(b + 0x10);
    let data = s.r64(b + 8);
    let h = fnv1a(s.bytes(data, len as usize));
    let (qn, bn) = (s.aq.qname(q), s.aq.bname(b));
    s.aq.note(format!("AudioQueueEnqueueBuffer {qn} {bn} bytes={len} fnv={h:016x}"));
    if let Some(x) = s.aq.queues.get_mut(&q) {
        x.enqueued.push_back(b);
    }
    0
}

/// `AudioQueueStart(queue, NULL)`: the voice starts pulling.
pub fn start(s: &mut Snd, q: u64) -> i32 {
    let qn = s.aq.qname(q);
    s.aq.note(format!("AudioQueueStart {qn}"));
    let aq = &mut s.aq;
    if let Some(x) = aq.queues.get_mut(&q) {
        x.started = true;
        if let (Some(v), Some(k)) = (x.voice, &aq.sink) {
            k.mixer.play(v);
        }
    }
    0
}

/// `AudioQueueSetParameter(queue, id, value)`: volume (1) and pan (13) go to the voice.
pub fn set_parameter(s: &mut Snd, q: u64, id: u32, value: f32) -> i32 {
    let qn = s.aq.qname(q);
    s.aq.note(format!("AudioQueueSetParameter {qn} id={id} v={:08x}", value.to_bits()));
    let aq = &mut s.aq;
    if let Some(x) = aq.queues.get_mut(&q) {
        match id {
            PARAM_VOLUME => x.volume = value,
            PARAM_PAN => x.pan = value,
            _ => {}
        }
        if let (Some(v), Some(k)) = (x.voice, &aq.sink) {
            match id {
                PARAM_VOLUME => k.mixer.set_volume(v, value),
                PARAM_PAN => k.mixer.set_pan(v, value),
                _ => {}
            }
        }
    }
    0
}

/// `AudioQueueDispose(queue, immediate)`: the voice is released.
pub fn dispose(s: &mut Snd, q: u64, immediate: bool) -> i32 {
    let qn = s.aq.qname(q);
    s.aq.note(format!("AudioQueueDispose {qn} immediate={}", u8::from(immediate)));
    let aq = &mut s.aq;
    if let Some(x) = aq.queues.remove(&q)
        && let (Some(v), Some(k)) = (x.voice, &aq.sink)
    {
        k.mixer.release(v);
    }
    0
}

/// The voice of queue `q` needs its next chunk: the buffer it just played goes to the queue's
/// callback (which may enqueue it again), then the next enqueued buffer's bytes are decoded into
/// `out` as the queue format says. False when nothing is enqueued (or the queue is gone).
pub fn pull(s: &mut Snd, q: u64, out: &mut Vec<i16>) -> bool {
    let Some(x) = s.aq.queues.get_mut(&q) else { return false };
    if !x.started {
        return false;
    }
    if let Some(done) = x.playing.take() {
        let (cb, user) = (x.callback, x.user);
        if cb == AUDIO_BUFFER_CALLBACK {
            // Unlike the original game, a buffer object released while its queue still runs does
            // not leave the callback reading freed memory. The original's callback then finds the
            // stop flag that the destructor's stop call set, and does not enqueue. The port treats
            // an unmapped object as exactly that: nothing is enqueued.
            if user == 0 || s.is_mapped(user, super::dsound_mac::BUFFER_SIZE) {
                super::dsound_mac::audio_buffer_callback(s, user, q, done);
            }
        } else {
            panic!("AudioQueue callback {cb:#x} is not the shim's AudioBufferCallback");
        }
    }
    let Some(x) = s.aq.queues.get_mut(&q) else { return false };
    let Some(b) = x.enqueued.pop_front() else { return false };
    x.playing = Some(b);
    let f = x.format;
    let len = s.r32(b + 0x10) as usize;
    let data = s.r64(b + 8);
    decode_lpcm(s.bytes(data, len), &f, out);
    // An empty buffer yields no audio. It still counts as played (its completion callback runs
    // on the next pull), but the caller must see "nothing to play" instead of an empty chunk.
    !out.is_empty()
}

/// Interleaved 16-bit samples from LPCM bytes of `f` (8-bit read as signed, the shim's ASBD says
/// signed integer; 24/32-bit keep the top 16 bits).
pub fn decode_lpcm(bytes: &[u8], f: &Asbd, out: &mut Vec<i16>) {
    match f.bits_per_channel {
        8 => out.extend(bytes.iter().map(|&b| i16::from(b.cast_signed()) << 8)),
        24 => out.extend(bytes.as_chunks::<3>().0.iter().map(|c| i16::from_le_bytes([c[1], c[2]]))),
        32 => out.extend(bytes.as_chunks::<4>().0.iter().map(|c| i16::from_le_bytes([c[2], c[3]]))),
        _ => out.extend(bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]]))),
    }
}

/// Plays the library's queues on the process-wide cpal mixer: every queue created from now on
/// gets a callback voice whose closure pulls through [`crate::state::SND`] (S12 calls this when
/// it starts the output; `AVENUE_MUTE=1` never starts the cpal stream, so the voices are never
/// pulled).
pub fn attach_process_output(s: &mut Snd) {
    s.aq.sink = Some(Sink {
        mixer: sound::backend::mixer().clone(),
        pull: Arc::new(|q, out| crate::state::SND.with(|s| pull(s, q, out))),
    });
}

#[cfg(test)]
mod tests;
