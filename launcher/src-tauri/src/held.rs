//! The launcher update the last check found, held for the matching install command.

use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// An update that knows its own version.
pub trait Versioned {
    fn version(&self) -> &str;
}

impl Versioned for tauri_plugin_updater::Update {
    fn version(&self) -> &str {
        &self.version
    }
}

/// The launcher update offered by the last check, and the version installed during this session (it runs from the
/// next start, so the running launcher still reports the old one).
///
/// The offer stays held until an install succeeds, so Retry after a failed download installs the same update. A
/// version already installed (or an older one) is never offered again before the restart.
pub struct HeldLauncherUpdate<T> {
    offer: Mutex<Option<T>>,
    installed: Mutex<Option<String>>,
}

impl<T> Default for HeldLauncherUpdate<T> {
    fn default() -> Self {
        HeldLauncherUpdate { offer: Mutex::new(None), installed: Mutex::new(None) }
    }
}

/// Locks a mutex, also after a panic while it was held: both values are only ever replaced whole.
fn turn<V>(m: &Mutex<V>) -> MutexGuard<'_, V> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `offered` is not newer than `installed`. Versions that are not semver compare by equality only.
fn not_newer(offered: &str, installed: &str) -> bool {
    match (semver::Version::parse(offered), semver::Version::parse(installed)) {
        (Ok(o), Ok(i)) => o <= i,
        _ => offered == installed,
    }
}

impl<T: Versioned + Clone> HeldLauncherUpdate<T> {
    /// Keeps what a check found as the offer (replacing an older one) and returns it, unless that version is
    /// already installed: then nothing is held and `None` is returned.
    pub fn offer(&self, update: Option<T>) -> Option<T> {
        let update = update.filter(|u| !self.already_installed(u.version()));
        *turn(&self.offer) = update.clone();
        update
    }

    /// Whether `version` (or a newer one) was installed during this session and waits for the next start.
    pub fn already_installed(&self, version: &str) -> bool {
        turn(&self.installed).as_deref().is_some_and(|installed| not_newer(version, installed))
    }

    /// Installs the held offer with `install`. The offer stays held while `install` runs and after it fails; once
    /// it succeeds the version is recorded as installed and the offer is let go. Returns the version installed.
    pub async fn install<F, Fut, E>(&self, install: F) -> Result<String, String>
    where
        F: FnOnce(T) -> Fut,
        Fut: Future<Output = Result<(), E>>,
        E: std::fmt::Display,
    {
        let update = turn(&self.offer).clone().ok_or("check for updates first")?;
        let version = update.version().to_owned();
        install(update).await.map_err(|e| e.to_string())?;
        *turn(&self.installed) = Some(version.clone());
        let mut offer = turn(&self.offer);
        if offer.as_ref().is_some_and(|o| not_newer(o.version(), &version)) {
            *offer = None;
        }
        Ok(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Fake(&'static str);

    impl Versioned for Fake {
        fn version(&self) -> &str {
            self.0
        }
    }

    fn block_on<F: Future>(f: F) -> F::Output {
        tauri::async_runtime::block_on(f)
    }

    /// Behaviour: an install that fails keeps the offer, so Retry installs the same update; only a successful
    /// install lets it go.
    /// Why: the offer was taken out before the download, so after one network error every retry answered "check
    /// for updates first" although the window still showed the update.
    #[test]
    fn a_failed_install_keeps_the_offer_for_a_retry() {
        let held = HeldLauncherUpdate::default();
        held.offer(Some(Fake("0.2.0")));
        let failed = block_on(held.install(|_| async { Err::<(), _>("network down") }));
        assert_eq!(failed, Err("network down".to_owned()));
        let retried = block_on(held.install(|u| async move {
            assert_eq!(u, Fake("0.2.0"), "the retry installs the same update");
            Ok::<(), String>(())
        }));
        assert_eq!(retried, Ok("0.2.0".to_owned()));
        assert_eq!(
            block_on(held.install(|_| async { Ok::<(), String>(()) })),
            Err("check for updates first".to_owned()),
            "once installed, nothing is held"
        );
    }

    /// Behaviour: once a version is installed (it runs from the next start), a later check of this session does
    /// not offer it again, nor an older one; a newer version is offered as usual.
    /// Why: the running launcher still reports its old version, so every check after "Install, restart later"
    /// offered (and could install again) the update that was already in place.
    #[test]
    fn an_installed_update_is_not_offered_again_until_the_restart() {
        let held = HeldLauncherUpdate::default();
        held.offer(Some(Fake("0.2.0")));
        block_on(held.install(|_| async { Ok::<(), String>(()) })).unwrap();
        assert!(held.already_installed("0.2.0"));
        assert!(held.already_installed("0.1.9"), "an older version neither");
        assert!(!held.already_installed("0.3.0"));
        assert_eq!(held.offer(Some(Fake("0.2.0"))), None, "the installed version is not held again");
        assert_eq!(held.offer(Some(Fake("0.3.0"))), Some(Fake("0.3.0")));
        let fresh = HeldLauncherUpdate::<Fake>::default();
        assert!(!fresh.already_installed("0.2.0"), "nothing installed: everything is offered");
    }

    /// Behaviour: a check that finds nothing (or only the installed version) drops an older held offer.
    /// Why: an offer kept from an earlier check would install a version the server no longer offers.
    #[test]
    fn a_check_that_finds_nothing_drops_the_offer() {
        let held = HeldLauncherUpdate::default();
        held.offer(Some(Fake("0.2.0")));
        assert_eq!(held.offer(None), None);
        assert_eq!(
            block_on(held.install(|_| async { Ok::<(), String>(()) })),
            Err("check for updates first".to_owned())
        );
    }
}
