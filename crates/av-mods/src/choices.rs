//! What the player chose, persisted per user in the choices file of the settings folder:
//!
//! ```toml
//! enabled = ["no_fade_vehicles", "some_content_mod"]
//! trusted = ["no_fade_vehicles@0.1.0"]
//! ```
//!
//! No file means no mod is on and none is trusted, which is the game with no mods. The sets are unordered on
//! purpose: the order comes from the manifests (order.rs), so two users with the same mods load them the
//! same way. A trust key is `<id>@<version>` (`Manifest::trust_key`): a new version asks again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ModError;
use crate::id::ModId;
use crate::names::CHOICES_FILE;
use crate::settings::values::keep_aside;

/// The mods the player enabled and the versions the player trusted.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choices {
    #[serde(default)]
    enabled: BTreeSet<ModId>,
    #[serde(default)]
    trusted: BTreeSet<String>,
}

impl Choices {
    #[must_use]
    pub fn is_enabled(&self, id: &str) -> bool {
        self.enabled.contains(id)
    }

    pub fn set_enabled(&mut self, id: ModId, on: bool) {
        if on {
            self.enabled.insert(id);
        } else {
            self.enabled.remove(id.as_str());
        }
    }

    #[must_use]
    pub fn is_trusted(&self, trust_key: &str) -> bool {
        self.trusted.contains(trust_key)
    }

    pub fn set_trusted(&mut self, trust_key: String, on: bool) {
        if on {
            self.trusted.insert(trust_key);
        } else {
            self.trusted.remove(&trust_key);
        }
    }

    /// The enabled ids, in id order.
    pub fn enabled(&self) -> impl Iterator<Item = &ModId> {
        self.enabled.iter()
    }
}

/// The choices file.
#[derive(Debug, Clone)]
pub struct ChoiceStore {
    path: PathBuf,
}

impl ChoiceStore {
    #[must_use]
    pub fn in_folder(settings_dir: &Path) -> Self {
        ChoiceStore { path: settings_dir.join(CHOICES_FILE) }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved choices; the default (nothing on, nothing trusted) when there is no file. A file that
    /// cannot be read or parsed is an error: the caller reports it and runs with no mod on (it never
    /// guesses which were meant). A file that cannot be parsed (not UTF-8, not TOML, or not choices) is
    /// moved to `choices.toml.corrupt` first, so the save of the next toggle cannot wipe it, and the
    /// error says where it went.
    pub fn load(&self) -> Result<Choices, ModError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Choices::default()),
            Err(e) => return Err(ModError::io(&self.path, e)),
        };
        let parsed = match std::str::from_utf8(&bytes) {
            Ok(text) => toml::from_str(text).map_err(|e| e.message().to_owned()),
            Err(e) => Err(format!("not UTF-8: {e}")),
        };
        parsed.map_err(|mut message| {
            keep_aside(&self.path, &mut message);
            ModError::Store { path: self.path.clone(), message }
        })
    }

    /// Writes the file through a temporary file and a rename.
    pub fn save(&self, choices: &Choices) -> Result<(), ModError> {
        let text = toml::to_string(choices)
            .map_err(|e| ModError::Store { path: self.path.clone(), message: e.to_string() })?;
        write_atomic(&self.path, &text)
    }
}

/// Writes `text` to `path` through a temporary file in the same folder and a rename, creating the
/// folder when needed; an interrupted write leaves the previous file whole. The temporary name is unique
/// per process and call, so two writers never share one, and the data is flushed to disk before the rename.
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<(), ModError> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| ModError::io(dir, e))?;
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".{}.{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let tmp = dir.join(tmp_name);
    let written = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(ModError::io(&tmp, e));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(ModError::io(path, e));
    }
    sync_folder(dir);
    Ok(())
}

/// Best effort: makes the rename itself durable. Only Unix can open a folder to flush it.
#[cfg(unix)]
fn sync_folder(dir: &Path) {
    if let Ok(folder) = std::fs::File::open(dir) {
        let _ = folder.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_folder(_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> ModId {
        ModId::new(s).unwrap()
    }

    #[test]
    fn no_file_means_nothing_enabled_or_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChoiceStore::in_folder(dir.path());
        assert_eq!(store.load().unwrap(), Choices::default());
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChoiceStore::in_folder(&dir.path().join("deep").join("er"));
        let mut choices = Choices::default();
        choices.set_enabled(id("b"), true);
        choices.set_enabled(id("a"), true);
        choices.set_enabled(id("c"), true);
        choices.set_enabled(id("c"), false);
        store.save(&choices).unwrap();
        let back = store.load().unwrap();
        assert_eq!(back, choices);
        assert!(back.is_enabled("a") && back.is_enabled("b") && !back.is_enabled("c"));
        assert_eq!(back.enabled().map(ModId::as_str).collect::<Vec<_>>(), ["a", "b"]);
        assert!(!store.path().with_extension("toml.tmp").exists(), "no temporary file left");
    }

    #[test]
    fn trusted_keys_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChoiceStore::in_folder(dir.path());
        let mut choices = Choices::default();
        choices.set_trusted("a@1.0.0".to_owned(), true);
        choices.set_trusted("b@2.0.0".to_owned(), true);
        choices.set_trusted("b@2.0.0".to_owned(), false);
        store.save(&choices).unwrap();
        let back = store.load().unwrap();
        assert!(back.is_trusted("a@1.0.0"));
        assert!(!back.is_trusted("a@1.0.1"), "another version is not trusted");
        assert!(!back.is_trusted("b@2.0.0"));
        assert_eq!(back, choices);
    }

    #[test]
    fn a_corrupt_file_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChoiceStore::in_folder(dir.path());
        for bad in ["enabled = [", "enabled = [\"Bad Id\"]", "enabled = 3", "other = []", "trusted = [1]"] {
            std::fs::write(store.path(), bad).unwrap();
            assert!(matches!(store.load(), Err(ModError::Store { .. })), "{bad}");
        }
    }

    /// Behaviour: a choices file that cannot be parsed (a bad id, an unknown key, bytes that are not UTF-8) is set aside
    /// as `choices.toml.corrupt` with its bytes untouched, and the error says where it went; a save then writes a
    /// fresh file without touching the copy. Why: the game runs with no mod on after such an error, and the first
    /// toggle on the Mods screen saved the choices over the player's file, losing every enabled mod and trust entry.
    #[test]
    fn a_corrupt_file_is_kept_aside_before_a_save_can_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChoiceStore::in_folder(dir.path());
        let aside = dir.path().join(format!("{CHOICES_FILE}.corrupt"));
        let originals: [&[u8]; 3] = [
            b"enabled = [\"a\", \"Bad Id\"]\ntrusted = [\"a@1.0.0\"]\n",
            b"other = []\n",
            b"enabled = [\"caf\xe9\"]\n",
        ];
        for original in originals {
            std::fs::write(store.path(), original).unwrap();
            let error = store.load().expect_err("a corrupt file is an error");
            assert!(error.to_string().contains(".corrupt"), "{error}");
            assert_eq!(std::fs::read(&aside).unwrap(), original, "the player's bytes survive");
            assert!(!store.path().exists(), "the broken file is no longer in the way");
            let mut choices = Choices::default();
            choices.set_enabled(ModId::new("c").unwrap(), true);
            store.save(&choices).unwrap();
            assert_eq!(std::fs::read(&aside).unwrap(), original, "a save does not touch the kept copy");
        }
    }

    /// Behaviour: a stale temporary file from an earlier crash does not stop a write, and no temporary is left
    /// after it. Why: the temporary name was fixed, so a leftover (or a second writer) shared it.
    #[test]
    fn a_stale_temporary_file_does_not_matter_and_none_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.toml");
        std::fs::write(dir.path().join("c.toml.tmp"), "half a wri").unwrap();
        write_atomic(&path, "enabled = []\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "enabled = []\n");
        let mut names: Vec<_> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["c.toml", "c.toml.tmp"], "only the pre-existing stale file remains, untouched");
        assert_eq!(std::fs::read_to_string(dir.path().join("c.toml.tmp")).unwrap(), "half a wri");
    }

    /// Behaviour: a failed rename (a folder sits where the file should go) is an error and leaves no temporary.
    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.toml");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), "x").unwrap();
        assert!(matches!(write_atomic(&path, "a = 1\n"), Err(ModError::Io { .. })));
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["c.toml"]);
    }

    /// Behaviour: writers on several threads to one file end with one complete, parseable file holding one
    /// writer's whole text, and no temporary file. Why: a shared temporary name interleaved or lost writes.
    #[test]
    fn concurrent_writers_leave_one_complete_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = ChoiceStore::in_folder(dir.path());
        let candidates: Vec<Choices> = (0..8)
            .map(|n| {
                let mut c = Choices::default();
                for k in 0..=n {
                    c.set_enabled(id(&format!("mod{k}")), true);
                }
                c
            })
            .collect();
        std::thread::scope(|scope| {
            for choices in &candidates {
                let store = store.clone();
                scope.spawn(move || {
                    for _ in 0..25 {
                        store.save(choices).expect("every concurrent save succeeds");
                    }
                });
            }
        });
        let back = store.load().expect("the final file parses");
        assert!(candidates.contains(&back), "the file is exactly one writer's choices: {back:?}");
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, [CHOICES_FILE], "no temporary file is left");
    }
}
