//! The COM macros for this crate's view input controls. The occupant-filter COM part of these filters (the interface lookup, Write, Read, `GetCLSID`, delegated to the struct's `base`) is `::av_lib::occupant_filter_com!(T, base, into_rc)`: the `Rc` is the count and the self handle (`AddRef` and Release have no last-release action beyond the destructor, which the `Rc` runs on its last drop).

/// The `AddRef` taken on a view input control: the count stays (see docs/ARCHITECTURE.md, COM section, as used for the view input controls in av_networks) because the last Release runs the final-release hook, which calls the tool's virtual `Shutdown`. The stack holds one reference per control, as the current-control setters and their siblings do.
pub(crate) fn tool_add_ref<T: framework::Object + ?Sized>(c: &std::rc::Rc<T>) -> u32 {
    framework::refcount::add_ref(&**c)
}

/// The Release counterpart of [`tool_add_ref`]; the last one runs the tool's Shutdown.
pub(crate) fn tool_release<T: framework::Object + ?Sized>(c: &std::rc::Rc<T>) -> u32 {
    framework::refcount::release(&**c)
}

/// The interface faces answered by the interface lookup, written once for every tool that inherits it: the view input control interface (IID `0xc6bb8345`) and Object (IID `1`) answer `this`. Used inside the `impl Object for T` block; `T { arms }` puts the tool's own faces (e.g. its `MessageTarget2Interface`) before the base's, since the derived the interface lookup checks them in that order. The `Rc` is the self handle, with no `me` field.
macro_rules! view_input_control_faces {
    ($t:ident) => {
        $crate::com_macros::view_input_control_faces!($t {});
    };
    ($t:ident { $($own:tt)* }) => {
        framework::interfaces! { $t {
            $($own)*
            dyn av_iface::ViewInputControlInterface,
            dyn av_iface::Object,
        } }
    };
}
pub(crate) use view_input_control_faces;

/// `into_rc` of a view input control: the tool as a COM object, in its `Rc` (the original's `new`;
/// The interface lookup's `*ppv = this` is the `Rc` itself). Build tools with it.
macro_rules! view_input_control_into_rc {
    ($t:ident) => {
        impl $t {
            /// The tool as a COM object: in its `Rc`.
            pub fn into_rc(self) -> ::std::rc::Rc<Self> {
                ::std::rc::Rc::new(self)
            }
        }
    };
}
pub(crate) use view_input_control_into_rc;
