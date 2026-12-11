//! The dossier of a native mod.
//!
//! Native mods run with the player's full rights, so no static check can approve one: every native package
//! goes to the owner, and this module gathers what the owner needs to decide. For each binary it records the
//! format and architecture, the hash, the imported functions grouped by what they give access to, the exports,
//! the network addresses and paths written into it, and the entropy of each section (packed or encrypted code
//! is close to 8 bits per byte). Native mods can also ship source that the game build compiles in: for that
//! source the dossier lists build scripts, dependencies, `unsafe` blocks and the system facilities the code uses.

use std::collections::{BTreeMap, BTreeSet};

use object::read::macho::{FatArch, MachOFatFile32, MachOFatFile64};
use object::{FileKind, NameOrOrdinal, Object, ObjectSection, ObjectSymbol, SectionFlags};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::manifest::escape;
use crate::report::{Findings, Severity};

/// Imports, exports and sections listed per binary; the rest are counted.
const MAX_LISTED: usize = 2_000;
/// Addresses and paths listed per kind.
const MAX_STRINGS: usize = 100;
/// The shortest run of printable characters read as a string.
const MIN_STRING: usize = 6;
/// The longest string kept; longer runs are cut.
const MAX_STRING: usize = 300;
/// Entropy, in bits per byte, above which a section is likely packed or encrypted.
const HIGH_ENTROPY: f64 = 7.2;
/// Sections smaller than this are too short for their entropy to mean anything.
const ENTROPY_MIN_BYTES: u64 = 4_096;

/// Everything gathered about the native code of a package.
#[derive(Clone, Debug, Default, Serialize)]
pub struct NativeDossier {
    pub binaries: Vec<BinaryDossier>,
    /// What the package's source code reaches for, when it ships source.
    pub source: Option<SourceDossier>,
}

/// What a function import gives a binary access to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskCategory {
    Network,
    ProcessExec,
    Filesystem,
    DynamicLoad,
    Crypto,
    RegistryOs,
}

impl RiskCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskCategory::Network => "network",
            RiskCategory::ProcessExec => "process_exec",
            RiskCategory::Filesystem => "filesystem",
            RiskCategory::DynamicLoad => "dynamic_load",
            RiskCategory::Crypto => "crypto",
            RiskCategory::RegistryOs => "registry_os",
        }
    }

    /// How much an import of this kind matters to the review.
    fn severity(self) -> Severity {
        match self {
            RiskCategory::Filesystem | RiskCategory::Crypto => Severity::Info,
            _ => Severity::Warn,
        }
    }
}

/// One binary of a native package: an executable, a library, an object file, or the slices of a fat Mach-O.
#[derive(Clone, Debug, Default, Serialize)]
pub struct BinaryDossier {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// `pe`, `elf`, `mach-o`, `mach-o-fat`, `coff`, or `unknown`.
    pub format: String,
    pub architecture: String,
    pub bits: u8,
    /// `executable`, `dynamic_library`, `relocatable`, `core`, or `unknown`.
    pub object_kind: String,
    pub entry: u64,
    /// Why the binary could not be read, when it could not.
    pub parse_error: Option<String>,
    pub libraries: Vec<String>,
    pub imports: Vec<ImportedSymbol>,
    /// The imported functions that fall into a risk category, by category.
    pub imports_by_risk: BTreeMap<RiskCategory, Vec<String>>,
    pub imports_total: usize,
    pub exports: Vec<String>,
    pub exports_total: usize,
    pub sections: Vec<SectionInfo>,
    /// The entropy of the whole file, in bits per byte.
    pub entropy: f64,
    pub strings: EmbeddedStrings,
    /// The architectures of a fat Mach-O, each with its own dossier.
    pub slices: Vec<BinaryDossier>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImportedSymbol {
    /// The library the symbol comes from, when the format records it (PE does; ELF and Mach-O resolve it later).
    pub library: String,
    pub name: String,
    pub category: Option<RiskCategory>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SectionInfo {
    pub name: String,
    pub size: u64,
    /// Bits per byte over the section's bytes in the file; 0 for sections with no file bytes.
    pub entropy: f64,
    pub executable: bool,
    pub writable: bool,
}

/// Strings found in a binary that say where it reaches.
#[derive(Clone, Debug, Default, Serialize)]
pub struct EmbeddedStrings {
    pub urls: Vec<String>,
    pub ips: Vec<String>,
    pub paths: Vec<String>,
    pub registry_keys: Vec<String>,
    /// How many strings were read, ASCII and UTF-16 together.
    pub scanned: usize,
}

/// Function names by risk category, matched on the bare name (leading `_` and `@version` removed, compared
/// without case). An entry ending in `*` matches every name starting with it, which covers Windows `A`/`W`
/// variants and library families.
const RISK_RULES: &[(RiskCategory, &[&str])] = &[
    (
        RiskCategory::Network,
        &[
            "socket",
            "connect",
            "bind",
            "listen",
            "accept",
            "accept4",
            "send",
            "sendto",
            "sendmsg",
            "recv",
            "recvfrom",
            "recvmsg",
            "getaddrinfo",
            "gethostbyname*",
            "gethostbyaddr",
            "inet_*",
            "wsa*",
            "internet*",
            "http*",
            "urldownload*",
            "winhttp*",
            "curl_*",
            "ssl_*",
            "dnsquery*",
            "nsurl*",
            "cfsocket*",
            "cfstream*",
            "nw_*",
        ],
    ),
    (
        RiskCategory::ProcessExec,
        &[
            "system",
            "popen",
            "_popen",
            "execv",
            "execve",
            "execvp",
            "execvpe",
            "execl",
            "execle",
            "execlp",
            "fexecve",
            "posix_spawn*",
            "fork",
            "vfork",
            "createprocess*",
            "shellexecute*",
            "winexec",
            "createremotethread*",
            "openprocess",
            "writeprocessmemory",
            "readprocessmemory",
            "virtualallocex",
            "ntcreateprocess*",
            "ntcreatethreadex",
            "queueuserapc",
            "ptrace",
            "task_for_pid",
            "nsworkspace*",
        ],
    ),
    (
        RiskCategory::Filesystem,
        &[
            "open",
            "open64",
            "openat",
            "fopen",
            "fopen64",
            "creat",
            "unlink",
            "unlinkat",
            "remove",
            "rename",
            "renameat",
            "rmdir",
            "mkdir",
            "opendir",
            "readdir",
            "chmod",
            "chown",
            "createfile*",
            "deletefile*",
            "movefile*",
            "copyfile*",
            "findfirstfile*",
            "removedirectory*",
            "setfileattributes*",
            "shfileoperation*",
        ],
    ),
    (
        RiskCategory::DynamicLoad,
        &[
            "dlopen",
            "dlmopen",
            "dlsym",
            "dlvsym",
            "loadlibrary*",
            "getprocaddress",
            "ldrloaddll",
            "ldrgetprocedureaddress",
            "nsaddimage",
            "mprotect",
            "virtualprotect*",
            "virtualalloc",
            "ntprotectvirtualmemory",
            "mmap",
            "mmap64",
        ],
    ),
    (
        RiskCategory::Crypto,
        &[
            "crypt*",
            "bcrypt*",
            "ncrypt*",
            "evp_*",
            "aes_*",
            "rsa_*",
            "cccrypt*",
            "seckey*",
            "sectransform*",
            "rand_bytes",
            "getrandom",
            "arc4random*",
        ],
    ),
    (
        RiskCategory::RegistryOs,
        &[
            "reg*",
            "openscmanager*",
            "createservice*",
            "startservice*",
            "setwindowshookex*",
            "adjusttokenprivileges",
            "lookupprivilegevalue*",
            "isdebuggerpresent",
            "checkremotedebuggerpresent",
            "ntqueryinformationprocess",
            "getasynckeystate",
            "getkeystate",
            "keybd_event",
            "setwineventhook",
            "setuid",
            "seteuid",
            "setgid",
            "sysctl*",
            "authorizationexecutewithprivileges",
            "smjobbless",
            "cgeventtapcreate",
            "lsregister*",
        ],
    ),
];

/// Builds the dossier of one binary and records what the owner should look at first.
pub(crate) fn inspect(path: &str, bytes: &[u8], findings: &mut Findings) -> BinaryDossier {
    let dossier = dossier(path, bytes, true);
    report(&dossier, findings);
    dossier
}

fn dossier(path: &str, bytes: &[u8], allow_fat: bool) -> BinaryDossier {
    let mut dossier = BinaryDossier {
        path: path.to_owned(),
        size: bytes.len() as u64,
        sha256: crate::hex(&Sha256::digest(bytes)),
        format: "unknown".to_owned(),
        architecture: "unknown".to_owned(),
        object_kind: "unknown".to_owned(),
        entropy: entropy(bytes),
        strings: strings(bytes),
        ..BinaryDossier::default()
    };
    match FileKind::parse(bytes) {
        Ok(FileKind::MachOFat32 | FileKind::MachOFat64) if allow_fat => {
            dossier.format = "mach-o-fat".to_owned();
            if let Err(error) = fat_slices(path, bytes, &mut dossier) {
                dossier.parse_error = Some(error.to_string());
            }
        }
        _ => {
            if let Err(error) = describe(bytes, &mut dossier) {
                dossier.parse_error = Some(error.to_string());
            }
        }
    }
    dossier
}

fn fat_slices(path: &str, bytes: &[u8], dossier: &mut BinaryDossier) -> object::Result<()> {
    let ranges: Vec<(String, object::Result<&[u8]>)> = if bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbf]) {
        let fat = MachOFatFile64::parse(bytes)?;
        fat.arches().iter().map(|arch| (format!("{:?}", arch.architecture()), arch.data(bytes))).collect()
    } else {
        let fat = MachOFatFile32::parse(bytes)?;
        fat.arches().iter().map(|arch| (format!("{:?}", arch.architecture()), arch.data(bytes))).collect()
    };
    let architectures: Vec<String> = ranges.iter().map(|(arch, _)| arch.to_ascii_lowercase()).collect();
    dossier.architecture = architectures.join(",");
    for (index, (architecture, data)) in ranges.into_iter().enumerate() {
        let slice_path = format!("{path}#{index}:{}", architecture.to_ascii_lowercase());
        match data {
            Ok(data) => dossier.slices.push(self::dossier(&slice_path, data, false)),
            Err(error) => dossier.slices.push(BinaryDossier {
                path: slice_path,
                parse_error: Some(error.to_string()),
                ..BinaryDossier::default()
            }),
        }
    }
    Ok(())
}

fn describe(bytes: &[u8], dossier: &mut BinaryDossier) -> object::Result<()> {
    let file = object::File::parse(bytes)?;
    dossier.format = match file.format() {
        object::BinaryFormat::Pe => "pe",
        object::BinaryFormat::Elf => "elf",
        object::BinaryFormat::MachO => "mach-o",
        object::BinaryFormat::Coff => "coff",
        _ => "other",
    }
    .to_owned();
    dossier.architecture = format!("{:?}", file.architecture()).to_ascii_lowercase();
    dossier.bits = if file.is_64() { 64 } else { 32 };
    dossier.object_kind = match file.kind() {
        object::ObjectKind::Executable => "executable",
        object::ObjectKind::Dynamic => "dynamic_library",
        object::ObjectKind::Relocatable => "relocatable",
        object::ObjectKind::Core => "core",
        _ => "unknown",
    }
    .to_owned();
    dossier.entry = file.entry();

    let symbol_name = |name: NameOrOrdinal<&[u8]>| match name {
        NameOrOrdinal::Name(name) => String::from_utf8_lossy(name).into_owned(),
        NameOrOrdinal::Ordinal(ordinal) => format!("#{ordinal}"),
    };
    let mut imported = Vec::new();
    for import in file.imports()? {
        let import = import?;
        imported.push((String::from_utf8_lossy(import.library()).into_owned(), symbol_name(import.name())));
    }
    let mut exported = Vec::new();
    for export in file.exports()? {
        exported.push(symbol_name(export?.name()));
    }
    // An object file has no import or export tables yet: what it will import is its undefined symbols, what it
    // exports its global definitions.
    if file.kind() == object::ObjectKind::Relocatable {
        for symbol in file.symbols() {
            let Ok(name) = symbol.name() else { continue };
            if name.is_empty() || symbol.kind() == object::SymbolKind::Section {
                continue;
            }
            if symbol.is_undefined() {
                imported.push((String::new(), name.to_owned()));
            } else if symbol.is_global() && symbol.is_definition() {
                exported.push(name.to_owned());
            }
        }
    }

    let mut libraries = BTreeSet::new();
    let mut by_risk: BTreeMap<RiskCategory, BTreeSet<String>> = BTreeMap::new();
    dossier.imports_total = imported.len();
    for (library, name) in imported {
        if !library.is_empty() {
            libraries.insert(library.clone());
        }
        let category = categorize(&name);
        if let Some(category) = category {
            by_risk.entry(category).or_default().insert(name.clone());
        }
        if dossier.imports.len() < MAX_LISTED {
            dossier.imports.push(ImportedSymbol { library, name, category });
        }
    }
    dossier.libraries = libraries.into_iter().take(MAX_LISTED).collect();
    dossier.imports_by_risk =
        by_risk.into_iter().map(|(category, names)| (category, names.into_iter().collect())).collect();
    dossier.exports_total = exported.len();
    exported.truncate(MAX_LISTED);
    dossier.exports = exported;

    for section in file.sections().take(MAX_LISTED) {
        let (executable, writable) = match section.flags() {
            SectionFlags::Coff { characteristics } => (
                characteristics.0 & object::pe::IMAGE_SCN_MEM_EXECUTE.0 != 0,
                characteristics.0 & object::pe::IMAGE_SCN_MEM_WRITE.0 != 0,
            ),
            SectionFlags::Elf { sh_flags, .. } => {
                (sh_flags.0 & object::elf::SHF_EXECINSTR.0 != 0, sh_flags.0 & object::elf::SHF_WRITE.0 != 0)
            }
            _ => (section.kind() == object::SectionKind::Text, false),
        };
        let data = section.data().unwrap_or_default();
        dossier.sections.push(SectionInfo {
            name: section.name().unwrap_or("?").to_owned(),
            size: section.size(),
            entropy: entropy(data),
            executable,
            writable,
        });
    }
    Ok(())
}

/// The risk category of an imported function, if any.
fn categorize(name: &str) -> Option<RiskCategory> {
    // Linkers decorate imported names: the Windows import-table prefix (`__imp_`), leading underscores, stdcall
    // argument sizes and symbol versions after `@`, and Apple variant suffixes after `$` (`popen$UNIX2003`).
    let bare = name.strip_prefix("__imp_").unwrap_or(name).trim_start_matches('_');
    let bare = bare.split(['@', '$']).next().unwrap_or(bare).to_ascii_lowercase();
    RISK_RULES.iter().find_map(|(category, patterns)| {
        patterns
            .iter()
            .any(|pattern| match pattern.strip_suffix('*') {
                Some(prefix) => bare.starts_with(prefix.trim_start_matches('_')),
                None => bare == pattern.trim_start_matches('_'),
            })
            .then_some(*category)
    })
}

/// Records the findings a dossier raises. A native binary always needs the owner; the rest tells the owner
/// where to look.
fn report(dossier: &BinaryDossier, findings: &mut Findings) {
    let path = dossier.path.as_str();
    findings.add(
        "N001",
        Severity::Review,
        path,
        format!(
            "native {} binary ({}, {}): it runs with the player's rights and needs the owner's review",
            dossier.format, dossier.architecture, dossier.object_kind
        ),
    );
    report_details(dossier, findings, path);
    for slice in &dossier.slices {
        report_details(slice, findings, &slice.path);
    }
}

fn report_details(dossier: &BinaryDossier, findings: &mut Findings, path: &str) {
    if let Some(error) = &dossier.parse_error {
        findings.add(
            "N002",
            Severity::Review,
            path,
            format!("the binary could not be read ({}): its structure may be damaged or crafted", escape(error)),
        );
    }
    for (category, names) in &dossier.imports_by_risk {
        let shown: Vec<String> = names.iter().take(8).map(|name| escape(name)).collect();
        let more = names.len().saturating_sub(shown.len());
        let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
        findings.add(
            "N003",
            category.severity(),
            path,
            format!("imports {} functions: {}{tail}", category.as_str(), shown.join(", ")),
        );
    }
    for section in &dossier.sections {
        if section.size >= ENTROPY_MIN_BYTES && section.entropy > HIGH_ENTROPY {
            findings.add(
                "N004",
                Severity::Warn,
                path,
                format!(
                    "section {} has {:.2} bits of entropy per byte: likely packed or encrypted code",
                    escape(&section.name),
                    section.entropy
                ),
            );
        }
        if section.executable && section.writable {
            findings.add(
                "N005",
                Severity::Warn,
                path,
                format!(
                    "section {} is both writable and executable, as self-modifying code needs",
                    escape(&section.name)
                ),
            );
        }
    }
    if dossier.parse_error.is_none()
        && dossier.slices.is_empty()
        && dossier.imports_total == 0
        && dossier.object_kind != "relocatable"
        && dossier.size >= ENTROPY_MIN_BYTES
    {
        findings.add(
            "N006",
            Severity::Warn,
            path,
            "no imported functions: packed binaries resolve what they call at run time".to_owned(),
        );
    }
    let strings = &dossier.strings;
    if !strings.urls.is_empty() || !strings.ips.is_empty() {
        let mut sample: Vec<String> = strings.urls.iter().chain(&strings.ips).take(5).map(|s| escape(s)).collect();
        sample.dedup();
        findings.add(
            "N007",
            Severity::Warn,
            path,
            format!(
                "embeds {} URLs and {} IP addresses, such as {}",
                strings.urls.len(),
                strings.ips.len(),
                sample.join(", ")
            ),
        );
    }
    if !strings.registry_keys.is_empty() {
        findings.add(
            "N008",
            Severity::Warn,
            path,
            format!(
                "names {} registry keys, such as {}",
                strings.registry_keys.len(),
                escape(&strings.registry_keys[0])
            ),
        );
    }
}

/// The source code of a native package, as the owner needs to review it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct SourceDossier {
    pub files: usize,
    pub lines: usize,
    /// Files that run while the mod is built, with the builder's rights.
    pub build_scripts: Vec<String>,
    /// Dependencies declared by `Cargo.toml` files: `name (where it comes from)`.
    pub dependencies: Vec<String>,
    pub unsafe_blocks: usize,
    /// Uses of system facilities by risk category, as `path:line: construct`.
    pub uses_by_risk: BTreeMap<RiskCategory, Vec<String>>,
}

/// Source file extensions the source dossier reads.
const SOURCE_EXTENSIONS: &[&str] =
    &["rs", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm", "zig", "go", "swift", "asm", "s"];
/// File names that run during a build.
const BUILD_FILES: &[&str] =
    &["build.rs", "makefile", "cmakelists.txt", "meson.build", "build.zig", "configure", "build.sh", "build.ps1"];
/// Constructs in source code by risk category. Compared as written: source is case-sensitive.
const SOURCE_RULES: &[(RiskCategory, &[&str])] = &[
    (
        RiskCategory::Network,
        &[
            "std::net",
            "TcpStream",
            "UdpSocket",
            "TcpListener",
            "reqwest",
            "hyper::",
            "ureq::",
            "tokio::net",
            "socket(",
            "curl_easy",
        ],
    ),
    (
        RiskCategory::ProcessExec,
        &[
            "std::process",
            "process::Command",
            "Command::new",
            "system(",
            "popen(",
            "execv",
            "CreateProcess",
            "ShellExecute",
        ],
    ),
    (
        RiskCategory::Filesystem,
        &["std::fs", "File::open", "File::create", "remove_file", "remove_dir", "fopen(", "CreateFile"],
    ),
    (
        RiskCategory::DynamicLoad,
        &["libloading", "dlopen", "LoadLibrary", "GetProcAddress", "extern \"C\"", "#[link(", "asm!", "global_asm!"],
    ),
    (RiskCategory::Crypto, &["openssl", "ring::", "aes_gcm", "chacha20", "BCrypt"]),
    (
        RiskCategory::RegistryOs,
        &["winreg", "Win32::System::Registry", "RegSetValue", "setuid", "ptrace", "IsDebuggerPresent"],
    ),
];

/// Builds the source dossier from every file of the package; `None` when there is no source at all.
pub(crate) fn source_dossier<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    findings: &mut Findings,
) -> Option<SourceDossier> {
    let mut dossier = SourceDossier::default();
    let mut by_risk: BTreeMap<RiskCategory, Vec<String>> = BTreeMap::new();
    let mut any = false;
    for (path, bytes) in files {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if BUILD_FILES.contains(&name.as_str()) || extension == "cmake" {
            dossier.build_scripts.push(path.to_owned());
            any = true;
        }
        if name == "cargo.toml" {
            any = true;
            cargo_dependencies(path, bytes, &mut dossier.dependencies, findings);
            continue;
        }
        if !SOURCE_EXTENSIONS.contains(&extension) {
            continue;
        }
        any = true;
        dossier.files += 1;
        let text = String::from_utf8_lossy(bytes);
        for (number, line) in text.lines().enumerate() {
            dossier.lines += 1;
            let code = line.split("//").next().unwrap_or(line);
            if extension == "rs" && code.contains("unsafe") {
                dossier.unsafe_blocks += code.matches("unsafe").count();
            }
            for (category, needles) in SOURCE_RULES {
                if let Some(needle) = needles.iter().find(|needle| uses_construct(code, needle)) {
                    let list = by_risk.entry(*category).or_default();
                    if list.len() < MAX_STRINGS {
                        list.push(format!("{path}:{}: {needle}", number + 1));
                    }
                }
            }
        }
    }
    if !any {
        return None;
    }
    dossier.uses_by_risk = by_risk;
    for script in &dossier.build_scripts {
        findings.add(
            "N010",
            Severity::Warn,
            script,
            "a build script: it runs on the machine that builds the mod, before any review of the result".to_owned(),
        );
    }
    for (category, uses) in &dossier.uses_by_risk {
        let shown: Vec<String> = uses.iter().take(5).map(|place| escape(place)).collect();
        findings.add(
            "N012",
            category.severity(),
            "",
            format!(
                "the source uses {} facilities in {} places, such as {}",
                category.as_str(),
                uses.len(),
                shown.join("; ")
            ),
        );
    }
    if dossier.unsafe_blocks > 0 {
        findings.add(
            "N013",
            Severity::Info,
            "",
            format!("the Rust source has {} `unsafe` uses", dossier.unsafe_blocks),
        );
    }
    Some(dossier)
}

/// Whether a line of code uses a construct: the match must start a word (`ring::` is not in `String::`), and a
/// call such as `system(` must not be a definition (`fn system(`) or a method of some other type (`.system(`).
fn uses_construct(code: &str, needle: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(needle).any(|(start, _)| {
        let before = &code[..start];
        let starts_word = !needle.starts_with(is_word) || !before.ends_with(is_word);
        let is_call = needle.ends_with('(');
        let definition_or_method = before.ends_with('.') || before.trim_end().ends_with("fn");
        starts_word && !(is_call && definition_or_method)
    })
}

/// Lists the dependencies of a `Cargo.toml`, noting the ones fetched from git or taken from outside the package.
fn cargo_dependencies(path: &str, bytes: &[u8], list: &mut Vec<String>, findings: &mut Findings) {
    let Ok(table) = std::str::from_utf8(bytes).ok().map(str::parse::<toml::Table>).transpose() else {
        findings.add("N011", Severity::Warn, path, "`Cargo.toml` is not valid TOML".to_owned());
        return;
    };
    let Some(table) = table else { return };
    let mut sections: Vec<&toml::Table> = ["dependencies", "build-dependencies", "dev-dependencies"]
        .iter()
        .filter_map(|key| table.get(*key).and_then(toml::Value::as_table))
        .collect();
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            sections.extend(
                ["dependencies", "build-dependencies", "dev-dependencies"]
                    .iter()
                    .filter_map(|key| target.get(*key).and_then(toml::Value::as_table)),
            );
        }
    }
    let depth = path.matches('/').count();
    for (name, spec) in sections.into_iter().flatten() {
        let source = match spec {
            toml::Value::String(version) => format!("crates.io {version}"),
            toml::Value::Table(spec) => {
                if let Some(git) = spec.get("git").and_then(toml::Value::as_str) {
                    findings.add(
                        "N011",
                        Severity::Warn,
                        path,
                        format!(
                            "dependency `{}` comes from git ({}), outside any registry review",
                            escape(name),
                            escape(git)
                        ),
                    );
                    format!("git {git}")
                } else if let Some(local) = spec.get("path").and_then(toml::Value::as_str) {
                    let climbs = local.split('/').filter(|segment| *segment == "..").count();
                    if climbs > depth || local.starts_with('/') {
                        findings.add(
                            "N011",
                            Severity::Warn,
                            path,
                            format!(
                                "dependency `{}` is taken from `{}`, outside the package",
                                escape(name),
                                escape(local)
                            ),
                        );
                    }
                    format!("path {local}")
                } else if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                    "workspace".to_owned()
                } else {
                    let version = spec.get("version").and_then(toml::Value::as_str).unwrap_or("*");
                    format!("crates.io {version}")
                }
            }
            _ => "unknown".to_owned(),
        };
        if list.len() < MAX_LISTED {
            list.push(format!("{name} ({source})"));
        }
    }
}

/// Shannon entropy in bits per byte.
pub(crate) fn entropy(bytes: &[u8]) -> f64 {
    if bytes.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &byte in bytes {
        counts[usize::from(byte)] += 1;
    }
    #[allow(clippy::cast_precision_loss, reason = "entropy is an estimate; files are far below 2^52 bytes")]
    let total = bytes.len() as f64;
    counts
        .iter()
        .filter(|&&count| count > 0)
        .map(|&count| {
            #[allow(clippy::cast_precision_loss, reason = "as above")]
            let p = count as f64 / total;
            -p * p.log2()
        })
        .sum()
}

/// Reads the printable runs of a binary, ASCII and UTF-16LE, and keeps the ones that name an address, a path
/// or a registry key.
fn strings(bytes: &[u8]) -> EmbeddedStrings {
    let mut found = EmbeddedStrings::default();
    let mut sets: [BTreeSet<String>; 4] = Default::default();
    let mut take = |text: String, found: &mut EmbeddedStrings| {
        found.scanned += 1;
        classify(&text, &mut sets);
    };
    let printable = |b: u8| (0x20..0x7f).contains(&b) || b == b'\t';

    let mut run = String::new();
    for &byte in bytes {
        if printable(byte) {
            if run.len() < MAX_STRING {
                run.push(char::from(byte));
            }
        } else {
            if run.len() >= MIN_STRING {
                take(std::mem::take(&mut run), &mut found);
            }
            run.clear();
        }
    }
    if run.len() >= MIN_STRING {
        take(std::mem::take(&mut run), &mut found);
    }

    for offset in 0..2 {
        let mut run = String::new();
        for pair in bytes.get(offset..).unwrap_or_default().as_chunks::<2>().0 {
            if pair[1] == 0 && printable(pair[0]) {
                if run.len() < MAX_STRING {
                    run.push(char::from(pair[0]));
                }
            } else {
                if run.len() >= MIN_STRING {
                    take(std::mem::take(&mut run), &mut found);
                }
                run.clear();
            }
        }
        if run.len() >= MIN_STRING {
            take(run, &mut found);
        }
    }
    let [urls, ips, paths, keys] = sets;
    found.urls = urls.into_iter().collect();
    found.ips = ips.into_iter().collect();
    found.paths = paths.into_iter().collect();
    found.registry_keys = keys.into_iter().collect();
    found
}

/// URL schemes worth listing.
const URL_SCHEMES: &[&str] = &["http://", "https://", "ftp://", "ws://", "wss://", "file://", "smb://"];
/// Path fragments worth listing: system folders, user secrets and the places malware persists in.
const PATH_MARKERS: &[&str] = &[
    "c:\\",
    "%appdata%",
    "%temp%",
    "%userprofile%",
    "%programdata%",
    "\\\\?\\",
    "\\system32\\",
    "\\startup\\",
    "/etc/",
    "/tmp/",
    "/bin/sh",
    "/bin/bash",
    "/usr/bin/",
    "/usr/local/",
    "~/.ssh",
    "/.ssh/",
    "/library/launch",
    "/library/application support",
    "/.config/autostart",
    "/.bashrc",
    "/.zshrc",
    "/.profile",
    "/proc/self",
    "/dev/tcp/",
    "/users/",
    "/home/",
];

fn classify(text: &str, sets: &mut [BTreeSet<String>; 4]) {
    let lower = text.to_ascii_lowercase();
    for scheme in URL_SCHEMES {
        let mut from = 0;
        while let Some(found) = lower[from..].find(scheme) {
            let start = from + found;
            let end = text[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
                .map_or(text.len(), |end| start + end);
            if end > start + scheme.len() && sets[0].len() < MAX_STRINGS {
                sets[0].insert(text[start..end].to_owned());
            }
            from = end.max(start + scheme.len());
        }
    }
    for ip in ipv4_addresses(text) {
        if sets[1].len() < MAX_STRINGS {
            sets[1].insert(ip);
        }
    }
    if PATH_MARKERS.iter().any(|marker| lower.contains(marker)) && sets[2].len() < MAX_STRINGS {
        sets[2].insert(text.to_owned());
    }
    if (lower.contains("hkey_") || lower.contains("software\\microsoft\\windows\\currentversion"))
        && sets[3].len() < MAX_STRINGS
    {
        sets[3].insert(text.to_owned());
    }
}

/// Dotted IPv4 addresses standing on their own in a string (not inside a longer run of digits and dots, which
/// is more likely a version number).
fn ipv4_addresses(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit()
            || (start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.'))
        {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        let candidate = &text[start..end];
        let octets: Vec<&str> = candidate.split('.').collect();
        let valid = octets.len() == 4
            && octets
                .iter()
                .all(|octet| !octet.is_empty() && octet.len() <= 3 && octet.parse::<u16>().is_ok_and(|v| v <= 255));
        if valid && octets.iter().any(|octet| octet.parse::<u16>().is_ok_and(|v| v >= 10)) {
            found.push(candidate.to_owned());
        }
        start = end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_fall_into_categories() {
        assert_eq!(categorize("_socket"), Some(RiskCategory::Network));
        assert_eq!(categorize("CreateProcessW"), Some(RiskCategory::ProcessExec));
        assert_eq!(categorize("dlopen@GLIBC_2.34"), Some(RiskCategory::DynamicLoad));
        assert_eq!(categorize("RegSetValueExA"), Some(RiskCategory::RegistryOs));
        assert_eq!(categorize("BCryptEncrypt"), Some(RiskCategory::Crypto));
        assert_eq!(categorize("fopen"), Some(RiskCategory::Filesystem));
        assert_eq!(categorize("memcpy"), None);
    }

    #[test]
    fn entropy_spans_zero_to_eight() {
        assert!(entropy(&[7; 1000]).abs() < 1e-9);
        let all: Vec<u8> = (0..=255u8).cycle().take(256 * 16).collect();
        assert!((entropy(&all) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn strings_find_addresses_paths_and_keys() {
        let mut blob = b"\x00\x01https://evil.example/payload\x00ip 203.0.113.7 here\x00version 1.2.3.4\x00".to_vec();
        blob.extend("HKEY_CURRENT_USER\\Software\\Run".encode_utf16().flat_map(u16::to_le_bytes));
        blob.extend(b"\x00\x00~/.ssh/id_rsa\x00");
        let found = strings(&blob);
        assert_eq!(found.urls, vec!["https://evil.example/payload"]);
        assert_eq!(found.ips, vec!["203.0.113.7"]);
        assert_eq!(found.registry_keys.len(), 1);
        assert!(found.paths.iter().any(|path| path.contains(".ssh")));
    }

    #[test]
    fn source_dossier_lists_what_the_code_reaches_for() {
        let cargo = b"[package]\nname = \"m\"\n[dependencies]\nmod-api = { path = \"../../crates/mod-api\" }\nx = { git = \"https://example.com/x\" }\n";
        let code = b"use std::process::Command;\nfn f() { unsafe { g() } }\n// std::net only in a comment\nfn system(x: String::new()) {}\nv.system(1);\n";
        let mut findings = Findings::default();
        let dossier = source_dossier(
            [("Cargo.toml", &cargo[..]), ("src/lib.rs", &code[..]), ("build.rs", &b"fn main() {}"[..])],
            &mut findings,
        )
        .expect("source present");
        assert_eq!(dossier.files, 2);
        assert_eq!(dossier.build_scripts, vec!["build.rs"]);
        assert_eq!(dossier.unsafe_blocks, 1);
        assert!(dossier.uses_by_risk.contains_key(&RiskCategory::ProcessExec));
        assert!(!dossier.uses_by_risk.contains_key(&RiskCategory::Network));
        assert!(!dossier.uses_by_risk.contains_key(&RiskCategory::Crypto), "`ring::` is not in `String::`");
        assert_eq!(dossier.uses_by_risk[&RiskCategory::ProcessExec].len(), 1, "a definition is not a call");
        let codes: Vec<_> = findings.into_vec().into_iter().map(|f| f.code).collect();
        assert_eq!(codes.iter().filter(|code| **code == "N011").count(), 2, "{codes:?}");
        assert!(codes.contains(&"N010"));
    }

    #[test]
    fn unreadable_binaries_still_get_a_dossier() {
        let mut findings = Findings::default();
        let dossier = inspect("lib/x.so", b"\x7fELF garbage", &mut findings);
        assert!(dossier.parse_error.is_some());
        let codes: Vec<_> = findings.into_vec().into_iter().map(|f| f.code).collect();
        assert!(codes.contains(&"N001") && codes.contains(&"N002"));
    }
}
