//! This exists only in Avenue. The original game has no mod system, so nothing matches this layer.
//! Plain `std` polling, no OS notification API, so it behaves the same on every OS: every
//! [`POLL_INTERVAL`] the watch takes a stamp of each file (modification time, length, and for small
//! files a hash of the bytes, so two writes within one mtime tick still differ). A change counts once
//! the new stamp is seen on two polls in a row ([`Scanner::poll`]), so a file still being written,
//! or missing for an instant between the two steps of a write-and-rename, raises nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use crate::choices::ChoiceStore;
use crate::names::{CHOICES_FILE, PACKAGE_EXTENSION, WASM_FILE};
use crate::paths::ModPaths;
use crate::runtime::{ModControl, ModControlTx};

/// How often the watch looks at the files.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// The folder of an unpacked mod whose `.wgsl` files are watched.
const SHADERS_DIR: &str = "shaders";
const SHADER_EXTENSION: &str = "wgsl";
/// Files up to this size are also hashed (choices and settings files are a few hundred bytes).
const HASHED_BYTES: u64 = 256 << 10;

/// What a file looks like on one poll; `None` (in the maps) is a file that is not there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    hash: Option<u64>,
}

/// FNV-1a over the bytes: cheap, and enough to tell two versions of a small text file apart.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// The stamp of a file now; `None` when it is not there (or cannot be read this instant: a rename in progress on
/// Windows, a permission flicker), which the debounce treats as "look again".
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let hash = if len <= HASHED_BYTES { Some(fnv1a(&std::fs::read(path).ok()?)) } else { None };
    Some(Stamp { modified: meta.modified().ok(), len, hash })
}

/// What a watched file is about.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Watched {
    Choices,
    Settings(String),
    Code(String),
    /// A `.wgsl` file under `<mods>/<id>/shaders/`.
    Shader(String),
}

/// One file's settled stamp, and the stamp it may be moving to.
#[derive(Clone, Copy, Debug)]
struct Track {
    settled: Option<Stamp>,
    /// A stamp different from `settled` seen on the previous poll; it settles when the next poll sees it again.
    // The outer `None` is "nothing pending"; `Some(None)` is a pending disappearance of the file.
    #[allow(clippy::option_option)]
    pending: Option<Option<Stamp>>,
}

/// The polling state, without the thread: [`Scanner::poll`] looks once and says what changed. The thread of
/// [`LiveWatcher`] calls it every [`POLL_INTERVAL`]; tests call it directly.
pub struct Scanner {
    paths: ModPaths,
    tracks: BTreeMap<PathBuf, (Watched, Track)>,
    /// The `enabled` set of the last choices file that parsed.
    enabled: BTreeSet<String>,
}

impl Scanner {
    /// A scanner whose baseline is the files as they are now: nothing that is already there raises a request.
    #[must_use]
    pub fn new(paths: ModPaths) -> Scanner {
        let mut scanner = Scanner { paths, tracks: BTreeMap::new(), enabled: BTreeSet::new() };
        scanner.enabled = scanner.read_enabled().unwrap_or_default();
        for (path, watched) in scanner.files() {
            let settled = stamp(&path);
            scanner.tracks.insert(path, (watched, Track { settled, pending: None }));
        }
        scanner
    }

    /// The `enabled` ids of the choices file; `None` when it does not parse (a half-written file: keep the last).
    fn read_enabled(&self) -> Option<BTreeSet<String>> {
        let choices = ChoiceStore::in_folder(&self.paths.settings_dir).load().ok()?;
        Some(choices.enabled().map(|id| id.as_str().to_owned()).collect())
    }

    /// Every file to watch now: the choices file, the settings files, the packages and the unpacked wasm mods.
    fn files(&self) -> Vec<(PathBuf, Watched)> {
        let mut files = vec![(self.paths.settings_dir.join(CHOICES_FILE), Watched::Choices)];
        for (path, stem) in entries(&self.paths.settings_dir) {
            if path.extension().is_some_and(|e| e == "toml") && path.file_name().is_some_and(|n| n != CHOICES_FILE) {
                files.push((path, Watched::Settings(stem)));
            }
        }
        for (path, stem) in entries(&self.paths.mods_dir) {
            if path.extension().is_some_and(|e| e == PACKAGE_EXTENSION) {
                files.push((path, Watched::Code(stem)));
            } else if path.is_dir() {
                for (shader, _) in entries(&path.join(SHADERS_DIR)) {
                    if shader.extension().is_some_and(|e| e == SHADER_EXTENSION) {
                        files.push((shader, Watched::Shader(stem.clone())));
                    }
                }
                files.push((path.join(WASM_FILE), Watched::Code(stem)));
            }
        }
        files
    }

    /// Looks once; the requests for the changes that settled on this poll, in path order.
    pub fn poll(&mut self) -> Vec<ModControl> {
        // Files that appeared since the last poll join with no settled stamp, so their first sighting is a change.
        for (path, watched) in self.files() {
            self.tracks.entry(path).or_insert((watched, Track { settled: None, pending: None }));
        }
        let mut changed: Vec<(PathBuf, Watched, bool)> = Vec::new();
        let mut gone = Vec::new();
        for (path, (watched, track)) in &mut self.tracks {
            let now = stamp(path);
            if now == track.settled {
                track.pending = None;
                continue;
            }
            if track.pending != Some(now) {
                // First sighting of this stamp: wait one poll for it to hold still.
                track.pending = Some(now);
                continue;
            }
            track.settled = now;
            track.pending = None;
            if now.is_none() && !matches!(watched, Watched::Choices) {
                gone.push(path.clone());
            }
            changed.push((path.clone(), watched.clone(), now.is_some()));
        }
        for path in gone {
            self.tracks.remove(&path);
        }
        let mut out = Vec::new();
        // The catalog of the packages, read once per poll and only when code changed.
        let mut catalog: Option<BTreeMap<PathBuf, String>> = None;
        for (path, watched, present) in changed {
            match watched {
                Watched::Choices => self.choices_changed(&mut out),
                // A removed settings file means the mod's defaults: it is read again all the same.
                Watched::Settings(id) => out.push(ModControl::SettingsChanged(id)),
                // A removed package is not a reload; the player disables it in choices.
                Watched::Code(stem) if present => {
                    let ids = catalog.get_or_insert_with(|| catalog_ids(&self.paths.mods_dir));
                    out.push(ModControl::Reload(code_mod_id(&path, stem, ids)));
                }
                Watched::Code(_) => {}
                // A shader edit, a new shader and a removed one all change what the mod draws.
                Watched::Shader(stem) => {
                    let folder = path.parent().and_then(Path::parent);
                    let reload = ModControl::Reload(folder.and_then(folder_manifest_id).unwrap_or(stem));
                    if !out.contains(&reload) {
                        out.push(reload);
                    }
                }
            }
        }
        out
    }

    /// The diff of the `enabled` set against the last one that parsed: disables first, then enables, each in id
    /// order (a swap of two mods frees its slot before it takes one).
    fn choices_changed(&mut self, out: &mut Vec<ModControl>) {
        let Some(now) = self.read_enabled() else { return };
        out.extend(self.enabled.difference(&now).cloned().map(ModControl::Disable));
        out.extend(now.difference(&self.enabled).cloned().map(ModControl::Enable));
        self.enabled = now;
    }
}

/// The manifest id of each package of the mods folder, as [`discover`](crate::discover) reads them
/// (the running set knows a mod by that id, not by its file name).
fn catalog_ids(mods_dir: &Path) -> BTreeMap<PathBuf, String> {
    let catalog = crate::discover(Some(mods_dir), &[]);
    let mut ids = BTreeMap::new();
    for available in &catalog.mods {
        if let crate::Source::Archive(path) = &available.source {
            ids.insert(path.clone(), available.manifest.id.as_str().to_owned());
        }
    }
    for (id, path) in &catalog.linked_archives {
        ids.insert(path.clone(), id.as_str().to_owned());
    }
    ids
}

/// The id of an unpacked mod folder: its `mod.toml`'s, when there is one that parses.
fn folder_manifest_id(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(crate::names::MANIFEST_FILE)).ok()?;
    crate::Manifest::parse(&text).ok().map(|m| m.id.as_str().to_owned())
}

/// The mod a changed code file belongs to: a package by the catalog (a duplicate id the catalog set
/// aside is read from the package itself), an unpacked `mod.wasm` by its folder's manifest; the file
/// or folder name when neither has a manifest that reads.
fn code_mod_id(path: &Path, stem: String, catalog: &BTreeMap<PathBuf, String>) -> String {
    if let Some(id) = catalog.get(path) {
        return id.clone();
    }
    if path.extension().is_some_and(|e| e == PACKAGE_EXTENSION) {
        return crate::Package::open(path).map_or(stem, |p| p.manifest().id.as_str().to_owned());
    }
    path.parent().and_then(folder_manifest_id).unwrap_or(stem)
}

/// The non-hidden entries of a folder with their file stems; nothing when it is not there.
fn entries(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(PathBuf, String)> = read
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| !path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')))
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_owned();
            Some((path, stem))
        })
        .collect();
    found.sort();
    found
}

/// The background thread of the watch. Dropping it (or [`LiveWatcher::stop`]) stops the thread and joins it.
pub struct LiveWatcher {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LiveWatcher {
    /// Starts polling the folders every `interval`; each request goes through `tx`. The thread ends by itself
    /// when the `Mods` behind `tx` is gone.
    ///
    /// # Errors
    /// When the OS refuses a new thread.
    pub fn start(paths: ModPaths, tx: ModControlTx, interval: Duration) -> std::io::Result<LiveWatcher> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new().name("mod-watch".to_owned()).spawn(move || {
            let mut scanner = Scanner::new(paths);
            // Short naps, so a stop is seen within a few milliseconds whatever the interval.
            let nap = interval.min(Duration::from_millis(25)).max(Duration::from_millis(1));
            'watch: while !flag.load(Ordering::Acquire) {
                let mut slept = Duration::ZERO;
                while slept < interval {
                    if flag.load(Ordering::Acquire) {
                        break 'watch;
                    }
                    std::thread::sleep(nap);
                    slept += nap;
                }
                for control in scanner.poll() {
                    if !tx.send(control) {
                        break 'watch;
                    }
                }
            }
        })?;
        Ok(LiveWatcher { stop, thread: Some(thread) })
    }

    /// Stops the thread and waits for it.
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Whether the thread is still running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|thread| !thread.is_finished())
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for LiveWatcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write through a temporary file and a rename, as the launcher and `ChoiceStore::save` write.
    fn write_atomic(path: &Path, text: &str) {
        crate::choices::write_atomic(path, text).unwrap();
    }

    fn folders() -> (tempfile::TempDir, ModPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = ModPaths { mods_dir: dir.path().join("Mods"), settings_dir: dir.path().join("ModSettings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        (dir, paths)
    }

    /// Two polls: a change settles on the second sighting.
    fn settle(scanner: &mut Scanner) -> Vec<ModControl> {
        let first = scanner.poll();
        assert!(first.is_empty(), "a change waits one poll: {first:?}");
        scanner.poll()
    }

    #[test]
    fn files_already_there_raise_nothing() {
        let (_dir, paths) = folders();
        write_atomic(&paths.settings_dir.join(CHOICES_FILE), "enabled = [\"a\"]\n");
        write_atomic(&paths.settings_dir.join("a.toml"), "x = 1\n");
        std::fs::write(paths.mods_dir.join("a.citymod"), b"zip").unwrap();
        let mut scanner = Scanner::new(paths);
        assert!(scanner.poll().is_empty());
        assert!(scanner.poll().is_empty());
    }

    #[test]
    fn a_choices_write_enables_and_disables_the_ids_that_changed() {
        let (_dir, paths) = folders();
        let choices = paths.settings_dir.join(CHOICES_FILE);
        write_atomic(&choices, "enabled = [\"a\", \"b\"]\n");
        let mut scanner = Scanner::new(paths);
        write_atomic(&choices, "enabled = [\"b\", \"c\", \"d\"]\ntrusted = []\n");
        assert_eq!(
            settle(&mut scanner),
            [ModControl::Disable("a".into()), ModControl::Enable("c".into()), ModControl::Enable("d".into())]
        );
        // The same set written again (a trust change) is no request.
        write_atomic(&choices, "enabled = [\"b\", \"c\", \"d\"]\ntrusted = [\"c@1.0.0\"]\n");
        assert!(settle(&mut scanner).is_empty());
    }

    #[test]
    fn a_choices_file_that_does_not_parse_keeps_the_last_set() {
        let (_dir, paths) = folders();
        let choices = paths.settings_dir.join(CHOICES_FILE);
        write_atomic(&choices, "enabled = [\"a\"]\n");
        let mut scanner = Scanner::new(paths);
        write_atomic(&choices, "enabled = [\"a\", ");
        assert!(settle(&mut scanner).is_empty());
        write_atomic(&choices, "enabled = []\n");
        assert_eq!(settle(&mut scanner), [ModControl::Disable("a".into())]);
    }

    #[test]
    fn a_settings_write_is_settings_changed() {
        let (_dir, paths) = folders();
        let settings = paths.settings_dir.join("traffic_plus.toml");
        write_atomic(&settings, "speed = 1\n");
        let mut scanner = Scanner::new(paths);
        // Same length, so only the bytes tell the versions apart.
        write_atomic(&settings, "speed = 2\n");
        assert_eq!(settle(&mut scanner), [ModControl::SettingsChanged("traffic_plus".into())]);
        // A new settings file is a change too.
        write_atomic(&scanner.paths.settings_dir.join("other.toml"), "on = true\n");
        assert_eq!(settle(&mut scanner), [ModControl::SettingsChanged("other".into())]);
    }

    /// Behaviour: editing, adding or removing a `.wgsl` under an unpacked mod's `shaders/` is one `Reload` per poll;
    /// other files there are not watched. Why: port-only live shader hot-reload (the original has no mods).
    #[test]
    fn a_shader_edit_in_an_unpacked_mod_is_a_reload() {
        let (_dir, paths) = folders();
        let shaders = paths.mods_dir.join("glow").join("shaders");
        std::fs::create_dir_all(&shaders).unwrap();
        write_atomic(&shaders.join("post.wgsl"), "fn a() {}\n");
        write_atomic(&shaders.join("notes.txt"), "x\n");
        let mut scanner = Scanner::new(paths);
        write_atomic(&shaders.join("post.wgsl"), "fn b() {}\n");
        write_atomic(&shaders.join("fog.wgsl"), "fn c() {}\n");
        assert_eq!(settle(&mut scanner), [ModControl::Reload("glow".into())]);
        write_atomic(&shaders.join("notes.txt"), "y\n");
        assert!(settle(&mut scanner).is_empty());
        std::fs::remove_file(shaders.join("fog.wgsl")).unwrap();
        assert_eq!(settle(&mut scanner), [ModControl::Reload("glow".into())]);
    }

    /// Behaviour: the running set knows a mod by its manifest `id`, so a package or an unpacked folder whose file
    /// name is not the id reloads that id (a `ModernCamera-v2.citymod` with `id = "modern_camera"`).
    #[test]
    fn a_reload_names_the_manifest_id_not_the_file_name() {
        use std::io::Write as _;
        let (_dir, paths) = folders();
        let manifest = |id: &str| {
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n")
        };
        let write_package = |path: &Path, text: &str| {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
            zip.start_file(crate::names::MANIFEST_FILE, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap();
        };
        let package = paths.mods_dir.join("ModernCamera-v2.citymod");
        write_package(&package, &manifest("modern_camera"));
        let folder = paths.mods_dir.join("cam-dev");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(crate::names::MANIFEST_FILE), manifest("cam_dev_id")).unwrap();
        let mut scanner = Scanner::new(paths.clone());
        write_package(&package, &format!("{}description = \"v2\"\n", manifest("modern_camera")));
        assert_eq!(settle(&mut scanner), [ModControl::Reload("modern_camera".into())]);
        std::fs::write(folder.join(WASM_FILE), b"\0asm").unwrap();
        assert_eq!(settle(&mut scanner), [ModControl::Reload("cam_dev_id".into())]);
    }

    #[test]
    fn a_rebuilt_package_or_wasm_is_a_reload() {
        let (_dir, paths) = folders();
        let package = paths.mods_dir.join("hot.citymod");
        std::fs::write(&package, b"v1").unwrap();
        std::fs::create_dir_all(paths.mods_dir.join("dev")).unwrap();
        let mut scanner = Scanner::new(paths.clone());
        let tmp = paths.mods_dir.join(".hot.citymod.tmp");
        std::fs::write(&tmp, b"version two").unwrap();
        std::fs::rename(&tmp, &package).unwrap();
        assert_eq!(settle(&mut scanner), [ModControl::Reload("hot".into())]);
        std::fs::write(paths.mods_dir.join("dev").join(WASM_FILE), b"\0asm").unwrap();
        assert_eq!(settle(&mut scanner), [ModControl::Reload("dev".into())]);
        // A removed package raises nothing.
        std::fs::remove_file(&package).unwrap();
        assert!(settle(&mut scanner).is_empty());
    }

    #[test]
    fn a_file_missing_for_one_poll_mid_rename_raises_nothing() {
        let (_dir, paths) = folders();
        let settings = paths.settings_dir.join("m.toml");
        write_atomic(&settings, "a = 1\n");
        let mut scanner = Scanner::new(paths);
        let aside = settings.with_extension("toml.old");
        std::fs::rename(&settings, &aside).unwrap();
        assert!(scanner.poll().is_empty(), "missing on one poll only");
        std::fs::rename(&aside, &settings).unwrap();
        assert!(scanner.poll().is_empty());
        assert!(scanner.poll().is_empty());
    }

    #[test]
    fn a_file_still_changing_waits_until_it_holds_still() {
        let (_dir, paths) = folders();
        let settings = paths.settings_dir.join("m.toml");
        write_atomic(&settings, "a = 1\n");
        let mut scanner = Scanner::new(paths);
        write_atomic(&settings, "a = 22\n");
        assert!(scanner.poll().is_empty());
        write_atomic(&settings, "a = 333\n");
        assert!(scanner.poll().is_empty(), "moved again: still pending");
        assert_eq!(scanner.poll(), [ModControl::SettingsChanged("m".into())]);
    }

    #[test]
    fn the_thread_sends_requests_and_stops() {
        let (_dir, paths) = folders();
        let (tx, rx) = crate::runtime::live::channel_for_tests();
        let watcher = LiveWatcher::start(paths.clone(), tx, Duration::from_millis(5)).unwrap();
        assert!(watcher.is_running());
        // Give the thread its baseline before the write.
        std::thread::sleep(Duration::from_millis(50));
        write_atomic(&paths.settings_dir.join("m.toml"), "a = 1\n");
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, ModControl::SettingsChanged("m".into()));
        watcher.stop();
    }
}
