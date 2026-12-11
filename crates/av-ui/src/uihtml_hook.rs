//! `UIHTMLHook` serves the `sc4://` URLs used by the UI's HTML, reading the resources from DBPF files.
//! It reads URLs through [`URLView`]. The resource manager is the framework's persist resource manager, looked up as a system service.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;
use av_iface::*;
use av_win::controls::grid::script::ato_uint32_hex_a;

/// The `WWWSystemURLHandler` interface, returned by `query_interface`.
pub const IID_IGZWWW_SYSTEM_URL_HANDLER: u32 = 0xc49b_192c;
/// Framework system-service pointer to the persist resource manager, acquired in `init`.
pub const SID_PERSIST_RESOURCE_MANAGER: u32 = 0x056b_906e;
pub const IID_IGZPERSIST_RESOURCE_MANAGER: u32 = 0x656b_8efc;
pub const LINK_PREFIX: &str = "sc4://";
pub const HTML_LINK_PREFIX: &str = "html";
pub const IMAGE_LINK_PREFIX: &str = "image";
/// Resource type used for keys loaded by `load_document`.
pub const DEFAULT_LINK_TYPE: u32 = 0x856d_dbac;
/// Group used for `sc4://html/...` links.
pub const HTML_LINK_GROUP: u32 = 0x0a13_3fc0;
/// Group used for `sc4://image/...` links.
pub const IMAGE_LINK_GROUP: u32 = 0xca13_3ecb;

/// The URL that the WWWSystemInterface passes.
pub trait URLView {
    fn get_scheme(&self) -> EngineString;
    fn get_full_url(&self) -> EngineString;
}

/// Splits a string on a separator byte, kept local until the framework provides an equivalent.
/// Skips leading separators. If a separator remains, `token` receives the text before it and `s` loses everything up to the first non-separator after it. Otherwise `token` takes the rest and `s` is emptied. Returns false only when `s` is empty. The internal index is -1 only when no non-separator follows the separator.
pub fn split_token_separated(s: &mut Vec<u8>, sep: u8, token: &mut Vec<u8>) -> bool {
    while let Some(pos) = s.iter().position(|&c| c == sep) {
        let end = s[pos..].iter().position(|&c| c != sep).map_or(s.len(), |e| pos + e);
        if pos != 0 {
            token.clear();
            token.extend_from_slice(&s[..pos]);
            s.drain(..end);
            return true;
        }
        s.drain(..end);
    }
    if s.is_empty() {
        return false;
    }
    token.clear();
    std::mem::swap(token, s);
    true
}

/// An HTML hook. It carries a reference count, stored in `ref_count`, a WWW system URL handler,
/// and the resource manager, stored in `rm`.
pub struct UIHTMLHook {
    pub me: Weak<Self>,
    /// The reference count.
    ref_count: Cell<u32>,
    rm: RefCell<Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>>,
}

impl UIHTMLHook {
    /// Creates the hook with a reference count of 0 and no resource manager.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), ref_count: Cell::new(0), rm: RefCell::new(None) })
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        self.ref_count.set(self.ref_count.get().wrapping_add(1));
        self.ref_count.get()
    }
    /// Decrements the reference count. Freeing at zero is left to the `Rc`.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().saturating_sub(1);
        self.ref_count.set(n);
        n
    }
    /// Accepts the URL handler interface ID and ID 1, both returning the handler interface.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZWWW_SYSTEM_URL_HANDLER || iid == 1
    }
    /// Stores the framework's persist resource manager, acquired from the system service.
    pub fn init(&self) -> bool {
        let rm = ctx().try_rm_service();
        *self.rm.borrow_mut() = rm;
        true
    }
    /// Releases the stored resource manager.
    pub fn shutdown(&self) -> bool {
        self.rm.borrow_mut().take();
        true
    }
    /// Returns whether the URL's scheme is `sc4`, compared with the flag set to false.
    pub fn test_url(&self, url: &dyn URLView) -> bool {
        url.get_scheme().is_equal_str("sc4", false)
    }
    /// Loads the record for a persist resource key into `out`. The size is queried first with no buffer. A segment of -1 returns false. Otherwise `out` is resized to the record's size and filled with the record. A missing resource manager returns false.
    pub fn load_document_key(&self, key: &PersistResourceKey, out: &mut Vec<u8>) -> bool {
        let Some(rm) = self.rm.borrow().clone() else { return false };
        let Some(seg) = rm.find_db_segment(key) else { return false };
        let mut size = 0u32;
        size = seg.read_record(key, std::ptr::null_mut(), &mut size);
        if size == u32::MAX {
            return false;
        }
        out.resize(size as usize, 0);
        seg.read_record(key, out.as_mut_ptr().cast::<std::ffi::c_void>(), &mut size);
        true
    }
    /// Loads the resource named by an `sc4://` URL into `out`. If the path has a further `/`, the group is the hex value of the second segment. Otherwise the first segment, lowercase `html` or `image`, selects the group. The type is fixed. The remaining text, if at least 8 characters, is the instance id in hex.
    pub fn load_document(&self, url: &dyn URLView, out: &mut Vec<u8>) -> bool {
        let full = url.get_full_url();
        let mut s: Vec<u8> = full.as_str().as_bytes().to_vec();
        if !s.starts_with(LINK_PREFIX.as_bytes()) {
            return false;
        }
        s.drain(..6);
        let mut first = Vec::new();
        if !split_token_separated(&mut s, b'/', &mut first) {
            return false;
        }
        let mut key = PersistResourceKey { type_id: DEFAULT_LINK_TYPE, group_id: 0, instance_id: 0 };
        if s.contains(&b'/') {
            let mut grp = Vec::new();
            split_token_separated(&mut s, b'/', &mut grp);
            key.group_id = ato_uint32_hex_a(&grp);
        } else {
            first.make_ascii_lowercase();
            if first == HTML_LINK_PREFIX.as_bytes() {
                key.group_id = HTML_LINK_GROUP;
            } else if first == IMAGE_LINK_PREFIX.as_bytes() {
                key.group_id = IMAGE_LINK_GROUP;
            }
        }
        if s.len() >= 8 {
            key.instance_id = ato_uint32_hex_a(&s);
        }
        self.load_document_key(&key, out)
    }
}

/// The stored resource manager is released when the hook is dropped.
impl Drop for UIHTMLHook {
    fn drop(&mut self) {}
}
