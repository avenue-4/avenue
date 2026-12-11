//! History warehouse: a per-key time series of integer values, each stamped with a date, kept in ordered lists with a maximum size and periodic coalescing of old records.
//! Each list is a doubly linked list in an arena. Index 0 is the sentinel, node indices stay stable across insert and erase, and `next(END)` is the first node and `prev(END)` the last, forming a circular list.
//! The map iterator is kept as a key (`None` = end). The map never loses nodes.
//! Date arguments are only read through `DayNumber()`. Internal functions take the day number directly, and trait methods call `day_number()` once per date, since the date does not change between calls.

use av_iface::msg::{self, MessageId, MessageServer2Ext, Subscriptions};
use av_iface::prelude::ctx;
use av_iface::*;
use av_win::controls::value_support::{Timer, timer_units};
use framework::cast::*;
use framework::date::JulianDate;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

/// Class identifier of the history warehouse.
pub const CLSID_HISTORY_WAREHOUSE: u32 = 0x89ef_a536;
/// Returns the serializable sub-object for this interface id.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// `RecordHistoryData` (Store) message: data1 = key, data2 = value.
pub const MSG_RECORD_HISTORY_DATA: u32 = <msg::RecordHistoryData as MessageId>::ID;
/// `SetSize` message: data1 = key, data2 = maximum size.
pub const MSG_SET_QUEUE_LENGTH: u32 = <msg::SetQueueLength as MessageId>::ID;
/// `DoMessage`: requests the coalesce pass (state 0 -> 1).
pub const MSG_START_COALESCE: u32 = <msg::StartCoalesce as MessageId>::ID;
/// `DoMessage`: the simulator's daily tick (`GetData3` discarded, `DoDailySimulation`).
pub const MSG_DAILY: u32 = <msg::Daily as MessageId>::ID;

/// MSVC uninitialized memory: Write/Read swap this jday for "previous + 1".
const UNINIT_DATE: u32 = 0xcdcd_cdcd;

/// Index of the `HistoryList` sentinel (the libc++ list's `__end_`).
pub const END: usize = 0;

// ---------------------------------------------------------------------------------------------
// std::list<HistoryNode>
// ---------------------------------------------------------------------------------------------

/// A history node: a value, and a date. The date's day number (jday) is stored within the date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryNode {
    pub value: i32,
    pub date: u32,
}

#[derive(Clone, Debug)]
struct Link {
    prev: usize,
    next: usize,
    node: HistoryNode,
}

/// libc++'s `std::list<HistoryNode>` in an arena: index 0 = sentinel (`END`).
#[derive(Clone, Debug)]
pub struct HistoryList {
    links: Vec<Link>,
    free: Vec<usize>,
    /// Number of entries in the list. Typed as u64 as in libc++; Store/Read may write its low 32
    /// bits.
    size: u64,
}

impl Default for HistoryList {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryList {
    pub fn new() -> Self {
        HistoryList {
            links: vec![Link { prev: END, next: END, node: HistoryNode::default() }],
            free: Vec::new(),
            size: 0,
        }
    }
    pub fn len(&self) -> u64 {
        self.size
    }
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }
    /// __end_.__next_ (`begin()`).
    pub fn first(&self) -> usize {
        self.links[END].next
    }
    /// __end_.__prev_ (the last node, or END if empty).
    pub fn last(&self) -> usize {
        self.links[END].prev
    }
    pub fn next(&self, i: usize) -> usize {
        self.links[i].next
    }
    pub fn prev(&self, i: usize) -> usize {
        self.links[i].prev
    }
    /// Day number (jday) of the node. The sentinel has no date: no path of the original reads it.
    pub fn date(&self, i: usize) -> u32 {
        debug_assert!(i != END, "data read from the list sentinel");
        self.links[i].node.date
    }
    pub fn set_date(&mut self, i: usize, d: u32) {
        debug_assert!(i != END, "data written to the list sentinel");
        self.links[i].node.date = d;
    }
    /// Value of the node. On the sentinel, this returns the list's `size`.
    pub fn value(&self, i: usize) -> i32 {
        if i == END { (self.size.trunc::<u32>()).cast_signed() } else { self.links[i].node.value }
    }
    /// Writes the integer value of the node. On the sentinel (empty list), the low 32 bits of the list size are written instead. This quirk is intentionally preserved.
    pub fn set_value(&mut self, i: usize, v: i32) {
        if i == END {
            self.size = (self.size & !0xffff_ffff) | u64::from(v.cast_unsigned());
        } else {
            self.links[i].node.value = v;
        }
    }
    pub fn node(&self, i: usize) -> HistoryNode {
        self.links[i].node
    }
    /// Appends a node to the end of the list.
    pub fn push_back(&mut self, node: HistoryNode) {
        let last = self.last();
        let link = Link { prev: last, next: END, node };
        let i = if let Some(i) = self.free.pop() {
            self.links[i] = link;
            i
        } else {
            self.links.push(link);
            self.links.len() - 1
        };
        self.links[last].next = i;
        self.links[END].prev = i;
        self.size = self.size.wrapping_add(1);
    }
    /// Removes the first node and decrements the size.
    pub fn pop_front(&mut self) {
        let f = self.first();
        if f == END {
            return;
        }
        let (p, n) = (self.links[f].prev, self.links[f].next);
        self.links[p].next = n;
        self.links[n].prev = p;
        self.size = self.size.wrapping_sub(1);
        self.free.push(f);
    }
    /// Unlinks the nodes in [f, l) and frees them.
    pub fn erase(&mut self, f: usize, l: usize) {
        if f == l {
            return;
        }
        let before = self.links[f].prev;
        self.links[before].next = l;
        self.links[l].prev = before;
        let mut i = f;
        while i != l {
            let n = self.links[i].next;
            self.size = self.size.wrapping_sub(1);
            self.free.push(i);
            i = n;
        }
    }
    /// __`list_imp::clear()`.
    pub fn clear(&mut self) {
        *self = HistoryList::new();
    }
    /// The nodes in order (begin..end).
    pub fn nodes(&self) -> Vec<HistoryNode> {
        let mut v = Vec::new();
        let mut i = self.first();
        while i != END {
            v.push(self.links[i].node);
            i = self.links[i].next;
        }
        v
    }
}

/// `DataHistory`: the list, and the maximum size (0 = no limit).
#[derive(Clone, Debug, Default)]
pub struct DataHistory {
    pub list: HistoryList,
    pub max_len: i32,
}

// ---------------------------------------------------------------------------------------------
// cVecRange / cStatVecRange
// ---------------------------------------------------------------------------------------------

/// `VecRange`: begin, end, the base jday, and the list, which is passed separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VecRange {
    pub begin: usize,
    pub end: usize,
    pub base: u32,
}

impl Default for VecRange {
    fn default() -> Self {
        VecRange { begin: END, end: END, base: 0 }
    }
}

impl VecRange {
    /// Builds a range over the list nodes whose day numbers fall between `from` and `to`.
    /// When `inclusive` is set, one node is pulled out at each end so that the regression has neighbours.
    pub fn new(list: &HistoryList, from: u32, to: u32, inclusive: bool) -> VecRange {
        // memset(this, 0, 16): the two null iterators; every path writes both.
        let mut r = VecRange { begin: END, end: END, base: from };
        if inclusive && !list.is_empty() {
            if from > list.date(list.last()) {
                r.end = END;
                r.begin = END;
                if list.first() == END {
                    return r;
                }
                r.begin = list.last();
                return r;
            }
            let first = list.first();
            if to < list.date(first) {
                r.end = first;
                r.begin = first;
                if first == END {
                    return r;
                }
                r.end = list.next(first);
                return r;
            }
        }
        let mut node = list.first();
        let mut found_begin = false;
        let mut found_end = false;
        if node != END {
            loop {
                if !found_begin {
                    if list.date(node) > to {
                        if !inclusive {
                            break;
                        }
                        r.end = node;
                        r.begin = node;
                        if list.first() != node {
                            r.begin = list.prev(node);
                        }
                        if node != END {
                            r.end = list.next(node);
                        }
                        return r;
                    }
                    if list.date(node) >= from {
                        r.begin = node;
                        found_begin = true;
                    }
                }
                if !found_end && found_begin && list.date(node) > to {
                    r.end = node;
                    let b = r.begin;
                    let c = if b == END { b } else { list.next(b) };
                    found_end = true;
                    if c == node && inclusive {
                        if list.first() != b {
                            r.begin = list.prev(b);
                        }
                        if node != END {
                            r.end = list.next(node);
                        }
                    }
                }
                if found_end && found_begin {
                    break;
                }
                node = list.next(node);
                if node == END {
                    break;
                }
            }
        }
        if !found_begin {
            r.begin = END;
        }
        if !found_end {
            r.end = END;
        }
        r
    }

    /// Groups the nodes of the interval by month (0), half-year (1), year (2) or five-year period (3). The first node of each group stays, dated to the group's start, and the others are erased.
    /// The last group of the interval is never closed; this is kept as-is.
    /// The date and key arguments are not needed here. Always returns true.
    pub fn coalesce(&self, list: &mut HistoryList, kind: i32) -> bool {
        let mut group = self.end;
        let mut date = JulianDate::from_jday(0);
        let mut node = self.begin;
        let mut prev_key: i32 = -1000;
        while self.end != node {
            let mut key: i32 = -1000;
            let mut start: Option<(u32, u32)> = None;
            match kind.cast_unsigned() {
                0 => {
                    let d = JulianDate::from_jday(list.date(node));
                    key = d.month().cast_signed();
                    if self.end == group {
                        start = Some((key.cast_unsigned(), d.year()));
                    }
                }
                1 => {
                    let d = JulianDate::from_jday(list.date(node));
                    let y = d.year();
                    let m = d.month();
                    key = (m.wrapping_sub(1) / 6).wrapping_add(y.wrapping_mul(2)).cast_signed();
                    if self.end == group {
                        let m0 = if key & 1 == 0 { 1 } else { 7 };
                        start = Some((m0, d.year()));
                    }
                }
                2 => {
                    let d = JulianDate::from_jday(list.date(node));
                    key = d.year().cast_signed();
                    if self.end == group {
                        start = Some((1, d.year()));
                    }
                }
                3 => {
                    let d = JulianDate::from_jday(list.date(node));
                    key = (d.year() / 5).cast_signed();
                    if self.end == group {
                        // Set(1, 1, Year()): the node's year, not the multiple of 5 (as in the original).
                        start = Some((1, d.year()));
                    }
                }
                _ => {}
            }
            if let Some((m, y)) = start {
                date.set(m, 1, y);
                group = node;
            } else if key != prev_key {
                list.set_date(group, date.jday());
                if group != END {
                    group = list.next(group);
                }
                if group != node {
                    list.erase(group, node);
                }
                group = self.end;
                if list.first() != node {
                    node = list.prev(node);
                }
                key = prev_key;
            }
            prev_key = key;
            node = list.next(node);
        }
        true
    }
}

/// cStatVecRange: the inclusive cVecRange and the statistics of (x = jday - base, y = value).
#[derive(Clone, Copy, Debug, Default)]
pub struct StatVecRange {
    pub range: VecRange,
    pub count: u64,
    /// Sum of the x values.
    pub sum_x: f64,
    /// Sum of the y values.
    pub sum_y: f64,
    pub mean_x: f64,
    pub mean_y: f64,
    pub sd_x: f64,
    pub sd_y: f64,
    /// Pearson correlation.
    pub r: f64,
}

impl StatVecRange {
    /// Creates an inclusive range over the list interval with count 0. If the interval is not empty, computes means, deviations and correlation. The float fields are 0 when the interval is empty.
    pub fn new(list: &HistoryList, from: u32, to: u32) -> StatVecRange {
        let mut s = StatVecRange { range: VecRange::new(list, from, to, true), ..Default::default() };
        s.count = 0;
        if s.range.begin == END {
            return s;
        }
        s.compute_means(list);
        s.compute_standard_deviations(list);
        s.compute_pearsons_correlation(list);
        s
    }

    fn x(&self, list: &HistoryList, i: usize) -> f64 {
        f64::from(list.date(i).wrapping_sub(self.range.base).cast_signed())
    }

    /// Computes the means of the range's values.
    pub fn compute_means(&mut self, list: &HistoryList) {
        self.sum_y = 0.0;
        self.sum_x = 0.0;
        self.count = 0;
        let mut node = self.range.begin;
        let (mut mx, mut my) = (0.0, 0.0);
        if self.range.end != node {
            let mut sx = 0.0f64;
            let mut sy = 0.0f64;
            loop {
                self.count = self.count.wrapping_add(1);
                sy += f64::from(list.value(node));
                self.sum_y = sy;
                sx += self.x(list, node);
                self.sum_x = sx;
                node = list.next(node);
                if self.range.end == node {
                    break;
                }
            }
            if self.count != 0 {
                let n = self.count.cast_signed().to_f64_lossy();
                mx = sx / n;
                my = sy / n;
            }
        }
        self.mean_x = mx;
        self.mean_y = my;
    }

    /// Computes the population standard deviation.
    pub fn compute_standard_deviations(&mut self, list: &HistoryList) {
        let mut ssx = 0.0f64;
        let mut ssy = 0.0f64;
        let mut node = self.range.begin;
        if self.range.end != node {
            loop {
                let dx = self.x(list, node) - self.mean_x;
                ssx += dx * dx;
                let dy = f64::from(list.value(node)) - self.mean_y;
                ssy += dy * dy;
                node = list.next(node);
                if self.range.end == node {
                    break;
                }
            }
        }
        let (mut a, mut b) = (0.0f64, 0.0f64);
        if self.count != 0 {
            let n = self.count.cast_signed().to_f64_lossy();
            a = (ssx / n).sqrt();
            b = (ssy / n).sqrt();
        }
        self.sd_x = a;
        self.sd_y = b;
    }

    /// Computes Pearson's correlation coefficient.
    pub fn compute_pearsons_correlation(&mut self, list: &HistoryList) {
        let sx = self.sd_x;
        let mut r = 0.0f64;
        if sx != 0.0 {
            let sy = self.sd_y;
            if sy != 0.0 && self.count != 0 {
                let mut acc = 0.0f64;
                let mut node = self.range.begin;
                if self.range.end != node {
                    loop {
                        let zx = (self.x(list, node) - self.mean_x) / sx;
                        let zy = (f64::from(list.value(node)) - self.mean_y) / sy;
                        acc += zy * zx;
                        node = list.next(node);
                        if self.range.end == node {
                            break;
                        }
                    }
                }
                r = acc / self.count.cast_signed().to_f64_lossy();
            }
        }
        self.r = r;
    }
}

// ---------------------------------------------------------------------------------------------
// HistoryWarehouse
// ---------------------------------------------------------------------------------------------

/// The mutable state.
#[derive(Default)]
pub struct WarehouseState {
    /// Keyed by u32, each entry holding a `DataHistory`.
    pub map: BTreeMap<u32, DataHistory>,
    /// The phase: 0 idle, 1 requested (0x66956817), 2 running the coalesce pass.
    pub state: u32,
    /// Position of the map iterator, as the key of the node it points at. None means past the end.
    pub iter: Option<u32>,
    /// How many `VariableCoalesce` have already run in this pass.
    pub done: i32,
}

pub struct HistoryWarehouse {
    /// Self handle: Init/Shutdown are interface methods called through `&dyn` that hand the warehouse to
    /// the message server (`target`), so no `Rc` reaches them (docs/ARCHITECTURE.md "COM in the port").
    me: Weak<Self>,
    pub inner: RefCell<WarehouseState>,
    pub initialized: Cell<bool>,
    /// A counted class (`COUNTED_CLASSES`).
    pub ref_count: framework::refcount::RefCount,
}

framework::concrete_slot!(HistoryWarehouse);

/// A history's key, record count and last record (day number, value), if it has one.
pub type HistorySummary = (u32, u64, Option<(u32, i32)>);

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

impl HistoryWarehouse {
    /// The message types the warehouse listens to, in subscription order.
    const SUBSCRIPTIONS: Subscriptions = msg::subscriptions![msg::RecordHistoryData, msg::SetQueueLength];

    /// Creates a warehouse with an empty map, and with `ref_count` and the other fields zeroed.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|w| HistoryWarehouse {
            me: w.clone(),
            inner: RefCell::new(WarehouseState::default()),
            initialized: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
        });
        Self::publish_concrete(&rc);
        rc
    }

    /// Every history by key with its record count and its last record (day number, value), the
    /// test kernel's city dump.
    pub fn last_records(&self) -> Vec<HistorySummary> {
        let inner = self.inner.borrow();
        inner
            .map
            .iter()
            .map(|(k, h)| {
                let last = (!h.list.is_empty()).then(|| (h.list.date(h.list.last()), h.list.value(h.list.last())));
                (*k, h.list.len(), last)
            })
            .collect()
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4HistoryWarehouse outside the Rc") as TargetRef
    }

    /// Finds the history for the key, inserting an empty one with maximum 0 if it is absent.
    /// The insert branch that would return nothing never happens, since the search has just failed.
    pub fn get_key_vector(map: &mut BTreeMap<u32, DataHistory>, key: u32) -> Option<&mut DataHistory> {
        Some(map.entry(key).or_default())
    }

    /// Stores a value at the simulator's current date for the key. The simulator is not checked for null.
    pub fn store(&self, key: u32, value: i32) -> bool {
        let sim = ctx().simulator();
        let today = sim.get_sim_date_number().cast_unsigned();
        self.store_at(key, value, today)
    }

    /// Body of Store with the day already read: if the day is after the last record, pushes a new node
    /// (dropping the first one if the queue is at its maximum); otherwise overwrites the last node's value.
    pub fn store_at(&self, key: u32, value: i32, today: u32) -> bool {
        let mut st = self.inner.borrow_mut();
        let Some(h) = Self::get_key_vector(&mut st.map, key) else { return false };
        let last = if h.list.is_empty() { 0 } else { h.list.date(h.list.last()) };
        if today > last {
            let max = u64::from(h.max_len.cast_unsigned());
            if max != 0 && h.list.len() >= max {
                h.list.pop_front();
            }
            h.list.push_back(HistoryNode { value, date: today });
        } else {
            let l = h.list.last();
            h.list.set_value(l, value);
        }
        true
    }

    /// Sets the maximum size for the key. If it is positive, erases the oldest records beyond it.
    pub fn set_size(&self, key: u32, max: i32) -> bool {
        let mut st = self.inner.borrow_mut();
        let Some(h) = Self::get_key_vector(&mut st.map, key) else { return false };
        h.max_len = max;
        if max <= 0 {
            return true;
        }
        let mut n = h.list.len().trunc::<i32>();
        if n <= max {
            return true;
        }
        let first = h.list.first();
        let mut it = first;
        loop {
            n -= 1;
            it = h.list.next(it);
            if n <= max {
                break;
            }
        }
        h.list.erase(first, it);
        true
    }

    /// Using the simulation date, erases records older than 500 years and merges the rest by period: five-year periods for records 500 to 100 years old, years for 100 to 50, half-years for 50 to 10, and months for the last 10 years up to last month.
    pub fn variable_coalesce(&self, key: u32) {
        let sim = ctx().simulator();
        let date = sim.get_sim_date().expect("GetSimDate null (the original does not test)");
        let month = date.month();
        let year = date.year();
        self.variable_coalesce_at(key, month, year);
    }

    /// Body of `VariableCoalesce` with the month and year of the simulator date. The dates are SharedDate(m,
    /// 1, a) (Jday, 0 if invalid) and SharedDate(0); the calls are virtual in the original (slots 10 and 9).
    pub fn variable_coalesce_at(&self, key: u32, month: u32, year: u32) {
        let last_month =
            JulianDate::to_jday(if month > 1 { month - 1 } else { 12 }, 1, year.wrapping_sub(u32::from(month < 2)));
        let y10 = JulianDate::to_jday(1, 1, year.wrapping_sub(10));
        let y50 = JulianDate::to_jday(1, 1, year.wrapping_sub(50));
        let y100 = JulianDate::to_jday(1, 1, year.wrapping_sub(100));
        let y500 = JulianDate::to_jday(1, 1, year.wrapping_sub(500));
        self.dispose_range_jd(key, 0, y500);
        self.coalesce_jd(key, y500, y100, 3);
        self.coalesce_jd(key, y100, y50, 2);
        self.coalesce_jd(key, y50, y10, 1);
        self.coalesce_jd(key, y10, last_month, 0);
    }

    /// Walks the map running `variable_coalesce` on keys without a maximum, up to size/365 + 1 keys per pass or 5 ms.
    /// Returns false while the pass has not finished yet.
    pub fn do_daily_simulation(&self) -> bool {
        {
            let mut st = self.inner.borrow_mut();
            if st.state == 1 {
                st.iter = st.map.keys().next().copied();
                st.done = 0;
                st.state = 2;
            } else if st.state != 2 {
                return true;
            }
        }
        // A millisecond timer on the tick counter: the budget counts whole ticks, not elapsed time.
        let timer = Timer::new(timer_units::MILLISECONDS);
        timer.start();
        let size = (self.inner.borrow().map.len().trunc::<u32>()).cast_signed();
        if size <= 0 {
            self.inner.borrow_mut().state = 0;
            return true;
        }
        let per_pass = (size.cast_unsigned() / 365).cast_signed();
        let mut done;
        loop {
            done = self.inner.borrow().done;
            if done > per_pass {
                break;
            }
            let Some(mut key) = self.inner.borrow().iter else {
                self.inner.borrow_mut().state = 0;
                break;
            };
            let max = self.inner.borrow().map.get(&key).map_or(0, |h| h.max_len);
            if max == 0 {
                self.variable_coalesce(key);
                let mut st = self.inner.borrow_mut();
                st.done += 1;
                key = st.iter.expect("iterador +0x40");
            }
            {
                let mut st = self.inner.borrow_mut();
                st.iter =
                    st.map.range((std::ops::Bound::Excluded(key), std::ops::Bound::Unbounded)).next().map(|(k, _)| *k);
            }
            if timer.get_elapsed_time() >= 5 {
                done = self.inner.borrow().done;
                break;
            }
        }
        if done <= per_pass {
            return false;
        }
        self.inner.borrow_mut().done = 0;
        true
    }

    /// Handles an incoming message.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::SetQueueLength(_) => {
                let k = msg.get_data(1).trunc::<u32>();
                let v = msg.get_data(2).trunc::<i32>();
                self.set_size(k, v);
                true
            }
            msg::StartCoalesce(_) => {
                let mut st = self.inner.borrow_mut();
                if st.state == 0 {
                    st.state = 1;
                }
                true
            }
            msg::RecordHistoryData(m) => {
                self.store(m.history_id, m.value);
                true
            }
            msg::Daily(_) => {
                let _ = msg.get_data(3);
                self.do_daily_simulation()
            }
            _ => true,
        })
    }

    /// Looks up the key in the map (the inline `lower_bound` of GetCount/GetTrend/GetPoint/...).
    fn with_history<R>(&self, key: u32, f: impl FnOnce(&mut DataHistory) -> R) -> Option<R> {
        let mut st = self.inner.borrow_mut();
        st.map.get_mut(&key).map(f)
    }

    /// Count of records for the key between the two day numbers, or `None` when the key is unknown.
    pub fn count_jd(&self, key: u32, from: u32, to: u32) -> Option<f32> {
        let s = self.with_history(key, |h| StatVecRange::new(&h.list, from, to))?;
        Some(s.count.cast_signed().to_f32_lossy())
    }

    /// Slope and intercept of the least squares line over the range, with x in days since `from`.
    /// Returns `(slope, intercept)`, or `None` when the key is unknown or the range holds no record.
    pub fn trend_jd(&self, key: u32, from: u32, to: u32) -> Option<(f32, f32)> {
        let r = self.with_history(key, |h| {
            let s = StatVecRange::new(&h.list, from, to);
            if s.range.begin == END {
                return None;
            }
            Some((s, h.list.value(s.range.begin)))
        });
        let (s, first) = r??;
        if s.sd_x == 0.0 {
            Some((0.0, first.to_f32_lossy()))
        } else {
            let m = (s.r * s.sd_y / s.sd_x).to_f32_lossy();
            let icpt = ((s.sum_y - f64::from(m) * s.sum_x) / s.count.cast_signed().to_f64_lossy()).to_f32_lossy();
            Some((m, icpt))
        }
    }

    /// Point value at day `at`: the regression intercept, based on the date itself.
    pub fn point_jd(&self, key: u32, at: u32) -> Option<f32> {
        let r = self.with_history(key, |h| {
            let s = StatVecRange::new(&h.list, at, at);
            if s.range.begin == END {
                return None;
            }
            Some((s, h.list.value(s.range.begin)))
        });
        let (s, first) = r??;
        Some(if s.sd_x == 0.0 {
            first.to_f32_lossy()
        } else {
            let m = (s.r * s.sd_y / s.sd_x).to_f32_lossy();
            ((s.sum_y - f64::from(m) * s.sum_x) / s.count.cast_signed().to_f64_lossy()).to_f32_lossy()
        })
    }

    /// Min, max and average over the range, taking day numbers. Range ends that do not fall on a record are obtained through the point lookup.
    /// Returns `(min, max, average)`, or `None` when the key is unknown or has no records.
    pub fn min_max_average_jd(&self, key: u32, from: u32, to: u32) -> Option<(f32, f32, f32)> {
        let r = self.with_history(key, |h| {
            if h.list.is_empty() {
                return None;
            }
            let rg = VecRange::new(&h.list, from, to, false);
            let mut v = Vec::new();
            if rg.begin != END && rg.end != rg.begin {
                let mut n = rg.begin;
                loop {
                    v.push(h.list.node(n));
                    n = h.list.next(n);
                    if rg.end == n {
                        break;
                    }
                }
            }
            Some(v)
        });
        let nodes = r??;
        let mut min = 3.4028235e38f32;
        let mut max = -3.4028235e38f32;
        let mut sum = 0.0f32;
        let mut cnt = 0.0f32;
        let mut has_from = false;
        let mut has_to = false;
        for n in &nodes {
            if n.date == from {
                has_from = true;
            }
            if n.date == to {
                has_to = true;
            }
            let v = n.value.to_f32_lossy();
            if min > v {
                min = v;
            }
            if v > max {
                max = v;
            }
            sum += v;
            cnt += 1.0;
        }
        let edge = |at: u32, min: &mut f32, max: &mut f32, sum: &mut f32, cnt: &mut f32| {
            if let Some(p) = self.point_jd(key, at) {
                if *min > p {
                    *min = p;
                }
                if p > *max {
                    *max = p;
                }
                *sum += p;
                *cnt += 1.0;
            }
        };
        if !has_from {
            edge(from, &mut min, &mut max, &mut sum, &mut cnt);
        }
        if !has_to {
            edge(to, &mut min, &mut max, &mut sum, &mut cnt);
        }
        Some((min, max, sum / cnt))
    }

    /// Coalesces the exclusive range by the given kind (month, half-year, year or five-year period), taking day numbers.
    pub fn coalesce_jd(&self, key: u32, from: u32, to: u32, kind: i32) -> bool {
        self.with_history(key, |h| {
            let rg = VecRange::new(&h.list, from, to, false);
            if rg.begin == END {
                return false;
            }
            rg.coalesce(&mut h.list, kind);
            true
        })
        .unwrap_or(false)
    }

    /// Erases the records of the exclusive range except its last one, taking day numbers.
    pub fn dispose_range_jd(&self, key: u32, from: u32, to: u32) -> bool {
        self.with_history(key, |h| {
            let rg = VecRange::new(&h.list, from, to, false);
            let b = rg.begin;
            if b == END {
                return false;
            }
            let mut e = rg.end;
            if b == e {
                e = b;
            } else if e != h.list.first() {
                e = h.list.prev(e);
            }
            if b == e {
                return true;
            }
            h.list.erase(b, e);
            true
        })
        .unwrap_or(false)
    }

    /// Writes format version 2: the map size, then for each key its key, maximum, list size, and the (day number, value) of each node.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let st = self.inner.borrow();
        s.set_uint32(st.map.len().trunc::<u32>());
        for (k, h) in &st.map {
            s.set_uint32(*k);
            s.set_uint32(h.max_len.cast_unsigned());
            s.set_uint32(h.list.len().trunc::<u32>());
            let mut prev = 0u32;
            let mut i = h.list.first();
            while i != END {
                let d = h.list.date(i);
                prev = if d == UNINIT_DATE { prev.wrapping_add(1) } else { d };
                s.set_uint32(prev);
                s.set_sint32(h.list.value(i));
                i = h.list.next(i);
            }
        }
        !s.get_error()
    }

    /// Reads the serialized history. A version above 2 fails. In version 1 a maximum of 100 becomes 0.
    /// Dates out of order overwrite the value of the last record. A repeated key fails the read, and the map keeps what it already has.
    /// The map is not cleared first. Values from the previous key carry over when a lookup fails.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version > 2 {
            return false;
        }
        let mut n_keys = 0u32;
        s.get_uint32(&mut n_keys);
        let mut key = 0u32;
        let mut max = 0u32;
        let mut count = 0u32;
        let mut date = 0u32;
        let mut value = 0i32;
        let mut i = 0u32;
        while i < n_keys {
            let mut list = HistoryList::new();
            s.get_uint32(&mut key);
            s.get_uint32(&mut max);
            if version == 1 && max == 100 {
                max = 0;
            }
            s.get_uint32(&mut count);
            if count != 0 {
                let mut last = 0u32;
                let mut j = 0u32;
                while j < count {
                    s.get_uint32(&mut date);
                    s.get_sint32(&mut value);
                    if date == UNINIT_DATE {
                        date = last.wrapping_add(1);
                    }
                    if date > last {
                        list.push_back(HistoryNode { value, date });
                        last = date;
                    } else {
                        let l = list.last();
                        list.set_value(l, value);
                    }
                    j += 1;
                }
            }
            let mut st = self.inner.borrow_mut();
            if st.map.contains_key(&key) {
                return false;
            }
            st.map.insert(key, DataHistory { list, max_len: max.cast_signed() });
            i += 1;
        }
        !s.get_error()
    }

    /// Nothing to do: dropping the last reference frees the map.
    pub fn final_release(&self) {}
}

impl Object for HistoryWarehouse {
    // Interface ids 0xe4fda3d4 (serializable, returns the serializable sub-object) and 0x69f4a803 and 1 (returns the object itself). The message-target interface is not returned by the query.
    // The typed query does not add a reference, since the `Rc` is the reference.
    // AddRef increments the count. Release: when the count is below 2, it sets the count to 0, drops the `Rc` and returns 0; otherwise it decrements the count.
    framework::interfaces! { HistoryWarehouse [ref_count => |o| { o.ref_count.set(0); o.final_release(); }] {
        dyn Serializable,
        dyn HistoryWarehouseInterface,
        dyn Object,
    } }
}

impl Serializable for HistoryWarehouse {
    /// Writes the history to the stream.
    fn write(&self, stream: &dyn OStream) -> bool {
        self.write_impl(stream)
    }
    /// Reads the history from the stream.
    fn read(&self, stream: &dyn IStream) -> bool {
        self.read_impl(stream)
    }
    framework::gzclsid! {
        /// Returns the class identifier.
        return CLSID_HISTORY_WAREHOUSE
    }
}

impl MessageTarget2Interface for HistoryWarehouse {
    /// Handles an incoming message.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl HistoryWarehouseInterface for HistoryWarehouse {
    /// Subscribes to two notifications on the message system and registers agents 4 and 7 with the simulator (flags 3).
    /// Sets the state to 0 and marks the object as initialized.
    fn init(&self) -> bool {
        let ms2 = ms2().expect("SL::spMS2 null (the original does not test)");
        let t = self.target();
        Self::SUBSCRIPTIONS.add(&*ms2, &t);
        let sim = ctx().simulator();
        let name = EngineString::from_str("cSC4HistoryWarehouse");
        sim.add_agent(Some(&t), 4, &name, 3);
        sim.add_agent(Some(&t), 7, &name, 3);
        self.inner.borrow_mut().state = 0;
        self.initialized.set(true);
        true
    }
    /// Unsubscribes the notifications and removes the agent from the city's simulator.
    fn shutdown(&self) -> bool {
        let ms2 = ms2().expect("SL::spMS2 null (the original does not test)");
        let t = self.target();
        Self::SUBSCRIPTIONS.remove(&*ms2, &t);
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&t));
        }
        self.initialized.set(false);
        true
    }
    /// Count of records for the key between the two dates, written to the output parameter.
    fn get_count(
        &self,
        history_id: u32,
        start: &dyn DateInterface,
        end: &dyn DateInterface,
        out_count: &mut f32,
    ) -> bool {
        self.count_jd(history_id, start.day_number(), end.day_number()).map(|v| *out_count = v).is_some()
    }
    /// Slope and intercept of the least squares line over the date range.
    fn get_trend(
        &self,
        history_id: u32,
        start: &dyn DateInterface,
        end: &dyn DateInterface,
        out_slope: &mut f32,
        out_intercept: &mut f32,
    ) -> bool {
        self.trend_jd(history_id, start.day_number(), end.day_number())
            .map(|(m, c)| {
                *out_slope = m;
                *out_intercept = c;
            })
            .is_some()
    }
    /// Min, max and average over the date range.
    fn get_min_max_average(
        &self,
        history_id: u32,
        start: &dyn DateInterface,
        end: &dyn DateInterface,
        out_min: &mut f32,
        out_max: &mut f32,
        out_average: &mut f32,
    ) -> bool {
        self.min_max_average_jd(history_id, start.day_number(), end.day_number())
            .map(|(lo, hi, avg)| {
                *out_min = lo;
                *out_max = hi;
                *out_average = avg;
            })
            .is_some()
    }
    /// Point value at the given date.
    fn get_point(&self, history_id: u32, date: &dyn DateInterface, out_point: &mut f32) -> bool {
        self.point_jd(history_id, date.day_number()).map(|v| *out_point = v).is_some()
    }
    /// Coalesces the records of the exclusive date range by the given kind.
    fn coalesce(&self, kind: u32, start: &dyn DateInterface, end: &dyn DateInterface, coalesce_kind: i32) -> bool {
        self.coalesce_jd(kind, start.day_number(), end.day_number(), coalesce_kind)
    }
    fn dispose_range(&self, kind: u32, start: &dyn DateInterface, end: &dyn DateInterface) -> bool {
        self.dispose_range_jd(kind, start.day_number(), end.day_number())
    }
    /// Clears the list stored for the key.
    fn dispose(&self, key: u32) -> bool {
        self.with_history(key, |h| h.list.clear()).is_some()
    }
    /// Records a signed value for the key by sending a standard message (data1 = key, data2 = value) through the message service. The `Rc` handles reference counting around the send.
    fn record_history_data(&self, history_key: u32, recorded_value: i32) {
        let ms2 = ms2().expect("SL::spMS2 null (the original does not test)");
        ms2.send(&msg::RecordHistoryData { history_id: history_key, value: recorded_value });
    }
    /// Sets the queue length by delegating to `SetSize` and returns its result.
    fn set_history_data_queue_length(&self, history_id: u32, length: u32) -> bool {
        self.set_size(history_id, length.cast_signed())
    }
    /// The values of the key's records dated from `from` to `to` (both included), oldest first.
    fn history_values(&self, history_id: u32, from: u32, to: u32) -> Vec<i32> {
        let st = self.inner.borrow();
        st.map.get(&history_id).map_or_else(Vec::new, |h| {
            h.list.nodes().into_iter().filter(|n| (from..=to).contains(&n.date)).map(|n| n.value).collect()
        })
    }
}

#[cfg(test)]
mod tests_daily;
#[cfg(test)]
mod tests_persist;
#[cfg(test)]
mod tests_ranges;
#[cfg(test)]
mod tests_store;
#[cfg(test)]
mod tests_support;
#[cfg(test)]
mod tests_trend_windows;
