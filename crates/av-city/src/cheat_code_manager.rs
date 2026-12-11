//! The app's cheat code manager, shared as a `dyn CheatCodeManagerInterface`. It replaces the earlier `framework::cheat` sketch because its notification lists hold the message targets themselves rather than ids.
//! State: a flag (initially 0), history recording (enabled), the registered cheat strings with their ids and flags, first-kind and second-kind notification targets with ids, a set of enabled states, 16-byte history records, and the password bytes with their length. Cheat codes start enabled, with the enable/disable strings set to `enable` and `disable`.

use av_iface::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use av_iface::sl::CheatCodeManagerInterface;
use av_win::rz::MessageTarget;
use framework::cast::*;
use framework::message2::{Message2 as _, TargetRef};

/// List node payload for a registered cheat code (48 bytes).
struct CheatCodeStringAssociation {
    /// The text of the cheat code.
    text: String,
    id: u32,
    /// Whether the state should be saved. Registering a cheat code sets it to 1, and
    /// `SetStateShouldBeSaved` writes it.
    #[allow(dead_code, reason = "kept for the node's layout; nothing reads it back")]
    should_save: bool,
}

/// The cheat code manager object (272 bytes).
pub struct CheatCodeManager {
    /// Whether the history is recorded. When it is off, adding a cheat code history record
    /// returns early.
    history_enabled: Cell<bool>,
    /// The list of string associations.
    strings: RefCell<Vec<CheatCodeStringAssociation>>,
    /// The list of notification associations.
    notifications: RefCell<Vec<(Rc<dyn MessageTarget>, u32)>>,
    /// The second list of notification associations.
    notifications2: RefCell<Vec<(TargetRef, u32)>>,
    /// The enabled cheat states. The set iterates in ascending order.
    enabled_states: RefCell<BTreeSet<u32>>,
    /// The history of cheat code records, each made of four u32 values.
    history: RefCell<Vec<[u32; 4]>>,
    /// The password bytes, and their length. None means there is no password.
    password: RefCell<Option<Vec<u8>>>,
    /// cheatCodesEnabled (ctor: 1)
    cheat_codes_enabled: Cell<bool>,
    /// Strings sent as the enable and disable words; the constructor sets them to `enable` and `disable`.
    enable_string: RefCell<String>,
    disable_string: RefCell<String>,
}

impl CheatCodeManager {
    /// Creates a manager with empty lists, history recording on, cheat codes on, and the enable/disable strings set to `enable` and `disable`.
    pub fn new() -> Self {
        let m = Self {
            history_enabled: Cell::new(true),
            strings: RefCell::new(Vec::new()),
            notifications: RefCell::new(Vec::new()),
            notifications2: RefCell::new(Vec::new()),
            enabled_states: RefCell::new(BTreeSet::new()),
            history: RefCell::new(Vec::new()),
            password: RefCell::new(None),
            cheat_codes_enabled: Cell::new(true),
            enable_string: RefCell::new(String::new()),
            disable_string: RefCell::new(String::new()),
        };
        m.set_enable_disable_strings("enable", "disable");
        m
    }

    /// Assigns both the enable and disable strings.
    pub fn set_enable_disable_strings(&self, enable: &str, disable: &str) {
        *self.enable_string.borrow_mut() = enable.to_owned();
        *self.disable_string.borrow_mut() = disable.to_owned();
    }

    /// Turns cheat code history recording on or off.
    pub fn enable_cheat_code_history(&self, on: bool) {
        self.history_enabled.set(on);
    }

    /// Appends a four-word history record, but only when history recording is enabled.
    pub fn add_cheat_code_history_record(&self, a: u32, b: u32, c: u32, d: u32) {
        if !self.history_enabled.get() {
            return;
        }
        self.history.borrow_mut().push([a, b, c, d]);
    }

    /// Reports whether cheat codes are currently enabled.
    pub fn get_cheat_codes_enabled(&self) -> bool {
        self.cheat_codes_enabled.get()
    }
}

impl Default for CheatCodeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CheatCodeManagerInterface for CheatCodeManager {
    /// Registers a cheat code under an id. Returns false if an already registered string matches this one case-sensitively; otherwise stores the text with the id and an enabled flag of 1.
    fn register_cheat_code(&self, id: u32, code: &str) -> bool {
        let mut s = self.strings.borrow_mut();
        if s.iter().any(|a| a.text == code) {
            return false;
        }
        s.push(CheatCodeStringAssociation { text: code.to_owned(), id, should_save: true });
        true
    }

    /// Removes the first cheat code registered under this id.
    fn unregister_cheat_code(&self, id: u32) -> bool {
        let mut s = self.strings.borrow_mut();
        match s.iter().position(|a| a.id == id) {
            Some(i) => {
                s.remove(i);
                true
            }
            None => false,
        }
    }

    /// Adds a notification target for this id. Returns false if the same target and id pair is already registered; otherwise records it and keeps a reference to the target.
    fn add_notification(&self, target: &Rc<dyn MessageTarget>, id: u32) -> bool {
        let mut n = self.notifications.borrow_mut();
        if n.iter().any(|(t, i)| *i == id && same(t, target)) {
            return false;
        }
        n.push((target.clone(), id));
        true
    }

    /// Removes the first matching target and id pair and releases its reference.
    fn remove_notification(&self, target: &Rc<dyn MessageTarget>, id: u32) -> bool {
        let mut n = self.notifications.borrow_mut();
        match n.iter().position(|(t, i)| *i == id && same(t, target)) {
            Some(i) => {
                n.remove(i);
                true
            }
            None => false,
        }
    }

    /// Same as `add_notification`, but for the second kind of target list.
    fn add_notification2(&self, target: &TargetRef, id: u32) -> bool {
        let mut n = self.notifications2.borrow_mut();
        if n.iter().any(|(t, i)| *i == id && same(t, target)) {
            return false;
        }
        n.push((target.clone(), id));
        true
    }

    /// Same as `remove_notification`, but for the second kind of target list.
    fn remove_notification2(&self, target: &TargetRef, id: u32) -> bool {
        let mut n = self.notifications2.borrow_mut();
        match n.iter().position(|(t, i)| *i == id && same(t, target)) {
            Some(i) => {
                n.remove(i);
                true
            }
            None => false,
        }
    }

    /// Discards all recorded cheat code history.
    fn clear_cheat_code_history(&self) {
        self.history.borrow_mut().clear();
    }

    /// Serializes the manager state into a buffer. The size is pad + 20 + 16*records + 4*states, where pad = ((len-1)|3)+1, which is 0 when len is 0 because of u32 wrap-around.
    /// Layout: size, pad, len, the password zero-padded to pad, 16*records as a byte count, the records, 4*states as a byte count (which `set_cheat_code_save_data` reads back as a count), then the states.
    fn get_cheat_code_save_data(&self, buf: Option<&mut [u8]>, len: &mut u32) -> bool {
        let pw = self.password.borrow();
        let pw_len = pw.as_ref().map_or(0, |p| p.len().trunc::<u32>());
        let pad_mask = pw_len.wrapping_sub(1) | 3;
        let pad = pad_mask.wrapping_add(1);
        let history = self.history.borrow();
        let states = self.enabled_states.borrow();
        let hist_bytes = (history.len().trunc::<u32>()).wrapping_mul(16) & 0xffff_fff0;
        let n = states.len().trunc::<u32>();
        let size = pad_mask.wrapping_add(hist_bytes).wrapping_add(n.wrapping_mul(4)).wrapping_add(21);
        *len = size;
        let Some(buf) = buf else { return true };
        let mut w = Writer { buf, at: 0 };
        w.u32(size);
        w.u32(pad);
        w.u32(pw_len);
        let start = w.at;
        w.buf[start..start + pad as usize].fill(0);
        if let Some(p) = pw.as_ref() {
            w.buf[start..start + p.len()].copy_from_slice(p);
        }
        w.at += pad as usize;
        w.u32(hist_bytes);
        for r in history.iter() {
            for v in r {
                w.u32(*v);
            }
        }
        w.u32(n << 2);
        for s in states.iter() {
            w.u32(*s);
        }
        true
    }

    /// Restores state from a buffer. Only a null input or one shorter than 4 bytes is rejected. Replaces the password, appends the records without clearing history, and inserts states as many words as the stored count field says.
    /// That field holds a byte count (4 per state), so reading that many words runs 3*states words past the block. Reads here stop at the end of the slice; the extra reads in the native layout would pick up whatever follows the buffer on the heap.
    fn set_cheat_code_save_data(&self, save_bytes: &[u8]) -> bool {
        if save_bytes.len() < 4 {
            return true;
        }
        let rd = |at: usize| -> Option<u32> {
            save_bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        };
        let pad = rd(4).unwrap_or(0) as usize;
        let pw_len = rd(8).unwrap_or(0) as usize;
        let pw = save_bytes.get(12..12 + pw_len).map(<[u8]>::to_vec).unwrap_or_default();
        *self.password.borrow_mut() = Some(pw);
        let mut at = 12 + pad + 4;
        let records = rd(at - 4).unwrap_or(0) >> 4;
        {
            let mut h = self.history.borrow_mut();
            for _ in 0..records {
                let Some(r) = (0..4).map(|k| rd(at + 4 * k)).collect::<Option<Vec<u32>>>() else { break };
                h.push([r[0], r[1], r[2], r[3]]);
                at += 16;
            }
        }
        let count = rd(at).unwrap_or(0).cast_signed();
        let mut s = self.enabled_states.borrow_mut();
        for _ in 0..count.max(0) {
            let Some(v) = rd(at + 4) else { break };
            s.insert(v);
            at += 4;
        }
        true
    }

    /// With count 0, returns the number of registered cheat strings. Otherwise writes at most count of them.
    fn get_list_of_all_cheat_strings(&self, out: Option<&mut Vec<String>>, count: &mut u32) -> u32 {
        let max = *count;
        let s = self.strings.borrow();
        if max == 0 {
            return s.len().trunc::<u32>();
        }
        *count = 0;
        let mut out = out;
        for a in s.iter() {
            if let Some(o) = out.as_deref_mut() {
                o.push(a.text.clone());
            }
            *count += 1;
            if *count >= max {
                break;
            }
        }
        *count
    }

    /// Sets id to 0. With cheats on and `does_cheat_code_match` true, sends cheat notifications, records history {id, today's julian day, 0, 0}, and returns true.
    /// Otherwise, if both enable and disable strings are empty, returns false. Otherwise the text is trimmed and lowercased. If it starts with the enable string (an empty string matches at index 0) it calls `enable_cheat_codes(true, rest)`; if it starts with the disable string it calls `enable_cheat_codes(false, rest)`, and returns true. Neither: false.
    /// `rest` is computed as `mid` from the prefix length, then cut again to `len(text) - len(prefix)` and left-trimmed. The first slice already has that length, so the second cut always yields an empty string. This always-empty result is preserved deliberately.
    fn do_default_cheat_code_processing(&self, text: &str, id: &mut u32) -> bool {
        *id = 0;
        if self.cheat_codes_enabled.get() && self.does_cheat_code_match(text, id) != 0 {
            let day = framework::date::JulianDate::today().jday();
            self.send_cheat_notifications(text, *id);
            self.add_cheat_code_history_record(*id, day, 0, 0);
            return true;
        }
        let enable = self.enable_string.borrow().clone();
        let disable = self.disable_string.borrow().clone();
        if enable.is_empty() && disable.is_empty() {
            return false;
        }
        let mut s = text.as_bytes().to_vec();
        trim(&mut s);
        let s = make_lower(&String::from_utf8_lossy(&s));
        let on = if find(s.as_bytes(), enable.as_bytes()) == Some(0) {
            Some((true, enable.len()))
        } else if find(s.as_bytes(), disable.as_bytes()) == Some(0) {
            Some((false, disable.len()))
        } else {
            None
        };
        let Some((on, plen)) = on else { return false };
        // Like `Mid`: empty when the string is no longer than `start`, otherwise the bytes from `start` to the end.
        let mid: &[u8] = if s.len() <= plen { &[] } else { &s.as_bytes()[plen..] };
        let off = s.len() - plen;
        let mut rest = mid.get(off..).unwrap_or(&[]).to_vec();
        ltrim(&mut rest);
        self.enable_cheat_codes(on, &String::from_utf8_lossy(&rest));
        true
    }
}

impl CheatCodeManager {
    /// Sets id to 0. Returns 0 when cheats are off or the text is empty.
    /// The text is lowercased. The first registered code (in list order) whose lowercased form is found at index 0 (an empty code matches at 0) gives its id, returning 2 when the lengths are equal and 1 otherwise. If none matches, returns 0.
    pub fn does_cheat_code_match(&self, text: &str, id: &mut u32) -> u32 {
        *id = 0;
        if !self.cheat_codes_enabled.get() || text.is_empty() {
            return 0;
        }
        let t = make_lower(text);
        for a in self.strings.borrow().iter() {
            let c = make_lower(&a.text);
            let at = if c.is_empty() { Some(0) } else { find(t.as_bytes(), c.as_bytes()) };
            if at.map(framework::cast::IntCast::trunc::<i32>) == Some(0) {
                *id = a.id;
                return if t.len() == c.len() { 2 } else { 1 };
            }
        }
        0
    }

    /// Does nothing when cheats are off. Each first-kind target registered for this id or for 0 receives a message of the cheat type (`MSG_CHEAT`) carrying the string as its object. Each second-kind target receives a new message of the cheat type with the id as data1 and the string as void2, released after the call. Always returns 0.
    /// Structure: the first-kind message carries the string as its object payload. The second-kind message keeps the string in slot 2 and also as its text, which receivers read.
    pub fn send_cheat_notifications(&self, text: &str, id: u32) -> u32 {
        if !self.cheat_codes_enabled.get() {
            return 0;
        }
        let targets: Vec<Rc<dyn MessageTarget>> =
            self.notifications.borrow().iter().filter(|(_, i)| *i == id || *i == 0).map(|(t, _)| t.clone()).collect();
        for t in targets {
            let mut msg = av_win::message::Message {
                msg_type: MSG_CHEAT,
                p1: u64::from(id),
                obj: Some(av_win::message::WinPayload::Text(Rc::new(framework::EngineString::from_str(text)))),
                ..Default::default()
            };
            t.do_message(&mut msg);
        }
        let targets2: Vec<TargetRef> =
            self.notifications2.borrow().iter().filter(|(_, i)| *i == id || *i == 0).map(|(t, _)| t.clone()).collect();
        for t in targets2 {
            let m = framework::message2::StandardMessage::new();
            m.set_type(MSG_CHEAT);
            m.set_data(1, u64::from(id));
            // SetVoid2(the StringInterface of the typed text): the message keeps the string.
            m.set_void_object(2, Some(framework::string::SharedString::new(text) as Rc<dyn framework::Object>));
            m.set_string(Some(text.to_owned()));
            let r: framework::message2::MessageRef = m;
            t.do_message(&r);
        }
        0
    }

    /// Enables or disables cheat codes with a password. Returns false for a password longer than 64 bytes.
    /// Off: returns false when already off. A non-empty password becomes the new stored block, laid out as [u32 total][packed bytes], where total is the packed length + 4 and packing uses `framework::refpack::compress` with the quick flag set. The previous block is not freed (a leak this port does not need). Then sends a notification of `MSG_CHEATS_DISABLED` with empty text, cheats are turned off, and returns true.
    /// On: returns false when already on. With a stored block: returns false when the password length does not match the block's size, and, when that size is <= 64 and decoding yields bytes, false when those bytes differ from the password. Then the block is freed. Cheats are turned on, the enable notification is sent with empty text, and returns true.
    pub fn enable_cheat_codes(&self, on: bool, password: &str) -> bool {
        let pw = password.as_bytes();
        if pw.len() > 64 {
            return false;
        }
        if !on {
            if !self.cheat_codes_enabled.get() {
                return false;
            }
            if !pw.is_empty() {
                // Packs the password: a 0x10fb header, a 3-byte big-endian size, then refpack coding. The quick flag is set when the argument is nonzero.
                let packed = framework::refpack::compress(pw, true);
                let total = packed.len().trunc::<u32>() + 4;
                let mut b = total.to_le_bytes().to_vec();
                b.extend_from_slice(&packed);
                *self.password.borrow_mut() = Some(b);
            }
            self.send_cheat_notifications("", MSG_CHEATS_DISABLED);
            self.cheat_codes_enabled.set(false);
            return true;
        }
        if self.cheat_codes_enabled.get() {
            return false;
        }
        let block = self.password.borrow().clone();
        if let Some(b) = block {
            let data = b.get(4..).unwrap_or(&[]);
            let size = sizeref(data);
            if pw.len().trunc::<u32>() != size {
                return false;
            }
            if size <= 64 {
                let dec = framework::refpack::decompress(data).unwrap_or_default();
                if !dec.is_empty() && pw.get(..dec.len()) != Some(&dec[..]) {
                    return false;
                }
            }
            *self.password.borrow_mut() = None;
        }
        self.cheat_codes_enabled.set(true);
        self.send_cheat_notifications("", MSG_CHEATS_ENABLED);
        true
    }

    /// Sets or clears the stored password block. With None, frees the block and returns true.
    /// Otherwise the copy is kept only when its first u32 (the stored total) equals the data length. In that case cheats are turned on and it returns true; otherwise the copy is freed and it returns false.
    pub fn set_cheat_code_password(&self, password_block: Option<&[u8]>) -> bool {
        *self.password.borrow_mut() = None;
        let Some(d) = password_block else { return true };
        let head = d.get(..4).map(|h| u32::from_le_bytes(h.try_into().unwrap()));
        if head == Some(d.len().trunc::<u32>()) {
            *self.password.borrow_mut() = Some(d.to_vec());
            self.cheat_codes_enabled.set(true);
            return true;
        }
        false
    }
}

/// Message type used for cheat notifications (`MSG_CHEAT`), value 588130220.
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
/// Message ids sent by `enable_cheat_codes`: disabled is 1775871811 (`MSG_CHEATS_DISABLED`), enabled is 51259319.
pub const MSG_CHEATS_DISABLED: u32 = <msg::CheatsDisabled as MessageId>::ID;
pub const MSG_CHEATS_ENABLED: u32 = <msg::CheatsEnabled as MessageId>::ID;

/// Reads the size stored after the 2-byte magic: 3 bytes, big-endian. If the first two bytes are not `0x10fb`, the size is read after 5 bytes instead. Short input reads as zeros.
fn sizeref(d: &[u8]) -> u32 {
    let at = |i: usize| u32::from(*d.get(i).unwrap_or(&0));
    let magic = (at(0) << 8) | at(1);
    let o = if magic == 4347 { 2 } else { 5 };
    (at(o) << 16) | (at(o + 1) << 8) | at(o + 2)
}

/// libc++ `basic_string::find(s)` (memchr of the first byte, then memcmp); empty needle: 0.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Strips leading spaces and tabs.
fn ltrim(s: &mut Vec<u8>) {
    let i = s.iter().position(|&b| b != b' ' && b != b'\t').unwrap_or(s.len());
    s.drain(..i);
}

/// Strips leading and then trailing spaces and tabs.
fn trim(s: &mut Vec<u8>) {
    ltrim(s);
    let i = s.iter().rposition(|&b| b != b' ' && b != b'\t').map_or(0, |i| i + 1);
    s.truncate(i);
}

/// Bytes below 127 are lowercased as ASCII. At the first byte 127 or above, the whole string is instead converted to UTF-16 and lowercased with Unicode rules, which approximates the platform's wide-character lowercase table.
fn make_lower(s: &str) -> String {
    if s.bytes().all(|b| b < 127) { s.to_ascii_lowercase() } else { s.to_lowercase() }
}

/// The pointer compare of the notification lists (`node->target == p2`).
fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

struct Writer<'a> {
    buf: &'a mut [u8],
    at: usize,
}
impl Writer<'_> {
    fn u32(&mut self, v: u32) {
        self.buf[self.at..self.at + 4].copy_from_slice(&v.to_le_bytes());
        self.at += 4;
    }
}

#[cfg(test)]
mod tests;
