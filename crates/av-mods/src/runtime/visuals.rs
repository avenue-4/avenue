//! What the mods change of how the city looks, beyond render hints: the free camera (who turned it
//! on, so the game's camera comes back when that mod goes) and the WGSL shaders and shader
//! parameters of the `shaders` capability.
//!
//! This exists only in Avenue: the original game has no mod API and no free camera or programmable
//! shaders. The renderer side lives in `av_render::free_camera` and
//! `graphic::wgpu_driver::shaders`; this crate only keeps the checked requests and hands them to
//! the game through `WorldCommand`s and [`ActiveShaders`].

use std::path::Path;

use avenue_mod_api::{SHADER_PARAMS, SHADER_SLOTS};

use super::mods::LoadedMod;
use crate::id::ModId;
use crate::manifest::{Capability, Manifest, ShaderSlot};
use crate::package::Package;
use crate::paths::ModPaths;

/// The biggest `[[shader]]` file the host reads, in bytes.
pub const SHADER_BYTES: usize = 256 << 10;

/// One shader file of a loaded mod, read at load (or reload) time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveShader {
    pub mod_id: ModId,
    pub slot: ShaderSlot,
    /// The path inside the package, as `mod.toml` names it.
    pub file: String,
    /// The WGSL text.
    pub source: String,
}

/// The shaders of the running mods, in load order, and a revision that goes up each time the list changes, so the
/// game only hands the renderer a new set when there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveShaders {
    shaders: Vec<ActiveShader>,
    revision: u64,
}

impl ActiveShaders {
    /// Every shader, in load order (a later mod's file for the same slot comes later and wins).
    #[must_use]
    pub fn shaders(&self) -> &[ActiveShader] {
        &self.shaders
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shaders.is_empty()
    }

    /// Goes up by one each time [`ActiveShaders::shaders`] changes.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Replaces the list; the revision goes up only when it differs.
    pub fn replace(&mut self, shaders: Vec<ActiveShader>) {
        if shaders != self.shaders {
            self.shaders = shaders;
            self.revision += 1;
        }
    }
}

/// The session's free camera and shader parameter state.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Visuals {
    /// The mod whose `SetCameraMode(Free)` is in force; `None` while the game's camera is on.
    pub camera_owner: Option<ModId>,
    /// The frame block's mod parameters and the mod that set each.
    pub params: [[f32; 4]; SHADER_PARAMS as usize],
    pub param_owners: [Option<ModId>; SHADER_PARAMS as usize],
    /// Goes up on every parameter change.
    pub params_revision: u64,
    /// The sun path a mod set (`CameraCommand::SetSunPath`, already clamped) and that mod; `None` keeps the game's sun.
    pub sun_path: Option<(avenue_mod_api::SunPath, ModId)>,
}

impl Visuals {
    /// Stores a parameter that passed `avenue_mod_api::camera::shader_param_ok`.
    pub(crate) fn set_param(&mut self, index: u8, value: [f32; 4], by: &ModId) {
        let i = usize::from(index);
        if i < self.params.len() {
            self.params[i] = value;
            self.param_owners[i] = Some(by.clone());
            self.params_revision += 1;
        }
    }

    /// Stores the sun path of a mod (already clamped), or gives the game's sun back with `None`.
    pub(crate) fn set_sun_path(&mut self, path: Option<avenue_mod_api::SunPath>, by: &ModId) {
        self.sun_path = path.map(|path| (path, by.clone()));
    }

    /// Forgets what a mod that is going away set: its parameters go back to zero and its sun path goes. Returns
    /// whether it held the free camera (the caller then turns the game's camera back on).
    pub(crate) fn release(&mut self, id: &ModId) -> bool {
        if self.sun_path.as_ref().is_some_and(|(_, owner)| owner == id) {
            self.sun_path = None;
        }
        for (value, owner) in self.params.iter_mut().zip(self.param_owners.iter_mut()) {
            if owner.as_ref() == Some(id) {
                *value = [0.0; 4];
                *owner = None;
                self.params_revision += 1;
            }
        }
        if self.camera_owner.as_ref() == Some(id) {
            self.camera_owner = None;
            return true;
        }
        false
    }
}

/// The slot number `SetShaderParam` uses for a manifest slot (`avenue_mod_api::camera::SHADER_SLOTS` order).
#[must_use]
pub fn slot_number(slot: ShaderSlot) -> u8 {
    let n = ShaderSlot::ALL.iter().position(|s| *s == slot).unwrap_or(0);
    debug_assert!(n < usize::from(SHADER_SLOTS));
    u8::try_from(n).unwrap_or(0)
}

/// Reads the `[[shader]]` files of a mod: from the unpacked folder `<mods>/<id>/<file>` when it is there (a mod
/// author's working copy, which the live watch follows), else from the mod's package. A mod without the
/// `shaders` capability gets none. Each file that cannot be read, is over [`SHADER_BYTES`] or is not UTF-8 is
/// left out and reported in the returned lines.
pub(crate) fn read_shaders(
    manifest: &Manifest,
    allowed: bool,
    package: Option<&Package>,
    paths: Option<&ModPaths>,
) -> (Vec<ActiveShader>, Vec<String>) {
    let mut shaders = Vec::new();
    let mut problems = Vec::new();
    if manifest.shaders.is_empty() {
        return (shaders, problems);
    }
    if !allowed {
        problems.push(format!(
            "its shaders were left out: the manifest does not list the capability \"{}\"",
            Capability::Shaders
        ));
        return (shaders, problems);
    }
    let folder = paths.map(|p| p.mods_dir.join(manifest.id.as_str()));
    for shader in &manifest.shaders {
        let bytes = match read_one(folder.as_deref(), package, &shader.file, SHADER_BYTES as u64 + 1) {
            Ok(bytes) => bytes,
            Err(why) => {
                problems.push(format!("the shader {} was left out: {why}", shader.file));
                continue;
            }
        };
        if bytes.len() > SHADER_BYTES {
            problems.push(format!("the shader {} is over the {SHADER_BYTES} byte cap; it was left out", shader.file));
            continue;
        }
        match String::from_utf8(bytes) {
            Ok(source) => shaders.push(ActiveShader {
                mod_id: manifest.id.clone(),
                slot: shader.slot,
                file: shader.file.clone(),
                source,
            }),
            Err(_) => problems.push(format!("the shader {} is not UTF-8; it was left out", shader.file)),
        }
    }
    (shaders, problems)
}

/// Reads at most `limit` bytes of one shader file: a longer file comes back as `limit` bytes, never more.
fn read_one(folder: Option<&Path>, package: Option<&Package>, file: &str, limit: u64) -> Result<Vec<u8>, String> {
    // The manifest checked that `file` is a relative '/' path with no '..', so the join stays inside the folder.
    if let Some(path) = folder.map(|f| f.join(file)).filter(|p| p.is_file()) {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|file| file.take(limit).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        return Ok(bytes);
    }
    match package {
        Some(package) => package.read_limited(file, limit).map_err(|e| e.to_string()),
        None => Err("the mod has no package or unpacked folder to read it from".to_owned()),
    }
}

/// Loads a mod's shaders into it, logging what was left out.
pub(crate) fn load_shaders(loaded: &mut LoadedMod, manifest: &Manifest, paths: Option<&ModPaths>) {
    let allowed = loaded.allows(Capability::Shaders);
    let (shaders, problems) = read_shaders(manifest, allowed, loaded.package.as_ref(), paths);
    loaded.shaders = shaders;
    for line in problems {
        loaded.push_log(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasing_a_mod_zeroes_its_params_and_hands_back_the_camera() {
        let a = ModId::new("cam_a").unwrap();
        let b = ModId::new("cam_b").unwrap();
        let mut v = Visuals { camera_owner: Some(a.clone()), ..Visuals::default() };
        v.set_param(3, [1.0; 4], &a);
        v.set_param(4, [2.0; 4], &b);
        assert!(!v.release(&b));
        assert_eq!(v.params[4], [0.0; 4]);
        assert_eq!(v.params[3], [1.0; 4]);
        assert!(v.release(&a));
        assert_eq!(v.params[3], [0.0; 4]);
        assert_eq!(v.camera_owner, None);
    }

    #[test]
    fn the_revision_moves_only_when_the_list_changes() {
        let mut active = ActiveShaders::default();
        active.replace(Vec::new());
        assert_eq!(active.revision(), 0);
        let shader = ActiveShader {
            mod_id: ModId::new("glow").unwrap(),
            slot: ShaderSlot::Post,
            file: "shaders/p.wgsl".into(),
            source: "fn x() {}".into(),
        };
        active.replace(vec![shader.clone()]);
        active.replace(vec![shader]);
        assert_eq!(active.revision(), 1);
    }

    #[test]
    fn an_oversized_loose_shader_is_read_only_up_to_the_cap_and_left_out() {
        let dir = tempfile::tempdir().expect("folder");
        let file = dir.path().join("big.wgsl");
        std::fs::write(&file, vec![b'a'; SHADER_BYTES * 4]).expect("written");
        let bytes = read_one(Some(dir.path()), None, "big.wgsl", SHADER_BYTES as u64 + 1).expect("read");
        assert_eq!(bytes.len(), SHADER_BYTES + 1, "never reads past the cap by more than the probe byte");
    }

    #[test]
    fn an_oversized_packaged_shader_is_refused_before_it_is_inflated() {
        use std::io::Write;
        let dir = tempfile::tempdir().expect("folder");
        let path = dir.path().join("m.citymod");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("file"));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(crate::names::MANIFEST_FILE, options).expect("start");
        zip.write_all(b"id = \"m\"\nname = \"m\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n")
            .expect("write");
        zip.start_file("big.wgsl", options).expect("start");
        zip.write_all(&vec![b'a'; 4 << 20]).expect("write");
        zip.finish().expect("finish");
        let package = Package::open(&path).expect("opens");
        assert!(read_one(None, Some(&package), "big.wgsl", SHADER_BYTES as u64 + 1).is_err());
    }
}
