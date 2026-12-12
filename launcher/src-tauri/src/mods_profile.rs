//! The mods profile of a launch profile: which kinds of package a launch may build and load.
//!
//! `compatibility` (the default) is the launcher of every earlier release: native mods published as source are
//! built on this computer and indexed for the engine. `wasm-only` never builds or loads native code: the launcher
//! never probes, installs or runs a compiler, never writes a native index, and tells the engine
//! (`AVENUE_MODS_PROFILE=wasm-only`, `av_mods::ModsProfile`) to refuse native packages too. A native package, and
//! every package that needs one (directly or through another, optional dependencies exempt), is shown as
//! incompatible with the reason. Wasm and content packages are unaffected.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::mods::ModInfo;

/// `av_mods::PROFILE_ENV`: the environment variable the engine reads its mods profile from.
pub const PROFILE_ENV: &str = "AVENUE_MODS_PROFILE";

/// Which kinds of package a launch profile may build and load (`av_mods::ModsProfile`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModsProfile {
    /// Every kind builds and loads, native packages included.
    #[default]
    Compatibility,
    /// Native packages and the packages that need them are refused; wasm and content packages load.
    WasmOnly,
}

impl ModsProfile {
    /// The profile's name, as `AVENUE_MODS_PROFILE` spells it.
    pub const fn name(self) -> &'static str {
        match self {
            ModsProfile::Compatibility => "compatibility",
            ModsProfile::WasmOnly => "wasm-only",
        }
    }

    /// Whether native code may be built (and a compiler looked for or installed) under this profile.
    pub const fn builds_native(self) -> bool {
        matches!(self, ModsProfile::Compatibility)
    }

    /// The variable a launch passes the engine: only `wasm-only` is named, so a compatibility launch runs exactly
    /// as before.
    pub fn launch_env(self) -> Option<(String, String)> {
        (!self.builds_native()).then(|| (PROFILE_ENV.to_owned(), self.name().to_owned()))
    }

    /// Refuses `what` (a build, a compiler check or install) when this profile never builds native code.
    pub fn allow_native_work(self, what: &str) -> Result<(), String> {
        if self.builds_native() {
            return Ok(());
        }
        Err(format!(
            "{what} is turned off: this profile only loads WASM and content mods and never builds native code \
             (mods profile {}; switch the profile's mods to compatibility to build it)",
            self.name()
        ))
    }
}

/// Every mod of `mods` this profile refuses, by id, with the reason the player sees: each native package, then
/// (until nothing changes) each package with a required dependency already refused. Empty for compatibility.
pub fn refusals(profile: ModsProfile, mods: &[ModInfo]) -> BTreeMap<String, String> {
    let mut refused = BTreeMap::new();
    if profile.builds_native() {
        return refused;
    }
    for m in mods.iter().filter(|m| m.manifest.kind == "native") {
        refused.insert(
            m.manifest.id.clone(),
            "incompatible with WASM-only: it is a native package, and this profile never builds or loads native code"
                .to_owned(),
        );
    }
    // A dependent may come before its dependency in the list: repeat until no more mod is refused.
    loop {
        let mut grew = false;
        for m in mods {
            if refused.contains_key(&m.manifest.id) {
                continue;
            }
            let needed = m
                .manifest
                .dependencies
                .keys()
                .filter(|id| !m.manifest.optional_dependencies.contains(id))
                .find(|id| refused.contains_key(*id))
                .cloned();
            if let Some(dep) = needed {
                let why = format!("incompatible with WASM-only: it needs {dep}, which this profile does not load");
                refused.insert(m.manifest.id.clone(), why);
                grew = true;
            }
        }
        if !grew {
            return refused;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods;
    use std::io::Write;
    use std::path::PathBuf;

    fn package(text: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file(mods::MANIFEST_FILE, opts).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    /// A mods folder: a native package, a content package that needs it, a wasm package that needs that one
    /// (listed first, so the refusal has to travel backwards), a wasm package that only optionally needs the
    /// native one, and a plain content package.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            let root = std::env::temp_dir().join(format!("avenue-mods-profile-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(root.join("mods")).unwrap();
            std::fs::create_dir_all(root.join("settings")).unwrap();
            let head = |id: &str, kind: &str| {
                format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"{kind}\"\n")
            };
            let files = [
                ("a_wasm_user", head("a_wasm_user", "wasm") + "[dependencies]\nm_content_user = \"^1\"\n"),
                ("m_content_user", head("m_content_user", "content") + "[dependencies]\nn_native = \"^1\"\n"),
                ("n_native", head("n_native", "native") + "[native]\nbuild = \"source\"\n"),
                (
                    "o_optional",
                    head("o_optional", "wasm") + "[dependencies.n_native]\nversion = \"^1\"\noptional = true\n",
                ),
                ("p_plain", head("p_plain", "content")),
            ];
            for (id, text) in files {
                std::fs::write(root.join("mods").join(format!("{id}.citymod")), package(&text)).unwrap();
            }
            Folder(root)
        }

        fn list(&self) -> mods::ModList {
            mods::list(None, &self.0.join("mods"), &self.0.join("settings"), true)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Behaviour: under wasm-only the native package and every package that needs it (directly or through
    /// another, whatever the list order) is refused with a reason naming WASM-only; a package that only optionally
    /// needs it, and the wasm and content packages, are not. Under compatibility nothing is refused.
    /// Why: the engine refuses exactly these (`av_mods` `apply_profile`); the launcher must show the same set
    /// before the launch, not let the player find out from the engine's log.
    #[test]
    fn wasm_only_refuses_native_packages_and_their_dependents() {
        let folder = Folder::new();
        let list = folder.list();
        assert_eq!(list.mods.len(), 5, "{:?}", list.problems);
        let refused = refusals(ModsProfile::WasmOnly, &list.mods);
        assert_eq!(
            refused.keys().map(String::as_str).collect::<Vec<_>>(),
            ["a_wasm_user", "m_content_user", "n_native"]
        );
        assert!(refused.values().all(|why| why.contains("WASM-only")), "{refused:?}");
        assert!(refused["n_native"].contains("native"), "{refused:?}");
        assert!(refused["m_content_user"].contains("n_native"), "it names what it needs: {refused:?}");
        assert!(refused["a_wasm_user"].contains("m_content_user"), "{refused:?}");

        assert!(refusals(ModsProfile::Compatibility, &list.mods).is_empty());
    }

    /// Behaviour: the Mods page of a WASM-only profile marks each refused package incompatible with its reason and
    /// offers no build for the native one (no build state); the others are untouched. A compatibility page is
    /// the page of before: nothing incompatible, the native package still offers its build.
    /// Why: the player has to see why a mod will not load before launching, and a build button would ask for a
    /// compiler this profile never uses.
    #[test]
    fn the_mods_page_marks_refused_packages_incompatible() {
        let folder = Folder::new();
        let marked = folder.list().with_mods_profile(ModsProfile::WasmOnly);
        assert_eq!(marked.mods_profile, ModsProfile::WasmOnly);
        let state = |list: &mods::ModList, id: &str| {
            let m = list.mods.iter().find(|m| m.manifest.id == id).unwrap();
            (m.incompatible.clone(), m.build_state.is_some())
        };
        for id in ["n_native", "m_content_user", "a_wasm_user"] {
            let (why, offers_build) = state(&marked, id);
            assert!(why.is_some_and(|w| w.contains("WASM-only")), "{id}");
            assert!(!offers_build, "{id}");
        }
        assert_eq!(state(&marked, "p_plain"), (None, false));
        assert_eq!(state(&marked, "o_optional"), (None, false));
        let json = serde_json::to_value(&marked).unwrap();
        assert_eq!(json["modsProfile"], "wasm-only");
        assert!(json["mods"].as_array().unwrap().iter().any(|m| m["incompatible"].is_string()));

        let compat = folder.list().with_mods_profile(ModsProfile::Compatibility);
        assert_eq!(compat.mods_profile, ModsProfile::Compatibility);
        assert!(compat.mods.iter().all(|m| m.incompatible.is_none()));
        assert_eq!(state(&compat, "n_native"), (None, true), "the native package still offers its build");
        let json = serde_json::to_value(&compat).unwrap();
        assert!(json["mods"].as_array().unwrap().iter().all(|m| m.get("incompatible").is_none()));
    }

    /// Behaviour: only wasm-only names itself to the engine; it never allows native work, and its refusal says why
    /// and how to get native mods back; compatibility allows it and passes nothing.
    /// Why: a compatibility launch must run exactly as before, and a refused build must not look like a failure.
    #[test]
    fn only_wasm_only_reaches_the_engine_and_refuses_native_work() {
        assert_eq!(
            ModsProfile::WasmOnly.launch_env(),
            Some(("AVENUE_MODS_PROFILE".to_owned(), "wasm-only".to_owned()))
        );
        assert_eq!(ModsProfile::Compatibility.launch_env(), None);
        let err = ModsProfile::WasmOnly.allow_native_work("Building native code").unwrap_err();
        assert!(err.contains("Building native code") && err.contains("WASM") && err.contains("compatibility"), "{err}");
        assert_eq!(ModsProfile::Compatibility.allow_native_work("Building native code"), Ok(()));
        assert_eq!(ModsProfile::default(), ModsProfile::Compatibility);
        assert_eq!(serde_json::to_string(&ModsProfile::WasmOnly).unwrap(), "\"wasm-only\"");
    }
}
