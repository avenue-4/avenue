//! A map from a packed key to the message to send through the v1 message server when that key goes down (or up) on a window that has the accelerator.
//! Keys are packed as `(!is_down) << 28 | (modifiers & 0xFFFFFF8F) << 16 | vkey`. The mouse-button bits 0x70 of the modifiers are ignored, and the modifier keys themselves (VK 16..18) never trigger.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::message::{Message, msg};
use crate::rz::MessageServer;
use crate::services;
use framework::cast::*;

/// WinKeyAcceleratorInterface (IID -490622012), slots of the WinKeyAccelerator vtable.
pub trait WinKeyAcceleratorInterface {
    /// Initializes the accelerator table. Takes the message server.
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    /// Registers a key to send a message built from the command ID, with zeros in the other three
    /// fields: `{cmdID, 0, 0, 0}`.
    fn register_accelerator_cmd(&self, key: u32, cmd: u32) -> bool {
        self.register_accelerator(key, &Message::new(cmd, 0, 0, 0))
    }
    /// Registers a key to send the given message.
    /// The first registration of a key wins.
    fn register_accelerator(&self, key: u32, m: &Message) -> bool;
    /// Removes the registration for a key.
    fn unregister_accelerator(&self, key: u32) -> bool;
    /// Reports whether a key is registered, optionally matching `match_modifiers` and
    /// `match_up_down`.
    fn is_accelerator_present(&self, key: u32, match_modifiers: bool, match_up_down: bool) -> bool;
    /// Looks up the command ID registered for a key message.
    fn test_for_accelerator_cmd(&self, key_msg: &Message) -> Option<u32> {
        self.test_for_accelerator_msg(key_msg).map(|m| m.msg_type)
    }
    /// Looks up the registered message for a key message.
    /// Only key down and key up messages (types 5, 6) are checked.
    fn test_for_accelerator_msg(&self, key_msg: &Message) -> Option<Message> {
        if key_msg.msg_type.wrapping_sub(msg::KEY_DOWN) <= 1 {
            self.test_for_accelerator(
                key_msg.p1.trunc::<u32>(),
                key_msg.p2.trunc::<u32>(),
                key_msg.msg_type == msg::KEY_DOWN,
            )
        } else {
            None
        }
    }
    /// Looks up the command ID for a virtual key with the given modifiers and up/down state.
    fn test_for_accelerator_key_cmd(&self, vkey: u32, mods: u32, is_down: bool) -> Option<u32> {
        self.test_for_accelerator(vkey, mods, is_down).map(|m| m.msg_type)
    }
    /// Looks up the registered message for a virtual key with the given modifiers and up/down
    /// state.
    fn test_for_accelerator(&self, vkey: u32, mods: u32, is_down: bool) -> Option<Message>;
    /// Gets the keys registered for a command ID: fills up to `max` keys whose message type is
    /// `cmd`; returns how many there are in total.
    fn get_keys_for_accelerator(&self, cmd: u32, keys: &mut Vec<u32>, max: u32) -> u32;
    /// Sends the registered message for a key message.
    fn process_accelerator(&self, key_msg: &Message) -> bool;
}
framework::interface_id!(dyn WinKeyAcceleratorInterface = crate::ids::IID_IGZWINKEYACCELERATOR);

/// Packs a key the way `TestForAccelerator` looks it up.
pub fn pack_key(vkey: u32, mods: u32, is_down: bool) -> u32 {
    (u32::from(!is_down)) << 28 | (mods & 0xFFFF_FF8F) << 16 | vkey
}

/// WinKeyAccelerator (CLSID 1122592702).
#[derive(Default)]
pub struct WinKeyAccelerator {
    /// Whether the accelerator table has been initialized.
    inited: Cell<bool>,
    /// Maps each key code to the message it sends.
    map: RefCell<BTreeMap<u32, Message>>,
    /// The message server, if one has been set.
    ms: RefCell<Option<Rc<MessageServer>>>,
}

impl WinKeyAccelerator {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }
}

impl WinKeyAcceleratorInterface for WinKeyAccelerator {
    fn init(&self) -> bool {
        if self.inited.get() {
            return true;
        }
        *self.ms.borrow_mut() = services::ms();
        self.inited.set(true);
        true
    }

    fn shutdown(&self) -> bool {
        if !self.inited.get() {
            return true;
        }
        *self.ms.borrow_mut() = None;
        self.inited.set(false);
        true
    }

    fn register_accelerator(&self, key: u32, m: &Message) -> bool {
        self.map.borrow_mut().entry(key).or_insert_with(|| m.clone());
        true
    }

    fn unregister_accelerator(&self, key: u32) -> bool {
        self.map.borrow_mut().remove(&key).is_some()
    }

    fn is_accelerator_present(&self, key: u32, match_modifiers: bool, match_up_down: bool) -> bool {
        self.map.borrow().keys().any(|&k| {
            let k1 = if match_modifiers { k } else { k & 0xFFF8_FFFF };
            let k2 = if match_up_down { k1 } else { k1 & 0xEFFF_FFFF };
            k2 == key
        })
    }

    fn test_for_accelerator(&self, vkey: u32, mods: u32, is_down: bool) -> Option<Message> {
        if mods == u32::MAX || vkey.wrapping_sub(16) < 3 {
            return None;
        }
        self.map.borrow().get(&pack_key(vkey, mods, is_down)).cloned()
    }

    fn get_keys_for_accelerator(&self, cmd: u32, keys: &mut Vec<u32>, max: u32) -> u32 {
        keys.clear();
        let mut total = 0;
        for (&k, m) in self.map.borrow().iter() {
            if m.msg_type == cmd {
                total += 1;
                if (keys.len().trunc::<u32>()) < max {
                    keys.push(k);
                }
            }
        }
        total
    }

    fn process_accelerator(&self, key_msg: &Message) -> bool {
        let Some(mut out) = self.test_for_accelerator_msg(key_msg) else { return false };
        let ms = self.ms.borrow().clone();
        if let Some(ms) = ms {
            ms.message_send(&mut out);
        }
        true
    }
}

/// The interface ID of the resource face whose slot 3 is `register_resources`. Querying this ID returns that face.
pub trait WinKeyAcceleratorResInterface {
    fn register_resources(&self, acc: &dyn WinKeyAcceleratorInterface) -> bool;
}
/// Interface ID of `WinKeyAcceleratorRes`.
pub const IID_IGZ_WIN_KEY_ACCELERATOR_RES: u32 = 0x42e3_ea4b;
framework::interface_id!(dyn WinKeyAcceleratorResInterface = IID_IGZ_WIN_KEY_ACCELERATOR_RES);

/// A resource holding the key-to-message map. `SerialRead` fills the map from the key-config text,
/// and `RegisterResources` hands it to an accelerator.
///
/// Unlike the original game, where this class belongs to `Persist`, it lives here: its
/// `RegisterResources` takes a key accelerator from this crate, and the persist crate sits below
/// av_win, so the map and both methods are defined here. The persistence COM interface is in
/// `avenue::key_accelerator_res`.
#[derive(Default)]
pub struct WinKeyAcceleratorRes {
    /// A map from packed key code to the message it sends.
    pub map: RefCell<BTreeMap<u32, Message>>,
}

/// `std::string::find(needle, 0)` on bytes.
fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > s.len() {
        return None;
    }
    (0..=s.len() - needle.len()).find(|&i| &s[i..i + needle.len()] == needle)
}

/// Trims leading and trailing spaces and tabs only.
fn trim(s: &mut Vec<u8>) {
    let start = s.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(s.len());
    s.drain(..start);
    while s.last().is_some_and(|&c| c == b' ' || c == b'\t') {
        s.pop();
    }
}

/// Splits off the next token: skips leading runs of `sep`, moves the next token into `out` and erases it along with the run of separators after it. The last token is taken whole. Returns false when nothing is left.
fn split_token_separated(s: &mut Vec<u8>, sep: u8, out: &mut Vec<u8>) -> bool {
    while let Some(p) = s.iter().position(|&c| c == sep) {
        let after = (p..s.len()).find(|&i| s[i] != sep).unwrap_or(s.len());
        if p != 0 {
            *out = s[..p].to_vec();
            s.drain(..after);
            return true;
        }
        s.drain(..after);
    }
    if s.is_empty() {
        return false;
    }
    *out = std::mem::take(s);
    true
}

/// C `atoi` (base 10, leading white space and sign).
fn atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C) {
        i += 1;
    }
    let neg = i < s.len() && s[i] == b'-';
    if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add(i64::from(s[i] - b'0'));
        i += 1;
    }
    (if neg { -v } else { v }).trunc::<i32>()
}

/// The named keys `SerialRead` looks for anywhere in a token (`find(name) != npos`), in the order
/// of the checks (the first hit wins).
const NAMED_KEYS: &[(&[u8], u32)] = &[
    (b"numlock", 144),
    (b"capslock", 20),
    (b"scrolllock", 145),
    (b"back", 8),
    (b"tab", 9),
    (b"return", 13),
    (b"enter", 13),
    (b"pause", 19),
    (b"break", 3),
    (b"cancel", 3),
    (b"esc", 27),
    (b"space", 32),
    (b"pageup", 33),
    (b"pagedown", 34),
    (b"end", 35),
    (b"home", 36),
    (b"left", 37),
    (b"up", 38),
    (b"right", 39),
    (b"down", 40),
    (b"printscreen", 44),
    (b"insert", 45),
    (b"delete", 46),
    (b"help", 47),
];

/// The punctuation keys: only at the start of the token (`find(c) == 0`), in check order.
const PUNCT_KEYS: &[(&[u8], u32)] = &[
    (b"`", 192),
    (b"~", 192),
    (b"-", 189),
    (b"_", 189),
    (b"=", 187),
    (b"+", 187),
    (b"[", 219),
    (b"{", 219),
    (b"]", 221),
    (b"}", 221),
    (b"\\", 220),
    (b"|", 220),
    (b";", 186),
    (b":", 186),
    (b"semicolon", 186),
    (b"'", 222),
    (b"\"", 222),
    (b",", 188),
    (b"<", 188),
    (b".", 190),
    (b">", 190),
    (b"/", 191),
    (b"?", 191),
];

/// The modifier and key state of one line's key part.
#[derive(Default)]
struct KeyState {
    key: u32,
    up: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

/// Handles one token of the key part, after trimming and lowercasing. Returns nothing: every path ends in the next token.
fn key_token(st: &mut KeyState, tok: &mut Vec<u8>) {
    // "down" after a key clears the up flag, and falls through (it is also the Down key).
    if tok.as_slice() == b"down" && st.key != 0 {
        st.up = false;
    }
    if tok.as_slice() == b"up" && st.key != 0 {
        st.up = true;
        return;
    }
    match tok.as_slice() {
        b"control" => return st.ctrl = true,
        b"shift" => return st.shift = true,
        b"alt" => return st.alt = true,
        _ => {}
    }
    // One alphanumeric character: its upper case (MakeUpper, then the signed char).
    if tok.len() == 1 && tok[0].is_ascii_alphanumeric() {
        st.key = i32::from(tok[0].to_ascii_uppercase().cast_signed()).cast_unsigned();
        return;
    }
    if find(tok, b"0x") == Some(0) {
        st.key = crate::controls::grid::script::ato_uint32_hex_a(tok);
        return;
    }
    if tok.iter().all(u8::is_ascii_digit) {
        st.key = atoi(tok).cast_unsigned();
        return;
    }
    if let Some(&(_, vk)) = NAMED_KEYS.iter().find(|(n, _)| find(tok, n).is_some()) {
        st.key = vk;
        return;
    }
    if let Some(&(_, vk)) = PUNCT_KEYS.iter().find(|(n, _)| find(tok, n) == Some(0)) {
        st.key = vk;
        return;
    }
    // F<n>: the first 'f' at 0 and a digit after it; erase(0, 1), Trim, atoi + 111 (VK_F1 0x70).
    if find(tok, b"f") == Some(0) && tok.len() >= 2 && tok[1].is_ascii_digit() {
        tok.drain(..1);
        trim(tok);
        st.key = atoi(tok).wrapping_add(111).cast_unsigned();
        return;
    }
    // Numpad: erase(0, 6) wherever "numpad" is, Trim; a digit gives atoi + 96 (VK_NUMPAD0),
    // else the first of * + - . / anywhere.
    if find(tok, b"numpad").is_some() {
        tok.drain(..6.min(tok.len()));
        trim(tok);
        if tok.is_empty() {
            return;
        }
        if tok[0].is_ascii_digit() {
            st.key = atoi(tok).wrapping_add(96).cast_unsigned();
            return;
        }
        for (c, vk) in [(b'*', 106), (b'+', 107), (b'-', 109), (b'.', 110), (b'/', 111)] {
            if tok.contains(&c) {
                st.key = vk;
                return;
            }
        }
    }
}

/// Handles one trimmed line of the form `keys = 0xMSG [0xP1 0xP2 0xP3] ["comment"]`, adding its entries to `map`. The first entry for a key wins.
fn key_line(map: &mut BTreeMap<u32, Message>, line: &[u8]) {
    let mut work = line.to_vec();
    if work.is_empty() || work[0] == b';' || work.len() < 2 {
        return;
    }
    if find(&work, b"//") == Some(0) {
        return;
    }
    let Some(hex_at) = find(&work, b"0x") else { return };
    let Some(eq) = work.iter().position(|&c| c == b'=') else { return };
    let mut keys;
    match work[eq + 1..].iter().position(|&c| c == b'=').map(|p| p + eq + 1) {
        // A second '=' before the "0x": the key part ends one before it (the '=' key).
        Some(eq2) if eq2 < hex_at => {
            keys = work[..eq2 - 1].to_vec();
            work.drain(..=eq2);
        }
        // Splits the keys part off at the '=' delimiter.
        _ => {
            keys = work[..eq].to_vec();
            work.drain(..=eq);
        }
    }
    let mut st = KeyState::default();
    let mut tok = Vec::new();
    while split_token_separated(&mut keys, b' ', &mut tok) {
        trim(&mut tok);
        tok.make_ascii_lowercase();
        key_token(&mut st, &mut tok);
    }
    if let Some(q) = work.iter().position(|&c| c == b'"') {
        work.truncate(q);
    }
    let mut msg = [0u32; 4];
    let mut n = 0;
    while split_token_separated(&mut work, b' ', &mut tok) {
        if n <= 3 && find(&tok, b"0x") == Some(0) {
            msg[n] = crate::controls::grid::script::ato_uint32_hex_a(&tok);
            n += 1;
        }
    }
    // No key: a lone modifier is the key itself (control, then shift, then alt).
    if st.key == 0 {
        if st.ctrl {
            st.key = 17;
            st.ctrl = false;
        } else if st.shift {
            st.key = 16;
            st.shift = false;
        } else if st.alt {
            st.key = 18;
            st.alt = false;
        } else {
            return;
        }
    }
    let packed = (u32::from(st.up)) << 28
        | st.key
        | (u32::from(st.ctrl)) << 17
        | (u32::from(st.shift)) << 16
        | (u32::from(st.alt)) << 18;
    map.entry(packed).or_insert_with(|| Message::new(msg[0], u64::from(msg[1]), u64::from(msg[2]), u64::from(msg[3])));
}

impl WinKeyAcceleratorRes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears `line` and reads one byte at a time up to a CR or LF that ends a non-empty line. Empty lines are skipped. Returns true when the line is not empty.
    pub fn get_text_line(read_byte: &mut dyn FnMut(&mut u8) -> bool, line: &mut Vec<u8>) -> bool {
        line.clear();
        let mut c = 0u8;
        while read_byte(&mut c) {
            if c == b'\r' || c == b'\n' {
                if !line.is_empty() {
                    break;
                }
            } else {
                line.push(c);
            }
        }
        !line.is_empty()
    }

    /// Reads every line that, after trimming, is not empty, not a `;` or `//` comment, and contains "0x" and '='. Each such line becomes one map entry. Always returns true.
    /// Only ASCII is case-mapped. Non-ASCII bytes are left unchanged, and no key name uses them.
    pub fn serial_read(&self, read_byte: &mut dyn FnMut(&mut u8) -> bool) -> bool {
        let mut line = Vec::new();
        let mut map = self.map.borrow_mut();
        while Self::get_text_line(read_byte, &mut line) {
            trim(&mut line);
            key_line(&mut map, &line);
        }
        true
    }

    /// Registers every entry with the accelerator, in key order. Always returns true.
    pub fn register_resources(&self, acc: &dyn WinKeyAcceleratorInterface) -> bool {
        for (&k, m) in self.map.borrow().iter() {
            acc.register_accelerator(k, m);
        }
        true
    }

    /// Writing is not supported; always returns false.
    pub fn serial_write(&self) -> bool {
        false
    }
}

/// Object of WinKeyAccelerator. The interface lookup: -490622012 WinKeyAcceleratorInterface and 1.
/// AddRef/Release: Unknown's, no last-release action.
impl framework::Object for WinKeyAccelerator {
    framework::interfaces! { WinKeyAccelerator {
        dyn WinKeyAcceleratorInterface,
        dyn framework::Object,
    } }
}

#[cfg(test)]
mod tests_key_overflow {
    use super::*;

    /// Runs one key-part token through the parser and returns the resulting key code.
    fn key_of(token: &str) -> u32 {
        let mut st = KeyState::default();
        let mut tok = token.as_bytes().to_vec();
        key_token(&mut st, &mut tok);
        st.key
    }

    /// Behaviour: `f2147483600` yields 2147483600 + 111 computed in 32-bit two's complement, i.e. 0x800000BF.
    /// Why: the original adds in a 32-bit int, which wraps instead of trapping; a debug-build panic here would let a
    /// hand-edited key config crash the game at start-up.
    #[test]
    fn function_key_number_near_i32_max_wraps() {
        assert_eq!(key_of("f2147483600"), 2_147_483_711);
    }

    /// Behaviour: a function key number beyond 32 bits is truncated by `atoi` first, then offset by 111.
    /// Why: 99999999999 is 23 * 2^32 + 1215752191, so the 32-bit value is 1215752191.
    #[test]
    fn function_key_number_beyond_32_bits_truncates_then_offsets() {
        assert_eq!(key_of("f99999999999"), 1_215_752_302);
    }

    /// Behaviour: ordinary function keys still map to VK_F1 + n - 1.
    /// Why: the wrapping arithmetic must not change in-range results.
    #[test]
    fn function_key_in_range_is_unchanged() {
        assert_eq!(key_of("f1"), 112);
        assert_eq!(key_of("f12"), 123);
    }

    /// Behaviour: a numpad digit string near the 32-bit limit wraps when 96 is added.
    /// Why: 2147483600 + 96 = 2147483696 does not fit i32 but the original's int arithmetic wraps to the same bits.
    #[test]
    fn numpad_number_near_i32_max_wraps() {
        assert_eq!(key_of("numpad2147483600"), 2_147_483_696);
    }

    /// Behaviour: a huge numpad number is truncated to 32 bits (4294967295 reads as -1) and then offset by 96.
    /// Why: C `atoi` on out-of-range input yields the low 32 bits in this port; -1 + 96 = 95.
    #[test]
    fn numpad_number_beyond_32_bits_truncates_then_offsets() {
        assert_eq!(key_of("numpad4294967295"), 95);
        assert_eq!(key_of("numpad99999999999"), 1_215_752_287);
    }

    /// Behaviour: ordinary numpad digits still map to VK_NUMPAD0 + n.
    /// Why: the wrapping arithmetic must not change in-range results.
    #[test]
    fn numpad_digit_in_range_is_unchanged() {
        assert_eq!(key_of("numpad0"), 96);
        assert_eq!(key_of("numpad7"), 103);
    }
}
