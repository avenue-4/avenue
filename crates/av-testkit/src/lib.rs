//! The phase-1 test facade (docs/ARCHITECTURE-TARGET.md section 9, docs/CONTRACT-TESTS.md).
//!
//! A test written against this crate names only: the facade ([`World`], [`Msg`], [`Sent`],
//! [`Dat`], [`original!`]), the interfaces and value types of [`api`], the original's IDs as
//! numbers, and the shared fakes. Phase 2 changes what the facade wraps (the SL slots, the service
//! table, the message server, the COM directors), not what the test writes.
//!
//! Shared fakes: each one implements the `FakeIFoo` trait that `#[av_derive::fakeable]` generates
//! next to the interface, so every method it does not store answers `unreachable!("fake
//! IFoo::method")`. A test needing one more method wraps the shared fake and forwards the rest
//! with `framework::delegate!`.
//!
//! Only for crates above `av_api`: framework, persist, graphic, av_win and sound keep their fakes
//! local (a dev-dependency on this crate would be a second copy of them).

pub mod advisors;
pub mod api;
mod bus;
pub mod city;
pub mod dat;
pub mod fakes;
pub mod occupants;
mod original;
pub mod ram;
mod world;
#[cfg(test)]
mod world_tests;

pub use advisors::{ClassObject, FakeAdvisorSystem, framework_with_class_getter, gzcom_create};
pub use bus::{Msg, Probe, Sent};
pub use city::FakeCity;
pub use fakes::{
    FakeAnimationTickManager, FakeCommandServer, FakeDisasterInstance, FakeDisplay, FakeEffectsManager, FakeGrid,
    FakeSimulator, FakeWinApp, install_native_resolutions,
};
pub use occupants::{FakeOccupant, FakeOccupantManager, FakeProperty, FakePropertyHolder, FakeValue, FakeVariant};
pub use original::Original;
pub use ram::{ClassFactory, ObjectIStream, RamSegment};
pub use world::{Class, Dat, LocaleError, World, WorldBuilder};
