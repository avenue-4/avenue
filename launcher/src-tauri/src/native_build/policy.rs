//! What a native source may ask of the build, checked before anything runs, and the exact build that follows.
//!
//! These rules mirror the registry's, so a package the registry accepted is accepted here too:
//! - `mod.toml` is a native mod built from source (`kind = "native"`, `[native] build = "source"`) and names the
//!   same mod and version as the signed package;
//! - `Cargo.toml` and `Cargo.lock` exist, the package is the one the package manifest names, and its library is a
//!   `cdylib`;
//! - no `[patch]`, `[replace]`, `cargo-features` or workspace members, and no `.cargo/` folder anywhere in the
//!   source: cargo configuration comes from the launcher alone;
//! - every path the manifest names (path dependencies, `build`, target paths) stays inside the source;
//! - every locked package is either part of the source, from crates.io with a checksum and vendored in `deps/`, or
//!   a git source vendored in `deps/vendor`.
//!
//! The build then runs offline against the vendored dependencies only (`--offline --locked` and a generated
//! `--config` that replaces every source with the vendored one), with a cleared environment.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::extract::Extracted;
use super::toolchain::Toolchain;

/// The crates.io source as `Cargo.lock` spells it.
const CRATES_IO: [&str; 2] =
    ["registry+https://github.com/rust-lang/crates.io-index", "sparse+https://index.crates.io/"];
/// The name of the vendored source in the generated cargo config.
const VENDORED: &str = "avenue-vendored";
/// The oldest macOS the engine runs on.
const MACOS_DEPLOYMENT_TARGET: &str = "11.0";

/// Why a source is refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PolicyError {
    /// A required file is missing.
    Missing(String),
    /// `mod.toml` does not describe a native mod built from this source.
    ModManifest(String),
    /// `Cargo.toml` or `Cargo.lock` cannot be read.
    Manifest(String),
    /// The library is not a `cdylib`.
    NotCdylib,
    /// Something the policy never allows (`[patch]`, `.cargo/`, ...).
    Forbidden(String),
    /// A path leads out of the source.
    Escape(String),
    /// A locked package is not available offline.
    Unvendored(String),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(what) => write!(f, "{what} is missing"),
            Self::ModManifest(why) => write!(f, "mod.toml: {why}"),
            Self::Manifest(why) => write!(f, "{why}"),
            Self::NotCdylib => write!(f, "the library is not built as a cdylib"),
            Self::Forbidden(what) => write!(f, "{what} is not allowed"),
            Self::Escape(path) => write!(f, "the path {path:?} leads out of the source"),
            Self::Unvendored(what) => write!(f, "{what} is not vendored in the package"),
        }
    }
}

impl std::error::Error for PolicyError {}

/// One `[[package]]` of `Cargo.lock`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedPackage {
    pub name: String,
    pub version: String,
    /// `None` for a package of the source itself.
    pub source: Option<String>,
}

/// The build a checked source gets.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildPlan {
    /// The mod's source tree, holding `Cargo.toml`.
    pub crate_dir: PathBuf,
    pub package: String,
    /// The library's crate name.
    pub lib: String,
    pub target: String,
    pub locked: Vec<LockedPackage>,
    /// The generated cargo config, also written to `config_path`.
    pub cargo_config: String,
    pub config_path: PathBuf,
    pub cargo: PathBuf,
    /// The arguments after `cargo`.
    pub args: Vec<OsString>,
    /// The whole environment of the build; nothing else is inherited.
    pub env: Vec<(OsString, OsString)>,
    /// `CARGO_TARGET_DIR`.
    pub target_dir: PathBuf,
}

impl BuildPlan {
    /// Where cargo leaves the library.
    pub fn library_path(&self) -> PathBuf {
        self.target_dir.join(&self.target).join("release").join(library_file_name(&self.lib, &self.target))
    }

    /// The packages the source depends on (the locked packages that are not part of it).
    pub fn dependencies(&self) -> usize {
        self.locked.iter().filter(|p| p.source.is_some()).count()
    }
}

/// The file name of the `cdylib` named `lib` on `target`.
pub fn library_file_name(lib: &str, target: &str) -> String {
    if target.contains("windows") {
        format!("{lib}.dll")
    } else if target.contains("apple") {
        format!("lib{lib}.dylib")
    } else {
        format!("lib{lib}.so")
    }
}

/// Checks the unpacked source and writes the cargo config of its build to `<staging>/cargo-config.toml`.
pub fn plan(ex: &Extracted, tc: &Toolchain, staging: &Path, target: &str) -> Result<BuildPlan, PolicyError> {
    check_mod_manifest(ex)?;
    refuse_cargo_dirs(&ex.src_dir)?;
    let manifest_path = ex.src_dir.join("Cargo.toml");
    let lock_path = ex.src_dir.join("Cargo.lock");
    let manifest = read_toml(&manifest_path, "Cargo.toml")?;
    let lock = read_toml(&lock_path, "Cargo.lock")?;
    let lib = check_cargo_manifest(&manifest, ex)?;
    let locked = locked_packages(&lock)?;
    let config = vendored_config(&locked, &ex.deps_dir)?;
    let cargo_config = toml::to_string(&config).map_err(|e| PolicyError::Manifest(e.to_string()))?;

    let config_path = staging.join("cargo-config.toml");
    fs::write(&config_path, &cargo_config).map_err(|e| PolicyError::Manifest(format!("cargo config: {e}")))?;
    let target_dir = staging.join("t");
    let args: Vec<OsString> = vec![
        "build".into(),
        "--release".into(),
        "--offline".into(),
        "--locked".into(),
        "--lib".into(),
        "--manifest-path".into(),
        manifest_path.into_os_string(),
        "--target".into(),
        target.into(),
        "--message-format=json-render-diagnostics".into(),
        "--config".into(),
        config_path.clone().into_os_string(),
    ];
    Ok(BuildPlan {
        crate_dir: ex.src_dir.clone(),
        package: ex.manifest.package.clone(),
        lib,
        target: target.to_owned(),
        locked,
        cargo_config,
        config_path,
        cargo: tc.cargo.clone(),
        args,
        env: build_env(tc, staging, &ex.src_dir, target),
        target_dir,
    })
}

fn read_toml(path: &Path, what: &str) -> Result<toml::Table, PolicyError> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file()) {
        return Err(PolicyError::Missing(what.into()));
    }
    let text = fs::read_to_string(path).map_err(|e| PolicyError::Manifest(format!("{what}: {e}")))?;
    toml::from_str(&text).map_err(|e| PolicyError::Manifest(format!("{what}: {e}")))
}

fn check_mod_manifest(ex: &Extracted) -> Result<(), PolicyError> {
    let m = read_toml(&ex.package_dir.join("mod.toml"), "mod.toml")?;
    let text = |key: &str| m.get(key).and_then(toml::Value::as_str);
    if text("kind") != Some("native") {
        return Err(PolicyError::ModManifest("kind must be \"native\"".into()));
    }
    if text("id") != Some(ex.manifest.id.as_str()) {
        return Err(PolicyError::ModManifest(format!("the id is not {:?}", ex.manifest.id)));
    }
    if text("version") != Some(ex.manifest.version.as_str()) {
        return Err(PolicyError::ModManifest(format!("the version is not {:?}", ex.manifest.version)));
    }
    let build = m.get("native").and_then(|n| n.get("build")).and_then(toml::Value::as_str);
    if build != Some("source") {
        return Err(PolicyError::ModManifest("[native] build must be \"source\"".into()));
    }
    Ok(())
}

/// Refuses any `.cargo` folder (or file) in the source: it could point cargo at other sources or tools.
fn refuse_cargo_dirs(src: &Path) -> Result<(), PolicyError> {
    for entry in walkdir::WalkDir::new(src).follow_links(false) {
        let entry = entry.map_err(|e| PolicyError::Manifest(e.to_string()))?;
        if entry.file_name().to_string_lossy().eq_ignore_ascii_case(".cargo") {
            let shown = entry.path().strip_prefix(src).unwrap_or(entry.path()).display().to_string();
            return Err(PolicyError::Forbidden(format!("cargo configuration in the source ({shown})")));
        }
    }
    Ok(())
}

/// The path `relative` names inside `root`, if it stays inside it (checked without touching the disk).
fn inside(root: &Path, relative: &str) -> Result<PathBuf, PolicyError> {
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for c in Path::new(relative).components() {
        match c {
            Component::Normal(p) => parts.push(p),
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.pop().is_none() {
                    return Err(PolicyError::Escape(relative.into()));
                }
            }
            Component::RootDir | Component::Prefix(_) => return Err(PolicyError::Escape(relative.into())),
        }
    }
    Ok(parts.iter().fold(root.to_path_buf(), |p, c| p.join(c)))
}

/// Checks `Cargo.toml` and returns the library's crate name.
fn check_cargo_manifest(m: &toml::Table, ex: &Extracted) -> Result<String, PolicyError> {
    for key in ["patch", "replace", "cargo-features"] {
        if m.contains_key(key) {
            return Err(PolicyError::Forbidden(format!("[{key}] in Cargo.toml")));
        }
    }
    if let Some(ws) = m.get("workspace") {
        let ws = ws.as_table().ok_or_else(|| PolicyError::Manifest("[workspace] is not a table".into()))?;
        for key in ["members", "default-members", "exclude"] {
            if ws.get(key).and_then(toml::Value::as_array).is_some_and(|a| !a.is_empty()) {
                return Err(PolicyError::Forbidden(format!("workspace {key}")));
            }
        }
        if ws.contains_key("dependencies") {
            check_dependency_table(ws.get("dependencies"), &ex.src_dir)?;
        }
    }
    let package = m
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| PolicyError::Manifest("Cargo.toml has no [package]".into()))?;
    let name = package.get("name").and_then(toml::Value::as_str).unwrap_or_default();
    if name != ex.manifest.package {
        return Err(PolicyError::Manifest(format!(
            "Cargo.toml builds {name:?}, the package says {:?}",
            ex.manifest.package
        )));
    }
    if package.contains_key("workspace") {
        return Err(PolicyError::Forbidden("package.workspace".into()));
    }
    if let Some(build) = package.get("build").and_then(toml::Value::as_str) {
        inside(&ex.src_dir, build)?;
    }

    let lib = m.get("lib").and_then(toml::Value::as_table);
    let crate_types: Vec<&str> = lib
        .and_then(|l| l.get("crate-type").or_else(|| l.get("crate_type")))
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().filter_map(toml::Value::as_str).collect())
        .unwrap_or_default();
    if !crate_types.contains(&"cdylib") {
        return Err(PolicyError::NotCdylib);
    }
    let lib_name = lib
        .and_then(|l| l.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| name.replace('-', "_"));
    if lib_name != ex.manifest.lib {
        return Err(PolicyError::Manifest(format!(
            "the library is {lib_name:?}, the package says {:?}",
            ex.manifest.lib
        )));
    }

    // Every target path stays inside the source.
    if let Some(path) = lib.and_then(|l| l.get("path")).and_then(toml::Value::as_str) {
        inside(&ex.src_dir, path)?;
    }
    for kind in ["bin", "example", "test", "bench"] {
        for target in m.get(kind).and_then(toml::Value::as_array).into_iter().flatten() {
            if let Some(path) = target.get("path").and_then(toml::Value::as_str) {
                inside(&ex.src_dir, path)?;
            }
        }
    }
    for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
        check_dependency_table(m.get(table), &ex.src_dir)?;
    }
    for (_, target) in m.get("target").and_then(toml::Value::as_table).into_iter().flatten() {
        for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
            check_dependency_table(target.get(table), &ex.src_dir)?;
        }
    }
    Ok(lib_name)
}

fn check_dependency_table(deps: Option<&toml::Value>, src: &Path) -> Result<(), PolicyError> {
    for (name, dep) in deps.and_then(toml::Value::as_table).into_iter().flatten() {
        let Some(dep) = dep.as_table() else { continue };
        if let Some(path) = dep.get("path").and_then(toml::Value::as_str) {
            inside(src, path)?;
        }
        if let Some(registry) = dep.get("registry").or_else(|| dep.get("registry-index")) {
            return Err(PolicyError::Forbidden(format!("the dependency {name} from registry {registry}")));
        }
    }
    Ok(())
}

fn locked_packages(lock: &toml::Table) -> Result<Vec<LockedPackage>, PolicyError> {
    let packages = lock.get("package").and_then(toml::Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for p in &packages {
        let field = |k: &str| p.get(k).and_then(toml::Value::as_str).map(str::to_owned);
        let (Some(name), Some(version)) = (field("name"), field("version")) else {
            return Err(PolicyError::Manifest("Cargo.lock has a package without a name or version".into()));
        };
        let source = field("source");
        if let Some(src) = &source
            && CRATES_IO.contains(&src.as_str())
            && field("checksum").is_none_or(|c| c.len() != 64)
        {
            return Err(PolicyError::Unvendored(format!("{name} {version} (no checksum in Cargo.lock)")));
        }
        out.push(LockedPackage { name, version, source });
    }
    if out.is_empty() {
        return Err(PolicyError::Manifest("Cargo.lock lists no package".into()));
    }
    Ok(out)
}

fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// The cargo config that replaces crates.io and every git source with the package's vendored dependencies.
fn vendored_config(locked: &[LockedPackage], deps: &Path) -> Result<toml::Table, PolicyError> {
    let vendor = deps.join("vendor");
    let registry = deps.join("registry");
    let use_registry = fs::read_dir(&registry)
        .map(|rd| rd.filter_map(Result::ok).any(|e| e.file_name().to_string_lossy().ends_with(".crate")))
        .unwrap_or(false);
    let vendored =
        |p: &LockedPackage| is_dir(&vendor.join(format!("{}-{}", p.name, p.version))) || is_dir(&vendor.join(&p.name));

    let mut sources = toml::Table::new();
    let mut git_sources = HashSet::new();
    for p in locked {
        let Some(source) = &p.source else { continue };
        if CRATES_IO.contains(&source.as_str()) {
            let present = if use_registry {
                is_file(&registry.join(format!("{}-{}.crate", p.name, p.version)))
            } else {
                vendored(p)
            };
            if !present {
                return Err(PolicyError::Unvendored(format!("{} {}", p.name, p.version)));
            }
        } else if let Some(git) = source.strip_prefix("git+") {
            if use_registry || !vendored(p) {
                return Err(PolicyError::Unvendored(format!("the git dependency {} {}", p.name, p.version)));
            }
            git_sources.insert(git.to_owned());
        } else {
            return Err(PolicyError::Forbidden(format!("the dependency source {source}")));
        }
    }

    let mut crates_io = toml::Table::new();
    crates_io.insert("replace-with".into(), VENDORED.into());
    sources.insert("crates-io".into(), crates_io.into());
    let mut git_sources: Vec<_> = git_sources.into_iter().collect();
    git_sources.sort();
    for (i, git) in git_sources.iter().enumerate() {
        // `url?rev=...#commit`, as `cargo vendor` writes the replacement for it.
        let (url_part, _) = git.split_once('#').unwrap_or((git, ""));
        let (url, query) = url_part.split_once('?').unwrap_or((url_part, ""));
        let mut entry = toml::Table::new();
        entry.insert("git".into(), url.into());
        for pair in query.split('&').filter(|q| !q.is_empty()) {
            if let Some((key @ ("rev" | "tag" | "branch"), value)) = pair.split_once('=') {
                entry.insert(key.into(), value.into());
            }
        }
        entry.insert("replace-with".into(), VENDORED.into());
        sources.insert(format!("avenue-git-{i}"), entry.into());
    }
    let mut vendored_source = toml::Table::new();
    if use_registry {
        vendored_source.insert("local-registry".into(), registry.to_string_lossy().into_owned().into());
    } else {
        vendored_source.insert("directory".into(), vendor.to_string_lossy().into_owned().into());
    }
    sources.insert(VENDORED.into(), vendored_source.into());

    let mut net = toml::Table::new();
    net.insert("offline".into(), true.into());
    let mut config = toml::Table::new();
    config.insert("source".into(), sources.into());
    config.insert("net".into(), net.into());
    Ok(config)
}

/// The system directories a build may run tools from.
fn system_path() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
        vec![root.join("System32"), root.clone()]
    }
    #[cfg(not(windows))]
    {
        ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].iter().map(PathBuf::from).collect()
    }
}

/// Variables passed through from the launcher's environment because the system linker needs them to be found.
const PASS_THROUGH: &[&str] = if cfg!(windows) {
    &[
        "SystemRoot",
        "SystemDrive",
        "windir",
        "ComSpec",
        "PATHEXT",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
    ]
} else if cfg!(target_os = "macos") {
    &["DEVELOPER_DIR"]
} else {
    &[]
};

/// The whole environment of a build: nothing else from the launcher's environment is inherited.
pub fn build_env(tc: &Toolchain, staging: &Path, src: &Path, target: &str) -> Vec<(OsString, OsString)> {
    let tmp = staging.join("tmp");
    let mut path = vec![tc.bin_dir.clone()];
    path.extend(system_path());
    let jobs = std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(1).max(1);
    let sep = "\u{1f}";
    let mut rustflags = format!(
        "--remap-path-prefix={}=/avenue/src{sep}--remap-path-prefix={}=/avenue/build",
        src.display(),
        staging.display()
    );
    if target.ends_with("-windows-msvc") {
        rustflags.push_str(sep);
        rustflags.push_str("-Ctarget-feature=+crt-static");
    }

    let mut env: Vec<(OsString, OsString)> = vec![
        ("PATH".into(), std::env::join_paths(path).unwrap_or_default()),
        ("HOME".into(), staging.join("home").into_os_string()),
        ("TMPDIR".into(), tmp.clone().into_os_string()),
        ("TEMP".into(), tmp.clone().into_os_string()),
        ("TMP".into(), tmp.into_os_string()),
        ("CARGO_HOME".into(), staging.join("ch").into_os_string()),
        ("CARGO_TARGET_DIR".into(), staging.join("t").into_os_string()),
        ("RUSTC".into(), tc.rustc.clone().into_os_string()),
        ("RUSTC_WRAPPER".into(), "".into()),
        ("RUSTC_WORKSPACE_WRAPPER".into(), "".into()),
        ("CARGO_NET_OFFLINE".into(), "true".into()),
        ("CARGO_TERM_COLOR".into(), "never".into()),
        ("CARGO_INCREMENTAL".into(), "0".into()),
        ("CARGO_BUILD_JOBS".into(), jobs.to_string().into()),
        ("CARGO_ENCODED_RUSTFLAGS".into(), rustflags.into()),
    ];
    if target.contains("apple") {
        env.push(("MACOSX_DEPLOYMENT_TARGET".into(), MACOS_DEPLOYMENT_TARGET.into()));
    }
    if let (Some(home), Some(name)) = (&tc.rustup_home, &tc.rustup_toolchain) {
        env.push(("RUSTUP_HOME".into(), home.clone().into_os_string()));
        env.push(("RUSTUP_TOOLCHAIN".into(), name.into()));
    }
    for key in PASS_THROUGH {
        if let Some(value) = std::env::var_os(key) {
            env.push(((*key).into(), value));
        }
    }
    env
}

/// The cargo configuration files above `dir` that cargo would read besides the launcher's. They cannot be switched
/// off, so the launcher logs them as a warning with each build.
pub fn ancestor_configs(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for ancestor in dir.ancestors().skip(1) {
        for name in ["config.toml", "config"] {
            let path = ancestor.join(".cargo").join(name);
            if path.is_file() {
                found.push(path);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::extract::SourceManifest;
    use super::super::toolchain::{LinkerStatus, ToolchainSource};
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-nb-policy-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const CARGO: &str = "[package]\nname = \"hello_native\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                         [lib]\ncrate-type = [\"cdylib\"]\n\n[workspace]\n";
    const LOCK: &str = "version = 4\n\n[[package]]\nname = \"hello_native\"\nversion = \"0.1.0\"\n";
    const MOD: &str = "id = \"hello_native\"\nversion = \"0.1.0\"\nkind = \"native\"\napi = \"1.0\"\n\n\
                       [native]\nbuild = \"source\"\n";

    /// An unpacked source with the given files, as `extract_package` leaves it.
    struct Source {
        ex: Extracted,
        staging: PathBuf,
    }

    impl Source {
        fn new(name: &str) -> Self {
            let root = scratch(name);
            let ex = Extracted {
                root: root.clone(),
                package_dir: root.join("pkg"),
                src_dir: root.join("src"),
                deps_dir: root.join("pkg").join("deps"),
                manifest: SourceManifest {
                    format: 1,
                    id: "hello_native".into(),
                    version: "0.1.0".into(),
                    abi: 1,
                    package: "hello_native".into(),
                    lib: "hello_native".into(),
                    ..SourceManifest::default()
                },
            };
            fs::create_dir_all(ex.deps_dir.join("vendor")).unwrap();
            fs::create_dir_all(ex.deps_dir.join("registry")).unwrap();
            fs::create_dir_all(ex.src_dir.join("src")).unwrap();
            let staging = root.join("staging");
            fs::create_dir_all(&staging).unwrap();
            let s = Self { ex, staging };
            s.src("Cargo.toml", CARGO).src("Cargo.lock", LOCK).src("src/lib.rs", "").pkg("mod.toml", MOD)
        }

        fn src(self, name: &str, text: &str) -> Self {
            let path = self.ex.src_dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
            self
        }

        fn pkg(self, name: &str, text: &str) -> Self {
            let path = self.ex.package_dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
            self
        }

        fn plan(&self) -> Result<BuildPlan, PolicyError> {
            plan(&self.ex, &toolchain(), &self.staging, "aarch64-apple-darwin")
        }
    }

    fn toolchain() -> Toolchain {
        Toolchain {
            cargo: PathBuf::from("/tc/bin/cargo"),
            rustc: PathBuf::from("/tc/bin/rustc"),
            bin_dir: PathBuf::from("/tc/bin"),
            release: "1.99.1".into(),
            host: "aarch64-apple-darwin".into(),
            version_line: "rustc 1.99.1".into(),
            source: ToolchainSource::Rustup,
            linker: LinkerStatus::Ready,
            rustup_home: Some(PathBuf::from("/home/u/.rustup")),
            rustup_toolchain: Some("1.99.1-aarch64-apple-darwin".into()),
        }
    }

    fn with_cargo(s: Source, extra: &str) -> Source {
        s.src("Cargo.toml", &format!("{CARGO}{extra}"))
    }

    #[test]
    fn a_clean_source_plans_an_offline_locked_build() {
        let s = Source::new("clean");
        let plan = s.plan().unwrap();
        let args: Vec<String> = plan.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[..5], ["build", "--release", "--offline", "--locked", "--lib"]);
        assert!(args.windows(2).any(|w| w == ["--target", "aarch64-apple-darwin"]), "{args:?}");
        assert!(args.contains(&"--message-format=json-render-diagnostics".to_owned()));
        let manifest = s.ex.src_dir.join("Cargo.toml").to_string_lossy().into_owned();
        assert!(args.windows(2).any(|w| w[0] == "--manifest-path" && w[1] == manifest), "{args:?}");
        let config = plan.config_path.to_string_lossy().into_owned();
        assert!(args.windows(2).any(|w| w[0] == "--config" && w[1] == config), "{args:?}");
        assert_eq!(fs::read_to_string(&plan.config_path).unwrap(), plan.cargo_config);
        assert_eq!(plan.cargo, PathBuf::from("/tc/bin/cargo"));
        assert_eq!(plan.lib, "hello_native");
        assert_eq!(plan.dependencies(), 0);
        assert_eq!(
            plan.library_path(),
            s.staging.join("t").join("aarch64-apple-darwin").join("release").join("libhello_native.dylib")
        );
        // The config only points at the vendored dependencies, and keeps cargo offline.
        let config: toml::Table = toml::from_str(&plan.cargo_config).unwrap();
        assert_eq!(config["source"]["crates-io"]["replace-with"].as_str(), Some(VENDORED));
        let directory = config["source"][VENDORED]["directory"].as_str().unwrap();
        assert_eq!(Path::new(directory), s.ex.deps_dir.join("vendor"));
        assert_eq!(config["net"]["offline"].as_bool(), Some(true));
        assert!(!plan.cargo_config.contains("http"), "{}", plan.cargo_config);
    }

    #[test]
    fn the_library_must_be_a_cdylib() {
        let cargo = "[package]\nname = \"hello_native\"\nversion = \"0.1.0\"\n";
        let s = Source::new("rlib").src("Cargo.toml", cargo);
        assert_eq!(s.plan(), Err(PolicyError::NotCdylib));
        let s = s.src("Cargo.toml", &format!("{cargo}[lib]\ncrate-type = [\"rlib\"]\n"));
        assert_eq!(s.plan(), Err(PolicyError::NotCdylib));
        let s = s.src("Cargo.toml", &format!("{cargo}[lib]\ncrate-type = [\"rlib\", \"cdylib\"]\n"));
        assert!(s.plan().is_ok());
        // The library must also be the one the signed package names.
        let s = s.src("Cargo.toml", &format!("{cargo}[lib]\nname = \"other\"\ncrate-type = [\"cdylib\"]\n"));
        assert!(matches!(s.plan(), Err(PolicyError::Manifest(_))));
        let s = s.src("Cargo.toml", &CARGO.replace("name = \"hello_native\"", "name = \"other\""));
        assert!(matches!(s.plan(), Err(PolicyError::Manifest(_))));
    }

    #[test]
    fn mod_toml_must_describe_this_native_source() {
        for bad in [
            MOD.replace("kind = \"native\"", "kind = \"wasm\""),
            MOD.replace("id = \"hello_native\"", "id = \"other\""),
            MOD.replace("version = \"0.1.0\"", "version = \"0.2.0\""),
            MOD.replace("build = \"source\"", "build = \"0.0.1\""),
            MOD.replace("[native]\nbuild = \"source\"\n", ""),
        ] {
            let s = Source::new("mod").pkg("mod.toml", &bad);
            assert!(matches!(s.plan(), Err(PolicyError::ModManifest(_))), "{bad}");
        }
        let s = Source::new("mod-missing");
        fs::remove_file(s.ex.package_dir.join("mod.toml")).unwrap();
        assert_eq!(s.plan(), Err(PolicyError::Missing("mod.toml".into())));
    }

    #[test]
    fn a_missing_manifest_or_lock_is_refused() {
        let s = Source::new("nolock");
        fs::remove_file(s.ex.src_dir.join("Cargo.lock")).unwrap();
        assert_eq!(s.plan(), Err(PolicyError::Missing("Cargo.lock".into())));
        let s = Source::new("nomanifest");
        fs::remove_file(s.ex.src_dir.join("Cargo.toml")).unwrap();
        assert_eq!(s.plan(), Err(PolicyError::Missing("Cargo.toml".into())));
    }

    #[test]
    fn a_patch_section_is_refused() {
        for extra in [
            "\n[patch.crates-io]\nserde = { path = \"serde\" }\n",
            "\n[replace]\n\"serde:1.0.0\" = { path = \"serde\" }\n",
        ] {
            let s = with_cargo(Source::new("patch"), extra);
            assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))), "{extra}");
        }
        let s = Source::new("features").src("Cargo.toml", &format!("cargo-features = [\"x\"]\n{CARGO}"));
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
        let s = Source::new("members")
            .src("Cargo.toml", &CARGO.replace("[workspace]\n", "[workspace]\nmembers = [\"../x\"]\n"));
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
        let s = Source::new("pkgws").src("Cargo.toml", &CARGO.replace("edition", "workspace = \"..\"\nedition"));
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
    }

    #[test]
    fn a_cargo_config_in_the_source_is_refused() {
        let s = Source::new("cfg").src(".cargo/config.toml", "[source.crates-io]\nreplace-with = \"x\"\n");
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
        let s = Source::new("cfg-nested").src("sub/.cargo/config", "");
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
    }

    #[test]
    fn a_path_dependency_outside_the_source_is_refused() {
        for extra in [
            "\n[dependencies]\nevil = { path = \"../evil\" }\n",
            "\n[dependencies]\nevil = { path = \"/etc/evil\" }\n",
            "\n[build-dependencies]\nevil = { path = \"a/../../evil\" }\n",
            "\n[target.'cfg(unix)'.dependencies]\nevil = { path = \"../../evil\" }\n",
            "\n[[bin]]\nname = \"x\"\npath = \"../x.rs\"\n",
        ] {
            let s = with_cargo(Source::new("pathdep"), extra);
            assert!(matches!(s.plan(), Err(PolicyError::Escape(_))), "{extra}");
        }
        let s = Source::new("buildrs").src("Cargo.toml", &CARGO.replace("edition", "build = \"../build.rs\"\nedition"));
        assert!(matches!(s.plan(), Err(PolicyError::Escape(_))));
        let s =
            Source::new("libpath").src("Cargo.toml", &CARGO.replace("crate-type", "path = \"../lib.rs\"\ncrate-type"));
        assert!(matches!(s.plan(), Err(PolicyError::Escape(_))));

        // A path dependency inside the source is fine.
        let s = with_cargo(Source::new("pathdep-ok"), "\n[dependencies]\nhelper = { path = \"crates/helper\" }\n")
            .src("Cargo.lock", &format!("{LOCK}\n[[package]]\nname = \"helper\"\nversion = \"0.1.0\"\n"));
        let plan = s.plan().unwrap();
        assert_eq!(plan.dependencies(), 0);
        assert_eq!(plan.locked.len(), 2);
    }

    #[test]
    fn a_dependency_from_another_registry_is_refused() {
        let s = with_cargo(Source::new("registry"), "\n[dependencies]\nx = { version = \"1\", registry = \"evil\" }\n");
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
        let lock = format!(
            "{LOCK}\n[[package]]\nname = \"x\"\nversion = \"1.0.0\"\nsource = \"registry+https://evil.example/index\"\n"
        );
        let s = Source::new("registry-lock").src("Cargo.lock", &lock);
        assert!(matches!(s.plan(), Err(PolicyError::Forbidden(_))));
    }

    const SERDE_LOCK: &str = "\n[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\n\
        source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
        checksum = \"ddc6f9cc94d67c0e21aaf7eda3a010fd3af78ebf6e096aa6e2e13c79749cce4f\"\n";

    #[test]
    fn crates_io_dependencies_must_be_vendored_with_a_checksum() {
        let s = Source::new("serde").src("Cargo.lock", &format!("{LOCK}{SERDE_LOCK}"));
        assert_eq!(s.plan(), Err(PolicyError::Unvendored("serde 1.0.200".into())));
        fs::create_dir_all(s.ex.deps_dir.join("vendor").join("serde-1.0.200")).unwrap();
        let plan = s.plan().unwrap();
        assert_eq!(plan.dependencies(), 1);

        let no_sum =
            SERDE_LOCK.replace("checksum = \"ddc6f9cc94d67c0e21aaf7eda3a010fd3af78ebf6e096aa6e2e13c79749cce4f\"\n", "");
        let s = s.src("Cargo.lock", &format!("{LOCK}{no_sum}"));
        assert!(matches!(s.plan(), Err(PolicyError::Unvendored(_))));
    }

    #[test]
    fn a_local_registry_is_used_when_the_package_ships_one() {
        let s = Source::new("localreg").src("Cargo.lock", &format!("{LOCK}{SERDE_LOCK}"));
        fs::write(s.ex.deps_dir.join("registry").join("other-1.0.0.crate"), b"").unwrap();
        assert_eq!(s.plan(), Err(PolicyError::Unvendored("serde 1.0.200".into())));
        fs::write(s.ex.deps_dir.join("registry").join("serde-1.0.200.crate"), b"").unwrap();
        let plan = s.plan().unwrap();
        let config: toml::Table = toml::from_str(&plan.cargo_config).unwrap();
        let registry = config["source"][VENDORED]["local-registry"].as_str().unwrap();
        assert_eq!(Path::new(registry), s.ex.deps_dir.join("registry"));
    }

    #[test]
    fn a_git_dependency_not_vendored_is_refused() {
        let git = "\n[[package]]\nname = \"gitdep\"\nversion = \"0.3.0\"\n\
                   source = \"git+https://github.com/example/gitdep?rev=abc123#abc1234567\"\n";
        let s = Source::new("git").src("Cargo.lock", &format!("{LOCK}{git}"));
        assert!(matches!(s.plan(), Err(PolicyError::Unvendored(_))));
        fs::create_dir_all(s.ex.deps_dir.join("vendor").join("gitdep")).unwrap();
        let plan = s.plan().unwrap();
        let config: toml::Table = toml::from_str(&plan.cargo_config).unwrap();
        let entry = &config["source"]["avenue-git-0"];
        assert_eq!(entry["git"].as_str(), Some("https://github.com/example/gitdep"));
        assert_eq!(entry["rev"].as_str(), Some("abc123"));
        assert_eq!(entry["replace-with"].as_str(), Some(VENDORED));
    }

    #[test]
    fn the_build_env_is_cleared_to_the_whitelist() {
        let staging = PathBuf::from("/data/NativeBuilds/staging/abcd1234");
        let env = build_env(&toolchain(), &staging, &staging.join("x/src"), "aarch64-apple-darwin");
        let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.to_string_lossy().into_owned());
        let mut allowed: HashSet<&str> = [
            "PATH",
            "HOME",
            "TMPDIR",
            "TEMP",
            "TMP",
            "CARGO_HOME",
            "CARGO_TARGET_DIR",
            "RUSTC",
            "RUSTC_WRAPPER",
            "RUSTC_WORKSPACE_WRAPPER",
            "CARGO_NET_OFFLINE",
            "CARGO_TERM_COLOR",
            "CARGO_INCREMENTAL",
            "CARGO_BUILD_JOBS",
            "CARGO_ENCODED_RUSTFLAGS",
            "MACOSX_DEPLOYMENT_TARGET",
            "RUSTUP_HOME",
            "RUSTUP_TOOLCHAIN",
        ]
        .into();
        allowed.extend(PASS_THROUGH);
        for (key, _) in &env {
            assert!(allowed.contains(key.to_str().unwrap()), "{key:?} is not whitelisted");
        }
        let keys: HashSet<_> = env.iter().map(|(k, _)| k.clone()).collect();
        assert_eq!(keys.len(), env.len(), "a variable is set twice");
        assert_eq!(get("CARGO_HOME"), Some(staging.join("ch").to_string_lossy().into_owned()));
        assert_eq!(get("CARGO_TARGET_DIR"), Some(staging.join("t").to_string_lossy().into_owned()));
        assert_eq!(get("HOME"), Some(staging.join("home").to_string_lossy().into_owned()));
        assert_eq!(get("RUSTC").as_deref(), Some("/tc/bin/rustc"));
        assert_eq!(get("CARGO_NET_OFFLINE").as_deref(), Some("true"));
        assert_eq!(get("RUSTC_WRAPPER").as_deref(), Some(""));
        assert_eq!(get("MACOSX_DEPLOYMENT_TARGET").as_deref(), Some(MACOS_DEPLOYMENT_TARGET));
        let path = get("PATH").unwrap();
        assert!(path.starts_with("/tc/bin"), "{path}");
        let flags = get("CARGO_ENCODED_RUSTFLAGS").unwrap();
        assert!(flags.contains("--remap-path-prefix="), "{flags}");
        assert!(!flags.contains("crt-static"), "{flags}");
        // Nothing of the launcher's own environment leaks in.
        assert!(get("CARGO_TARGET_DIR").is_some_and(|t| !t.contains("src-tauri")));

        let windows = build_env(&toolchain(), &staging, &staging.join("x/src"), "x86_64-pc-windows-msvc");
        let flags =
            windows.iter().find(|(k, _)| k == "CARGO_ENCODED_RUSTFLAGS").unwrap().1.to_string_lossy().into_owned();
        assert!(flags.ends_with("\u{1f}-Ctarget-feature=+crt-static"), "{flags}");
        assert!(!windows.iter().any(|(k, _)| k == "MACOSX_DEPLOYMENT_TARGET"));
    }

    #[test]
    fn rustup_toolchain_overrides_a_rust_toolchain_file() {
        let s = Source::new("toolchainfile").src("rust-toolchain.toml", "[toolchain]\nchannel = \"nightly\"\n");
        let plan = s.plan().unwrap();
        let get = |k: &str| plan.env.iter().find(|(key, _)| key == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(get("RUSTUP_TOOLCHAIN").as_deref(), Some("1.99.1-aarch64-apple-darwin"));
        assert_eq!(get("RUSTUP_HOME").as_deref(), Some("/home/u/.rustup"));
        // cargo and rustc are the toolchain's own binaries, never a proxy that would read the file.
        assert_eq!(plan.cargo, PathBuf::from("/tc/bin/cargo"));
        assert_eq!(get("RUSTC").as_deref(), Some("/tc/bin/rustc"));
        // Without rustup there is nothing to override.
        let mut tc = toolchain();
        tc.rustup_home = None;
        tc.rustup_toolchain = None;
        let env = build_env(&tc, &s.staging, &s.ex.src_dir, "x86_64-unknown-linux-gnu");
        assert!(!env.iter().any(|(k, _)| k == "RUSTUP_TOOLCHAIN" || k == "RUSTUP_HOME"));
    }

    #[test]
    fn library_names_follow_the_target() {
        assert_eq!(library_file_name("hello", "aarch64-apple-darwin"), "libhello.dylib");
        assert_eq!(library_file_name("hello", "x86_64-pc-windows-msvc"), "hello.dll");
        assert_eq!(library_file_name("hello", "x86_64-unknown-linux-gnu"), "libhello.so");
    }

    #[test]
    fn ancestor_cargo_configs_are_found() {
        let root = scratch("ancestors");
        fs::create_dir_all(root.join(".cargo")).unwrap();
        fs::write(root.join(".cargo").join("config.toml"), "").unwrap();
        let deep = root.join("a").join("b");
        fs::create_dir_all(&deep).unwrap();
        assert!(ancestor_configs(&deep).contains(&root.join(".cargo").join("config.toml")));
        assert!(!ancestor_configs(&root).contains(&root.join(".cargo").join("config.toml")));
    }
}
