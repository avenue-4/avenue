//! The string resource and its factory, registered for the LTEXT type.
//! `SerialRead` and `SerialWrite` take a persist-DB serial record, whose trait lives in `av_iface` (above this crate); they are implemented in `avenue::com::classes_misc` over [`StringResource`].
//! The string is held in a `RefCell<EngineString>`, and the `StringInterface` face is handed out as a copy in a `Box<EngineString>`, the convention the readers (`av_lib::string_detokenizer`, `av_res::property_view`) expect.

use framework::DynObj;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::Object;
use framework::cast::*;
use framework::string::{EngineString, StringInterface};

use crate::iface::{PersistResourceInterface, PersistResourceKey};

/// The `StringInterface` interface ID, queried by the factory's `SerialRead`.
pub const IID_IGZ_STRING: u32 = 0x089b_7dc8;
/// The only type the factory creates: LTEXT.
pub const STRING_RESOURCE_TYPE: u32 = 0x2026_960b;
/// CLSID under which the factory is registered with the COM director.
pub const CLSID_GZ_STRING_RESOURCE_FACTORY: u32 = 0x0043_6eb4;

/// The string resource, which holds a string of text together with its persistence key.
/// Unlike the original game, the reference count is the `Rc`'s.
pub struct StringResource {
    key: Cell<PersistResourceKey>,
    text: RefCell<EngineString>,
}

impl StringResource {
    /// Creates an empty string resource: an empty `EngineString` and zeroed persistence state.
    pub fn new() -> Rc<Self> {
        let obj = Rc::new(StringResource {
            key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            text: RefCell::new(EngineString::new()),
        });
        framework::concrete_slot::publish_role(&(obj.clone() as Rc<dyn framework::string::StringInterface>));
        obj
    }

    /// The StringInterface face: the text (what `GetFieldString` of `SerialRead` filled).
    pub fn text(&self) -> EngineString {
        EngineString::from_str(self.text.borrow().as_str())
    }

    /// The StringInterface face as `SerialRead` writes it (`GetFieldString` into `*this`).
    pub fn set_text(&self, s: EngineString) {
        *self.text.borrow_mut() = s;
    }
}

impl Object for StringResource {
    // Interface query: the persist-resource IID is answered with the persistence sub-object; otherwise the query defers to the EngineString query, which serves StringInterface and interface id 1.
    framework::interfaces! { StringResource {
        dyn PersistResourceInterface,
        dyn StringInterface,
        dyn Object,
    } }
    // AddRef/Release: the `Rc` (the original's count has no last-release action and no reader).
}

crate::persist_resource_base! { StringResource;
    /// A string resource is its own text.
    fn as_string(&self) -> Option<&dyn StringInterface> {
        Some(self)
    }
}

/// StringResourceFactory (sizeof 0x20, the PersistResourceFactory base only).
#[derive(Default)]
pub struct StringResourceFactory;

impl StringResourceFactory {
    /// Creates a new string resource (72 bytes) only for the LTEXT type; any other type is rejected.
    /// The new object's requested interface is returned via its first interface slot, so the new object is not released here.
    pub fn create_instance(&self, type_id: u32, iid: u32) -> Option<DynObj> {
        if type_id != STRING_RESOURCE_TYPE {
            return None;
        }
        StringResource::new().by_id(iid)
    }
}

#[cfg(test)]
mod tests;

impl StringInterface for StringResource {
    /// The string resource holds its text in a string, and the string operations work on
    ///     that text.
    fn from_char(&self, s: &str) {
        self.text.borrow_mut().strncpy(s, s.len());
    }
    fn from_char_n(&self, s: &str, len: u32) {
        let n = (len as usize).min(s.len());
        self.text.borrow_mut().strncpy(s, n);
    }
    fn to_char(&self) -> String {
        self.text.borrow().as_str().to_owned()
    }
    fn strlen(&self) -> u32 {
        self.text.borrow().strlen().trunc::<u32>()
    }
    fn is_equal(&self, other: &dyn StringInterface, case_sensitive: bool) -> bool {
        let me = self.text.borrow();
        other.strlen() as usize == me.strlen() && me.is_equal_str(&other.to_char(), case_sensitive)
    }
    fn copy(&self, other: &dyn StringInterface) {
        self.from_char_n(&other.to_char(), other.strlen());
    }
    fn resize(&self, n: u32) {
        self.text.borrow_mut().resize(n as usize);
    }
    fn append_char(&self, s: &str, len: u32) {
        let n = (len as usize).min(s.len());
        self.text.borrow_mut().append(&s[..n]);
    }
    fn append(&self, other: &dyn StringInterface) {
        self.append_char(&other.to_char(), other.strlen());
    }
    fn erase(&self, pos: u32, len: u32) {
        let mut t = self.text.borrow_mut();
        let cur = t.as_str().to_owned();
        let p = (pos as usize).min(cur.len());
        let e = p.saturating_add(len as usize).min(cur.len());
        let mut b = cur.into_bytes();
        b.drain(p..e);
        let out = String::from_utf8_lossy(&b).into_owned();
        t.strncpy(&out, out.len());
    }
}
