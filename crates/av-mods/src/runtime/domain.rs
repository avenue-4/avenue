//! What the host keeps for the commands it does not hand to the game: grid overlays, silenced sounds and exports.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use avenue_mod_api::command::MAX_GRID_OVERLAYS;
use avenue_mod_api::{AudioCommand, GridOverlay, OverlayCommand, SoundScope};

use super::commands::Quota;
use super::mods::Mods;
use crate::file_name::is_unsafe_segment;
use crate::id::ModId;

/// The most bytes one mod may export in a session.
pub const EXPORT_SESSION_BYTES: usize = 64 << 20;

/// The most files one mod may export in a session.
pub const MAX_EXPORT_FILES: usize = 256;
/// The most sound ids one mod may silence in one scope.
pub const MAX_SUPPRESSED_SOUNDS: usize = 4096;
/// The longest exported file name, in bytes.
const MAX_EXPORT_NAME_BYTES: usize = 64;

/// Why `name` cannot be an exported file, or `None` when it can: one plain `[A-Za-z0-9._-]` name of at most 64
/// bytes, not starting with a dot and not a device name.
fn bad_export_name(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > MAX_EXPORT_NAME_BYTES {
        return Some("an export name has 1 to 64 bytes");
    }
    if name.starts_with('.') {
        return Some("an export name does not start with a dot");
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
        return Some("an export name has only letters, digits, '.', '_' and '-'");
    }
    let mut parts = Path::new(name).components();
    if !matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) {
        return Some("an export name is one plain name");
    }
    if is_unsafe_segment(name) {
        return Some("an export name is not a device name and does not end in a dot");
    }
    None
}

/// One overlay, as the game reads it.
#[derive(Clone, Copy, Debug)]
pub struct GridOverlayRef<'a> {
    pub mod_id: &'a ModId,
    pub id: u32,
    /// Moves when the overlay's content does.
    pub revision: u64,
    pub overlay: &'a GridOverlay,
}

/// The host's own v0.2 state.
#[derive(Debug, Default)]
pub(crate) struct DomainState {
    overlays: BTreeMap<ModId, BTreeMap<u32, (u64, Box<GridOverlay>)>>,
    overlay_revision: u64,
    sounds: BTreeMap<(ModId, SoundScope), BTreeSet<u32>>,
    /// `ModPaths::export_root`; `None` with no user folder.
    export_root: Option<PathBuf>,
}

impl DomainState {
    pub(crate) fn new(export_root: Option<PathBuf>) -> DomainState {
        DomainState { export_root, ..DomainState::default() }
    }

    /// Drops everything the host keeps for a mod that is going.
    pub(crate) fn release(&mut self, id: &ModId) {
        if self.overlays.remove(id).is_some() {
            self.overlay_revision += 1;
        }
        self.sounds.retain(|(owner, _), _| owner != id);
    }

    /// Nothing painted on one city's ground carries over to another.
    pub(crate) fn clear_overlays(&mut self) {
        if !self.overlays.is_empty() {
            self.overlays.clear();
            self.overlay_revision += 1;
        }
    }

    pub(super) fn overlay(&mut self, by: &ModId, command: OverlayCommand) -> Result<(), String> {
        match command {
            OverlayCommand::SetGridOverlay { id, overlay } => {
                overlay.check()?;
                let held = self.overlays.entry(by.clone()).or_default();
                if !held.contains_key(&id) && held.len() >= MAX_GRID_OVERLAYS {
                    return Err(format!("the mod already has {MAX_GRID_OVERLAYS} overlays"));
                }
                self.overlay_revision += 1;
                held.insert(id, (self.overlay_revision, overlay));
            }
            OverlayCommand::ClearGridOverlay { id } => {
                if self.overlays.get_mut(by).and_then(|held| held.remove(&id)).is_some() {
                    self.overlay_revision += 1;
                }
            }
            OverlayCommand::ClearGridOverlays => {
                if self.overlays.remove(by).is_some() {
                    self.overlay_revision += 1;
                }
            }
        }
        Ok(())
    }

    pub(super) fn suppress(&mut self, by: &ModId, command: AudioCommand) -> Result<(), String> {
        let AudioCommand::SuppressSounds { ids, scope } = command;
        if ids.len() > MAX_SUPPRESSED_SOUNDS {
            return Err(format!("more than {MAX_SUPPRESSED_SOUNDS} sounds to silence at once"));
        }
        let key = (by.clone(), scope);
        if ids.is_empty() {
            self.sounds.remove(&key);
        } else {
            self.sounds.insert(key, ids.into_iter().collect());
        }
        Ok(())
    }

    /// Writes one exported file, whole or not at all.
    pub(super) fn export(&self, by: &ModId, quota: &mut Quota, name: &str, bytes: &[u8]) -> Result<(), String> {
        if let Some(why) = bad_export_name(name) {
            return Err(format!("{name:?} cannot be exported: {why}"));
        }
        let root = self.export_root.as_ref().ok_or_else(|| "there is no user folder".to_owned())?;
        if quota.exported_files >= MAX_EXPORT_FILES {
            return Err(format!("the mod passed its {MAX_EXPORT_FILES} exported files for this session"));
        }
        let total = quota.exported.saturating_add(bytes.len());
        if total > EXPORT_SESSION_BYTES {
            return Err(format!("the mod passed its {EXPORT_SESSION_BYTES} bytes of exports for this session"));
        }
        let folder = root.join(by.as_str()).join("exports");
        let partial = folder.join(format!(".{name}.partial"));
        let written = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&partial, bytes))
            .and_then(|()| std::fs::rename(&partial, folder.join(name)));
        if let Err(error) = written {
            // Best effort: a leftover partial file must not pile up unaccounted.
            let _ = std::fs::remove_file(&partial);
            return Err(error.to_string());
        }
        quota.exported = total;
        quota.exported_files += 1;
        Ok(())
    }
}

impl Mods {
    /// Goes up on every change of the grid overlays.
    #[must_use]
    pub fn grid_overlay_revision(&self) -> u64 {
        self.session.domain.overlay_revision
    }

    /// The grid overlays: mods in load order, each mod's by `id` (the caller sorts by `GridOverlay::order`).
    pub fn grid_overlays(&self) -> impl Iterator<Item = GridOverlayRef<'_>> {
        self.order.iter().filter_map(|key| self.loaded.get(*key)).flat_map(|loaded| {
            self.session.domain.overlays.get_key_value(&loaded.id).into_iter().flat_map(|(mod_id, held)| {
                held.iter().map(move |(id, (revision, overlay))| GridOverlayRef {
                    mod_id,
                    id: *id,
                    revision: *revision,
                    overlay,
                })
            })
        })
    }

    /// Whether a running mod silences `sound` where `scope` plays it. One test and no allocation when no mod does.
    #[must_use]
    pub fn is_sound_suppressed(&self, sound: u32, scope: SoundScope) -> bool {
        self.session
            .domain
            .sounds
            .iter()
            .any(|((_, held), ids)| (*held == scope || *held == SoundScope::Everywhere) && ids.contains(&sound))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mod_id() -> ModId {
        ModId::new("exporter").expect("a valid id")
    }

    #[test]
    fn export_names_that_leave_the_folder_or_name_a_device_are_refused() {
        let dir = tempfile::tempdir().expect("folder");
        let state = DomainState::new(Some(dir.path().to_path_buf()));
        let mut quota = Quota::default();
        for name in [
            "../escape",
            "/abs",
            "a/b",
            "",
            ".hidden",
            "CON",
            "nul.txt",
            "file:stream",
            "trail.",
            "a\\b",
            "a b",
            &"x".repeat(65),
        ] {
            assert!(state.export(&mod_id(), &mut quota, name, b"x").is_err(), "{name:?}");
        }
        assert!(!dir.path().join("escape").exists());
        state.export(&mod_id(), &mut quota, "report-1.2_final.txt", b"ok").expect("a plain name");
        assert_eq!(quota.exported_files, 1);
    }

    #[test]
    fn a_mod_may_export_only_so_many_files() {
        let dir = tempfile::tempdir().expect("folder");
        let state = DomainState::new(Some(dir.path().to_path_buf()));
        let mut quota = Quota::default();
        for n in 0..MAX_EXPORT_FILES {
            state.export(&mod_id(), &mut quota, &format!("f{n}"), b"").expect("under the cap");
        }
        assert!(state.export(&mod_id(), &mut quota, "one-more", b"").is_err());
    }

    #[test]
    fn a_failed_write_leaves_no_partial_file() {
        let dir = tempfile::tempdir().expect("folder");
        let state = DomainState::new(Some(dir.path().to_path_buf()));
        let folder = dir.path().join("exporter").join("exports");
        // A folder where the file should go makes the rename fail after the partial file was written.
        std::fs::create_dir_all(folder.join("taken")).expect("folder");
        let mut quota = Quota::default();
        assert!(state.export(&mod_id(), &mut quota, "taken", b"x").is_err());
        assert!(!folder.join(".taken.partial").exists());
        assert_eq!(quota.exported_files, 0);
    }

    #[test]
    fn too_many_sounds_to_silence_are_refused() {
        let mut state = DomainState::default();
        let ids = (0..=u32::try_from(MAX_SUPPRESSED_SOUNDS).unwrap()).collect();
        let command = AudioCommand::SuppressSounds { ids, scope: SoundScope::Everywhere };
        assert!(state.suppress(&mod_id(), command).is_err());
    }
}
