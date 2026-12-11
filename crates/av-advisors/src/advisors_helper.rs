use av_iface::{EngineString, PersistResourceKey};
use av_lib::sl_string::{LTEXT_TYPE, SLString};
use framework::cast::*;

/// Group of the advisor LTEXT keys: the key `0x6a231ea42026960b` (type LTEXT, group 0x6a231ea4) is built when the string is initialised.
pub const K_ADV_STRING_GROUP: u32 = 0x6a23_1ea4;

/// The four key format strings are tried in order; the first one that matches supplies the instance.
pub const K_RES_KEY_STRING_FORMATS: [&str; 4] = ["text@0x%08x", "text@%08x", "text@%u", "text@%i"];

/// Combines two values by bitwise XOR: `a ^ b`.
pub fn g_combine_guids(a: i32, b: i32) -> i32 {
    a ^ b
}

/// One integer conversion of Apple's (FreeBSD) `vfscanf` (`parseint`): skips white space, takes
/// at most `width` chars of sign, `0x` prefix (`%x` and `%i`) and digits, gives back a trailing
/// `x`, and converts with strtoumax (`%x`, `%u`) or strtoimax (`%i`), both saturating, stored to an
/// `int` (low 32 bits). `None` is a matching failure (no digit).
fn scanf_int(s: &[u8], base: u32, width: usize, signed: bool) -> Option<u32> {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        i += 1;
    }
    let s = &s[i..];
    let mut base = base;
    let (mut sign_ok, mut ndigits, mut nzdigits, mut have_sign) = (true, true, true, false);
    let mut pfx_ok = base == 16 || base == 0;
    let mut buf: Vec<u8> = Vec::new();
    let fix = |b: u32| if b == 0 { 10 } else { b };
    for &c in s.iter().take(width) {
        match c {
            b'0' => {
                if base == 0 {
                    base = 8;
                    pfx_ok = true;
                }
                if nzdigits {
                    sign_ok = false;
                    nzdigits = false;
                    ndigits = false;
                } else {
                    sign_ok = false;
                    pfx_ok = false;
                    ndigits = false;
                }
            }
            b'1'..=b'7' => {
                base = fix(base);
                sign_ok = false;
                pfx_ok = false;
                ndigits = false;
            }
            b'8' | b'9' => {
                base = fix(base);
                if base <= 8 {
                    break;
                }
                sign_ok = false;
                pfx_ok = false;
                ndigits = false;
            }
            b'a'..=b'f' | b'A'..=b'F' => {
                if base <= 10 {
                    break;
                }
                sign_ok = false;
                pfx_ok = false;
                ndigits = false;
            }
            b'+' | b'-' => {
                if !sign_ok {
                    break;
                }
                sign_ok = false;
                have_sign = true;
            }
            b'x' | b'X' => {
                if !(pfx_ok && buf.len() == 1 + usize::from(have_sign)) {
                    break;
                }
                base = 16;
                pfx_ok = false;
            }
            _ => break,
        }
        buf.push(c);
    }
    if ndigits {
        return None;
    }
    if matches!(buf.last(), Some(b'x' | b'X')) {
        buf.pop();
    }
    let base = fix(base);
    // strtoumax / strtoimax over the collected text.
    let (neg, mut d) = match buf.first() {
        Some(b'-') => (true, &buf[1..]),
        Some(b'+') => (false, &buf[1..]),
        _ => (false, &buf[..]),
    };
    if base == 16 && d.len() >= 3 && d[0] == b'0' && (d[1] | 0x20) == b'x' {
        d = &d[2..];
    }
    let mut over = false;
    let mut v: u64 = 0;
    for &c in d {
        let Some(x) = (c as char).to_digit(base) else { break };
        match v.checked_mul(u64::from(base)).and_then(|n| n.checked_add(u64::from(x))) {
            Some(n) => v = n,
            None => over = true,
        }
    }
    let r: u64 = if signed {
        if neg {
            if over || v > 1u64 << 63 { 1u64 << 63 } else { (v.cast_signed()).wrapping_neg().cast_unsigned() }
        } else if over || v > i64::MAX as u64 {
            i64::MAX as u64
        } else {
            v
        }
    } else if over {
        u64::MAX
    } else if neg {
        v.wrapping_neg()
    } else {
        v
    };
    Some(r.trunc::<u32>())
}

/// `sscanf(text, fmt, &int) == 1` for the four kResKeyStringFormats (a literal prefix, then one
/// conversion `%08x`, `%u` or `%i`).
fn scan_res_key(text: &[u8], prefix: &[u8], base: u32, width: usize, signed: bool) -> Option<u32> {
    let rest = text.strip_prefix(prefix)?;
    scanf_int(rest, base, width, signed)
}

/// An advisor string wrapping a string resource whose key comes from a script text of the form "text@<instance>".
pub struct ADVString {
    pub base: SLString,
}

impl ADVString {
    /// Creates an empty string, then initialises it from the given text.
    pub fn new(text: &str) -> Self {
        let mut s = Self { base: SLString::new() };
        s.init(text);
        s
    }

    /// Sets the key to LTEXT / 0x6a231ea4 / instance, where the instance is parsed by the first matching format string (or 0 if none match). The key is set without loading the string itself.
    pub fn init(&mut self, text: &str) {
        let t = text.as_bytes();
        let instance = scan_res_key(t, b"text@0x", 16, 8, false)
            .or_else(|| scan_res_key(t, b"text@", 16, 8, false))
            .or_else(|| scan_res_key(t, b"text@", 10, usize::MAX, false))
            .or_else(|| scan_res_key(t, b"text@", 0, usize::MAX, true))
            .unwrap_or(0);
        let key = PersistResourceKey { type_id: LTEXT_TYPE, group_id: K_ADV_STRING_GROUP, instance_id: instance };
        self.base.set_key(&key);
    }

    /// Initialises the string from the script text; the length argument is ignored.
    pub fn from_script_text_len(&mut self, text: &str, _len: u32) {
        self.init(text);
    }

    /// Initialises the string from the script text.
    pub fn from_script_text(&mut self, text: &str) {
        self.init(text);
    }

    /// Assigns from another string by delegating to the base string's assignment.
    pub fn assign(&mut self, s: &EngineString) {
        self.base.assign_gz(s);
    }
}

// Freeing the string happens automatically through Rust's drop of the underlying string.

// Module-level statics for the shared zero/one and percentage constants, plus string statics, are plain constants in Rust.
// Token for the link ID.
pub const K_LINK_ID_TOKEN: &str = "link_id";
/// Token for the situation link ID.
pub const K_SITUATION_LINK_ID_TOKEN: &str = "sit_link_id";
/// Token for the advisor name.
pub const K_ADVISOR_NAME_TOKEN: &str = "advisor";
/// Token for the reward building plop cost.
pub const K_REWARD_BUILDING_PLOP_COST: &str = "building_initial_cost";
/// Token for the reward building budget cost.
pub const K_REWARD_BUILDING_BUDGET_COST: &str = "building_monthly_cost";
/// Token for the situation target name.
pub const K_SITUATION_TARGET_NAME_TOKEN: &str = "mission_target";
/// Token for the number of situation targets.
pub const K_SITUATION_NUM_TARGETS_TOKEN: &str = "num_targets";
/// Token for the current situation target index.
pub const K_SITUATION_TARGET_INDEX_TOKEN: &str = "cur_target_index";
/// Token for the number of situation targets remaining.
pub const K_SITUATION_TARGETS_REMAINING_TOKEN: &str = "num_targets_remaining";
/// Token for the situation mayor rating.
pub const K_SITUATION_MAYOR_RATING_TOKEN: &str = "mission_mayor_rating";
/// Token for the situation mayor rating failure.
pub const K_SITUATION_MAYOR_RATING_FAILURE_TOKEN: &str = "mission_failure_mayor_rating";
/// Token for the situation money.
pub const K_SITUATION_MONEY_TOKEN: &str = "mission_money";
/// Token for the situation money failure.
pub const K_SITUATION_MONEY_FAILURE_TOKEN: &str = "mission_failure_money";

/// Statics set up by the module initialiser, listed in initialisation order.
pub const ADVISORS_HELPER_STATICS: [&str; 13] = [
    K_LINK_ID_TOKEN,
    K_SITUATION_LINK_ID_TOKEN,
    K_ADVISOR_NAME_TOKEN,
    K_REWARD_BUILDING_PLOP_COST,
    K_REWARD_BUILDING_BUDGET_COST,
    K_SITUATION_TARGET_NAME_TOKEN,
    K_SITUATION_NUM_TARGETS_TOKEN,
    K_SITUATION_TARGET_INDEX_TOKEN,
    K_SITUATION_TARGETS_REMAINING_TOKEN,
    K_SITUATION_MAYOR_RATING_TOKEN,
    K_SITUATION_MAYOR_RATING_FAILURE_TOKEN,
    K_SITUATION_MONEY_TOKEN,
    K_SITUATION_MONEY_FAILURE_TOKEN,
];
