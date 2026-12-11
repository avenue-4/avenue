//! The `LEGACY` tag. Its vocabulary maps control names and property names to numbers. `SetParameters` creates the window by CLSID and applies the common properties. Per-control `InterpretProperties*` handling is delegated to the host.

use std::cell::RefCell;
use std::collections::BTreeMap;

use framework::VariantValue;

use super::vocabulary_table::LEGACY_VOCABULARY;
use super::win::{WinHost, WinId, WinProcRef, WinProp};
use crate::ids;
use crate::terp::{Param, Vocab, VocabRef};
use framework::cast::*;

/// `(CLSID, IID)` inserted into `sCLSIDtoIIDMap` (and IID into
/// `sInterpretVocab`) by each `ControlVocabularyXxx`, in call order.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const CONTROL_CLASSES: [(u32, u32); 20] = [
    (-1028675730i32 as u32, -1028675729i32 as u32), // WinFlatRect
    (1426, 556588063),                              // WinText
    (588913752, 588913751),                         // WinTextEdit
    (1432, 1093805099),                             // WinListBox
    (1435, 1093461142),                             // WinCombo
    (585956423, 34832),                             // WinBtn
    (-2097256252i32 as u32, -1054021101i32 as u32), // WinBMP
    (556945928, 556945927),                         // WinSlider
    (1630689838, 1630689837),                       // WinScrollbar
    (557014106, 557014105),                         // WinLineInput
    (-1590465343i32 as u32, -1590465344i32 as u32), // WinOptGrp
    (1630331076, 1630331075),                       // WinSpinner
    (1124328886, -486283858i32 as u32),             // WinOutline
    (-483456207i32 as u32, 53414716),               // WinTextTicker
    (447032996, 983903844),                         // WinFileBrowser
    (988330721, 988330706),                         // WinTreeView
    (126779477, -1590472264i32 as u32),             // WinFolders
    (-626607681i32 as u32, -626607682i32 as u32),   // WinGrid
    (ids::CLSID_GZWIN_CUSTOM, ids::IID_IGZWIN_CUSTOM),
    (ids::CLSID_SC3WINGEN, ids::IID_IGZWINGEN),
];

/// `(CLSID, IID)` pairs known to the LEGACY control.
pub fn control_classes() -> impl Iterator<Item = (u32, u32)> {
    CONTROL_CLASSES.iter().copied()
}

thread_local! {
    /// Vocabulary shared by every legacy control.
    static LOCAL_VOCAB: RefCell<Option<VocabRef>> = const { RefCell::new(None) };
}

/// `spLocalVocab`, built once by the first control (the 21
/// `ControlVocabulary*` calls). Duplicate words keep the first value
/// (`center` = 61448, not `WinText`'s 4).
pub fn local_vocabulary() -> VocabRef {
    LOCAL_VOCAB.with(|v| {
        v.borrow_mut()
            .get_or_insert_with(|| {
                let voc = Vocab::new_ref();
                {
                    let mut b = voc.borrow_mut();
                    for &(_, word, value) in LEGACY_VOCABULARY {
                        b.add_translation_u32(word, value);
                    }
                }
                voc
            })
            .clone()
    })
}

/// `sCLSIDtoIIDMap`.
pub fn clsid_to_iid_map() -> BTreeMap<u32, u32> {
    CONTROL_CLASSES.iter().copied().collect()
}

// `GetPropertyUint32`: returns the value of the first parameter with the given id, provided it holds a uint32 (type 6).

/// `GetPropertyUint32`: first param with the id holding a uint32 (type 6).
pub fn get_property_u32(params: &[Param], id: u32) -> Option<u32> {
    params.iter().find_map(|(p, v)| match v {
        Some(VariantValue::Uint32(x)) if *p == id => Some(*x),
        _ => None,
    })
}

/// `GetPropertyString`: first param with the id holding a string (type 0x800E).
pub fn get_property_string(params: &[Param], id: u32) -> Option<&str> {
    params.iter().find_map(|(p, v)| match v {
        Some(VariantValue::String(s)) if *p == id => Some(s.as_str()),
        _ => None,
    })
}

enum Conv {
    D(i64),
    X(u64),
}

/// Minimal `sscanf` for the formats used here (`%d`, `%x`, literals, spaces).
fn scanf(input: &str, fmt: &str) -> Vec<Conv> {
    let s = input.as_bytes();
    let f = fmt.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    let mut out = Vec::new();
    // C isspace: ' ' and \t \n \v \f \r (is_ascii_whitespace has no \v).
    let is_space = |c: u8| c == b' ' || (9..=13).contains(&c);
    let skip_ws = |i: &mut usize| {
        while *i < s.len() && is_space(s[*i]) {
            *i += 1;
        }
    };
    while j < f.len() {
        let c = f[j];
        if is_space(c) {
            skip_ws(&mut i);
            j += 1;
        } else if c == b'%' && j + 1 < f.len() {
            let conv = f[j + 1];
            j += 2;
            skip_ws(&mut i);
            let neg = i < s.len() && s[i] == b'-';
            if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
                i += 1;
            }
            let base = if conv == b'x' { 16 } else { 10 };
            if base == 16 && i + 1 < s.len() && s[i] == b'0' && (s[i + 1] | 0x20) == b'x' {
                i += 2;
            }
            let start = i;
            let mut v: u64 = 0;
            while i < s.len() && (s[i] as char).is_digit(base) {
                v = v.wrapping_mul(u64::from(base)).wrapping_add(u64::from((s[i] as char).to_digit(base).unwrap()));
                i += 1;
            }
            if i == start {
                return out;
            }
            let v = if neg { v.wrapping_neg() } else { v };
            out.push(if conv == b'x' { Conv::X(v) } else { Conv::D(v.cast_signed()) });
        } else {
            if i >= s.len() || s[i] != c {
                return out;
            }
            i += 1;
            j += 1;
        }
    }
    out
}

fn ints(v: &[Conv]) -> Vec<i32> {
    v.iter()
        .map(|c| match c {
            Conv::D(x) => (*x).trunc::<i32>(),
            Conv::X(x) => (*x).trunc::<i32>(),
        })
        .collect()
}

/// `GetPropertyCoords`: `"(%d,%d)"`, both required.
pub fn get_property_coords(params: &[Param], id: u32) -> Option<(i32, i32)> {
    let s = get_property_string(params, id)?;
    let v = ints(&scanf(s, "(%d,%d)"));
    (v.len() == 2).then(|| (v[0], v[1]))
}

/// `GetPropertyColor`: `"(%d,%d,%d)"`, low byte of each.
pub fn get_property_color(params: &[Param], id: u32) -> Option<(u8, u8, u8)> {
    let s = get_property_string(params, id)?;
    let v = ints(&scanf(s, "(%d,%d,%d)"));
    (v.len() == 3).then(|| (v[0].trunc::<u8>(), v[1].trunc::<u8>(), v[2].trunc::<u8>()))
}

/// Captionres group whose instances map to native resolutions.
const RES_CAPTION_GROUP: u32 = 173361896; // 0x0A554AE8
/// Instances that first clear the caption (`inst - 179749953 <= 2`).
const RES_CAPTION_CLEAR_FIRST: u32 = 179749953;
/// Resource instance IDs for the common `Window` properties.
pub const RES_INSTANCES: [u32; 4] = [0xCA7E_17D8, 0xCA7E_17D9, 0xCA7E_17DA, 0xCA7E_17DB];

/// `InterpretPropertiesWinCommon(win, params, pre)`.
pub fn interpret_properties_common(host: &mut dyn WinHost, w: WinId, params: &[Param], pre: bool) {
    if !pre {
        for (id, mask) in [(61467, 0x2), (61471, 0x1_0000), (61472, 0x20000), (61473, 0x40000), (61474, 0x10_0000)] {
            if let Some(v) = get_property_u32(params, id) {
                host.set_flag(w, mask, v != 0);
            }
        }
        return;
    }
    for (mask, on) in
        [(1, true), (65536, true), (2048, false), (131072, true), (262144, true), (4, false), (32768, true)]
    {
        host.set_flag(w, mask, on);
    }
    for (id, mask) in [
        (61466, 0x1),
        (61468, 0x100),
        (61469, 0x200),
        (61470, 0x800),
        (61477, 0x8000),
        (61478, 0x4),
        (61475, 0x80000),
        (61476, 0x200000),
    ] {
        if let Some(v) = get_property_u32(params, id) {
            host.set_flag(w, mask, v != 0);
        }
    }
    if let Some(id) = get_property_u32(params, 256) {
        host.set_id(w, id);
    }
    if let Some(area) = get_property_string(params, 257) {
        // Unmatched fields are uninitialised stack in the original; 0 here.
        let v = ints(&scanf(area, "( %d, %d, %d, %d)"));
        let mut r = [0i32; 4];
        for (k, x) in v.iter().enumerate() {
            r[k] = *x;
        }
        host.set_area(w, r);
    } else {
        if let Some((x, y)) = get_property_coords(params, 258) {
            host.set_position(w, x, y);
        }
        if let Some((x, y)) = get_property_coords(params, 259) {
            host.set_size(w, x, y);
        }
    }
    if let Some((r, g, b)) = get_property_color(params, 260) {
        host.set_fill_color(w, r, g, b);
    }
    if let Some(c) = get_property_string(params, 261) {
        host.set_caption(w, c);
    }
    let (mut group, mut inst) = (0u32, 0u32);
    if let Some(s) = get_property_string(params, 262) {
        let v = scanf(s, "{%x,%x}");
        if let Some(Conv::X(g)) = v.first() {
            group = (*g).trunc::<u32>();
        }
        if let Some(Conv::X(i)) = v.get(1) {
            inst = (*i).trunc::<u32>();
        }
        if let Some(text) = host.load_string(group, inst) {
            host.set_caption(w, &text);
        }
        let mut key = Vec::with_capacity(12);
        for x in [ids::TYPE_LTEXT, group, inst] {
            key.extend_from_slice(&x.to_le_bytes());
        }
        host.set_param(w, ids::WINPROP_CAPTION_RES_KEY, WinProp::Bytes(key));
    }
    if group == RES_CAPTION_GROUP {
        if inst.wrapping_sub(RES_CAPTION_CLEAR_FIRST) <= 2 {
            host.set_caption(w, "");
        }
        if let Some(n) = RES_INSTANCES.iter().position(|&r| r == inst) {
            let (x, y) = host.native_resolution(n).unwrap_or((0, 0));
            host.set_caption(w, &format!("{x}x{y}"));
        }
    }
    let mut gi = Vec::with_capacity(8);
    gi.extend_from_slice(&group.to_le_bytes());
    gi.extend_from_slice(&inst.to_le_bytes());
    host.set_param(w, ids::WINPROP_CAPTION_RES, WinProp::Bytes(gi));
    if params.iter().any(|(p, _)| *p == 263) {
        host.set_flag(w, 0x20000, true);
    }
    let comments = (264..=271).map(|id| get_property_string(params, id).unwrap_or("").to_owned()).collect();
    host.set_param(w, ids::WINPROP_COMMENTS, WinProp::Strings(comments));
}

/// LegacyControl.
#[derive(Debug, Default)]
pub struct LegacyControl {
    pub control: Option<WinId>,
    /// `f28`: parent window (consumed by `SetParameters`).
    parent: Option<WinId>,
    /// `f30`: win proc handed to `WinGenInterface` windows.
    win_proc: Option<WinProcRef>,
    /// `f38`: the control owns (and removes) its window.
    pub own_control: bool,
}

impl LegacyControl {
    /// Constructor: makes sure `spLocalVocab` exists.
    pub fn new() -> Self {
        let _ = local_vocabulary();
        Self::default()
    }
    /// `GetControlVocabulary()`.
    pub fn control_vocabulary(&self) -> VocabRef {
        local_vocabulary()
    }
    /// `SetParent(scriptable control)`: remembers the parent's window.
    pub fn set_parent(&mut self, parent_win: Option<WinId>) {
        self.parent = parent_win;
    }
    /// `UseWinProc(proc)`.
    pub fn use_win_proc(&mut self, p: Option<WinProcRef>) {
        self.win_proc = p;
    }
    /// `ForceControl(win)`.
    pub fn force_control(&mut self, w: Option<WinId>) {
        self.control = w;
    }
    /// `GetID()` (0 without a window).
    pub fn id(&self, host: &dyn WinHost) -> u32 {
        self.control.map_or(0, |w| host.get_id(w))
    }
    /// `SetOwnControl(b)`.
    pub fn set_own_control(&mut self, b: bool) {
        self.own_control = b;
    }

    /// `DoExceptions(win, true)`: hand the win proc to `WinGenInterface` windows.
    fn do_exceptions(&mut self, host: &mut dyn WinHost, w: WinId) {
        if host.is_win_gen(w)
            && let Some(p) = self.win_proc.take()
        {
            host.set_win_proc(w, p);
        }
    }

    /// `SetParameters(params)` - the work behind `</LEGACY>`. Always returns
    /// false (0) like the original; `self.control` tells whether a window exists.
    pub fn set_parameters(&mut self, host: &mut dyn WinHost, params: &[Param]) -> bool {
        let Some(clsid) = get_property_u32(params, ids_param::CLSID) else { return false };
        if clsid == 0 {
            return false;
        }
        let map = clsid_to_iid_map();
        let iid = get_property_u32(params, ids_param::IID).or_else(|| map.get(&clsid).copied()).unwrap_or(0);
        self.control = None;
        let mut w = host.create_window(clsid);
        if w.is_none() {
            // first class (in CLSID order) whose IID matches, then WinCustom
            if let Some((&c, _)) = map.iter().find(|&(_, &i)| i == iid) {
                w = host.create_window(c);
            }
            if w.is_none() {
                w = host.create_window(ids::CLSID_GZWIN_CUSTOM);
            }
        }
        let Some(w) = w else { return false };
        self.control = Some(w);
        host.set_param(w, ids::WINPROP_CLSID, WinProp::Variant(VariantValue::Uint32(clsid)));
        if iid != 0 {
            host.set_param(w, ids::WINPROP_IID, WinProp::Variant(VariantValue::Uint32(iid)));
        }
        self.own_control = true;
        let has_interp = map.values().any(|&i| i == iid);
        if has_interp {
            host.interpret_properties(w, iid, params, true);
        }
        interpret_properties_common(host, w, params, true);
        self.do_exceptions(host, w);
        host.init(w);
        let parent = self.parent.take();
        host.add_child(parent, w);
        host.pull_to_front(w);
        if has_interp {
            host.interpret_properties(w, iid, params, false);
        }
        interpret_properties_common(host, w, params, false);
        false
    }
}

/// Parameter ids with special meaning to `SetParameters`.
pub mod ids_param {
    /// `clsid` word.
    pub const CLSID: u32 = u32::MAX; // -1
    /// `iid` word.
    pub const IID: u32 = u32::MAX - 1; // -2
}
