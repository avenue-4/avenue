//! [`services!`](crate::services): the declaration of the services table.

/// Declares the services table: a struct with one [`Slot`](crate::Slot) per SL global, its
/// [`ServiceTable`](crate::ServiceTable) impl (the rows tools and tests read), the context type,
/// and the thread's current context (`ctx()`, `enter(..)`).
///
/// One entry per slot, in the order the `SL::On`* functions store them:
///
/// ```ignore
/// av_core::services! {
///     pub struct Services;
///     City {
///         /// doc
///         lot_manager, try_lot_manager, set_lot_manager: dyn ISC4LotManager = "spLotManager",
///             set [CityInit], reset [CityShutdown];
///     }
/// }
/// ```
///
/// For each slot: `lot_manager()` (panics "`SL::spLotManager` is null (the original crashes
/// here)"), `try_lot_manager()` (only where the original tests the pointer) and
/// `set_lot_manager(Option<..>)` (the `SL::On`* functions and tests). The three names are written
/// out because `macro_rules!` cannot build identifiers.
#[macro_export]
macro_rules! services {
    (
        $(#[$sm:meta])*
        $vis:vis struct $S:ident;
        $(
            $scope:ident {
                $(
                    $(#[$fm:meta])*
                    $name:ident, $try:ident, $set:ident : $ty:ty = $sl:literal,
                        set [$($by:ident),*] $(, reset [$($reset:ident),*])? ;
                )*
            }
        )*
    ) => {
        $(#[$sm])*
        $vis struct $S {
            rec: $crate::Recorder,
            $( $( $name: $crate::Slot<$ty>, )* )*
            // after the slots: they drop first, then the system services and their faces
            sys: $crate::SystemRegistry,
        }

        impl ::core::default::Default for $S {
            fn default() -> Self {
                $S {
                    rec: $crate::Recorder::default(),
                    $( $( $name: $crate::Slot::new(), )* )*
                    sys: $crate::SystemRegistry::default(),
                }
            }
        }

        impl $S {
            $( $(
                $(#[$fm])*
                #[doc = concat!("\n\nSL::", $sl, "; panics when null, as the original crashes on it.")]
                pub fn $name(&self) -> ::std::rc::Rc<$ty> {
                    self.$name.get().unwrap_or_else(|| panic!(concat!("SL::", $sl, " is null (the original crashes here)")))
                }
                #[doc = concat!("SL::", $sl, ", None when null: only where the original tests the pointer.")]
                pub fn $try(&self) -> ::core::option::Option<::std::rc::Rc<$ty>> {
                    self.$name.get()
                }
                #[doc = concat!("`SL::", $sl, " = v` (the `SL::On`* functions; tests).")]
                pub fn $set(&self, v: ::core::option::Option<::std::rc::Rc<$ty>>) {
                    self.rec.note($sl, v.is_some());
                    self.$name.set(v);
                }
            )* )*
        }

        impl $crate::ServiceTable for $S {
            const TABLE: &'static [$crate::SlotInfo] = &[
                $( $(
                    $crate::SlotInfo {
                        name: stringify!($name),
                        sl: $sl,
                        scope: $crate::Scope::$scope,
                        set_by: &[$($crate::SlFn::$by),*],
                        reset_by: &[$($($crate::SlFn::$reset),*)?],
                    },
                )* )*
            ];
            fn recorder(&self) -> &$crate::Recorder {
                &self.rec
            }
            fn registry(&self) -> &$crate::SystemRegistry {
                &self.sys
            }
            fn slots(&self) -> ::std::vec::Vec<&dyn $crate::ErasedSlot> {
                ::std::vec![$( $( &self.$name as &dyn $crate::ErasedSlot, )* )*]
            }
        }

        /// The game context over this table.
        $vis type Ctx = $crate::Context<$S>;

        thread_local! {
            static CURRENT: $crate::Current<$S> = const { $crate::Current::new() };
        }

        /// The context of this thread: the game thread's, or the one a test entered.
        $vis fn ctx() -> ::std::rc::Rc<Ctx> {
            $crate::current(&CURRENT)
        }

        /// Makes `c` this thread's context until the guard drops.
        $vis fn enter(c: ::std::rc::Rc<Ctx>) -> $crate::Entered<$S> {
            $crate::enter(&CURRENT, c)
        }

        /// One registry of system services: removing a service from the framework also removes its ID from the lookup of this thread's current context (`ctx().service`).
        /// Whoever builds the framework the game registers its services in links it, such as the app's service setup and the test world.
        $vis fn link_framework(fw: &$crate::Framework) {
            fw.set_on_remove_service(::core::option::Option::Some(::std::rc::Rc::new(|sid| {
                ctx().remove_service(sid);
            })));
        }
    };
}
