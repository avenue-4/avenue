//! The "not ported" constructor: what the boot gets for a class that has no
//! Rust port yet.
//!
//! A COM factory for such a class returns a [`NotPorted`] object that answers
//! no IID, so `GetClassObject(clsid, iid)` fails exactly as it does in the
//! original for a CLSID nobody registered, and the caller takes the original's
//! fallback path (`new` of the concrete class, or skipping the object). Code
//! that would `new` a class that is not ported calls [`report`] and leaves the
//! pointer null, documenting at the call site what the original does with it.
//! Every report is logged once per class and kept for the integration step
//! (`reported()`), so missing pieces are visible, not silent.

use std::cell::RefCell;

use framework::Object;

/// The object a not-ported factory hands out.
pub struct NotPorted {
    pub class_name: &'static str,
    /// The original module that implements the class (`Sim`, `Lib`, ...).
    pub owner: &'static str,
}

impl Object for NotPorted {}

thread_local! {
    static REPORTED: RefCell<Vec<(&'static str, &'static str)>> = const { RefCell::new(Vec::new()) };
}

/// Records that the boot reached a class without a port (logged once).
pub fn report(class_name: &'static str, owner: &'static str) {
    let first = REPORTED
        .try_with(|r| {
            let mut r = r.borrow_mut();
            if r.iter().any(|(c, _)| *c == class_name) {
                false
            } else {
                r.push((class_name, owner));
                true
            }
        })
        .unwrap_or(false);
    if first {
        framework::av_debug!("engine", "unported service: {class_name} ({owner})");
    }
}

/// The classes reported so far, in first-report order.
pub fn reported() -> Vec<(&'static str, &'static str)> {
    REPORTED.try_with(|r| r.borrow().clone()).unwrap_or_default()
}

/// A `fn() -> Box<dyn Object>` for `COMDllDirector::add_class` that
/// reports the class and returns a [`NotPorted`].
///
/// Arguments: the class name and the original module that owns it, both
/// string literals (see the `add_class` calls in `com/directors.rs`).
#[macro_export]
macro_rules! not_ported_factory {
    ($class:literal, $owner:literal) => {{
        fn factory() -> Box<dyn ::framework::Object> {
            $crate::not_ported::report($class, $owner);
            Box::new($crate::not_ported::NotPorted { class_name: $class, owner: $owner })
        }
        factory as fn() -> Box<dyn ::framework::Object>
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The factory reports the class once and its object answers no IID, so
    /// `GetClassObject` fails as for an unregistered CLSID.
    #[test]
    fn factory_reports_once_and_answers_no_iid() {
        let f = crate::not_ported_factory!("cTestNotPortedClass", "TestOwner");
        let a: std::rc::Rc<dyn Object> = f().into();
        let b: std::rc::Rc<dyn Object> = f().into();
        assert!(a.by_id(0x00000001).is_none());
        assert!(b.by_id(0x12345678).is_none());
        let n = reported().iter().filter(|(c, _)| *c == "cTestNotPortedClass").count();
        assert_eq!(n, 1);
        assert!(reported().contains(&("cTestNotPortedClass", "TestOwner")));
    }
}
