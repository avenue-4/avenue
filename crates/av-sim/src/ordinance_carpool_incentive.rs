//! Carpool incentive ordinance.
//! Shared plumbing for the simple ordinance subclasses of this kind (this file sorts first among them):
//! - [`OrdinanceHooks`]: the overridable slots a subclass may replace (Init, Shutdown, `GetCurrentMonthlyIncome`, `CheckConditions`, Simulate, `SetOn`, `GetCLSID`). The defaults are the `OrdinanceSimple` behaviour, with virtual calls dispatching back through the subclass.
//! - [`impl_ordinance_subclass!`]: the interface impls of a subclass struct with `base: OrdinanceSimple` as its first field. Every slot the subclass does not override uses the `OrdinanceSimple` implementation; interface answers with `this` for the subclass.
//!   The subclass constructors are not separately defined: `new()` is the base constructor plus the subclass members zeroed.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_simple::OrdinanceSimple;

/// Returns this ordinance's class ID.
pub const CLSID_ORDINANCE_CARPOOL_INCENTIVE: u32 = 0xa2bf_1ddc;

pub(crate) use framework::x86::cvttss2si64 as cvttss2si_i64;

/// The overridable slots of an OrdinanceSimple subclass. Defaults: the base bodies.
pub trait OrdinanceHooks: 'static {
    fn base(&self) -> &OrdinanceSimple;
    /// `this` as Ordinance (for the base's virtual calls).
    fn as_ordinance(&self) -> &dyn Ordinance;

    /// Init hook, using the base `OrdinanceSimple` behaviour by default.
    fn hook_init(&self) -> bool {
        self.base().init()
    }
    /// Shutdown hook, using the base `OrdinanceSimple` behaviour by default.
    fn hook_shutdown(&self) -> bool {
        self.base().shutdown()
    }
    /// Returns the current monthly income; defaults to the base `OrdinanceSimple` behaviour.
    fn hook_get_current_monthly_income(&self) -> i64 {
        self.base().get_current_monthly_income()
    }
    /// `CheckConditions` hook, using the base `OrdinanceSimple` behaviour by default.
    fn hook_check_conditions(&self) -> bool {
        self.base().check_conditions()
    }
    /// Simulate hook, using the base `OrdinanceSimple` behaviour by default.
    /// The income it reads goes through the overridable `GetCurrentMonthlyIncome`.
    fn hook_simulate(&self) -> bool {
        self.base().simulate_as(self.as_ordinance())
    }
    /// `SetOn` hook, using the base `OrdinanceSimple` behaviour by default.
    fn hook_set_on(&self, on: bool) -> bool {
        self.base().set_on(on)
    }
    /// Slot 34: `GetCLSID` (every subclass has its own).
    fn hook_get_gzclsid(&self) -> u32;
}

/// The Object, Ordinance and Serializable impls of an OrdinanceSimple subclass
/// (a struct with `base: OrdinanceSimple` that implements
/// [`OrdinanceHooks`]). The calling module needs `use av_iface::*` and `std::rc::Rc` in scope.
macro_rules! impl_ordinance_subclass {
    ($t:ty) => {
        impl Object for $t {
            // The interface lookup on the subclass: exposes the base's interfaces, with `this` for the subclass and the property holder of the base.
            $crate::ordinance_simple::ordinance_simple_faces!($t, o => o.base);
        }

        impl Ordinance for $t {
            fn init(&self) -> bool {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_init(self)
            }
            fn shutdown(&self) -> bool {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_shutdown(self)
            }
            fn get_current_monthly_income(&self) -> i64 {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_get_current_monthly_income(self)
            }
            framework::delegate! { to self.base;
                fn get_id(&self) -> u32;
                fn get_name(&self) -> EngineString;
                fn get_description(&self) -> EngineString;
                fn get_year_first_available(&self) -> i32;
                fn get_chance_availability(&self) -> Percentage;
                fn get_enactment_income(&self) -> i64;
                fn get_retracment_income(&self) -> i64;
                fn get_monthly_constant_income(&self) -> i64;
                fn get_monthly_income_factor(&self) -> f32;
                fn get_advisor_id(&self) -> i32;
                fn get_misc_properties(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
                fn is_available(&self) -> bool;
                fn is_on(&self) -> bool;
                fn is_enabled(&self) -> bool;
                fn get_monthly_adjusted_income(&self) -> i64;
            }
            fn check_conditions(&self) -> bool {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_check_conditions(self)
            }
            fn is_income_ordinance(&self) -> bool {
                self.base.is_income_ordinance()
            }
            fn simulate(&self) -> bool {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_simulate(self)
            }
            fn set_available(&self, available: bool) -> bool {
                self.base.set_available_as(self, available)
            }
            fn set_on(&self, on: bool) -> bool {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_set_on(self, on)
            }
            framework::delegate! { to self.base;
                fn set_enabled(&self, enabled: bool) -> bool;
                fn force_available(&self, available: bool) -> bool;
                fn force_on(&self, on: bool) -> bool;
                fn force_monthly_adjusted_income(&self, income: i64) -> bool;
                /// `set_key` is inherited from the base `OrdinanceSimple`, not overridden.
                fn set_key(&self, key: &av_iface::PersistResourceKey) -> bool;
            }
        }

        impl Serializable for $t {
            framework::delegate! { to self.base;
                fn write(&self, ostream: &dyn OStream) -> bool;
                fn read(&self, istream: &dyn IStream) -> bool;
            }
            fn get_gzclsid(&self) -> u32 {
                $crate::ordinance_carpool_incentive::OrdinanceHooks::hook_get_gzclsid(self)
            }
        }
    };
}
pub(crate) use impl_ordinance_subclass;

/// The plain subclasses (only a destructor and a CLSID of their own): struct, `new()`, Drop
/// (the empty destructor, `$dtor` its doc) and hooks.
macro_rules! plain_ordinance {
    ($t:ident, $clsid:ident, $dtor:literal, $clsid_doc:literal) => {
        #[doc = concat!("`", stringify!($t), "` (sizeof 0xe8: only the base).")]
        pub struct $t {
            pub base: $crate::ordinance_simple::OrdinanceSimple,
        }

        impl $t {
            /// The inlined constructor: `OrdinanceSimple()` and the subclass vtables.
            pub fn new() -> Rc<Self> {
                Rc::new(Self { base: $crate::ordinance_simple::OrdinanceSimple::new_base() })
            }
        }

        impl Drop for $t {
            #[doc = $dtor]
            fn drop(&mut self) {}
        }

        impl $crate::ordinance_carpool_incentive::OrdinanceHooks for $t {
            fn base(&self) -> &$crate::ordinance_simple::OrdinanceSimple {
                &self.base
            }
            fn as_ordinance(&self) -> &dyn Ordinance {
                self
            }
            #[doc = $clsid_doc]
            fn hook_get_gzclsid(&self) -> u32 {
                $clsid
            }
        }

        $crate::ordinance_carpool_incentive::impl_ordinance_subclass!($t);
    };
}
pub(crate) use plain_ordinance;

plain_ordinance!(
    SC4OrdinanceCarpoolIncentive,
    CLSID_ORDINANCE_CARPOOL_INCENTIVE,
    "`cSC4OrdinanceCarpoolIncentive::~cSC4OrdinanceCarpoolIncentive()`, SC4OrdinanceCarpoolIncentive.cpp:3: empty; the base's Drop follows.",
    "`cSC4OrdinanceCarpoolIncentive::GetGZCLSID()` const."
);

#[cfg(test)]
mod set_key_tests {
    use super::*;

    /// Called through the interface pointer when a standard ordinance is created.
    /// The base `set_key` copies type, group and instance into the ordinance's key fields and returns success.
    #[test]
    fn set_key_through_the_ordinance_face() {
        let o = SC4OrdinanceCarpoolIncentive::new();
        let face: Rc<dyn Ordinance> = o.clone();
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x4a4a_88f0, instance_id: 0xa2bf_1ddc };
        assert!(face.set_key(&key));
        assert_eq!(o.base.key(), key);
    }
}
