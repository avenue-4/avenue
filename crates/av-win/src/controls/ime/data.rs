//! The data the IME server hands to its windows: the public composition-string and candidate-list structures the windows read, the Ex types that own the storage their pointers point into and rebuild it in `Set()`, and the UTF-16 branch of `ConvertStringEncoding` that the windows use to convert strings.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::language_manager_service;
use framework::cast::*;

// ---------------------------------------------------------------------------
// IMECompositionStringData
// ---------------------------------------------------------------------------

/// The base of `IMECompositionStringDataEx`. It holds a pointer to the UTF-16 text, a pointer to
/// the attribute bytes, the length in UTF-16 units, the caret (characters from the start),
/// and the language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IMECompositionStringData {
    /// None for a null pointer.
    pub string: Option<Vec<u16>>,
    /// None for a null pointer.
    pub attributes: Option<Vec<u8>>,
    pub length: u32,
    pub caret: u32,
    pub language: u32,
}

impl IMECompositionStringData {
    /// `string[i]` (0 past the copy).
    pub fn unit(&self, i: usize) -> u16 {
        self.string.as_ref().and_then(|s| s.get(i).copied()).unwrap_or(0)
    }

    /// `attributes[i]` (0 past the copy).
    pub fn attribute(&self, i: usize) -> u8 {
        self.attributes.as_ref().and_then(|a| a.get(i).copied()).unwrap_or(0)
    }
}

/// Layout of the composition-string Ex (0x58 bytes): the public part at 0x00..0x1C, a UTF-16 string holding the composition text at 0x20, a byte vector of its attributes at 0x38, a byte that nothing writes at 0x50, and the composition-active flag at 0x51 (read through `GetCompositionActive`).
pub struct IMECompositionStringDataEx {
    data: Rc<RefCell<IMECompositionStringData>>,
    string: RefCell<Vec<u16>>,
    /// The vector's begin pointer is null exactly while it has no storage, which is when a Rust Vec
    /// has capacity 0: `Set()` hands a null attribute pointer then.
    attributes: RefCell<Vec<u8>>,
    /// Neither the constructor nor anything else writes it (heap garbage in the original), 0 here.
    byte_0x50: Cell<u8>,
    active: Cell<bool>,
}

impl Default for IMECompositionStringDataEx {
    fn default() -> Self {
        Self::new()
    }
}

impl IMECompositionStringDataEx {
    /// Constructor: zeroes 0x20..0x4F so the string and attribute vector start empty; the language field at 0x18 comes from the language manager's `GetCurrentLanguage()` (0 when there is none); 0x14 is set to 0; the flag at 0x51 is false; then `Set()` is called.
    pub fn new() -> Self {
        let language = language_manager_service().map_or(0, |lm| lm.get_current_language());
        let ex = IMECompositionStringDataEx {
            data: Rc::new(RefCell::new(IMECompositionStringData {
                string: None,
                attributes: None,
                length: 0,
                caret: 0,
                language,
            })),
            string: RefCell::new(Vec::new()),
            attributes: RefCell::new(Vec::new()),
            byte_0x50: Cell::new(0),
            active: Cell::new(false),
        };
        ex.set();
        ex
    }

    /// Rebuilds the public pointers from the owned string and attributes. An empty string gives null string and attribute pointers and length 0. Otherwise they point at the string's data and the attribute vector's start, with the string's length. Short and long string storage give the same values. The caret and language fields are left unchanged.
    pub fn set(&self) {
        let s = self.string.borrow();
        let a = self.attributes.borrow();
        let mut d = self.data.borrow_mut();
        if s.is_empty() {
            d.string = None;
            d.attributes = None;
            d.length = 0;
        } else {
            d.string = Some(s.clone());
            d.attributes = if a.capacity() == 0 { None } else { Some(a.clone()) };
            d.length = s.len().trunc::<u32>();
        }
    }

    /// The public part (what `GetCompositionStringData` returns, at the start of the Ex).
    pub fn data(&self) -> Rc<RefCell<IMECompositionStringData>> {
        self.data.clone()
    }

    /// The string.
    pub fn string(&self) -> Vec<u16> {
        self.string.borrow().clone()
    }

    /// Replaces the stored composition string with the given UTF-16 units.
    pub fn assign_string(&self, units: &[u16]) {
        let mut s = self.string.borrow_mut();
        s.clear();
        s.extend_from_slice(units);
    }

    /// The attributes.
    pub fn attributes(&self) -> Vec<u8> {
        self.attributes.borrow().clone()
    }

    /// Replaces the attributes with the given bytes, keeping the storage, as the vector does.
    pub fn assign_attributes(&self, attrs: &[u8]) {
        let mut a = self.attributes.borrow_mut();
        a.clear();
        a.extend_from_slice(attrs);
    }

    pub fn byte_0x50(&self) -> u8 {
        self.byte_0x50.get()
    }

    pub fn active(&self) -> bool {
        self.active.get()
    }

    /// Writes the `active` field.
    pub fn set_active(&self, on: bool) {
        self.active.set(on);
    }
}

// ---------------------------------------------------------------------------
// IMECandidateListData
// ---------------------------------------------------------------------------

/// The base of `IMECandidateListDataEx`. It holds a pointer to the candidate strings, the
/// count, the selection, and the language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IMECandidateListData {
    /// The strings the pointer table points at, each ending in the NUL `Set()` makes sure of; None
    /// for a null pointer.
    pub candidates: Option<Vec<Vec<u16>>>,
    pub count: u32,
    pub selection: u32,
    pub language: u32,
}

impl IMECandidateListData {
    /// `candidates[i]` (null past the table).
    pub fn candidate_ptr(&self, i: usize) -> Option<&[u16]> {
        self.candidates.as_ref().and_then(|c| c.get(i)).map(std::vec::Vec::as_slice)
    }

    /// Returns the units of candidate `i` up to its NUL terminator, scanning until a zero unit. Units past the end of the string read as 0.
    pub fn candidate(&self, i: usize) -> Vec<u16> {
        let s = self.candidate_ptr(i).unwrap_or(&[]);
        s.iter().copied().take_while(|&u| u != 0).collect()
    }
}

/// Layout of the candidate-list Ex (0x50 bytes): the public part at 0x00..0x14, a vector of UTF-16 strings holding the candidates at 0x18, a vector of UTF-16 pointers at 0x30 (the public table pointer at 0x00 points to it), and the candidate-list-active flag at 0x48 (read through `GetCandidateListActive`).
pub struct IMECandidateListDataEx {
    data: Rc<RefCell<IMECandidateListData>>,
    strings: RefCell<Vec<Vec<u16>>>,
    /// The table's size (its entries are the strings' data).
    table_len: Cell<usize>,
    active: Cell<bool>,
}

impl Default for IMECandidateListDataEx {
    fn default() -> Self {
        Self::new()
    }
}

impl IMECandidateListDataEx {
    /// Constructor: zeroes 0x18..0x47 so both vectors start empty; the language field at 0x10 comes from the language manager's `GetCurrentLanguage()` (0 when there is none); 0x0C is set to 0; the active flag at 0x48 is false; then `Set()` is called.
    pub fn new() -> Self {
        let language = language_manager_service().map_or(0, |lm| lm.get_current_language());
        let ex = IMECandidateListDataEx {
            data: Rc::new(RefCell::new(IMECandidateListData { candidates: None, count: 0, selection: 0, language })),
            strings: RefCell::new(Vec::new()),
            table_len: Cell::new(0),
            active: Cell::new(false),
        };
        ex.set();
        ex
    }

    /// Rebuilds the public part from the candidates. With candidates, the count is their number (stored as 32 bits), the pointer table is resized to match, and each candidate that is empty or lacks a trailing 0 gets a 0 appended before its data pointer is written into the table. The table pointer at 0x00 points to it. Without candidates the table pointer is null and the count is 0. The selection and language fields are left unchanged.
    pub fn set(&self) {
        let mut strings = self.strings.borrow_mut();
        let mut d = self.data.borrow_mut();
        if strings.is_empty() {
            d.candidates = None;
            d.count = 0;
        } else {
            let count = strings.len().trunc::<u32>();
            d.count = count;
            self.table_len.set(count as usize);
            let mut i: u32 = 0;
            while d.count > i {
                let s = &mut strings[i as usize];
                let ends_in_nul = s.last().is_some_and(|&u| u == 0);
                if !ends_in_nul {
                    s.push(0);
                }
                i += 1;
            }
            d.candidates = Some(strings[..self.table_len.get()].to_vec());
        }
    }

    /// The public part (what `GetCandidateListData` returns, at the start of the Ex).
    pub fn data(&self) -> Rc<RefCell<IMECandidateListData>> {
        self.data.clone()
    }

    /// The candidate strings.
    pub fn strings(&self) -> Vec<Vec<u16>> {
        self.strings.borrow().clone()
    }

    /// Replaces the candidate strings.
    pub fn assign_strings(&self, strings: Vec<Vec<u16>>) {
        *self.strings.borrow_mut() = strings;
    }

    /// The number of candidate strings (`(end - begin) / 24`, what
    /// `SetCandidateListSelection` compares with).
    pub fn string_count(&self) -> u64 {
        self.strings.borrow().len() as u64
    }

    /// The size of the pointer table.
    pub fn table_len(&self) -> usize {
        self.table_len.get()
    }

    pub fn active(&self) -> bool {
        self.active.get()
    }

    /// Writes the `active` field.
    pub fn set_active(&self, on: bool) {
        self.active.set(on);
    }
}

// ---------------------------------------------------------------------------
// ConvertStringEncoding (XGlobal) for UTF-16
// ---------------------------------------------------------------------------

/// `src[i]`, 0 past the slice.
fn unit(src: &[u16], i: usize) -> u16 {
    src.get(i).copied().unwrap_or(0)
}

/// Converts UTF-16 units to UTF-8 for the IME windows, which always pass code page 16. It uses a `len * 6` byte buffer, encodes the units as UTF-8, and passes the result to `out` via `FromChar`. Each unit becomes 1, 2 or 3 bytes depending on its value (< 0x80, < 0x800, otherwise). Surrogate halves are encoded one by one. Returns the number of units consumed and the bytes stored in `out`. The other code-page paths belong to the shared string conversion and are not used by the IME.
pub fn convert_string_encoding_utf16(src: &[u16], len: u32) -> (u32, Vec<u8>) {
    if len == 0 {
        // The inner conversion: `if (a2 == 0) { *a5 = 0; return 0; }`, then
        // FromChar(buf, 0).
        return (0, Vec::new());
    }
    // `l572 = (a2 << 1) * 3`, the buffer size in bytes.
    let cap = (len << 1).wrapping_mul(3) as usize;
    let mut buf = vec![0u8; cap];
    let end = len as usize;
    let mut p: usize = 0;
    let mut out: usize = 0;
    let mut total: usize;
    loop {
        let start = out;
        let mut c = u32::from(unit(src, p));
        let mut lead = c.trunc::<u8>();
        let n: usize = if c < 128 {
            1
        } else if c < 2048 {
            2
        } else {
            3
        };
        let next = start + n;
        if next > cap {
            total = start;
            break;
        }
        total = next;
        if n == 3 {
            buf[start + 2] = (lead & 0x3F) | 0x80;
            c = (c >> 6) | 0x800;
        }
        if n >= 2 {
            buf[start + 1] = (c.trunc::<u8>() & 0x3F) | 0x80;
            lead = ((c >> 6) | 0xC0).trunc::<u8>();
        }
        buf[start] = lead;
        if p + 1 >= end {
            break;
        }
        p += 1;
        out = next;
    }
    buf.truncate(total);
    ((p + 1).trunc::<u32>(), buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_to_utf8_matches_the_branch() {
        // 'A', U+00E9, U+3042: 1, 2 and 3 bytes.
        let (n, s) = convert_string_encoding_utf16(&[0x41, 0xE9, 0x3042], 3);
        assert_eq!(n, 3);
        assert_eq!(s, "Aéあ".as_bytes());
        // A surrogate pair is written as two 3-byte sequences.
        let (_, s) = convert_string_encoding_utf16(&[0xD83D, 0xDE00], 2);
        assert_eq!(s, [0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]);
        assert_eq!(convert_string_encoding_utf16(&[], 0), (0, Vec::new()));
    }

    #[test]
    fn candidate_set_terminates_strings() {
        let ex = IMECandidateListDataEx::new();
        ex.assign_strings(vec![vec![0x41], vec![], vec![0x42, 0]]);
        ex.set();
        let d = ex.data();
        let d = d.borrow();
        assert_eq!(d.count, 3);
        assert_eq!(d.candidates.as_ref().unwrap(), &vec![vec![0x41, 0], vec![0], vec![0x42, 0]]);
        assert_eq!(d.candidate(0), vec![0x41]);
    }
}
