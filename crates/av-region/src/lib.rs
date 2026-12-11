//! av_region: the nation, the region and the regional city of `SimCity` 4, and the region-view thumbnail reader.
//! Carved out of avenue (docs/ARCHITECTURE-TARGET.md §1.2, §11.1 S3); the module paths are the ones it had there (`region::{nation, region, regional_city, thumbnail}`, `nation`), and avenue re-exports them.
//! Calls into the app's `sl` module go through the static-class slot `ctx().app_statics()` ([`app_statics`]); `rz` and `iface` moved to `av_api`.

pub mod app_statics;
pub mod backdrop;
pub mod nation;
pub mod region;
pub mod region_tiles;
mod thread_state;

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static RULES: Mutex<()> = Mutex::new(());

    /// Rule values published for one test: the published snapshot is one per process, so the tests that publish (or
    /// pin the original) take turns, and the original comes back when the guard drops.
    pub(crate) struct PublishedRules {
        _turn: MutexGuard<'static, ()>,
    }

    impl Drop for PublishedRules {
        fn drop(&mut self) {
            framework::extension::rules::reset();
        }
    }

    /// Publishes `rules` until the guard drops.
    pub(crate) fn publish_rules(rules: framework::extension::RuleSet) -> PublishedRules {
        let turn = RULES.lock().unwrap_or_else(PoisonError::into_inner);
        framework::extension::rules::publish(rules);
        PublishedRules { _turn: turn }
    }
}
