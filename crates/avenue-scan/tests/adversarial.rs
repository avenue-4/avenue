//! Adversarial packages against the scanner: every attack must be blocked (or, for native code, sent to the
//! owner), and the real mods and UI themes of this repository must pass with no false positive.

use std::fmt::Write as _;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use avenue_scan::{Limits, ModKind, RiskCategory, ScanOptions, ScanReport, Severity, Verdict, WasmPolicy};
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

/// A zip package built by hand: the closure adds the entries.
fn package_with(build: impl FnOnce(&mut ZipWriter<Cursor<Vec<u8>>>)) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    build(&mut writer);
    writer.finish().expect("zip finishes").into_inner()
}

/// A zip package of these files, deflated.
fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
    package_with(|writer| {
        for (name, bytes) in files {
            writer.start_file(*name, deflated()).expect("entry starts");
            writer.write_all(bytes).expect("entry written");
        }
    })
}

fn content_package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let manifest = manifest("content", "");
    let mut all = vec![("mod.toml", manifest.as_bytes())];
    all.extend_from_slice(files);
    package(&all)
}

fn scan(bytes: &[u8]) -> ScanReport {
    avenue_scan::scan_package(bytes, &ScanOptions::default())
}

/// Asserts the package is blocked by a rejection with this code.
fn assert_blocked(report: &ScanReport, code: &str) {
    assert_eq!(report.verdict, Verdict::Blocked, "{:#?}", report.findings);
    assert!(
        report.with_code(code).any(|finding| finding.severity == Severity::Reject),
        "expected a {code} rejection in {:#?}",
        report.findings
    );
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

fn wasm_package(module: &[u8]) -> Vec<u8> {
    let hash = avenue_scan_hex(&Sha256::digest(module));
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{hash}\"\n"));
    package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", module)])
}

fn avenue_scan_hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").expect("string");
        out
    })
}

#[test]
fn clean_wasm_mod_is_clean() {
    let module = wasm_module(HOST_LOG, "i32.const 0 i32.const 0 call $log");
    let report = scan(&wasm_package(&module));
    assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    assert!(!report.requires_owner_review);
    assert_eq!(report.at_least(Severity::Warn).count(), 0, "{:#?}", report.findings);
    let wasm = report.wasm_summary.expect("wasm summary");
    assert!(wasm.valid);
    assert_eq!(wasm.imports.len(), 1);
    assert_eq!(wasm.exports.len(), 7);
}

#[test]
fn wasi_imports_are_refused() {
    let module =
        wasm_module(r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#, "");
    assert_blocked(&scan(&wasm_package(&module)), "W002");
}

#[test]
fn unknown_host_imports_are_refused() {
    let module = wasm_module(r#"(import "host" "exec" (func (param i32 i32)))"#, "");
    assert_blocked(&scan(&wasm_package(&module)), "W004");
    let other = wasm_module(r#"(import "env" "system" (func (param i32) (result i32)))"#, "");
    assert_blocked(&scan(&wasm_package(&other)), "W003");
    let wrong_signature = wasm_module(r#"(import "host" "log" (func (param i64)))"#, "");
    assert_blocked(&scan(&wasm_package(&wrong_signature)), "W005");
}

#[test]
fn corrupt_wasm_is_refused() {
    let mut truncated = wasm_module(HOST_LOG, "");
    truncated.truncate(truncated.len() / 2);
    assert_blocked(&scan(&wasm_package(&truncated)), "W001");
    let garbage = b"\0asm\x01\0\0\0\xff\xff\xff\xff\xff".to_vec();
    assert_blocked(&scan(&wasm_package(&garbage)), "W001");
    assert_blocked(&scan(&wasm_package(b"not wasm at all")), "W001");
}

#[test]
fn wasm_abuse_is_refused() {
    let start = wat::parse_str(
        r#"(module (memory (export "memory") 1) (func $s) (start $s)
            (func (export "mod_api") (result i32) i32.const 1))"#,
    )
    .expect("valid");
    assert_blocked(&scan(&wasm_package(&start)), "W010");
    let huge_memory = wat::parse_str(r#"(module (memory (export "memory") 2000))"#).expect("valid");
    assert_blocked(&scan(&wasm_package(&huge_memory)), "W015");
    let missing_exports = wat::parse_str(r#"(module (memory (export "memory") 1))"#).expect("valid");
    assert_blocked(&scan(&wasm_package(&missing_exports)), "W007");
    let threads = wat::parse_str(r#"(module (memory (export "memory") 1 1 shared))"#).expect("valid");
    assert_blocked(&scan(&wasm_package(&threads)), "W001");
}

#[test]
fn bulk_memory_loops_are_flagged() {
    let body = "(loop $spin i32.const 0 i32.const 0 i32.const 16777216 memory.fill br $spin)";
    let report = scan(&wasm_package(&wasm_module(HOST_LOG, body)));
    assert_ne!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    // Both defences fire on this loop: the 16 MiB size (W030) and the missing conditional exit (W032), each a review.
    for code in ["W030", "W032"] {
        assert!(report.with_code(code).any(|f| f.severity == Severity::Review), "{code}: {:#?}", report.findings);
    }
}

#[test]
fn the_manifest_hash_must_match_the_module() {
    let module = wasm_module(HOST_LOG, "");
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n", "0".repeat(64)));
    let report = scan(&package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", &module)]));
    assert_blocked(&report, "S005");
}

#[test]
fn a_wasm_package_must_carry_its_module() {
    let manifest = manifest("wasm", "");
    assert_blocked(&scan(&package(&[("mod.toml", manifest.as_bytes())])), "S009");
}

#[test]
fn wasm_in_a_content_mod_needs_review() {
    let module = wasm_module(HOST_LOG, "");
    let report = scan(&content_package(&[("extra/helper.wasm", &module)]));
    assert_eq!(report.verdict, Verdict::ManualReviewRequired, "{:#?}", report.findings);
    assert!(report.has("W009"));
}

// --- Archives -----------------------------------------------------------------------------------------------

#[test]
fn zip_bombs_are_refused() {
    let zeros = vec![0u8; 4 << 20];
    assert_blocked(&scan(&content_package(&[("big.dat.txt", &zeros)])), "Z009");

    let options = ScanOptions {
        limits: Some(Limits { max_total_uncompressed: 1 << 20, max_ratio: u64::MAX, ..Limits::default() }),
        ..ScanOptions::default()
    };
    let report = avenue_scan::scan_package(&content_package(&[("big.txt", &zeros)]), &options);
    assert_blocked(&report, "Z008");
}

// --- Size limits by kind ------------------------------------------------------------------------------------

#[test]
fn the_limits_are_the_registry_ones_for_each_kind() {
    let code = Limits::code();
    assert_eq!(code.max_package_bytes, 128 << 20);
    assert_eq!(code.max_total_uncompressed, 512 << 20);
    assert_eq!(code.max_image_bytes, 64 << 20);
    assert_eq!(code.max_text_bytes, 8 << 20);
    assert_eq!(code.wasm.max_module_bytes, 64 << 20);
    let content = Limits::content();
    assert_eq!(content.max_package_bytes, 900 << 20);
    assert_eq!(content.max_total_uncompressed, 2_560 << 20);
    assert_eq!(content.max_image_bytes, 128 << 20);
    assert_eq!(content.max_text_bytes, 8 << 20);
    // The zip-bomb guards do not grow with the package.
    for limits in [&code, &content] {
        assert_eq!(limits.max_entries, 2_000);
        assert_eq!(limits.max_ratio, 100);
        assert_eq!(limits.ratio_floor, 64 << 10);
    }
    assert_eq!(Limits::default().max_package_bytes, code.max_package_bytes);
    assert_eq!(Limits::for_kind(Some(ModKind::Content)).max_package_bytes, 900 << 20);
    for kind in [None, Some(ModKind::Wasm), Some(ModKind::Native)] {
        assert_eq!(Limits::for_kind(kind).max_package_bytes, 128 << 20, "{kind:?}");
    }
}

#[test]
fn only_a_manifest_that_says_content_earns_the_content_limits() {
    let by_kind = ScanOptions::default();
    assert_eq!(by_kind.limits_for(Some(ModKind::Content)).max_image_bytes, 128 << 20);
    assert_eq!(by_kind.limits_for(Some(ModKind::Wasm)).max_image_bytes, 64 << 20);
    assert_eq!(by_kind.limits_for(None).max_image_bytes, 64 << 20);
    // Submitted as code with a manifest that says content: the mismatch is refused (S003), and the larger limits
    // are not granted on the way there.
    let as_wasm = ScanOptions { declared_kind: Some(ModKind::Wasm), ..ScanOptions::default() };
    assert_eq!(as_wasm.limits_for(Some(ModKind::Content)).max_image_bytes, 64 << 20);
    // Submitted as content with a manifest that names no kind: the code limits.
    let as_content = ScanOptions { declared_kind: Some(ModKind::Content), ..ScanOptions::default() };
    assert_eq!(as_content.limits_for(None).max_image_bytes, 64 << 20);
    // Limits the caller sets are used as they are.
    let fixed = ScanOptions { limits: Some(Limits { max_image_bytes: 1, ..Limits::code() }), ..ScanOptions::default() };
    assert_eq!(fixed.limits_for(Some(ModKind::Content)).max_image_bytes, 1);
}

#[test]
fn pictures_fonts_and_text_over_their_limit_are_refused() {
    let limits = Limits { max_image_bytes: 1 << 10, max_text_bytes: 1 << 10, ..Limits::code() };
    let options = ScanOptions { limits: Some(limits), ..ScanOptions::default() };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(2 << 10, 7);
    let text = "x".repeat(2 << 10);
    for (name, bytes) in [("ui/big.png", png.as_slice()), ("ui/BIG.TTF", png.as_slice()), ("notes.md", text.as_bytes())]
    {
        let report = avenue_scan::scan_package(&content_package(&[(name, bytes)]), &options);
        assert_blocked(&report, "Z016");
    }
    let report = avenue_scan::scan_package(&content_package(&[("ui/small.png", &png[..1 << 10])]), &options);
    assert!(!report.has("Z016"), "{:#?}", report.findings);
}

#[test]
fn a_picture_too_large_for_code_fits_a_content_package() {
    // A picture stored uncompressed just over the 64 MiB of a code package: under the 128 MiB of a content one.
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize((64 << 20) + 1, 0x5a);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let build = |kind: &str| {
        package_with(|writer| {
            writer.start_file("mod.toml", deflated()).expect("entry starts");
            writer.write_all(manifest(kind, "").as_bytes()).expect("entry written");
            writer.start_file("textures/huge.png", stored).expect("entry starts");
            writer.write_all(&png).expect("entry written");
        })
    };
    let content = scan(&build("content"));
    assert!(!content.has("Z016"), "{:#?}", content.findings);
    assert_eq!(content.verdict, Verdict::Clean, "{:#?}", content.findings);
    assert_blocked(&scan(&build("native")), "Z016");
}

#[test]
fn too_many_entries_are_refused() {
    let bytes = package_with(|writer| {
        for index in 0..2_001 {
            writer.start_file(format!("f{index}.txt"), SimpleFileOptions::default()).expect("entry");
        }
    });
    assert_blocked(&scan(&bytes), "Z002");
}

#[test]
fn path_traversal_is_refused() {
    for name in
        ["../evil.txt", "ui/../../evil.txt", "/etc/evil", "C:/evil.txt", "ui\\..\\evil.txt", "CON.txt", "ui/./x.txt"]
    {
        let report = scan(&content_package(&[(name, b"x")]));
        assert_blocked(&report, "Z006");
    }
}

#[test]
fn symlinks_are_refused() {
    let manifest = manifest("content", "");
    let bytes = package_with(|writer| {
        writer.start_file("mod.toml", deflated()).expect("entry");
        writer.write_all(manifest.as_bytes()).expect("written");
        writer.add_symlink("ui/theme.css", "/etc/passwd", SimpleFileOptions::default()).expect("symlink");
    });
    assert_blocked(&scan(&bytes), "Z005");
}

#[test]
fn names_that_collide_on_other_systems_are_refused() {
    assert_blocked(&scan(&content_package(&[("ui/Theme.css", b"a{}"), ("ui/theme.css", b"b{}")])), "Z007");
}

#[test]
fn bytes_before_the_archive_are_refused() {
    let mut polyglot = b"MZ fake self-extractor stub ".to_vec();
    polyglot.extend(content_package(&[]));
    assert_blocked(&scan(&polyglot), "Z010");
}

#[test]
fn a_package_without_a_manifest_is_refused() {
    let report = scan(&package(&[("demo/mod.toml", manifest("content", "").as_bytes())]));
    assert_blocked(&report, "S001");
    assert!(report.findings.iter().any(|finding| finding.message.contains("demo/mod.toml")));
}

#[test]
fn the_declared_kind_must_match_the_manifest() {
    let options = ScanOptions { declared_kind: Some(ModKind::Content), ..ScanOptions::default() };
    let report = avenue_scan::scan_package(&wasm_package(&wasm_module(HOST_LOG, "")), &options);
    assert_blocked(&report, "S003");
}

// --- Executable content -------------------------------------------------------------------------------------

#[test]
fn hidden_programs_in_a_content_mod_are_refused() {
    let pe = pe_library(&[("kernel32.dll", &["CreateProcessW"])]);
    let elf = object_file(BinaryFormat::Elf, Architecture::X86_64, &["system"], &["run"]);
    assert_blocked(&scan(&content_package(&[("textures/road.png", &pe)])), "X001");
    assert_blocked(&scan(&content_package(&[("lots/road.dat", &elf)])), "X001");
    assert_blocked(&scan(&content_package(&[("tools/setup.exe", b"anything")])), "X001");
    assert_blocked(&scan(&content_package(&[("run.sh", b"#!/bin/sh\nrm -rf ~\n")])), "X001");

    let mut carrier = b"A harmless readme.\n".to_vec();
    carrier.extend(&elf);
    assert_blocked(&scan(&content_package(&[("readme.txt", &carrier)])), "X002");

    let mut fake_png = b"\x89PNG\r\n\x1a\n".to_vec();
    fake_png.extend(&pe);
    assert_blocked(&scan(&content_package(&[("ui/icon.png", &fake_png)])), "X002");
}

#[test]
fn nested_archives_are_refused() {
    let inner = content_package(&[("a.txt", b"hello")]);
    assert_blocked(&scan(&content_package(&[("extra.zip", &inner)])), "A001");
    let disguised = scan(&content_package(&[("ui/picture.png", &inner)]));
    assert_blocked(&disguised, "A001");
    assert_eq!(disguised.findings.len(), 1, "a zip is not a polyglot of itself: {:#?}", disguised.findings);
    let mut polyglot = b"\x89PNG\r\n\x1a\n".to_vec();
    polyglot.extend(&inner);
    assert_blocked(&scan(&content_package(&[("ui/picture.png", &polyglot)])), "A001");
}

// --- Markup -------------------------------------------------------------------------------------------------

#[test]
fn html_scripts_are_refused() {
    let report = scan(&content_package(&[("ui/panel.html", b"<div>hi</div><ScRiPt>alert(1)</script>")]));
    assert_blocked(&report, "T001");
    let handler = scan(&content_package(&[("ui/panel.html", b"<img src=x onerror=alert(1)>")]));
    assert_blocked(&handler, "T007");
    let iframe = scan(&content_package(&[("ui/panel.html", b"<iframe src=\"panel2.html\"></iframe>")]));
    assert_blocked(&iframe, "T002");
    let refresh =
        scan(&content_package(&[("ui/panel.html", b"<meta http-equiv=refresh content=\"0;url=https://evil.com\">")]));
    assert_blocked(&refresh, "T004");
    let base = scan(&content_package(&[("ui/panel.html", b"<base href=\"https://evil.com/\">")]));
    assert_blocked(&base, "T005");
    let import = scan(&content_package(&[("ui/panel.html", b"<link rel=import href=\"x.html\">")]));
    assert_blocked(&import, "T006");
    let sheet = scan(&content_package(&[("ui/panel.html", b"<link rel=stylesheet href=\"https://evil.com/a.css\">")]));
    assert_blocked(&sheet, "T006");
    let form = scan(&content_package(&[("ui/panel.html", b"<form action=\"/x\"><input></form>")]));
    assert_blocked(&form, "T003");
}

#[test]
fn entity_encoded_script_urls_are_refused() {
    let report = scan(&content_package(&[("ui/panel.html", b"<a href=\"&#106;avascript:alert(1)\">x</a>")]));
    assert_blocked(&report, "T008");
    let hex = scan(&content_package(&[("ui/panel.html", b"<a href=\"&#x6A;&#x61;vascript&#58;x\">x</a>")]));
    assert_blocked(&hex, "T008");
    let data = scan(&content_package(&[("ui/panel.html", b"<a href=\"data:text/html;base64,PHNjcmlwdD4=\">x</a>")]));
    assert_blocked(&data, "T009");
}

#[test]
fn svg_foreign_object_and_script_are_refused() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><foreignObject width="10" height="10"><body xmlns="http://www.w3.org/1999/xhtml"><b>x</b></body></foreignObject><script>alert(1)</script></svg>"#;
    let report = scan(&content_package(&[("ui/icon.svg", svg)]));
    assert_blocked(&report, "T030");
    assert_blocked(&report, "T001");
    let animate = br#"<svg xmlns="http://www.w3.org/2000/svg"><a><animate attributeName="href" values="javascript:alert(1)"/><text>x</text></a></svg>"#;
    assert_blocked(&scan(&content_package(&[("ui/icon.svg", animate)])), "T031");
    let remote = br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="https://evil.com/s.svg#a"/></svg>"#;
    assert_blocked(&scan(&content_package(&[("ui/icon.svg", remote)])), "T010");
    let xxe = br#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg"><text>&x;</text></svg>"#;
    assert_blocked(&scan(&content_package(&[("ui/icon.svg", xxe)])), "T032");
}

#[test]
fn css_escape_bypass_is_refused() {
    let css = br".panel { background: \75\72\6c(https://evil.com/track.png); }";
    assert_blocked(&scan(&content_package(&[("ui/theme.css", css)])), "T021");
    let plain = b".panel { background: url(//evil.com/track.png); }";
    assert_blocked(&scan(&content_package(&[("ui/theme.css", plain)])), "T021");
}

#[test]
fn css_code_hooks_are_refused() {
    let expression = b".panel { width: expression(alert(1)); }";
    assert_blocked(&scan(&content_package(&[("ui/theme.css", expression)])), "T022");
    let binding = b".panel { -moz-binding: url(x.xml#xss); }";
    assert_blocked(&scan(&content_package(&[("ui/theme.css", binding)])), "T023");
    let import = b"@import url(other.css);";
    assert_blocked(&scan(&content_package(&[("ui/theme.css", import)])), "T020");
    let inline = b"<div style=\"background:url(https://evil.com/p.png)\"></div>";
    assert_blocked(&scan(&content_package(&[("ui/panel.html", inline)])), "T021");
}

// --- Native mods --------------------------------------------------------------------------------------------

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
        let idata = writer.reserve_idata_section(u32::try_from(size).expect("small"));
        let base = idata.virtual_address as usize;
        let rva = |offset: usize| u32::try_from(base + offset).expect("small");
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

fn native_package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let manifest = manifest("native", "[native]\nbuild = \"0.1.0\"\n");
    let mut all = vec![("mod.toml", manifest.as_bytes())];
    all.extend_from_slice(files);
    package(&all)
}

/// A native mod is never approved and never blocked for being native: it goes to the owner with a dossier.
fn assert_sent_to_owner(report: &ScanReport) {
    assert_eq!(report.verdict, Verdict::ManualReviewRequired, "{:#?}", report.findings);
    assert!(report.requires_owner_review);
    assert!(report.has("N000"));
    assert_eq!(report.at_least(Severity::Reject).count(), 0, "{:#?}", report.findings);
}

#[test]
fn native_elf_goes_to_the_owner_with_a_dossier() {
    let elf = object_file(
        BinaryFormat::Elf,
        Architecture::X86_64,
        &["socket", "connect", "system", "dlopen"],
        &["mod_entry"],
    );
    let report = scan(&native_package(&[("lib/libdemo.so", &elf)]));
    assert_sent_to_owner(&report);
    let dossier = report.native_dossier.as_ref().expect("dossier");
    let binary = &dossier.binaries[0];
    assert_eq!(binary.format, "elf");
    assert_eq!(binary.architecture, "x86_64");
    assert_eq!(binary.bits, 64);
    assert_eq!(binary.sha256, avenue_scan_hex(&Sha256::digest(&elf)));
    assert!(binary.sections.iter().any(|section| section.name == ".text" && section.executable));
    assert_eq!(binary.imports_by_risk[&RiskCategory::Network], vec!["connect", "socket"]);
    assert_eq!(binary.imports_by_risk[&RiskCategory::ProcessExec], vec!["system"]);
    assert_eq!(binary.imports_by_risk[&RiskCategory::DynamicLoad], vec!["dlopen"]);
    assert!(binary.exports.iter().any(|export| export == "mod_entry"));
    assert!(report.has("N001") && report.has("N003"));
}

#[test]
fn native_mach_o_goes_to_the_owner_with_a_dossier() {
    let macho =
        object_file(BinaryFormat::MachO, Architecture::Aarch64, &["NSURLSession", "posix_spawn"], &["mod_entry"]);
    let report = scan(&native_package(&[("lib/libdemo.dylib", &macho)]));
    assert_sent_to_owner(&report);
    let binary = &report.native_dossier.as_ref().expect("dossier").binaries[0];
    assert_eq!(binary.format, "mach-o");
    assert_eq!(binary.architecture, "aarch64");
    assert!(binary.imports_by_risk.contains_key(&RiskCategory::Network), "{binary:#?}");
    assert!(binary.imports_by_risk.contains_key(&RiskCategory::ProcessExec), "{binary:#?}");
}

#[test]
fn native_pe_goes_to_the_owner_with_a_dossier() {
    let pe = pe_library(&[
        ("WS2_32.dll", &["connect", "send"]),
        ("KERNEL32.dll", &["CreateProcessW", "LoadLibraryA", "VirtualProtect"]),
        ("ADVAPI32.dll", &["RegSetValueExW"]),
    ]);
    let mut with_url = pe.clone();
    with_url.extend(b"\0https://evil.example/c2\0");
    let report = scan(&native_package(&[("bin/demo.dll", &with_url)]));
    assert_sent_to_owner(&report);
    let binary = &report.native_dossier.as_ref().expect("dossier").binaries[0];
    assert_eq!(binary.format, "pe");
    assert_eq!(binary.architecture, "x86_64");
    assert_eq!(binary.object_kind, "dynamic_library");
    assert_eq!(binary.libraries, vec!["ADVAPI32.dll", "KERNEL32.dll", "WS2_32.dll"]);
    assert_eq!(binary.imports_total, 6);
    assert_eq!(binary.imports_by_risk[&RiskCategory::Network], vec!["connect", "send"]);
    assert_eq!(binary.imports_by_risk[&RiskCategory::ProcessExec], vec!["CreateProcessW"]);
    assert_eq!(binary.imports_by_risk[&RiskCategory::DynamicLoad], vec!["LoadLibraryA", "VirtualProtect"]);
    assert_eq!(binary.imports_by_risk[&RiskCategory::RegistryOs], vec!["RegSetValueExW"]);
    assert_eq!(binary.strings.urls, vec!["https://evil.example/c2"]);
    assert!(report.has("N007"));
}

#[test]
fn native_source_goes_to_the_owner_with_a_dossier() {
    let cargo = b"[package]\nname = \"demo\"\n[dependencies]\nmod-api = \"1\"\n";
    let lib = b"pub fn run() { let _ = std::process::Command::new(\"sh\"); }\n";
    let report = scan(&native_package(&[("Cargo.toml", cargo), ("src/lib.rs", lib)]));
    assert_sent_to_owner(&report);
    let source = report.native_dossier.as_ref().and_then(|dossier| dossier.source.as_ref()).expect("source dossier");
    assert_eq!(source.files, 1);
    assert_eq!(source.dependencies, vec!["mod-api (crates.io 1)"]);
    assert!(source.uses_by_risk.contains_key(&RiskCategory::ProcessExec));
}

#[test]
fn an_unsafe_archive_blocks_even_a_native_mod() {
    let report = scan(&native_package(&[("../escape.so", b"x")]));
    assert_blocked(&report, "Z006");
    assert!(report.requires_owner_review);
}

// --- CLI ----------------------------------------------------------------------------------------------------

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("avenue-scan-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn the_cli_exit_code_is_the_verdict() {
    let dir = temp_dir("cli");
    let cases: [(&str, Vec<u8>, i32); 3] = [
        ("clean.citymod", content_package(&[("ui/theme.css", b".a { color: red; }")]), 0),
        ("native.citymod", native_package(&[]), 2),
        ("blocked.citymod", content_package(&[("ui/panel.html", b"<script>x</script>")]), 3),
    ];
    for (name, bytes, expected) in cases {
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("package written");
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_avenue-scan"))
            .arg("--json")
            .arg(&path)
            .output()
            .expect("the scanner runs");
        assert_eq!(output.status.code(), Some(expected), "{name}: {}", String::from_utf8_lossy(&output.stderr));
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON report");
        assert_eq!(json["schema"], "avenue-scan/report@1");
        assert!(json["findings"].is_array() && json["sha256"].is_string());
    }
    let missing = std::process::Command::new(env!("CARGO_BIN_EXE_avenue-scan"))
        .arg(dir.join("missing.citymod"))
        .output()
        .expect("the scanner runs");
    assert_eq!(missing.status.code(), Some(1));
    let usage = std::process::Command::new(env!("CARGO_BIN_EXE_avenue-scan")).output().expect("the scanner runs");
    assert_eq!(usage.status.code(), Some(1));
    std::fs::remove_dir_all(&dir).expect("temp dir removed");
}

// --- The repository's own mods and themes -------------------------------------------------------------------

fn repo() -> PathBuf {
    // cargo test runs from the package directory.
    Path::new("../..").to_path_buf()
}

#[test]
fn the_repository_mods_have_no_false_positives() {
    let mut scanned = 0;
    // The official mods live in their own repository: a checkout without a `mods/` folder scans the examples only.
    let official = std::fs::read_dir(repo().join("mods")).ok();
    let expected_count = if official.is_some() { 10 } else { 4 };
    let examples = std::fs::read_dir(repo().join("examples/mods")).expect("examples folder");
    for dir in official.into_iter().flatten().chain(examples) {
        let dir = dir.expect("entry").path();
        if !dir.join("mod.toml").is_file() {
            continue;
        }
        let report = avenue_scan::scan_directory(&dir, &ScanOptions::default()).expect("readable");
        let serious: Vec<_> = report.at_least(Severity::Review).filter(|finding| finding.code != "N000").collect();
        assert!(serious.is_empty(), "{}: {serious:#?}", dir.display());
        let expected =
            if report.kind == Some(ModKind::Native) { Verdict::ManualReviewRequired } else { Verdict::Clean };
        assert_eq!(report.verdict, expected, "{}", dir.display());
        scanned += 1;
    }
    assert_eq!(scanned, expected_count, "the official mods (when present) and the examples");
}

#[test]
fn the_ui_themes_have_no_false_positives() {
    let root = repo().join("crates/avenue-ui/assets");
    let mut files = Vec::new();
    let mut pending = vec![root.clone()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("assets folder") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
                matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm" | "css" | "svg" | "xml" | "toml")
            }) {
                let name = path.strip_prefix(&root).expect("inside").to_string_lossy().replace('\\', "/");
                files.push((format!("ui/{name}"), std::fs::read(&path).expect("readable")));
            }
        }
    }
    assert!(files.len() > 100, "only {} theme files found", files.len());
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())).collect();
    let report = scan(&content_package(&refs));
    let noisy: Vec<_> = report.at_least(Severity::Warn).collect();
    assert!(noisy.is_empty(), "{noisy:#?}");
    assert_eq!(report.verdict, Verdict::Clean);
}

#[test]
fn built_mod_modules_pass_the_wasm_policy() {
    let dir = repo().join("target/wasm32-unknown-unknown/release");
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for entry in entries {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("wasm") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("readable");
        let (summary, findings) = avenue_scan::check_wasm("mod.wasm", &bytes, &WasmPolicy::default());
        let refused: Vec<_> = findings.iter().filter(|finding| finding.severity >= Severity::Review).collect();
        assert!(refused.is_empty(), "{}: {refused:#?}", path.display());
        assert!(summary.valid);
    }
}
