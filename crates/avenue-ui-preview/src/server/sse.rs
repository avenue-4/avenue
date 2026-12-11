//! `GET /events`: server-sent events for the inspector, and the hub the render thread publishes to.
//!
//! The render thread publishes new frames and pushes events to one [`Hub`]; every `/events` connection waits on it
//! and writes what is new. Four kinds of event go out, each one line of JSON:
//!
//! ```text
//! event: frame     data: {"version":N}                       a new picture is ready at /api/frame.png
//! event: reload    data: {"reloads":R,"errors":[...],"sassDisabled":false}   the theme was read again
//! event: log       data: {"name":..,"args":..,"wired":..,"effect":..}       the HUD made a call
//! event: error     data: {"message":".."}                    something that is not a theme error went wrong
//! ```
//!
//! Frames are coalesced: a reader that falls behind gets only the newest version. A `: ping` comment goes out after
//! [`HEARTBEAT`] of quiet, and a reader that hung up is noticed within about a second, so its slot frees itself.

use std::collections::VecDeque;
use std::io::Write;
use std::net::TcpStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::api::{CallLog, FrameRef, ReloadReport};

/// How long a quiet stream waits before it sends a `: ping` comment.
pub const HEARTBEAT: Duration = Duration::from_secs(10);

/// The most `/events` readers at once.
pub const MAX_SSE: usize = 16;

/// How many events (frames aside) are kept for a reader that falls behind.
pub const BACKLOG: usize = 256;

/// How often a waiting stream checks that its reader is still there.
const LIVENESS: Duration = Duration::from_secs(1);

/// What the browser waits before it reconnects a dropped stream, in milliseconds.
const RETRY_MS: u32 = 1000;

/// One event for the inspector.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Frame(u64),
    Reload(ReloadReport),
    Log(CallLog),
    Error(String),
}

impl Event {
    /// The event's name on the wire.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Event::Frame(_) => "frame",
            Event::Reload(_) => "reload",
            Event::Log(_) => "log",
            Event::Error(_) => "error",
        }
    }

    /// The event's data: one line of JSON.
    #[must_use]
    pub fn data(&self) -> String {
        let text = match self {
            Event::Frame(version) => Ok(json!({ "version": version }).to_string()),
            Event::Reload(report) => serde_json::to_string(report),
            Event::Log(log) => serde_json::to_string(log),
            Event::Error(message) => Ok(json!({ "message": message }).to_string()),
        };
        text.unwrap_or_else(|_| "{}".to_owned())
    }

    /// The event as the stream carries it.
    #[must_use]
    pub fn encode(&self) -> String {
        format!("event: {}\ndata: {}\n\n", self.name(), self.data())
    }
}

/// Where a reader is in the hub: the last event and the last frame it was sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    seq: u64,
    version: u64,
}

/// What a wait on the hub found.
#[derive(Clone, Debug, PartialEq)]
pub enum Wait {
    /// New events, oldest first; a new frame comes last.
    Events(Vec<Event>),
    /// Nothing new within the time asked.
    Idle,
    /// The server is stopping.
    Closed,
}

/// What the render thread published.
#[derive(Default)]
struct Published {
    /// The newest frame.
    frame: Option<FrameRef>,
    /// The PNG of a frame, by version, encoded once for every reader.
    png: Option<(u64, Arc<Vec<u8>>)>,
    /// Events other than frames, with their sequence numbers.
    events: VecDeque<(u64, Event)>,
    next_seq: u64,
    closed: bool,
}

/// The render thread's published frame and events, shared with every connection.
#[derive(Default)]
pub struct Hub {
    published: Mutex<Published>,
    changed: Condvar,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Published> {
        self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Publishes a frame when it is newer than the one published; true when it was.
    pub fn publish_frame(&self, frame: FrameRef) -> bool {
        let mut published = self.lock();
        if published.frame.as_ref().is_some_and(|old| old.version >= frame.version) {
            return false;
        }
        published.frame = Some(frame);
        drop(published);
        self.changed.notify_all();
        true
    }

    /// The newest frame's version (0 before the first).
    #[must_use]
    pub fn version(&self) -> u64 {
        self.lock().frame.as_ref().map_or(0, |frame| frame.version)
    }

    /// Adds an event for every reader.
    pub fn push(&self, event: Event) {
        let mut published = self.lock();
        let seq = published.next_seq;
        published.next_seq += 1;
        published.events.push_back((seq, event));
        while published.events.len() > BACKLOG {
            published.events.pop_front();
        }
        drop(published);
        self.changed.notify_all();
    }

    /// The PNG of `version`, when it was encoded already.
    #[must_use]
    pub fn png(&self, version: u64) -> Option<Arc<Vec<u8>>> {
        self.lock().png.as_ref().filter(|(at, _)| *at == version).map(|(_, png)| Arc::clone(png))
    }

    /// Keeps the PNG of `version` for the next reader, unless a newer one is kept already.
    pub fn keep_png(&self, version: u64, png: Arc<Vec<u8>>) {
        let mut published = self.lock();
        if published.png.as_ref().is_none_or(|(at, _)| *at <= version) {
            published.png = Some((version, png));
        }
    }

    /// Ends every stream.
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    /// Whether the server is stopping.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// A cursor for a new reader: only events from now on, and the current frame at once.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        Cursor { seq: self.lock().next_seq, version: 0 }
    }

    /// Waits up to `timeout` for something newer than `cursor`, and moves the cursor past what it returns.
    pub fn wait(&self, cursor: &mut Cursor, timeout: Duration) -> Wait {
        let until = Instant::now() + timeout;
        let mut published = self.lock();
        loop {
            if published.closed {
                return Wait::Closed;
            }
            let mut events: Vec<Event> =
                published.events.iter().filter(|(seq, _)| *seq >= cursor.seq).map(|(_, event)| event.clone()).collect();
            cursor.seq = published.next_seq;
            if let Some(frame) = published.frame.as_ref().filter(|frame| frame.version > cursor.version) {
                cursor.version = frame.version;
                events.push(Event::Frame(frame.version));
            }
            if !events.is_empty() {
                return Wait::Events(events);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Wait::Idle;
            }
            published = self.changed.wait_timeout(published, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }
}

/// Streams events to one reader until it hangs up or the server stops. The answer's head is written here.
pub fn stream(mut socket: &TcpStream, hub: &Hub, heartbeat: Duration) -> std::io::Result<()> {
    socket.write_all(super::http::event_stream_head().as_bytes())?;
    socket.write_all(format!("retry: {RETRY_MS}\n\n").as_bytes())?;
    socket.flush()?;
    let mut cursor = hub.cursor();
    let mut quiet_since = Instant::now();
    loop {
        match hub.wait(&mut cursor, LIVENESS.min(heartbeat)) {
            Wait::Closed => return Ok(()),
            Wait::Events(events) => {
                let text: String = events.iter().map(Event::encode).collect();
                socket.write_all(text.as_bytes())?;
                socket.flush()?;
                quiet_since = Instant::now();
            }
            Wait::Idle => {
                if hung_up(socket) {
                    return Ok(());
                }
                if quiet_since.elapsed() >= heartbeat {
                    socket.write_all(b": ping\n\n")?;
                    socket.flush()?;
                    quiet_since = Instant::now();
                }
            }
        }
    }
}

/// Whether the reader closed its end: a peek that finds the end of the stream. A reader never sends anything on an
/// event stream, so anything else means it is still there.
fn hung_up(socket: &TcpStream) -> bool {
    if socket.set_read_timeout(Some(Duration::from_millis(1))).is_err() {
        return true;
    }
    matches!(socket.peek(&mut [0_u8; 1]), Ok(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(version: u64) -> FrameRef {
        FrameRef { version, width: 1, height: 1, rgba: vec![0, 0, 0, 255].into() }
    }

    #[test]
    fn events_are_one_line_of_json_each() {
        assert_eq!(Event::Frame(7).encode(), "event: frame\ndata: {\"version\":7}\n\n");
        let report = ReloadReport { reloads: 2, errors: Vec::new(), sass_disabled: true };
        assert_eq!(
            Event::Reload(report).encode(),
            "event: reload\ndata: {\"reloads\":2,\"errors\":[],\"sassDisabled\":true}\n\n"
        );
        let log = CallLog { name: "sim.setSpeed".into(), args: json!([3]), wired: true, effect: "speed 3".into() };
        assert_eq!(
            Event::Log(log).encode(),
            "event: log\ndata: {\"name\":\"sim.setSpeed\",\"args\":[3],\"wired\":true,\"effect\":\"speed 3\"}\n\n"
        );
        assert_eq!(Event::Error("a\nb".into()).encode(), "event: error\ndata: {\"message\":\"a\\nb\"}\n\n");
    }

    #[test]
    fn a_new_reader_gets_the_current_frame_then_only_newer_ones() {
        let hub = Hub::default();
        hub.publish_frame(frame(3));
        hub.push(Event::Error("before".into()));
        let mut cursor = hub.cursor();
        assert_eq!(hub.wait(&mut cursor, Duration::ZERO), Wait::Events(vec![Event::Frame(3)]));
        assert_eq!(hub.wait(&mut cursor, Duration::from_millis(5)), Wait::Idle);
        assert!(!hub.publish_frame(frame(2)), "an older frame is not published");
        hub.publish_frame(frame(4));
        hub.publish_frame(frame(5));
        hub.push(Event::Error("after".into()));
        assert_eq!(
            hub.wait(&mut cursor, Duration::ZERO),
            Wait::Events(vec![Event::Error("after".into()), Event::Frame(5)]),
            "frames coalesce to the newest"
        );
        assert_eq!(hub.version(), 5);
    }

    #[test]
    fn a_waiting_reader_wakes_on_a_new_frame() {
        let hub = Arc::new(Hub::default());
        let mut cursor = hub.cursor();
        let publisher = Arc::clone(&hub);
        let started = Instant::now();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            publisher.publish_frame(frame(1));
        });
        assert_eq!(hub.wait(&mut cursor, Duration::from_secs(5)), Wait::Events(vec![Event::Frame(1)]));
        assert!(started.elapsed() < Duration::from_secs(1));
        thread.join().expect("join");
        hub.close();
        assert_eq!(hub.wait(&mut cursor, Duration::from_secs(5)), Wait::Closed);
    }

    #[test]
    fn the_backlog_is_bounded() {
        let hub = Hub::default();
        let mut cursor = hub.cursor();
        for i in 0..BACKLOG + 10 {
            hub.push(Event::Error(i.to_string()));
        }
        let Wait::Events(events) = hub.wait(&mut cursor, Duration::ZERO) else { panic!("events") };
        assert_eq!(events.len(), BACKLOG);
        assert_eq!(events[0], Event::Error("10".into()));
    }

    #[test]
    fn the_png_is_kept_per_version() {
        let hub = Hub::default();
        hub.keep_png(4, Arc::new(vec![4]));
        assert_eq!(hub.png(4).as_deref(), Some(&vec![4]));
        assert_eq!(hub.png(5), None);
        hub.keep_png(3, Arc::new(vec![3]));
        assert_eq!(hub.png(4).as_deref(), Some(&vec![4]), "an older picture never replaces a newer one");
    }
}
