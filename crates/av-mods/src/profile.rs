//! The mods profile: which kinds of package this run may build and load.
//!
//! `compatibility` (the default) loads every kind as before. `wasm-only` never builds or loads native code: a native
//! package, and every package that needs one (directly or through another), is refused when the mods are found,
//! before any of them is built, opened or called. Content packages (data packs, translations, models, audio, shaders)
//! and wasm packages are unaffected. The profile is chosen with [`PROFILE_ENV`] (the launcher sets it from its own
//! setting).

use std::cell::Cell;
use std::ffi::OsStr;

use crate::manifest::ModKind;

/// The environment variable that chooses the profile: `compatibility` or `wasm-only`.
pub const PROFILE_ENV: &str = "AVENUE_MODS_PROFILE";

/// Which kinds of package a run may build and load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModsProfile {
    /// Every kind loads, native packages included (the profile of every earlier release).
    #[default]
    Compatibility,
    /// Native packages and the packages that need them are refused; wasm and content packages load.
    WasmOnly,
}

impl ModsProfile {
    /// The profile's name, as [`PROFILE_ENV`] spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ModsProfile::Compatibility => "compatibility",
            ModsProfile::WasmOnly => "wasm-only",
        }
    }

    /// The profile named `text` (surrounding spaces and letter case ignored).
    #[must_use]
    pub fn parse(text: &str) -> Option<ModsProfile> {
        let text = text.trim();
        [ModsProfile::Compatibility, ModsProfile::WasmOnly].into_iter().find(|p| p.name().eq_ignore_ascii_case(text))
    }

    /// The profile an environment value chooses: none (or an empty one) is the default profile.
    ///
    /// # Errors
    /// The value names no profile; the message says which values are known.
    pub fn from_env_value(value: Option<&OsStr>) -> Result<ModsProfile, String> {
        let text = value.map(OsStr::to_string_lossy).unwrap_or_default();
        if text.trim().is_empty() {
            return Ok(ModsProfile::default());
        }
        ModsProfile::parse(&text).ok_or_else(|| {
            format!(
                "{PROFILE_ENV}={text:?} names no mods profile; use {:?} or {:?}",
                ModsProfile::Compatibility.name(),
                ModsProfile::WasmOnly.name()
            )
        })
    }

    /// The profile [`PROFILE_ENV`] chooses for this process.
    ///
    /// # Errors
    /// As [`ModsProfile::from_env_value`].
    pub fn from_env() -> Result<ModsProfile, String> {
        ModsProfile::from_env_value(std::env::var_os(PROFILE_ENV).as_deref())
    }

    /// Whether a package of `kind` may be built and loaded under this profile.
    #[must_use]
    pub const fn admits(self, kind: ModKind) -> bool {
        match self {
            ModsProfile::Compatibility => true,
            ModsProfile::WasmOnly => !matches!(kind, ModKind::Native),
        }
    }

    /// Why a package of `kind` is refused under this profile, for the player; `None` when it is admitted.
    #[must_use]
    pub fn refusal(self, kind: ModKind) -> Option<String> {
        (!self.admits(kind)).then(|| {
            format!(
                "refused: it is a {kind} package, and the {} mods profile never builds or loads native code \
                 (set {PROFILE_ENV}={} to load it)",
                self.name(),
                ModsProfile::Compatibility.name()
            )
        })
    }
}

thread_local! {
    /// The profile of the mods being found and loaded on this thread ([`with_profile`]).
    static CURRENT: Cell<ModsProfile> = const { Cell::new(ModsProfile::Compatibility) };
}

/// The profile in force on this thread: the one [`with_profile`] set, else the default.
#[must_use]
pub fn current_profile() -> ModsProfile {
    CURRENT.get()
}

/// Runs `f` with `profile` in force on this thread (the finding of mods, `Mods::load` and the native loader read it),
/// then restores the previous one, also when `f` panics.
pub fn with_profile<R>(profile: ModsProfile, f: impl FnOnce() -> R) -> R {
    /// Puts the previous profile back when dropped.
    struct Restore(ModsProfile);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }
    let _restore = Restore(CURRENT.replace(profile));
    f()
}
