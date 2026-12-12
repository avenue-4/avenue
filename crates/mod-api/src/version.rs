//! The API line a mod is built against, and the contract between lines.
//!
//! A host at `M.n` serves a mod built against `M.m` when `m <= n`; another major is always refused
//! ([`ApiLine::serves`]). A minor release only appends:
//!
//! - new [`crate::Hook`] ids, after the last one (never reused);
//! - new [`crate::Query`] numbers, after the last one, each with its own [`crate::QueryReply`] tag;
//! - new commands at new tags, and new variants appended to the enums a guest sends the host
//!   ([`crate::RenderHint`], the `*Command` enums);
//! - new optional manifest keys and tables, and new locale tables.
//!
//! What the host sends a guest (the events of the hooks, the replies of the queries a guest of that minor can ask,
//! and the enums inside them) never gains a field or a variant within a major: an older guest's decoder would refuse
//! the bytes and the hook would silently answer its default. A change there is a new event or hook in a minor, or a
//! new major. `hooks::tests::host_to_guest_enums_are_frozen_for_1_x` and
//! `events::tests::event_layouts_are_frozen_for_1_x` pin this.

use std::fmt;

/// `major.minor`; a manifest says it as `api = "1.0"`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ApiLine {
    pub major: u16,
    pub minor: u16,
}

impl ApiLine {
    #[must_use]
    pub const fn new(major: u16, minor: u16) -> ApiLine {
        ApiLine { major, minor }
    }

    /// The 32-bit form a wasm guest returns from `mod_api`: major in the high half.
    #[must_use]
    pub const fn packed(self) -> u32 {
        ((self.major as u32) << 16) | self.minor as u32
    }

    #[must_use]
    pub const fn from_packed(packed: u32) -> ApiLine {
        ApiLine { major: (packed >> 16) as u16, minor: (packed & 0xffff) as u16 }
    }

    /// Whether a host at this line runs a mod built against `guest`: the same major, and a minor that is not newer.
    #[must_use]
    pub const fn serves(self, guest: ApiLine) -> bool {
        self.major == guest.major && guest.minor <= self.minor
    }
}

impl fmt::Display for ApiLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The API line this crate is: what a mod built against it declares, and the newest line the game serves.
pub const API: ApiLine = ApiLine::new(1, 3);

#[cfg(test)]
mod tests {
    use super::{API, ApiLine};

    /// Behaviour: a host serves every guest of its own major whose minor is not newer than its own.
    /// Why: a minor release only appends (hooks, queries, commands, optional manifest keys), so a mod built against
    /// an older minor still finds everything it was built against.
    #[test]
    fn a_host_serves_its_own_and_every_older_minor_of_its_major() {
        let host = ApiLine::new(1, 3);
        for minor in 0..=3 {
            assert!(host.serves(ApiLine::new(1, minor)), "1.3 serves 1.{minor}");
        }
        assert!(API.serves(API), "the crate's own line is served");
        assert!(ApiLine::new(1, 0).serves(ApiLine::new(1, 0)));
    }

    /// Behaviour: the crate is API 1.3 and still serves every guest of 1.0, 1.1 and 1.2, but not 1.4.
    /// Why: 1.3 adds the command receipt hook (74), replacement grants and the `[[providers]]` manifest table; old
    /// guests must keep working, and a newer one may rely on what this host does not have.
    #[test]
    fn the_crate_is_api_1_3_and_serves_1_0_to_1_2() {
        assert_eq!(API, ApiLine::new(1, 3));
        assert_eq!(API.to_string(), "1.3");
        assert!((0..=2).all(|minor| API.serves(ApiLine::new(1, minor))));
        assert!(!API.serves(ApiLine::new(1, 4)));
    }

    /// Behaviour: a guest built against a newer minor is refused.
    /// Why: it may subscribe to hooks, send commands or ask queries this host does not know.
    #[test]
    fn a_host_refuses_a_newer_minor() {
        assert!(!ApiLine::new(1, 0).serves(ApiLine::new(1, 1)));
        assert!(!ApiLine::new(1, 3).serves(ApiLine::new(1, 4)));
        assert!(!ApiLine::new(1, 0).serves(ApiLine::new(1, u16::MAX)));
    }

    /// Behaviour: a guest of another major is refused, older or newer, whatever its minor.
    /// Why: a major release may remove or renumber what the other major's mods rely on.
    #[test]
    fn a_host_refuses_another_major() {
        assert!(!ApiLine::new(1, 5).serves(ApiLine::new(0, 0)));
        assert!(!ApiLine::new(1, 5).serves(ApiLine::new(2, 0)));
        assert!(!ApiLine::new(2, 0).serves(ApiLine::new(1, 0)));
        assert!(!ApiLine::new(2, 9).serves(ApiLine::new(1, 9)));
    }
}
