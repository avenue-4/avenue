//! A system service that keeps a list of things to show on the debug overlay:
//! text lines, bar graphs and strip meters. Entries hold a **reference** to the
//! caller's data and re-read it on every paint, so the caller shares an `Arc` and
//! keeps updating it. Removal is by identity (`Arc::ptr_eq`).
//!
//! The service itself draws nothing. Every change posts or sends a message:
//! show [`MSG_RTD_SHOW`], hide [`MSG_RTD_HIDE`], re-layout [`MSG_RTD_RELAYOUT`];
//! the overlay window (see [`crate::debug_display`]) listens for them.
//!
//! Behaviour kept deliberately:
//! * `AddStripMeter` with labels never sets the entry kind, so it stays 0 (text line).
//!   `RemoveStripMeter` cannot find it, and the overlay gives it a text row. That row
//!   does not draw text: it runs the value dirty check instead, since a text dirty check
//!   on the null string pointer would crash on first paint.
//! * Strip meters (kind 2) get no window in the overlay's layout; they are listed but never shown.
//! * A value is "dirty" only when it moved by **more than 1.0**; the first check after
//!   creation is always dirty; an entry with 0 values never is.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use framework::system_service::SystemServiceInterface;

use crate::ids::*;

/// The caller-owned text of a line entry (`StringInterface*`).
pub type TextSource = Arc<RwLock<String>>;
/// The caller-owned values of a graph entry (`float*` + count).
pub type ValueSource = Arc<RwLock<Vec<f32>>>;

pub fn text_source(s: &str) -> TextSource {
    Arc::new(RwLock::new(s.to_string()))
}

pub fn value_source(v: &[f32]) -> ValueSource {
    Arc::new(RwLock::new(v.to_vec()))
}

/// The RTD uses this as its message server: `post_message` posts a message with a second
/// argument of 0, and `send_message` sends one. Implemented by whoever owns the message loop.
pub trait RtdMessageServer: Send + Sync {
    fn post_message(&self, msg_type: u32);
    fn send_message(&self, msg_type: u32);
}

#[derive(Debug)]
pub enum RtdPayload {
    /// `RTDEntry`: source string + cached copy (`f18`).
    Text { source: TextSource, cached: Mutex<String> },
    /// `RTDValueEntry`: `f40` source, `f48` count, labels, `f60` snapshot.
    Values { source: ValueSource, count: u32, labels: Vec<String>, snapshot: Mutex<Option<Vec<f32>>> },
}

/// One overlay entry. `kind` is the raw `f8` byte (0 text, 1 bar, 2 strip).
#[derive(Debug)]
pub struct RtdEntry {
    kind: u8,
    payload: RtdPayload,
}

impl RtdEntry {
    fn text(source: TextSource) -> Self {
        Self { kind: RTD_KIND_TEXT, payload: RtdPayload::Text { source, cached: Mutex::new(String::new()) } }
    }

    fn values(kind: u8, source: ValueSource, count: u32, labels: Vec<String>) -> Self {
        Self { kind, payload: RtdPayload::Values { source, count, labels, snapshot: Mutex::new(None) } }
    }

    pub fn kind(&self) -> u8 {
        self.kind
    }

    pub fn payload(&self) -> &RtdPayload {
        &self.payload
    }

    /// Text source (`f10`), only for text payloads.
    pub fn text_source(&self) -> Option<&TextSource> {
        match &self.payload {
            RtdPayload::Text { source, .. } => Some(source),
            RtdPayload::Values { .. } => None,
        }
    }

    /// Value source (`f40`), only for value payloads.
    pub fn value_source(&self) -> Option<&ValueSource> {
        match &self.payload {
            RtdPayload::Values { source, .. } => Some(source),
            RtdPayload::Text { .. } => None,
        }
    }

    /// Text currently cached (what the overlay paints).
    pub fn cached_text(&self) -> String {
        match &self.payload {
            RtdPayload::Text { cached, .. } => cached.lock().unwrap().clone(),
            RtdPayload::Values { .. } => String::new(),
        }
    }

    /// Last snapshot of the values (what the overlay paints).
    pub fn snapshot(&self) -> Vec<f32> {
        match &self.payload {
            RtdPayload::Values { snapshot, .. } => snapshot.lock().unwrap().clone().unwrap_or_default(),
            RtdPayload::Text { .. } => Vec::new(),
        }
    }

    pub fn labels(&self) -> &[String] {
        match &self.payload {
            RtdPayload::Values { labels, .. } => labels,
            RtdPayload::Text { .. } => &[],
        }
    }

    /// Refreshes the cache and reports whether it changed.
    ///
    /// Text: compares the cached string with the source (same length, then byte comparison).
    /// If they differ, copies the source into the cache as a C-string, stopping at the first NUL.
    /// A source holding a NUL therefore never compares equal to its cache and is dirty on every check.
    pub fn is_dirty(&self) -> bool {
        match &self.payload {
            RtdPayload::Text { source, cached } => {
                let src = source.read().unwrap();
                let mut c = cached.lock().unwrap();
                if *c == *src {
                    return false;
                }
                *c = src.split('\0').next().unwrap_or("").to_string();
                true
            }
            RtdPayload::Values { source, count, snapshot, .. } => {
                let n = *count as usize;
                let src = source.read().unwrap();
                let read = |i: usize| src.get(i).copied().unwrap_or(0.0);
                let mut snap = snapshot.lock().unwrap();
                // The original compares the snapshot's *capacity* with the count;
                // capacity is 0 until the first `reserve(count)`.
                let capacity = snap.as_ref().map_or(0, std::vec::Vec::len);
                if capacity == n {
                    if n == 0 {
                        return false;
                    }
                    let old = snap.as_ref().unwrap();
                    let changed = (0..n).any(|i| {
                        let d = read(i) - old[i];
                        d < -RTD_DIRTY_THRESHOLD || d > RTD_DIRTY_THRESHOLD
                    });
                    if !changed {
                        return false;
                    }
                }
                if n == 0 {
                    return true;
                }
                *snap = Some((0..n).map(read).collect());
                true
            }
        }
    }
}

/// `RealtimeDebugDisplay`.
pub struct RealtimeDebugDisplay {
    service_id: u32,
    running: bool,
    /// `isVisible`.
    visible: AtomicBool,
    /// `f38`.
    message_server: Mutex<Option<Arc<dyn RtdMessageServer>>>,
    /// `f40` list.
    entries: Mutex<Vec<Arc<RtdEntry>>>,
}

impl Default for RealtimeDebugDisplay {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeDebugDisplay {
    /// `COM_CreateRealtimeDebugDisplay()`.
    pub fn new() -> Self {
        Self {
            service_id: SID_REALTIME_DEBUG_DISPLAY,
            running: false,
            visible: AtomicBool::new(false),
            message_server: Mutex::new(None),
            entries: Mutex::new(Vec::new()),
        }
    }

    /// The interface lookup: [`IID_REALTIME_DEBUG_DISPLAY`] plus the system-service IIDs.
    pub fn supports_interface(iid: u32) -> bool {
        matches!(iid, IID_REALTIME_DEBUG_DISPLAY | IID_SYSTEM_SERVICE | 1)
    }

    /// Stand-in for `GetSystemService(1678128007, 3238549282)`.
    pub fn set_message_server(&self, server: Option<Arc<dyn RtdMessageServer>>) {
        *self.message_server.lock().unwrap() = server;
    }

    fn post(&self, msg: u32) {
        if let Some(ms) = self.message_server.lock().unwrap().clone() {
            ms.post_message(msg);
        }
    }

    fn send(&self, msg: u32) {
        if let Some(ms) = self.message_server.lock().unwrap().clone() {
            ms.send_message(msg);
        }
    }

    pub fn show(&self) {
        self.visible.store(true, Ordering::Relaxed);
        self.post(MSG_RTD_SHOW);
    }

    pub fn hide(&self) {
        self.visible.store(false, Ordering::Relaxed);
        self.post(MSG_RTD_HIDE);
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }

    fn push(&self, e: RtdEntry) -> bool {
        self.entries.lock().unwrap().push(Arc::new(e));
        self.post(MSG_RTD_RELAYOUT);
        true
    }

    fn remove_where(&self, pred: impl Fn(&RtdEntry) -> bool) -> bool {
        let removed = {
            let mut list = self.entries.lock().unwrap();
            match list.iter().position(|e| pred(e)) {
                Some(p) => {
                    list.remove(p);
                    true
                }
                None => false,
            }
        };
        if removed {
            self.send(MSG_RTD_RELAYOUT);
        }
        removed
    }

    pub fn add_line(&self, text: TextSource) -> bool {
        self.push(RtdEntry::text(text))
    }

    pub fn remove_line(&self, text: &TextSource) -> bool {
        self.remove_where(|e| e.kind == RTD_KIND_TEXT && e.text_source().is_some_and(|s| Arc::ptr_eq(s, text)))
    }

    pub fn add_bar_graph(&self, values: ValueSource, count: u32) -> bool {
        self.push(RtdEntry::values(RTD_KIND_BAR_GRAPH, values, count, Vec::new()))
    }

    pub fn add_bar_graph_labeled(&self, values: ValueSource, count: u32, labels: &[&str]) -> bool {
        let labels = labels.iter().map(std::string::ToString::to_string).collect();
        self.push(RtdEntry::values(RTD_KIND_BAR_GRAPH, values, count, labels))
    }

    pub fn remove_bar_graph(&self, values: &ValueSource) -> bool {
        self.remove_where(|e| e.kind == RTD_KIND_BAR_GRAPH && e.value_source().is_some_and(|s| Arc::ptr_eq(s, values)))
    }

    pub fn add_strip_meter(&self, values: ValueSource, count: u32) -> bool {
        self.push(RtdEntry::values(RTD_KIND_STRIP_METER, values, count, Vec::new()))
    }

    /// Kind stays 0 here, as in the original (see module docs).
    pub fn add_strip_meter_labeled(&self, values: ValueSource, count: u32, labels: &[&str]) -> bool {
        let labels = labels.iter().map(std::string::ToString::to_string).collect();
        self.push(RtdEntry::values(RTD_KIND_TEXT, values, count, labels))
    }

    pub fn remove_strip_meter(&self, values: &ValueSource) -> bool {
        self.remove_where(|e| {
            e.kind == RTD_KIND_STRIP_METER && e.value_source().is_some_and(|s| Arc::ptr_eq(s, values))
        })
    }

    /// The `f40` list in insertion order (what `SelfSetArea` walks).
    pub fn entries(&self) -> Vec<Arc<RtdEntry>> {
        self.entries.lock().unwrap().clone()
    }

    /// `Init()`: only acquires the message server (here: nothing to do).
    pub fn init_service(&self) -> bool {
        true
    }

    /// `Shutdown()`: releases the message server and every entry.
    pub fn shutdown_service(&self) -> bool {
        *self.message_server.lock().unwrap() = None;
        self.entries.lock().unwrap().clear();
        true
    }
}

impl SystemServiceInterface for RealtimeDebugDisplay {
    fn service_id(&self) -> u32 {
        self.service_id
    }
    fn set_service_id(&mut self, id: u32) {
        self.service_id = id;
    }
    fn service_priority(&self) -> i32 {
        RTD_PRIORITY
    }
    fn service_tick_priority(&self) -> i32 {
        RTD_PRIORITY
    }
    fn is_service_running(&self) -> bool {
        self.running
    }
    fn set_service_running(&mut self, running: bool) {
        self.running = running;
    }
    fn init(&mut self) -> bool {
        self.init_service()
    }
    fn shutdown(&mut self) -> bool {
        self.shutdown_service()
    }
}

impl framework::accessor::ServiceObject for RealtimeDebugDisplay {}

#[cfg(test)]
mod tests;
