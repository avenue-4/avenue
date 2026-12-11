//! Where mods and their settings live, per OS. Both folders sit under `names::APP_FOLDER`.
//!
//! | | mods folder (one package file each) | settings (choices file, `<id>.toml`) |
//! |---|---|---|
//! | macOS | `~/Library/Application Support/<app>/Mods` | `~/Library/Application Support/<app>/ModSettings` |
//! | Linux | `$XDG_DATA_HOME/<app>/Mods` (`~/.local/share`) | `$XDG_CONFIG_HOME/<app>/ModSettings` (`~/.config`) |
//! | Windows | `%APPDATA%\<app>\Mods` | `%APPDATA%\<app>\ModSettings` |
//!
//! `names::MODS_ENV` replaces the mods folder and `names::SETTINGS_ENV` the settings folder (tests, portable
//! installs). Both are the port's own folders: the game's `Plugins` folders are not touched, and what is
//! in them loads as it always did.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::error::ModError;
use crate::id::ModId;
use crate::names::{APP_FOLDER, MODS_ENV, SETTINGS_ENV};

/// The two folders of the mod system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModPaths {
    pub mods_dir: PathBuf,
    pub settings_dir: PathBuf,
}

impl ModPaths {
    /// From the environment and the OS's per-user folders.
    pub fn from_env() -> Result<ModPaths, ModError> {
        ModPaths::resolve(
            std::env::var_os(MODS_ENV),
            std::env::var_os(SETTINGS_ENV),
            dirs::data_dir(),
            dirs::config_dir(),
        )
    }

    /// The rule of [`ModPaths::from_env`] with its inputs given (an empty variable counts as unset).
    pub fn resolve(
        mods_env: Option<OsString>,
        settings_env: Option<OsString>,
        data_dir: Option<PathBuf>,
        config_dir: Option<PathBuf>,
    ) -> Result<ModPaths, ModError> {
        let set = |value: Option<OsString>| value.filter(|value| !value.is_empty()).map(PathBuf::from);
        let mods_dir = match set(mods_env) {
            Some(p) => p,
            None => data_dir.ok_or(ModError::NoUserFolder)?.join(APP_FOLDER).join("Mods"),
        };
        let settings_dir = match set(settings_env) {
            Some(p) => p,
            None => config_dir.ok_or(ModError::NoUserFolder)?.join(APP_FOLDER).join("ModSettings"),
        };
        Ok(ModPaths { mods_dir, settings_dir })
    }

    /// Where the mods' exported files go: `ModData` beside the settings folder, one `<id>/exports` per mod.
    #[must_use]
    pub fn export_root(&self) -> PathBuf {
        self.settings_dir.parent().unwrap_or(&self.settings_dir).join("ModData")
    }

    /// The settings file of one mod.
    #[must_use]
    pub fn settings_file(&self, id: &ModId) -> PathBuf {
        self.settings_dir.join(format!("{id}.toml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_under_the_os_folders() {
        let p = ModPaths::resolve(None, None, Some("/data".into()), Some("/conf".into())).unwrap();
        assert_eq!(p.mods_dir, PathBuf::from("/data").join(APP_FOLDER).join("Mods"));
        assert_eq!(p.settings_dir, PathBuf::from("/conf").join(APP_FOLDER).join("ModSettings"));
        assert_eq!(p.settings_file(&ModId::new("m").unwrap()), p.settings_dir.join("m.toml"));
    }

    #[test]
    fn environment_overrides() {
        let p = ModPaths::resolve(Some("/m".into()), Some("/s".into()), None, None).unwrap();
        assert_eq!(p, ModPaths { mods_dir: "/m".into(), settings_dir: "/s".into() });
        let p = ModPaths::resolve(Some("".into()), None, Some("/d".into()), Some("/c".into())).unwrap();
        assert_eq!(p.mods_dir, PathBuf::from("/d").join(APP_FOLDER).join("Mods"), "empty is unset");
    }

    #[test]
    fn no_home_is_an_error() {
        assert!(matches!(ModPaths::resolve(None, None, None, None), Err(ModError::NoUserFolder)));
        assert!(matches!(ModPaths::resolve(Some("/m".into()), None, None, None), Err(ModError::NoUserFolder)));
    }
}
