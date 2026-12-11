//! A mod's id.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::ManifestError;

/// A mod's stable id: 1 to 64 characters of `[a-z0-9_.-]`, starting with a letter or digit. It names
/// the mod's settings file and its entry in the choices, so it never changes. `choices` is reserved: its
/// settings file would be the file that holds every mod's choices.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ModId(String);

/// The well-formed ids no mod may take (see [`ModId`]): the choices file's name, and the name the host's
/// compatibility stamp is saved under, which no mod may be able to overwrite or forge.
const RESERVED: [&str; 2] = ["choices", crate::runtime::attachments::COMPAT_STAMP_NAME];

/// True when Windows would treat `id` (with or without an extension) as a device, not a file.
fn is_windows_device(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or(id);
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

impl ModId {
    /// Checks the rule above.
    pub fn new(id: impl Into<String>) -> Result<Self, ManifestError> {
        let id = id.into();
        let mut chars = id.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'));
        if first_ok
            && rest_ok
            && id.len() <= 64
            && !RESERVED.contains(&id.as_str())
            && !id.ends_with('.')
            && !is_windows_device(&id)
        {
            Ok(ModId(id))
        } else {
            Err(ManifestError::InvalidId(id))
        }
    }

    /// The name the host's own compatibility stamp goes by; no mod can have it.
    pub(crate) fn host_stamp() -> ModId {
        ModId(crate::runtime::attachments::COMPAT_STAMP_NAME.to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ModId {
    type Error = ManifestError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        ModId::new(s)
    }
}

impl From<ModId> for String {
    fn from(id: ModId) -> String {
        id.0
    }
}

impl fmt::Display for ModId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::borrow::Borrow<str> for ModId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked() {
        for good in ["a", "no_fade_vehicles", "x-1.2", "9lives"] {
            assert!(ModId::new(good).is_ok(), "{good}");
        }
        for bad in ["", "Upper", "_lead", "has space", "slash/", &"a".repeat(65)] {
            assert_eq!(ModId::new(bad), Err(ManifestError::InvalidId(bad.to_owned())));
        }
        assert!(ModId::new("a".repeat(64)).is_ok(), "64 characters is the limit");
    }

    #[test]
    fn windows_trailing_dots_and_device_names_are_refused() {
        for bad in ["x.", "nul", "con", "com1", "lpt9", "aux.txt", "prn"] {
            assert_eq!(ModId::new(bad), Err(ManifestError::InvalidId(bad.to_owned())), "{bad}");
        }
        for good in ["com", "com0", "console", "nulls", "x.y", "my-com1"] {
            assert!(ModId::new(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn the_choices_file_name_is_not_an_id() {
        assert_eq!(ModId::new("choices"), Err(ManifestError::InvalidId("choices".to_owned())));
        assert_eq!(format!("{}.toml", RESERVED[0]), crate::names::CHOICES_FILE);
        assert!(ModId::new("choices2").is_ok());
    }

    #[test]
    fn the_host_stamp_name_is_not_an_id() {
        assert_eq!(ModId::new("avenue.compat"), Err(ManifestError::InvalidId("avenue.compat".to_owned())));
        assert!(ModId::new("avenue.compat2").is_ok());
        assert_eq!(ModId::host_stamp().as_str(), "avenue.compat");
    }

    #[test]
    fn displays_and_borrows_as_its_text() {
        let id = ModId::new("m-1").expect("valid");
        assert_eq!(id.to_string(), "m-1");
        assert_eq!(id.as_str(), "m-1");
        assert_eq!(String::from(id), "m-1");
    }
}
