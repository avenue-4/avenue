//! Finding the mods: the native mods linked into the game, and the packages in the mods folder. The mods profile in
//! force ([`crate::profile`]) decides which of them are offered at all: a package it refuses never reaches the
//! catalog, so nothing of it is built, opened or called.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use avenue_mod_api::NativeMod;

use crate::error::{ManifestError, ModError};
use crate::id::ModId;
use crate::manifest::{Manifest, ModKind};
use crate::names::PACKAGE_EXTENSION;
use crate::package::Package;
use crate::profile::{ModsProfile, current_profile};

/// A native mod linked into the game: its manifest text, its translations and its entry point.
#[derive(Debug, Clone, Copy)]
pub struct Linked {
    pub manifest: &'static str,
    /// The mod's `locales/<tag>.toml` files as `(tag, text)`, applied over the manifest ([`Manifest::apply_locale`]).
    pub locales: &'static [(&'static str, &'static str)],
    pub entry: fn() -> NativeMod,
}

/// Where an available mod comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Linked into the game: the index into the list given to [`discover`].
    Linked(usize),
    /// A package file of the mods folder.
    Archive(PathBuf),
}

impl Source {
    fn describe(&self) -> String {
        match self {
            Source::Linked(_) => "a linked mod".to_owned(),
            Source::Archive(p) => p.display().to_string(),
        }
    }
}

/// A mod that can be enabled.
#[derive(Debug, Clone, PartialEq)]
pub struct Available {
    pub manifest: Manifest,
    pub source: Source,
}

/// What [`discover`] found, and what it could not use.
#[derive(Debug, Default)]
pub struct Catalog {
    /// Linked mods first (list order), then the archives by path.
    pub mods: Vec<Available>,
    pub problems: Vec<ModError>,
    /// The package of each linked mod that also has one in the mods folder (its content files).
    pub linked_archives: BTreeMap<ModId, PathBuf>,
}

impl Catalog {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Available> {
        self.mods.iter().find(|m| m.manifest.id.as_str() == id)
    }

    fn push(&mut self, candidate: Available) {
        if let Some(first) = self.get(candidate.manifest.id.as_str()) {
            self.problems.push(ModError::Duplicate {
                id: candidate.manifest.id.clone(),
                first: first.source.describe(),
                second: candidate.source.describe(),
            });
        } else {
            self.mods.push(candidate);
        }
    }

    fn add_linked(&mut self, index: usize, linked: &Linked) {
        const ORIGIN: &str = "a linked mod";
        let manifest = match Manifest::parse_with_locales(linked.manifest, linked.locales) {
            Ok(m) => m,
            Err(source) => {
                self.problems.push(ModError::Manifest { origin: ORIGIN.to_owned(), source });
                return;
            }
        };
        if manifest.kind != ModKind::Native {
            let source = ManifestError::KindSection { kind: manifest.kind, section: "native" };
            self.problems.push(ModError::Manifest { origin: ORIGIN.to_owned(), source });
            return;
        }
        self.push(Available { manifest, source: Source::Linked(index) });
    }

    fn add_archive(&mut self, path: PathBuf) {
        let package = match Package::open(&path) {
            Ok(p) => p,
            Err(e) => {
                self.problems.push(e);
                return;
            }
        };
        let manifest = package.manifest().clone();
        // A native archive of a linked mod is that mod's package: the linked one stays, silently.
        if self.is_linked_native_archive(&manifest) {
            self.linked_archives.entry(manifest.id).or_insert(path);
            return;
        }
        self.push(Available { manifest, source: Source::Archive(path) });
    }

    /// Takes out every mod `profile` refuses, and every mod that needs one of them (not optionally), directly or
    /// through another: each leaves a problem saying why. Nothing else changes, so the compatibility profile leaves
    /// the catalog as it was.
    fn apply_profile(&mut self, profile: ModsProfile) {
        let mut refused: BTreeMap<ModId, String> = BTreeMap::new();
        for available in &self.mods {
            if let Some(message) = profile.refusal(available.manifest.kind) {
                let id = available.manifest.id.clone();
                let why =
                    format!("refused by the {} mods profile: it is {} code", profile.name(), available.manifest.kind);
                refused.insert(id.clone(), why);
                self.problems.push(ModError::Declaration { id, message });
            }
        }
        if refused.is_empty() {
            return;
        }
        // A dependent may come before its dependency in the catalog: repeat until no more mod is refused.
        loop {
            let mut grew = false;
            for available in &self.mods {
                let manifest = &available.manifest;
                if refused.contains_key(&manifest.id) {
                    continue;
                }
                let needed =
                    manifest.dependencies.iter().filter(|dep| !dep.optional).find(|dep| refused.contains_key(&dep.id));
                if let Some(dep) = needed {
                    let why = refused.get(&dep.id).cloned().unwrap_or_default();
                    let own = format!("it needs {}, which the {} mods profile left out", dep.id, profile.name());
                    refused.insert(manifest.id.clone(), own);
                    self.problems.push(ModError::DependencyDown { id: manifest.id.clone(), dep: dep.id.clone(), why });
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        self.mods.retain(|available| !refused.contains_key(&available.manifest.id));
        self.linked_archives.retain(|id, _| !refused.contains_key(id));
    }

    /// Whether an archive's manifest is a native one whose id is already a linked mod.
    fn is_linked_native_archive(&self, manifest: &Manifest) -> bool {
        manifest.kind == ModKind::Native
            && self.get(manifest.id.as_str()).is_some_and(|a| matches!(a.source, Source::Linked(_)))
    }
}

/// The linked mods (in list order) plus every package of `mods_dir`, under the mods profile in force on this thread
/// ([`crate::with_profile`]). No folder, or a missing one, is not an error: there are simply no archives.
pub fn discover(mods_dir: Option<&Path>, linked: &[Linked]) -> Catalog {
    discover_with(mods_dir, linked, current_profile())
}

/// [`discover`] under `profile`: the mods it refuses, and the mods that need them, are left out with a problem each.
pub fn discover_with(mods_dir: Option<&Path>, linked: &[Linked], profile: ModsProfile) -> Catalog {
    let mut found = find(mods_dir, linked);
    found.apply_profile(profile);
    found
}

/// Every linked mod and package, whatever the profile.
fn find(mods_dir: Option<&Path>, linked: &[Linked]) -> Catalog {
    let mut found = Catalog::default();
    for (i, l) in linked.iter().enumerate() {
        found.add_linked(i, l);
    }
    let Some(mods_dir) = mods_dir else { return found };
    let entries = match std::fs::read_dir(mods_dir) {
        Ok(dir_entry) => dir_entry,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return found,
        Err(error) => {
            found.problems.push(ModError::io(mods_dir, error));
            return found;
        }
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|dir_entry| dir_entry.path()).collect();
    // Byte order of the paths, the same on every OS (read_dir's order is not).
    paths.sort_by(|left, right| left.as_os_str().as_encoded_bytes().cmp(right.as_os_str().as_encoded_bytes()));
    for path in paths {
        // Hidden entries (".git", macOS "._" files) are not mods.
        if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')) {
            continue;
        }
        if path.is_dir() {
            found.problems.push(ModError::NotAPackage { path });
        } else if path.extension().is_some_and(|extension| extension == PACKAGE_EXTENSION) {
            found.add_archive(path);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::names::MANIFEST_FILE;

    fn manifest(id: &str, kind: &str) -> String {
        let extra = if kind == "native" { "[native]\nbuild = \"b\"\n" } else { "" };
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"{kind}\"\n{extra}")
    }

    fn write_package(dir: &Path, file: &str, manifest_text: &str) -> PathBuf {
        let path = dir.join(file);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file(MANIFEST_FILE, SimpleFileOptions::default()).unwrap();
        zip.write_all(manifest_text.as_bytes()).unwrap();
        zip.finish().unwrap();
        path
    }

    fn pkg(dir: &Path, name: &str, text: &str) -> PathBuf {
        write_package(dir, &format!("{name}.{PACKAGE_EXTENSION}"), text)
    }

    struct Nothing;
    impl avenue_mod_api::Hooks for Nothing {
        fn register(&self, _r: &mut dyn avenue_mod_api::Registrar) {}
    }

    fn unused_entry() -> NativeMod {
        NativeMod { api: avenue_mod_api::API, create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(Nothing) } }
    }

    fn linked(text: &'static str) -> Linked {
        Linked { manifest: text, locales: &[], entry: unused_entry }
    }

    const NATIVE_A: &str = "id = \"nat_a\"\nname = \"A\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"b\"\n";

    #[test]
    fn no_folder_gives_only_linked_mods() {
        let d = discover(None, &[linked(NATIVE_A)]);
        assert_eq!(d.mods.len(), 1);
        assert_eq!(d.mods[0].source, Source::Linked(0));
        assert!(d.problems.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let d = discover(Some(&dir.path().join("absent")), &[]);
        assert!(d.mods.is_empty() && d.problems.is_empty());
    }

    #[test]
    fn archives_in_name_order_with_problems_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let second_pkg = pkg(root, "b_second", &manifest("b", "content"));
        let first_pkg = pkg(root, "a_first", &manifest("a", "content"));
        pkg(root, "dup", &manifest("a", "content"));
        pkg(root, "broken", "id = ");
        pkg(root, ".hidden", "garbage");
        std::fs::create_dir_all(root.join("loose_files")).unwrap();
        std::fs::write(root.join("stray.dat"), "DBPF").unwrap();
        std::fs::write(root.join(format!("fake.{PACKAGE_EXTENSION}")), "not a zip").unwrap();

        let catalog = discover(Some(root), &[]);
        let ids: Vec<_> = catalog.mods.iter().map(|available| available.manifest.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(catalog.mods[0].source, Source::Archive(first_pkg));
        assert_eq!(catalog.mods[1].source, Source::Archive(second_pkg));
        assert_eq!(catalog.problems.len(), 4, "{:?}", catalog.problems);
        assert!(catalog.problems.iter().any(|problem| matches!(problem, ModError::Manifest { .. })));
        assert!(
            catalog
                .problems
                .iter()
                .any(|problem| matches!(problem, ModError::Duplicate { id, .. } if id.as_str() == "a"))
        );
        assert!(
            catalog
                .problems
                .iter()
                .any(|problem| matches!(problem, ModError::NotAPackage { path } if path.ends_with("loose_files")))
        );
        assert!(catalog.problems.iter().any(|problem| matches!(
            problem,
            ModError::Package { source: crate::error::PackageError::NotAZip(_), .. }
        )));
    }

    #[test]
    fn a_native_archive_with_no_linked_mod_stays_in_the_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let path = pkg(dir.path(), "ghost", &manifest("ghost", "native"));
        let d = discover(Some(dir.path()), &[]);
        assert_eq!(d.mods.len(), 1);
        assert_eq!(d.mods[0].source, Source::Archive(path));
        assert!(d.problems.is_empty());
    }

    #[test]
    fn a_linked_mod_keeps_its_place_over_its_own_archive() {
        let dir = tempfile::tempdir().unwrap();
        let path = pkg(dir.path(), "copy", &manifest("nat_a", "native"));
        let d = discover(Some(dir.path()), &[linked(NATIVE_A)]);
        assert_eq!(d.mods.len(), 1);
        assert_eq!(d.mods[0].source, Source::Linked(0));
        assert!(d.problems.is_empty(), "{:?}", d.problems);
        assert_eq!(d.linked_archives.get("nat_a"), Some(&path));
    }

    #[test]
    fn an_archive_of_another_kind_with_a_linked_id_is_a_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        pkg(dir.path(), "copy", &manifest("nat_a", "content"));
        let d = discover(Some(dir.path()), &[linked(NATIVE_A)]);
        assert_eq!(d.mods.len(), 1);
        assert!(matches!(d.problems.as_slice(), [ModError::Duplicate { .. }]));
    }

    #[test]
    fn a_bad_linked_manifest_or_kind_is_a_problem() {
        let wasm = "id = \"w\"\nname = \"W\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n";
        let d = discover(None, &[linked("id = "), linked(wasm), linked(NATIVE_A)]);
        assert_eq!(d.mods.len(), 1);
        assert_eq!(d.mods[0].source, Source::Linked(2));
        assert!(matches!(&d.problems[0], ModError::Manifest { origin, .. } if origin == "a linked mod"));
        assert!(matches!(
            &d.problems[1],
            ModError::Manifest { source: ManifestError::KindSection { kind: ModKind::Wasm, section: "native" }, .. }
        ));
    }
}
