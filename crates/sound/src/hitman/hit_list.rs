//! Non-repeating random choice used by Hit tracks, also wrapped as a resource-keyed list (made for resource type 0x7B1ACFCD).
//! Holds two lists, `unused` and `recent`, plus a threshold that starts at 10.
//! `Choose()`:
//! - when `unused` is empty, the front of `recent` moves to its back and is returned;
//! - otherwise the item at `HitMan->Random(unused.len(), 0)` is taken out of `unused` and appended to `recent`. While the threshold is less than `recent.len()` (compared as signed 32-bit values), the front of `recent` goes back to the end of `unused`.
//!   Add/Remove recompute the threshold as `(unused + recent) >> 1` unless a fixed criterion was set via `SetCriterion`. `ReadResource` ends by calling SetCriterion(count / 3 + 1).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use persist::ResourceKey;

use crate::com::Object;
use crate::ids;
use crate::rzutil::convert_to_uint32;
use framework::cast::*;

use super::resource::{PersistResource, persist_resource_face};

thread_local! {
    /// g_lNumHitLists.
    static NUM_HIT_LISTS: Cell<i64> = const { Cell::new(0) };
}

/// `g_lNumHitLists` (live cHitList objects).
pub fn num_hit_lists() -> i64 {
    NUM_HIT_LISTS.with(std::cell::Cell::get)
}

pub struct HitList {
    unused: RefCell<VecDeque<i32>>,
    recent: RefCell<VecDeque<i32>>,
    /// f40
    threshold: Cell<i32>,
    /// f44: `SetCriterion` was called.
    criterion_set: Cell<bool>,
    /// cHitResource<cHitList>: the key (type/group/instance at f50..f58).
    resource_key: Option<Cell<ResourceKey>>,
}

impl HitList {
    /// `CreatecHitList` (CLSID 2065354701).
    pub fn new() -> Rc<Self> {
        Self::build(None)
    }

    /// cHitResource<cHitList> as `cHitResourceFactory::CreateInstance` makes
    /// it: type 2065354701, group/instance 0 until `SetKey`.
    pub fn new_resource(key: ResourceKey) -> Rc<Self> {
        Self::build(Some(key))
    }

    fn build(key: Option<ResourceKey>) -> Rc<Self> {
        NUM_HIT_LISTS.with(|n| n.set(n.get() + 1));
        Rc::new(HitList {
            unused: RefCell::new(VecDeque::new()),
            recent: RefCell::new(VecDeque::new()),
            threshold: Cell::new(10),
            criterion_set: Cell::new(false),
            resource_key: key.map(Cell::new),
        })
    }

    fn recompute_threshold(&self) {
        if !self.criterion_set.get() {
            let n = self.unused.borrow().len() as u64 + self.recent.borrow().len() as u64;
            self.threshold.set((n >> 1).trunc::<i32>());
        }
    }

    /// Add(int): appended to `unused`.
    pub fn add(&self, v: i32) -> bool {
        self.unused.borrow_mut().push_back(v);
        self.recompute_threshold();
        true
    }

    /// Add(VariantInterface const&): returns 0.
    pub fn add_variant(&self) -> bool {
        false
    }

    /// Remove(int): every occurrence in both lists.
    pub fn remove(&self, v: i32) -> bool {
        self.unused.borrow_mut().retain(|&x| x != v);
        self.recent.borrow_mut().retain(|&x| x != v);
        self.recompute_threshold();
        true
    }

    /// `RemoveAll` (the threshold is kept).
    pub fn remove_all(&self) -> bool {
        self.unused.borrow_mut().clear();
        self.recent.borrow_mut().clear();
        true
    }

    /// SetCriterion(n).
    pub fn set_criterion(&self, n: i32) -> bool {
        self.threshold.set(n);
        self.criterion_set.set(true);
        true
    }

    /// `NumItems()`.
    pub fn num_items(&self) -> u32 {
        (self.unused.borrow().len() + self.recent.borrow().len()).trunc::<u32>()
    }

    /// `cHitList::Random(n)` = HitMan->Random(n, 0). Without `HitMan` the
    /// original dereferences NULL; here 0.
    fn random(n: i32) -> i32 {
        match super::hm() {
            Some(hm) => hm.random(n, 0),
            None => 0,
        }
    }

    /// Returns a value from the list.
    ///
    /// Unlike the original game, if both lists are empty this returns 0 instead of reading past the
    /// end of the list, which is undefined behaviour there.
    pub fn choose(&self) -> i32 {
        let unused_len = self.unused.borrow().len();
        if unused_len == 0 {
            let front = self.recent.borrow_mut().pop_front();
            let Some(v) = front else { return 0 };
            self.recent.borrow_mut().push_back(v);
            return v;
        }
        let idx = Self::random(unused_len.trunc::<i32>());
        let v = {
            let mut u = self.unused.borrow_mut();
            // The walk is `idx` steps from the front; Random(n) < n.
            let i = (idx.cast_unsigned() as usize).min(u.len() - 1);
            u.remove(i).unwrap()
        };
        self.recent.borrow_mut().push_back(v);
        if self.threshold.get() >= self.recent.borrow().len().trunc::<i32>() {
            return v;
        }
        loop {
            let f = self.recent.borrow_mut().pop_front();
            let Some(f) = f else {
                // Unlike the original game, a negative threshold (set through the list_criterion
                // opcode, which the shipped .hit files never use) does not abort here. The walk
                // stops instead of popping from the empty list.
                break;
            };
            self.unused.borrow_mut().push_back(f);
            if self.threshold.get() >= self.recent.borrow().len().trunc::<i32>() {
                break;
            }
        }
        v
    }

    /// GetValueByIndex(i, int*): `unused` first, then `recent`.
    pub fn get_value_by_index(&self, i: u32) -> Option<i32> {
        let u = self.unused.borrow();
        if (i as usize) < u.len() {
            return Some(u[i as usize]);
        }
        if i >= self.num_items() {
            return None;
        }
        Some(self.recent.borrow()[i as usize - u.len()])
    }

    /// SetValueByIndex(i, int).
    pub fn set_value_by_index(&self, i: u32, v: i32) -> bool {
        let ulen = self.unused.borrow().len();
        if (i as usize) < ulen {
            self.unused.borrow_mut()[i as usize] = v;
            return true;
        }
        if i >= self.num_items() {
            return false;
        }
        self.recent.borrow_mut()[i as usize - ulen] = v;
        true
    }

    /// RemoveByIndex(i) (the threshold is not recomputed).
    pub fn remove_by_index(&self, i: u32) -> bool {
        let ulen = self.unused.borrow().len();
        if (i as usize) < ulen {
            self.unused.borrow_mut().remove(i as usize);
            return true;
        }
        if i >= self.num_items() {
            return false;
        }
        self.recent.borrow_mut().remove(i as usize - ulen);
        true
    }

    /// The variant / string overloads of Get/SetValueByIndex return 0.
    pub fn get_value_by_index_variant(&self, _i: u32) -> bool {
        false
    }

    /// The two lists (diagnostics / tests).
    pub fn lists(&self) -> (Vec<i32>, Vec<i32>) {
        (self.unused.borrow().iter().copied().collect(), self.recent.borrow().iter().copied().collect())
    }

    /// The threshold f40 (diagnostics / tests).
    pub fn threshold(&self) -> i32 {
        self.threshold.get()
    }

    /// Reads the whole record, then interprets it using the first two u32 words `w0` and `w1` and the record size `n`:
    /// - `n == w0 + 4`: text at offset 4, comma separated tokens, each a number or a range `a-b` (all values a..=b, unsigned), converted to unsigned integers;
    /// - `w0 == 1 && n == w1 * 4 + 8`: `w1` values from offset 8;
    /// - `n == w0 * 4 + 4`: `w0` values from offset 4;
    /// - otherwise the read fails.
    ///   The values are appended to `unused` (the threshold is not updated), then the criterion is set to `unused.len() / 3 + 1`.
    pub fn read_resource(&self, record: &[u8]) -> bool {
        let n = record.len().trunc::<u32>();
        let rd = |o: usize| -> u32 {
            let mut b = [0u8; 4];
            for (k, x) in b.iter_mut().enumerate() {
                *x = record.get(o + k).copied().unwrap_or(0);
            }
            u32::from_le_bytes(b)
        };
        let w0 = rd(0);
        let w1 = rd(4);
        if n == w0.wrapping_add(4) {
            // Text: the original NUL-terminates the buffer at n and parses
            // the C string from offset 4.
            let raw = &record[4.min(record.len())..];
            let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            let mut text = String::from_utf8_lossy(&raw[..end]).into_owned();
            while !text.is_empty() {
                let mut tok = split_token(&mut text, ",");
                if tok.is_empty() {
                    tok = std::mem::take(&mut text);
                }
                let lo = split_token(&mut tok, "-");
                if lo.is_empty() {
                    self.unused.borrow_mut().push_back(convert_to_uint32(&tok).cast_signed());
                } else {
                    let mut a = convert_to_uint32(&lo);
                    let b = convert_to_uint32(&tok);
                    // Unlike the original game, when b is u32::MAX the loop would never end there;
                    // here it is stopped by the check below.
                    while a <= b {
                        self.unused.borrow_mut().push_back(a.cast_signed());
                        if a == u32::MAX {
                            break;
                        }
                        a += 1;
                    }
                }
            }
        } else if w0 == 1 && n == w1.wrapping_mul(4).wrapping_add(8) {
            for k in 0..w1 as usize {
                self.unused.borrow_mut().push_back(rd(8 + 4 * k).cast_signed());
            }
        } else if n == w0.wrapping_mul(4).wrapping_add(4) {
            for k in 0..w0 as usize {
                self.unused.borrow_mut().push_back(rd(4 + 4 * k).cast_signed());
            }
        } else {
            return false;
        }
        let count = self.unused.borrow().len().trunc::<u32>();
        self.set_criterion((count / 3 + 1).cast_signed());
        true
    }

    /// `cHitList::WriteResource`: u32 1, u32 count, the `unused` values then
    /// the `recent` values (each list is rotated through itself while
    /// writing, which leaves it unchanged).
    pub fn write_resource(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&self.num_items().to_le_bytes());
        for v in self.unused.borrow().iter().chain(self.recent.borrow().iter()) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// Finds `delims` in `s`. When found, returns the text before it and removes that text plus the delimiter from `s`. When absent, returns an empty string and leaves `s` unchanged.
pub fn split_token(s: &mut String, delims: &str) -> String {
    if delims.is_empty() {
        return s.clone();
    }
    match s.find(delims) {
        Some(p) => {
            let tok = s[..p].to_string();
            s.drain(..p + delims.len());
            tok
        }
        None => String::new(),
    }
}

impl Drop for HitList {
    fn drop(&mut self) {
        NUM_HIT_LISTS.with(|n| n.set(n.get() - 1));
    }
}

crate::concrete_face!(HitList = ids::IID_IHITLIST);

impl Object for HitList {
    framework::interfaces! { HitList {
        id ids::IID_IHITLIST => |s| s.clone() as framework::DynObj,
        dyn Object,
        id super::IID_IGZPERSISTRESOURCE => |s| s.resource_key.is_some().then(|| persist_resource_face(s.clone())),
        id super::IID_IGZPERSISTRESOURCE_2 => |s| s.resource_key.is_some().then(|| persist_resource_face(s.clone())),
    } }
}

impl PersistResource for HitList {
    fn get_key(&self) -> ResourceKey {
        self.resource_key.as_ref().map_or(ResourceKey { type_id: 0, group_id: 0, instance_id: 0 }, std::cell::Cell::get)
    }
    fn set_key(&self, key: ResourceKey) -> bool {
        if let Some(k) = &self.resource_key {
            k.set(key);
        }
        true
    }
    /// cHitResource<cHitList>`::Read` → `cHitList::ReadResource`.
    fn read(&self, record: &[u8]) -> bool {
        self.read_resource(record)
    }
    fn write(&self) -> Option<Vec<u8>> {
        Some(self.write_resource())
    }
}
