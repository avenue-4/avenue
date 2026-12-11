//! The COM boilerplate macros of the `App` view input controls
//! (`sc4app_view_input_control_faces!`, `sc4app_view_input_control_into_rc!`); the occupant
//! filters' is `::av_lib::occupant_filter_com!(T, base[, into_rc me])`.
//!
//! Moved from `avenue::view_input_control_query` (step 3a, the avenue split): the city's filters
//! and ObliterateCity (a view input control) use them, and the views sit above the city; avenue
//! re-exports them at its root, so `crate::sc4app_...!` keeps working there. The expansions name
//! `av_iface` and `framework`, which every user depends on.

/// The base query-interface answer, written once for each tool that inherits this behaviour: the view-input-control interface and the Object interface (id 1) both return `this`.
/// Use it inside the `impl Object for T` block of a tool that keeps `me: RefCell<Weak<Self>>` (set by [`sc4app_view_input_control_into_rc!`]'s `into_rc`); `T { arms }` puts the tool's own interfaces (e.g. its `MessageTarget2Interface`) before the base's, since the derived query checks them in that order.
#[macro_export]
macro_rules! sc4app_view_input_control_faces {
    ($t:ident) => {
        $crate::sc4app_view_input_control_faces!($t {});
    };
    ($t:ident { $($own:tt)* }) => {
        framework::interfaces! { $t {
            $($own)*
            dyn av_iface::ViewInputControlInterface => |o| {
                o.me.borrow().upgrade().map(|m| m as ::std::rc::Rc<dyn av_iface::ViewInputControlInterface>)
            },
            dyn av_iface::Object => |o| {
                o.me.borrow().upgrade().map(|m| m as ::std::rc::Rc<dyn av_iface::Object>)
            },
        } }
    };
}

/// `into_rc` of a view input control with `me: RefCell<Weak<Self>>`: the tool in its `Rc`, which
/// its interface lookup hands out (the original's `*ppv = this`). Build tools with it, never `Rc::new`.
#[macro_export]
macro_rules! sc4app_view_input_control_into_rc {
    ($t:ident) => {
        impl $t {
            /// The tool as a COM object: in its `Rc`, with `me` pointing back at it.
            pub fn into_rc(self) -> ::std::rc::Rc<Self> {
                let rc = ::std::rc::Rc::new(self);
                *rc.me.borrow_mut() = ::std::rc::Rc::downgrade(&rc);
                rc
            }
        }
    };
}
