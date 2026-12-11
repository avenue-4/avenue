//! Adversarial tests of the launcher's untrusted inputs: `mod.toml` manifests, `.citymod` packages (zip), the
//! choices and settings files, the launcher config, install links and registry downloads.
//!
//! Every input here is hostile or damaged on purpose. The contract: an error the player can read, never a panic,
//! never a file outside the folder the launcher was given, never a half-written package under a real name.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::config::LauncherConfig;
use crate::deep_link::parse_install_link;
use crate::mods::{self, Choices, load_choices, parse_manifest, valid_id};
use crate::registry::{self, Listing, sha256_hex, verify_and_install};

// ---- helpers --------------------------------------------------------------------------------------------------

/// A fresh empty folder, removed when dropped.
struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "avenue-adversarial-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Sandbox(dir)
    }
    /// A sub-folder to work in, so anything written *beside* it (an escape) is visible in `self`.
    fn inner(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    /// Every path below the sandbox, relative, sorted.
    fn tree(&self) -> Vec<String> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                out.push(p.strip_prefix(base).unwrap().display().to_string().replace('\\', "/"));
                if p.is_dir() {
                    walk(&p, base, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LISTED: Listing<'static> = Listing { id: "m", version: "0.1.0" };
const BASE: &str = "id = \"m\"\nname = \"M\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"content\"\n";

fn manifest_with(id: &str, extra: &str) -> String {
    format!("id = \"{id}\"\nname = \"M\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"content\"\n{extra}")
}

/// A zip with the given `(name, bytes)` entries, stored (no compression), names written as given.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }
    buf.into_inner()
}

fn write_pkg(dir: &Path, file: &str, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(file);
    std::fs::write(&p, bytes).unwrap();
    p
}

// ---- manifests -------------------------------------------------------------------------------------------------

#[test]
fn invalid_toml_is_an_error_not_a_panic() {
    for bad in [
        "",
        "id = ",
        "id = \"m\"\nid = \"n\"",
        "[[[[",
        "id = \"unterminated",
        "\u{feff}\u{0}\u{0}",
        "id = 'm'\nname = 'M'\nversion = 0.1.0",
        "a = [1, 2\n",
        "id = \"m\" name = \"M\"",
        "= = =",
    ] {
        assert!(parse_manifest(bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn missing_required_fields_are_refused_one_by_one() {
    for skip in ["id", "name", "version", "api", "kind"] {
        let text: String = BASE.lines().filter(|l| !l.starts_with(skip)).map(|l| format!("{l}\n")).collect();
        assert!(parse_manifest(&text).is_err(), "a manifest without `{skip}` must be refused");
    }
}

#[test]
fn wrong_types_for_known_fields_are_refused() {
    for extra in [
        "authors = \"nobody\"",
        "authors = [1, 2]",
        "description = 5",
        "conflicts = \"x\"",
        "conflicts = [1]",
        "capabilities = \"all\"",
        "capabilities = [\"fly\"]",
        "load = 3",
        "[load]\npriority = \"high\"",
        "[load]\nafter = \"x\"",
        "[load]\nsurprise = 1",
        "mixin = 4",
        "settings = 4",
    ] {
        assert!(parse_manifest(&manifest_with("m", extra)).is_err(), "{extra:?}");
    }
    for swap in [("id = \"m\"", "id = 5"), ("name = \"M\"", "name = [\"M\"]"), ("kind = \"content\"", "kind = 1")] {
        assert!(parse_manifest(&BASE.replace(swap.0, swap.1)).is_err(), "{swap:?}");
    }
}

#[test]
fn unknown_top_level_fields_are_ignored_by_design() {
    // A manifest written for a newer engine still lists; the engine itself refuses what it cannot read.
    let m = parse_manifest(&manifest_with("m", "from_the_future = true")).expect("an unknown field is ignored");
    let known = parse_manifest(&manifest_with("m", "")).unwrap();
    assert_eq!((m.id.as_str(), m.version.as_str(), m.kind.as_str()), ("m", "0.1.0", "content"));
    assert_eq!(m.consent_key, known.consent_key, "the unknown field changes nothing the player confirmed");
}

#[test]
fn giant_strings_do_not_blow_up() {
    let huge = "x".repeat(2 << 20);
    // A huge name, description and author are plain data: accepted, and they serialise.
    let m = parse_manifest(&format!(
        "id = \"m\"\nname = \"{huge}\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"content\"\ndescription = \"{huge}\"\nauthors = [\"{huge}\"]\n"
    ))
    .unwrap();
    assert_eq!(m.name.len(), huge.len());
    let json = serde_json::to_value(&m).expect("a huge manifest serialises for the window");
    assert_eq!(json["name"].as_str().map(str::len), Some(huge.len()), "the window gets the whole name");
    assert_eq!(json["authors"][0].as_str().map(str::len), Some(huge.len()));
    // A huge id, version, requirement or API line is refused.
    assert!(parse_manifest(&manifest_with(&huge, "")).is_err());
    assert!(parse_manifest(&BASE.replace("0.1.0", &format!("0.1.{huge}"))).is_err());
    assert!(parse_manifest(&manifest_with("m", &format!("[dependencies]\nd = \"{huge}\""))).is_err());
    assert!(parse_manifest(&BASE.replace("\"1.0\"", &format!("\"{huge}\""))).is_err());
    // Thousands of dependencies are fine.
    let many: String = (0..5000).map(|i| format!("dep{i} = \"^1\"\n")).collect();
    let m = parse_manifest(&manifest_with("m", &format!("[dependencies]\n{many}"))).unwrap();
    assert_eq!(m.dependencies.len(), 5000);
}

#[test]
fn deeply_nested_values_do_not_overflow_the_stack() {
    let deep = format!("{}1{}", "[".repeat(5000), "]".repeat(5000));
    assert!(parse_manifest(&manifest_with("m", &format!("x = {deep}"))).is_err(), "5000 nested arrays are refused");
    let nested: String = (0..300).map(|i| format!("[settings.a{i}.b]\n")).collect();
    assert!(parse_manifest(&manifest_with("m", &nested)).is_err(), "300 undeclared nested tables are refused");
}

#[test]
fn bad_semver_versions_are_refused() {
    for v in [
        "",
        "1",
        "1.0",
        "1.0.0.0",
        "01.0.0",
        "1.0.0-",
        "1.0.0+",
        "1.0.0-01",
        "v1.0.0",
        " 1.0.0",
        "1.0.0 ",
        "1.0.0\\n",
        "1.0.0-a\\n",
        "-1.0.0",
        "1.-1.0",
        "999999999999999999999.0.0",
        "1.0.0-α",
        "١.٠.٠",
        "1.0.0;rm -rf /",
        "1.0.0\\u0000",
        "..",
        "1.0.0/../x",
    ] {
        let text = BASE.replace("\"0.1.0\"", &format!("\"{v}\""));
        assert!(parse_manifest(&text).is_err(), "version {v:?} must be refused");
    }
    for v in ["0.0.0", "1.2.3-alpha.1+build.5", "10.20.30", "1.0.0-0.3.7"] {
        assert!(parse_manifest(&BASE.replace("\"0.1.0\"", &format!("\"{v}\""))).is_ok(), "{v}");
    }
}

#[test]
fn bad_api_lines_are_refused() {
    for api in [
        "", "0", "1.0.0", "1.0\\n", " 1.0", "-1.0", "99999.1", "0.99999", "a.b", "1.0-x", "1..0", "١.٠", "0.9", "0.1",
        "2.0",
    ] {
        assert!(parse_manifest(&BASE.replace("\"1.0\"", &format!("\"{api}\""))).is_err(), "api {api:?}");
    }
}

#[test]
fn bad_dependency_requirements_are_refused() {
    for req in [
        "",
        "   ",
        "^",
        "not-a-version",
        ">=",
        "1.x.y.z",
        "^1.0.0 ||",
        "^^1",
        "1.0.0\\n\\u0000",
        "@@",
        "^1.0.0\\n",
        ">=\\n1.0",
        "\\n^1",
        "^1,\\n<2",
        "^١",
        "1.١",
    ] {
        let text = manifest_with("m", &format!("[dependencies]\nd = \"{req}\""));
        assert!(parse_manifest(&text).is_err(), "requirement {req:?}");
    }
    assert!(parse_manifest(&manifest_with("m", "[dependencies]\nd = 5")).is_err());
    assert!(parse_manifest(&manifest_with("m", "[dependencies]\nd = [\"^1\"]")).is_err());
    assert!(parse_manifest(&manifest_with("m", "[dependencies]\nd = true")).is_err());
}

#[test]
fn self_dependency_self_conflict_and_self_ordering_are_refused() {
    for extra in [
        "[dependencies]\nm = \"^0.1\"",
        "[dependencies.m]\nversion = \"^0.1\"",
        "conflicts = [\"m\"]",
        "[load]\nafter = [\"m\"]",
        "[load]\nbefore = [\"m\"]",
    ] {
        let err = parse_manifest(&manifest_with("m", extra)).unwrap_err();
        assert!(err.contains("itself"), "{extra:?}: {err}");
    }
}

#[test]
fn a_dependency_that_is_also_a_conflict_is_refused() {
    let text = manifest_with("m", "conflicts = [\"d\"]\n[dependencies]\nd = \"^1\"");
    assert!(parse_manifest(&text).unwrap_err().contains("both a dependency and a conflict"));
    let text = manifest_with("m", "conflicts = [\"d\"]\n[dependencies.d]\nversion = \"^1\"\nsettings = { k = 1 }");
    assert!(parse_manifest(&text).is_err());
}

#[test]
fn a_dependency_cycle_across_two_manifests_parses_and_lists_without_looping() {
    // One manifest cannot see a cycle; the launcher must still list both mods and never recurse.
    let sb = Sandbox::new("cycle");
    let mods_dir = sb.inner("mods");
    let a = manifest_with("cyc_a", "[dependencies]\ncyc_b = \"^0.1\"");
    let b = manifest_with("cyc_b", "[dependencies]\ncyc_a = \"^0.1\"");
    write_pkg(&mods_dir, "a.citymod", &zip_of(&[("mod.toml", a.as_bytes())]));
    write_pkg(&mods_dir, "b.citymod", &zip_of(&[("mod.toml", b.as_bytes())]));
    let list = mods::list(None, &mods_dir, &sb.inner("settings"), true);
    let ids: BTreeSet<_> = list.mods.iter().map(|m| m.manifest.id.as_str()).collect();
    assert!(ids.contains("cyc_a") && ids.contains("cyc_b"), "{ids:?}");
    assert!(serde_json::to_string(&list).is_ok());
}

#[test]
fn a_missing_transitive_dependency_does_not_stop_the_listing() {
    let sb = Sandbox::new("missing-dep");
    let mods_dir = sb.inner("mods");
    let a = manifest_with("needs_ghost", "[dependencies]\nghost_of_a_mod = \">=9.0.0\"");
    write_pkg(&mods_dir, "a.citymod", &zip_of(&[("mod.toml", a.as_bytes())]));
    let list = mods::list(None, &mods_dir, &sb.inner("settings"), true);
    let m = list.mods.iter().find(|m| m.manifest.id == "needs_ghost").expect("listed");
    assert_eq!(m.manifest.dependencies["ghost_of_a_mod"], ">=9.0.0");
}

#[test]
fn conflicting_pinned_settings_between_two_mods_are_kept_apart() {
    let sb = Sandbox::new("pins");
    let mods_dir = sb.inner("mods");
    let a = manifest_with("pin_a", "[dependencies.shared]\nversion = \"^1\"\nsettings = { mode = \"fast\" }");
    let b = manifest_with("pin_b", "[dependencies.shared]\nversion = \"^1\"\nsettings = { mode = \"slow\" }");
    write_pkg(&mods_dir, "a.citymod", &zip_of(&[("mod.toml", a.as_bytes())]));
    write_pkg(&mods_dir, "b.citymod", &zip_of(&[("mod.toml", b.as_bytes())]));
    let list = mods::list(None, &mods_dir, &sb.inner("settings"), true);
    let pin =
        |id: &str| list.mods.iter().find(|m| m.manifest.id == id).unwrap().manifest.pinned["shared"]["mode"].clone();
    assert_eq!(pin("pin_a"), "fast");
    assert_eq!(pin("pin_b"), "slow", "one mod's pin never leaks into another's");
}

#[test]
fn odd_pinned_setting_values_are_data_not_crashes() {
    let table = "[dependencies.d]\nversion = \"^1\"\n[dependencies.d.settings]\nnested = { a = { b = [1, 2, { c = 3 }] } }\nwhen = 1979-05-27T07:32:00Z\nnan = nan\nhuge = 9223372036854775807\ntext = \"line\\nbreak \\u0000 <b>\"\n";
    let m = parse_manifest(&manifest_with("m", table)).unwrap();
    assert_eq!(m.pinned["d"].len(), 5);
    assert!(serde_json::to_string(&m).is_ok());
    for bad in [
        "[dependencies.d]\nversion = \"^1\"\nsettings = 5",
        "[dependencies.d]\nversion = \"^1\"\nsettings = [\"a\"]",
        "[dependencies.d]\nversion = \"^1\"\nsettings = \"x\"",
        "[dependencies.d]\nsettings = { a = 1 }",
        "[dependencies.d]\nversion = 5",
        "[dependencies.d]\nversion = \"^1\"\nextra = 1",
        "[dependencies.d]\n",
    ] {
        assert!(parse_manifest(&manifest_with("m", bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn invalid_ui_and_shader_sections_are_refused_or_contained() {
    for extra in [
        "[[shader]]\nslot = \"lighting\"\nfile = \"../../etc/passwd\"",
        "[[shader]]\nslot = \"lighting\"\nfile = \"/etc/passwd\"",
        "[[shader]]\nslot = \"lighting\"\nfile = \"..\\\\..\\\\evil.wgsl\"",
        "[[shader]]\nslot = \"lighting\"\nfile = \"C:/evil.wgsl\"",
        "[[shader]]\nslot = \"lighting\"\nfile = \"a/./b.wgsl\"",
        "[[shader]]\nslot = \"lighting\"\nfile = \"a//b.wgsl\"",
        "[[shader]]\nslot = \"lighting\"\nfile = \"\"",
        "[[shader]]\nslot = \"nonsense\"\nfile = \"a.wgsl\"",
        "[[shader]]\nslot = \"fog\"\nfile = \"a.wgsl\"\n[[shader]]\nslot = \"fog\"\nfile = \"b.wgsl\"",
        "capabilities = [\"input\"]\n[[shader]]\nslot = \"fog\"\nfile = \"a.wgsl\"",
        "shader = 3",
    ] {
        assert!(parse_manifest(&manifest_with("m", extra)).is_err(), "{extra:?}");
    }
    // Malformed `[ui]` tables are refused (by their shape, or for the missing `ui` capability), never a panic.
    for extra in [
        "ui = 5",
        "ui = \"x\"",
        "[ui]\nfragment = 5",
        "[ui]\nfragment = [1]",
        "[[ui.fragment]]\nslot = 5\nentry = \"a.xml\"",
        "[[ui.fragment]]\nslot = \"a\"",
        "[ui]\ntheme = 5",
    ] {
        assert!(parse_manifest(&manifest_with("m", extra)).is_err(), "{extra:?}");
    }
}

#[test]
fn kind_sections_must_match() {
    assert!(parse_manifest(&manifest_with("m", "[wasm]\nsha256 = \"00\"")).is_err());
    assert!(parse_manifest(&manifest_with("m", "[native]\nbuild = \"0.1.0\"")).is_err());
    assert!(parse_manifest(&BASE.replace("content", "native")).is_err(), "native needs [native]");
    let wasm = BASE.replace("content", "wasm");
    let hash = "A".repeat(64);
    assert!(parse_manifest(&format!("{wasm}[wasm]\nsha256 = \"{hash}\"")).is_err(), "upper-case digest");
    assert!(parse_manifest(&format!("{wasm}[wasm]\nsha256 = \"{}\\n\"", "a".repeat(63))).is_err(), "63 hex + newline");
    assert!(parse_manifest(&format!("{wasm}[wasm]\nsha256 = \"{}\"", "a".repeat(64))).is_ok());
}

// ---- ids, filenames and attribution strings --------------------------------------------------------------------

#[test]
fn weird_mod_ids_are_refused() {
    let long = "a".repeat(65);
    for id in [
        "",
        "A",
        "-a",
        "_a",
        ".a",
        "a b",
        "a/b",
        "a\\b",
        "..",
        "../x",
        "a/../b",
        "a\0b",
        "a\n",
        "\na",
        "a\t",
        "é",
        "а",  // Cyrillic a
        "ａ", // fullwidth a
        "a\u{200b}",
        "a\u{202e}b",
        "a:b",
        "a*",
        "a%2e",
        "😀",
        &long,
    ] {
        assert!(!valid_id(id), "{id:?} must not be a mod id");
    }
    for id in ["a", "0", "a.b-c_d", &"a".repeat(64), "nam", "9lives"] {
        assert!(valid_id(id), "{id:?}");
    }
}

#[test]
fn weird_ids_in_a_manifest_text_are_refused() {
    for id in ["a\\n", "a\\u0000", "..\\\\..\\\\evil", "../evil", "a/b", "A", "a\\u202eb"] {
        let text = BASE.replace("id = \"m\"", &format!("id = \"{id}\""));
        assert!(parse_manifest(&text).is_err(), "id {id:?}");
    }
    // neighbours (dependency / conflict / load order) are validated as ids too
    for extra in [
        "conflicts = [\"../x\"]",
        "conflicts = [\"A\"]",
        "[load]\nafter = [\"a/b\"]",
        "[load]\nbefore = [\"\"]",
        "[dependencies]\n\"../x\" = \"^1\"",
        "[dependencies]\n\"\" = \"^1\"",
    ] {
        assert!(parse_manifest(&manifest_with("m", extra)).is_err(), "{extra:?}");
    }
}

#[test]
fn hostile_attribution_strings_are_carried_as_plain_data() {
    let name = "<script>alert(1)</script> \u{202e}evil";
    let author = "\"><img src=x onerror=alert(1)> line\\nbreak";
    let text = format!(
        "id = \"m\"\nname = \"{}\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"content\"\nauthors = [\"{}\"]\ndescription = \"{}\"\n",
        name.replace('"', "\\\""),
        author.replace('"', "\\\""),
        author.replace('"', "\\\"")
    );
    let m = parse_manifest(&text).unwrap();
    assert_eq!(m.name, name);
    assert!(m.authors[0].contains("onerror") && m.authors[0].contains('\n'));
    let json = serde_json::to_string(&m).unwrap();
    assert!(!json.contains('\n'), "JSON escapes the line break");
    // a blank or whitespace-only name is refused whatever the whitespace
    for blank in ["", " ", "\\t", "\\n", "\\u00a0", "\\u3000"] {
        let t = BASE.replace("name = \"M\"", &format!("name = \"{blank}\""));
        assert!(parse_manifest(&t).is_err(), "name {blank:?}");
    }
}

#[test]
fn settings_files_cannot_be_aimed_outside_the_settings_folder() {
    // `save_values` / `reset_values` write `<settings>/<id>.toml`; the id is validated before it gets there.
    let sb = Sandbox::new("settings-path");
    let mods_dir = sb.inner("mods");
    let settings = sb.inner("settings");
    for id in ["../escape", "..\\escape", "/abs", "a/b"] {
        let text = BASE.replace("id = \"m\"", &format!("id = {id:?}"));
        write_pkg(&mods_dir, "x.citymod", &zip_of(&[("mod.toml", text.as_bytes())]));
        let list = mods::list(None, &mods_dir, &settings, true);
        assert!(list.mods.iter().all(|m| m.manifest.id != id), "{id:?} was listed as a mod");
        assert!(!list.problems.is_empty());
    }
    assert!(!sb.0.join("escape.toml").exists());
}

// ---- packages --------------------------------------------------------------------------------------------------

#[test]
fn a_package_with_slip_entries_installs_without_writing_them_anywhere() {
    // The launcher only reads `mod.toml` and copies the archive whole; it never extracts. Zip-slip names must
    // therefore leave no trace outside the mods folder (the engine extracts with its own checks).
    let sb = Sandbox::new("slip");
    let src = sb.inner("src");
    let mods_dir = sb.inner("mods");
    let pkg = zip_of(&[
        ("mod.toml", BASE.as_bytes()),
        ("../../evil.txt", b"pwned"),
        ("/etc/evil.txt", b"pwned"),
        ("..\\..\\evil.txt", b"pwned"),
        ("C:\\Windows\\evil.txt", b"pwned"),
        ("a/../../evil2.txt", b"pwned"),
    ]);
    let path = write_pkg(&src, "slip.citymod", &pkg);
    let m = mods::install_package(&path, &mods_dir).expect("a valid manifest installs");
    assert_eq!(m.id, "m");
    assert_eq!(std::fs::read(mods_dir.join("slip.citymod")).unwrap(), pkg, "the archive is copied byte for byte");
    let tree = sb.tree();
    assert!(!tree.iter().any(|p| p.contains("evil")), "{tree:?}");
    assert!(!Path::new("/etc/evil.txt").exists());
    assert!(!std::env::temp_dir().join("evil.txt").exists());
    assert!(!std::env::temp_dir().join("evil2.txt").exists());
}

#[test]
fn the_manifest_must_sit_at_the_archive_root() {
    for name in ["sub/mod.toml", "../mod.toml", "/mod.toml", "MOD.TOML", "mod.toml.bak", " mod.toml"] {
        let sb = Sandbox::new("root");
        let path = write_pkg(&sb.inner("src"), "x.citymod", &zip_of(&[(name, BASE.as_bytes())]));
        assert!(mods::read_package_manifest(&path).is_err(), "{name:?} is not the root manifest");
        assert!(mods::install_package(&path, &sb.inner("mods")).is_err());
        assert!(!sb.0.join("mods/x.citymod").exists(), "nothing installed: {:?}", sb.tree());
    }
}

#[test]
fn damaged_archives_are_errors_not_panics() {
    let good = zip_of(&[("mod.toml", BASE.as_bytes())]);
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("one byte", vec![b'P']),
        ("garbage", b"this is not a zip archive at all".repeat(100)),
        ("only the signature", b"PK\x03\x04".to_vec()),
        ("only an end record", b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec()),
        ("empty archive", zip_of(&[])),
        ("no manifest", zip_of(&[("readme.txt", b"hi")])),
    ];
    for cut in [1, 10, good.len() / 2, good.len() - 1] {
        cases.push(("truncated", good[..cut].to_vec()));
    }
    // Every case so far is structurally broken or has no manifest: reading it MUST fail, and nothing is installed.
    for (what, bytes) in cases {
        let sb = Sandbox::new("damaged");
        let path = write_pkg(&sb.inner("src"), "d.citymod", &bytes);
        assert!(mods::read_package_manifest(&path).is_err(), "{what}: a damaged archive was read as a mod");
        assert!(mods::install_package(&path, &sb.inner("mods")).is_err(), "{what}: a damaged archive was installed");
        assert!(!sb.0.join("mods/d.citymod").exists(), "{what}: a bad package was installed");
    }
    // A flipped bit may land in a file name or a padding byte and still leave a readable archive, so it is only
    // required not to panic; whenever reading fails, installing must fail too and leave nothing behind.
    for at in [0, 4, 10, good.len() / 2, good.len() - 5] {
        let mut flipped = good.clone();
        flipped[at] ^= 0xFF;
        let sb = Sandbox::new("flipped");
        let path = write_pkg(&sb.inner("src"), "d.citymod", &flipped);
        if mods::read_package_manifest(&path).is_err() {
            assert!(mods::install_package(&path, &sb.inner("mods")).is_err(), "bit flip at {at}");
            assert!(!sb.0.join("mods/d.citymod").exists(), "bit flip at {at}: a bad package was installed");
        } else {
            // Still readable: it installs as the very bytes that were read, never as something else.
            mods::install_package(&path, &sb.inner("mods")).unwrap_or_else(|e| panic!("bit flip at {at}: {e}"));
            assert_eq!(std::fs::read(sb.0.join("mods/d.citymod")).unwrap(), flipped, "bit flip at {at}");
        }
    }
}

/// Behaviour: a package of more entries than the engine opens (`av_mods::package::MAX_ENTRIES`, 4096) is refused
/// when read, and the Mods page lists it as a problem; a package right at the limit reads and lists.
/// Why: the engine refuses such a package at start, so the launcher showed a mod the game never loads; and every
/// `locales/*.toml` entry of a package was read and held at once, so an archive of thousands of small entries
/// held gigabytes on every refresh of the Mods page.
#[test]
fn a_package_with_more_entries_than_the_engine_opens_is_refused() {
    let names: Vec<String> = (0..mods::MAX_ENTRIES).map(|n| format!("data/f{n}.dat")).collect();
    let package = |id: &str, others: usize| {
        let manifest = manifest_with(id, "");
        let mut entries: Vec<(&str, &[u8])> = vec![("mod.toml", manifest.as_bytes())];
        entries.extend(names[..others].iter().map(|n| (n.as_str(), &b""[..])));
        zip_of(&entries)
    };
    let sb = Sandbox::new("entries");
    let mods_dir = sb.inner("mods");
    let at_limit = write_pkg(&mods_dir, "at.citymod", &package("at_limit", mods::MAX_ENTRIES - 1));
    let over = write_pkg(&mods_dir, "over.citymod", &package("over_limit", mods::MAX_ENTRIES));
    assert_eq!(mods::read_package_manifest(&at_limit).map(|m| m.id).as_deref(), Ok("at_limit"));
    let refused = mods::read_package_manifest(&over).unwrap_err();
    assert!(refused.contains("4097 entries") && refused.contains("4096"), "{refused}");

    let list = mods::list(None, &mods_dir, &sb.inner("settings"), true);
    let ids: BTreeSet<_> = list.mods.iter().map(|m| m.manifest.id.as_str()).collect();
    assert!(ids.contains("at_limit") && !ids.contains("over_limit"), "{ids:?}");
    assert!(
        list.problems.iter().any(|p| p.path.ends_with("over.citymod") && p.message == refused),
        "{:?}",
        list.problems
    );
}

#[test]
fn a_non_utf8_or_binary_manifest_is_an_error() {
    for bytes in [&b"\xff\xfe\x00id = \"m\""[..], &b"id = \"m\xc3\x28\""[..], &[0u8; 64][..], &b"\x80\x81\x82"[..]] {
        let sb = Sandbox::new("utf8");
        let path = write_pkg(&sb.inner("src"), "u.citymod", &zip_of(&[("mod.toml", bytes)]));
        assert!(mods::read_package_manifest(&path).is_err(), "{bytes:?}");
    }
}

#[test]
fn a_zip_bomb_manifest_is_refused_after_a_bounded_read() {
    // 64 MiB of spaces deflates to a few dozen KiB. Reading stops just past the 64 KiB limit and the package is
    // refused: never 64 MiB in memory, never a truncated manifest accepted.
    let sb = Sandbox::new("bomb");
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("mod.toml", opts).unwrap();
        zip.write_all(BASE.as_bytes()).unwrap();
        let chunk = vec![b' '; 1 << 20];
        for _ in 0..64 {
            zip.write_all(&chunk).unwrap();
        }
        zip.write_all(b"[[[ broken").unwrap();
        zip.finish().unwrap();
    }
    let bytes = buf.into_inner();
    assert!(bytes.len() < 1 << 20, "the archive itself is small ({} bytes)", bytes.len());
    let path = write_pkg(&sb.inner("src"), "bomb.citymod", &bytes);
    assert!(mods::read_package_manifest(&path).unwrap_err().contains("larger than 64 KiB"));
}

#[test]
fn a_symlink_entry_named_mod_toml_is_not_followed() {
    let sb = Sandbox::new("symlink");
    // A perfectly valid manifest that lives outside the sandbox: if the symlink were followed, it would load.
    let outside = Sandbox::new("symlink-target");
    let target = outside.0.join("mod.toml");
    std::fs::write(&target, BASE).unwrap();
    assert!(parse_manifest(&std::fs::read_to_string(&target).unwrap()).is_ok(), "the target is a valid manifest");
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.add_symlink("mod.toml", target.to_str().unwrap(), opts).unwrap();
        zip.add_symlink("link-out", "../../../..", opts).unwrap();
        zip.finish().unwrap();
    }
    let path = write_pkg(&sb.inner("src"), "s.citymod", &buf.into_inner());
    // The "content" of the symlink entry is its target path text, which is not a manifest: the valid file it
    // points at is never read.
    assert!(mods::read_package_manifest(&path).is_err(), "the symlink was followed to a valid manifest");
    assert!(mods::install_package(&path, &sb.inner("mods")).is_err());
    assert!(!sb.0.join("mods/s.citymod").exists(), "nothing installed: {:?}", sb.tree());
}

#[test]
fn install_refuses_foreign_extensions_and_missing_files() {
    let sb = Sandbox::new("ext");
    let src = sb.inner("src");
    let good = zip_of(&[("mod.toml", BASE.as_bytes())]);
    for name in ["m.zip", "m", "m.citymod.exe", "m.CITYMOD.txt"] {
        let p = write_pkg(&src, name, &good);
        assert!(mods::install_package(&p, &sb.inner("mods")).is_err(), "{name}");
    }
    assert!(mods::install_package(&src.join("ghost.citymod"), &sb.inner("mods")).is_err());
    assert!(mods::install_package(&src, &sb.inner("mods")).is_err(), "a directory");
}

#[test]
fn install_keeps_weird_file_names_inside_the_mods_folder() {
    let sb = Sandbox::new("names");
    let src = sb.inner("src");
    let mods_dir = sb.inner("mods");
    for (n, name) in [
        "with space.citymod",
        "ünï©ode.citymod",
        "a'b\"c.citymod",
        "semi;colon&amp.citymod",
        "😀.citymod",
        "..citymod.citymod",
        "a.b.c.citymod",
    ]
    .into_iter()
    .enumerate()
    {
        // One mod id per file: a second package of the same id would shadow the first (refused).
        let good = zip_of(&[("mod.toml", manifest_with(&format!("m{n}"), "").as_bytes())]);
        // Some hosts (NTFS) cannot even create names with `"` and the like: skip those there.
        std::fs::create_dir_all(&src).unwrap();
        let p = src.join(name);
        if std::fs::write(&p, &good).is_err() {
            continue;
        }
        mods::install_package(&p, &mods_dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(mods_dir.join(name).is_file(), "{name}");
    }
    assert!(sb.tree().iter().all(|p| p.starts_with("src") || p.starts_with("mods")), "{:?}", sb.tree());
    // no temporary file is left behind
    assert!(
        std::fs::read_dir(&mods_dir).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part"))
    );
}

#[test]
fn installing_another_mod_over_a_file_name_is_refused() {
    let sb = Sandbox::new("overwrite");
    let mods_dir = sb.inner("mods");
    let src = sb.inner("src");
    let first = zip_of(&[("mod.toml", manifest_with("first", "").as_bytes())]);
    let other = zip_of(&[("mod.toml", manifest_with("other", "").as_bytes())]);
    mods::install_package(&write_pkg(&src, "same.citymod", &first), &mods_dir).unwrap();
    let err = mods::install_package(&write_pkg(&src.join("2"), "same.citymod", &other), &mods_dir).unwrap_err();
    assert!(err.contains("already holds"), "{err}");
    assert_eq!(std::fs::read(mods_dir.join("same.citymod")).unwrap(), first, "the first package is intact");
}

#[test]
fn duplicate_ids_in_two_packages_are_reported_not_merged() {
    let sb = Sandbox::new("dupes");
    let mods_dir = sb.inner("mods");
    let a = zip_of(&[("mod.toml", manifest_with("twin", "").as_bytes())]);
    write_pkg(&mods_dir, "a.citymod", &a);
    write_pkg(&mods_dir, "b.citymod", &a);
    let list = mods::list(None, &mods_dir, &sb.inner("settings"), true);
    assert_eq!(list.mods.iter().filter(|m| m.manifest.id == "twin").count(), 1);
    assert!(list.problems.iter().any(|p| p.message.contains("duplicate id twin")));
}

#[test]
fn the_mods_folder_full_of_junk_lists_without_panicking() {
    let sb = Sandbox::new("junk");
    let mods_dir = sb.inner("mods");
    write_pkg(&mods_dir, "empty.citymod", b"");
    write_pkg(&mods_dir, "text.citymod", b"hello");
    write_pkg(&mods_dir, "bad-utf8.citymod", &zip_of(&[("mod.toml", b"\xff\xff")]));
    write_pkg(&mods_dir, ".hidden.citymod", b"x");
    write_pkg(&mods_dir, "notes.txt", b"x");
    std::fs::create_dir_all(mods_dir.join("folder.citymod")).unwrap();
    std::fs::create_dir_all(mods_dir.join("unpacked")).unwrap();
    std::fs::write(mods_dir.join("unpacked/mod.toml"), BASE).unwrap();
    let list = mods::list(None, &mods_dir, &sb.inner("settings"), true);
    assert!(list.mods.iter().all(|m| m.manifest.id != "m"), "an unpacked folder is not loaded");
    // Each damaged package is one problem under its own name, and so is the unpacked folder (the engine never loads
    // it); the hidden file and the other files are not.
    let mut reported: Vec<String> =
        list.problems.iter().map(|p| Path::new(&p.path).file_name().unwrap().to_string_lossy().into_owned()).collect();
    reported.sort();
    assert_eq!(
        reported,
        ["bad-utf8.citymod", "empty.citymod", "folder.citymod", "text.citymod", "unpacked"],
        "{:?}",
        list.problems
    );
    assert!(list.problems.iter().all(|p| !p.message.trim().is_empty()), "{:?}", list.problems);
    let unpacked = list.problems.iter().find(|p| p.path.ends_with("unpacked")).unwrap();
    assert!(unpacked.message.contains(".citymod"), "the player is told what to do: {}", unpacked.message);
    let json = serde_json::to_value(&list).expect("the list serialises for the window");
    assert_eq!(json["problems"].as_array().map(Vec::len), Some(5));
}

// ---- registry downloads ----------------------------------------------------------------------------------------

#[test]
fn verify_and_install_cleans_up_after_a_wrong_package() {
    let sb = Sandbox::new("verify");
    let mods_dir = sb.inner("mods");
    // the digest matches but the bytes are not a package: refused and the temporary file is removed
    for bytes in [b"not a zip".to_vec(), zip_of(&[("nothing.txt", b"x")]), zip_of(&[("mod.toml", b"[[[")])] {
        let err = verify_and_install(&bytes, &sha256_hex(&bytes), None, LISTED, &mods_dir).unwrap_err();
        assert!(err.contains("not a valid"), "{err}");
        assert_eq!(std::fs::read_dir(&mods_dir).unwrap().count(), 0, "{:?}", sb.tree());
    }
}

/// Behaviour: a registry install and a local install each remove the hidden `.part` files that an install killed
/// halfway left in the mods folder, once they are [`mods::STALE_PART_AGE`] old. A younger part (another install
/// still writing it), a quarantined package and the player's own files are left alone, whatever their age.
/// Why: a part is written from memory and renamed within seconds, so one that old was left by a launcher that was
/// killed or lost power mid-install. Nothing ever removed it, and each one held up to 900 MiB.
#[test]
fn an_install_removes_the_parts_a_killed_install_left_behind() {
    let sb = Sandbox::new("stale-parts");
    let mods_dir = sb.inner("mods");
    let old = std::time::SystemTime::now() - mods::STALE_PART_AGE - std::time::Duration::from_secs(60);
    let put = |name: &str, aged: bool| {
        let p = write_pkg(&mods_dir, name, b"PK\x03\x04 half a package");
        if aged {
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
        }
    };
    let kept = [".registry-fedcba9876543210-0f0f.part", ".m.revoked.citymod", "notes.part", "keep.txt"];
    let install = |what: &str, run: &dyn Fn()| {
        put(".registry-0123456789abcdef-dead.part", true);
        put(".other.citymod.part", true);
        put(kept[0], false);
        for name in &kept[1..] {
            put(name, true);
        }
        run();
        let mut left: Vec<String> = std::fs::read_dir(&mods_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".citymod") || n.starts_with('.'))
            .collect();
        left.sort();
        let mut want: Vec<String> = kept.iter().map(|s| (*s).to_owned()).collect();
        want.sort();
        assert_eq!(left, want, "{what}");
    };
    let bytes = zip_of(&[("mod.toml", BASE.as_bytes())]);
    install("registry install", &|| {
        verify_and_install(&bytes, &sha256_hex(&bytes), None, LISTED, &mods_dir).unwrap();
    });
    let local = write_pkg(&sb.inner("src"), "n.citymod", &zip_of(&[("mod.toml", manifest_with("n", "").as_bytes())]));
    install("local install", &|| {
        mods::install_package(&local, &mods_dir).unwrap();
    });
}

#[test]
fn digests_with_padding_or_the_wrong_shape_are_refused() {
    let bytes = zip_of(&[("mod.toml", BASE.as_bytes())]);
    let good = sha256_hex(&bytes);
    let sb = Sandbox::new("digest");
    for bad in [
        String::new(),
        "0".repeat(63),
        "0".repeat(65),
        format!("{}g", "0".repeat(63)),
        format!("{good}\0"),
        format!("sha256:{good}"),
        format!("{good}{good}"),
        "é".repeat(32),
    ] {
        assert!(registry::normalize_sha256(&bad).is_err(), "{bad:?}");
        assert!(verify_and_install(&bytes, &bad, None, LISTED, &sb.inner("mods")).is_err(), "{bad:?}");
    }
    // surrounding whitespace and case are tolerated
    let padded = format!("  {}\n", good.to_uppercase());
    assert_eq!(registry::normalize_sha256(&padded).unwrap(), good);
    // a header for another file is refused even when the listing matches
    assert!(verify_and_install(&bytes, &good, Some(&"f".repeat(64)), LISTED, &sb.inner("mods")).is_err());
    assert!(verify_and_install(&bytes, &good, Some("garbage"), LISTED, &sb.inner("mods")).is_err());
    assert_eq!(std::fs::read_dir(sb.0.join("mods")).unwrap().count(), 0);
}

#[test]
fn a_package_cannot_choose_its_install_path_through_its_id() {
    // The package file name is `<id>.citymod`; the id is validated first, so no id can climb out of the folder.
    let sb = Sandbox::new("id-path");
    let mods_dir = sb.inner("mods");
    for id in ["../../evil", "..\\\\evil", "/abs/evil", "a/b"] {
        let text = BASE.replace("id = \"m\"", &format!("id = \"{id}\""));
        let bytes = zip_of(&[("mod.toml", text.as_bytes())]);
        assert!(verify_and_install(&bytes, &sha256_hex(&bytes), None, LISTED, &mods_dir).is_err(), "{id:?}");
    }
    assert_eq!(sb.tree(), ["mods"]);
}

// ---- install links ---------------------------------------------------------------------------------------------

/// Behaviour: each hostile link is refused for its own reason: characters a link never has (escapes, controls,
/// spaces, `\`, `?`, `#`), a scheme that is not `avenue://`, another action, a wrong number of segments, a bad
/// slug, a version that is not semver, or a link over the size limit.
/// Why: asserting only "an error" let one guard stand in for another: with the character filter gone, `%2e%2e`
/// was still refused (as a bad slug) and the test passed with that guard missing.
#[test]
fn hostile_install_links_are_refused() {
    const CHARS: &str = "the link has characters an install link never has";
    const SHAPE: &str = "expected avenue://install/<slug>/<version>";
    const SCHEME: &str = "not an avenue:// link";
    const ACTION: &str = "only install links are supported";
    let too_long = format!("the link is longer than {} bytes", crate::deep_link::MAX_LINK_BYTES);
    let long = "a".repeat(65);
    let cases: Vec<(String, &str)> = vec![
        ("avenue://install/a/1.0.0/..".into(), SHAPE),
        ("avenue://install/../../1.0.0".into(), SHAPE),
        ("avenue://install/./1.0.0".into(), r#"invalid mod name ".""#),
        ("avenue://install/a/..".into(), r#"invalid version "..""#),
        ("avenue://install/a\0b/1.0.0".into(), CHARS),
        ("avenue://install/a/1.0.0%00".into(), CHARS),
        ("avenue://install/%2e%2e/1.0.0".into(), CHARS),
        ("avenue://install/a/1.0.0?sha256=00".into(), CHARS),
        ("avenue://install/a/1.0.0#frag".into(), CHARS),
        ("avenue://install/а/1.0.0".into(), "invalid mod name"),
        ("avenue://install/ａ/1.0.0".into(), "invalid mod name"),
        ("avenue://install/a/1.0.0\u{202e}".into(), "invalid version"),
        ("avenue://install/a/١.٠.٠".into(), "invalid version"),
        ("avenue://install/a/01.0.0".into(), r#"invalid version "01.0.0""#),
        ("avenue://install/a/1.0".into(), r#"invalid version "1.0""#),
        ("avenue://install/a/1.0.0\\..\\..".into(), CHARS),
        ("avenue://install\\a/1.0.0".into(), CHARS),
        ("avenue:install/a/1.0.0".into(), SCHEME),
        ("avenue:///install/a/1.0.0".into(), ACTION),
        ("avenue://Install/a/1.0.0".into(), ACTION),
        ("AVENUE://install/a/1.0.0".into(), SCHEME),
        ("avenue://install/a/1.0.0 --engine=/tmp/evil".into(), CHARS),
        ("avenue://install/a/1.0.0\n--flag".into(), CHARS),
        (format!("avenue://install/{long}/1.0.0"), "invalid mod name"),
        (format!("avenue://install/a/{}", "9".repeat(5000)), &too_long),
        (format!("avenue://install/{}/1.0.0", "a/".repeat(5000)), &too_long),
        ("javascript:alert(1)".into(), SCHEME),
        ("file:///etc/passwd".into(), SCHEME),
        ("avenue://".into(), ACTION),
        ("avenue://install".into(), SHAPE),
        ("avenue://install/".into(), SHAPE),
        ("avenue://install//".into(), SHAPE),
    ];
    for (bad, why) in &cases {
        let short: String = bad.chars().take(60).collect();
        let err = parse_install_link(bad).expect_err(&short);
        assert!(err.starts_with(why), "{short:?}: refused as {err:?}, not as {why:?}");
    }
}

#[test]
fn install_links_found_in_arguments_are_parsed_strictly() {
    let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    // the program name (argument 0) is never a link
    assert!(crate::deep_link::from_args(args(&["avenue://install/a/1.0.0"])).is_none());
    let hit =
        crate::deep_link::from_args(args(&["x", "--flag", "avenue://install/../1.0.0", "avenue://install/b/1.0.0"]));
    assert_eq!(
        hit,
        Some(Err(r#"invalid mod name "..""#.into())),
        "the first link wins, and a bad one is reported, not skipped"
    );
}

// ---- choices, settings and config files ------------------------------------------------------------------------

#[test]
fn a_corrupt_choices_file_is_an_error_the_list_survives() {
    let sb = Sandbox::new("choices");
    let settings = sb.inner("settings");
    let file = settings.join(mods::CHOICES_FILE);
    let cases: Vec<Vec<u8>> = vec![
        b"enabled = [".to_vec(),
        b"enabled = \"nam\"".to_vec(),
        b"enabled = [1, 2]".to_vec(),
        b"enabled = [\"../../evil\"]".to_vec(),
        b"enabled = [\"A\"]".to_vec(),
        b"trusted = [\"ok\"]\nsurprise = 1".to_vec(),
        b"\xff\xfe\x00\x00".to_vec(),
        b"\x00".repeat(1000),
    ];
    for bytes in cases {
        std::fs::write(&file, &bytes).unwrap();
        assert!(load_choices(&settings).is_err(), "{:?}", String::from_utf8_lossy(&bytes));
        let list = mods::list(None, &sb.inner("mods"), &settings, true);
        assert!(list.mods.iter().all(|m| !m.enabled), "damaged choices never turn a mod on");
        assert!(list.choices_error.is_some());
    }
    // a very large but valid file still loads
    std::fs::write(&file, format!("enabled = [{}]", "\"a\",".repeat(100_000))).unwrap();
    assert_eq!(load_choices(&settings).unwrap().enabled.len(), 1);
}

#[test]
fn choices_round_trip_keeps_hostile_but_valid_text_intact() {
    let sb = Sandbox::new("choices-rt");
    let settings = sb.inner("settings");
    let c = Choices {
        enabled: ["a", "b.c", "d-e_f"].iter().map(|s| s.to_string()).collect(),
        trusted: ["x@1.0.0\"\n[evil]", "tab\tsep", "\u{202e}"].iter().map(|s| s.to_string()).collect(),
    };
    mods::save_choices(&settings, &c).unwrap();
    assert_eq!(load_choices(&settings).unwrap(), c, "quotes, newlines and bidi marks survive the file");
    assert_eq!(std::fs::read_dir(&settings).unwrap().count(), 1, "no temporary file is left");
}

const TUNED: &str = "[settings.speed]\nkind = \"int\"\ndefault = 3\nmin = 1\nmax = 10\n[settings.label]\nkind = \"string\"\ndefault = \"x\"\n";

#[test]
fn corrupt_mod_settings_files_fall_back_to_defaults() {
    let sb = Sandbox::new("settings-file");
    let mods_dir = sb.inner("mods");
    let settings = sb.inner("settings");
    write_pkg(&mods_dir, "t.citymod", &zip_of(&[("mod.toml", manifest_with("tuned", TUNED).as_bytes())]));
    for bytes in [
        &b"speed = "[..],
        b"speed = \"fast\"",
        b"speed = 99999999999999999999",
        b"speed = -5\nlabel = 7",
        b"[speed]\nx = 1",
        b"\xff\xfe\xfd",
        b"label = \"a\\u0000b\"",
        b"unknown = 1\nspeed = 2",
        b"",
    ] {
        std::fs::write(settings.join("tuned.toml"), bytes).unwrap();
        let list = mods::list(None, &mods_dir, &settings, true);
        let info = list.mods.iter().find(|m| m.manifest.id == "tuned").expect("still listed");
        assert_eq!(info.schema.len(), 2);
        assert!(serde_json::to_string(&info.values).is_ok());
    }
}

#[test]
fn saving_settings_with_hostile_values_never_corrupts_the_file() {
    let sb = Sandbox::new("save-values");
    let mods_dir = sb.inner("mods");
    let settings = sb.inner("settings");
    write_pkg(&mods_dir, "t.citymod", &zip_of(&[("mod.toml", manifest_with("tuned", TUNED).as_bytes())]));
    let list = mods::list(None, &mods_dir, &settings, true);
    let info = mods::find(&list, "tuned").unwrap();
    let mut values = mods::JsonValues::new();
    values.insert("speed".into(), serde_json::json!(5));
    values.insert("label".into(), serde_json::json!("a\"\n[inject]\nspeed = 999"));
    values.insert("../../escape".into(), serde_json::json!(1));
    // A key the mod does not declare is dropped; a string stays one string, however it is quoted.
    let saved = mods::save_values(&settings, info, &values).expect("the declared values are saved");
    assert_eq!(saved.keys().collect::<Vec<_>>(), ["label", "speed"]);
    let written = settings.join("tuned.toml");
    let text = std::fs::read_to_string(&written).unwrap();
    assert_eq!(text, "speed = 5\nlabel = \"\"\"\na\"\n[inject]\nspeed = 999\"\"\"\n");
    let table: toml::Table = toml::from_str(&text).expect("what was written parses");
    assert_eq!(table.keys().collect::<Vec<_>>(), ["label", "speed"], "a value cannot add a table or a key");
    assert_eq!(table["label"].as_str(), Some("a\"\n[inject]\nspeed = 999"));
    assert!(!sb.0.join("escape").exists() && !sb.0.join("escape.toml").exists());
    // A value of the wrong type is refused and the file keeps its bytes.
    for bad in [serde_json::json!(null), serde_json::json!([1]), serde_json::json!({"a": 1}), serde_json::json!(1e300)]
    {
        let mut v = mods::JsonValues::new();
        v.insert("speed".into(), bad.clone());
        assert_eq!(mods::save_values(&settings, info, &v), Err("speed: expected an integer".into()), "{bad}");
        assert_eq!(std::fs::read_to_string(&written).unwrap(), text, "{bad}: tuned.toml is byte-identical");
    }
    mods::reset_values(&settings, info).unwrap();
    mods::reset_values(&settings, info).unwrap(); // resetting twice is fine
}

#[test]
fn a_damaged_launcher_config_is_set_aside_and_replaced_by_defaults() {
    let sb = Sandbox::new("config");
    let dir = sb.inner("cfg");
    let cases: Vec<Vec<u8>> = vec![
        b"version = ".to_vec(),
        b"version = \"two\"".to_vec(),
        b"\xff\xfe\x00\x00 binary".to_vec(),
        b"[display]\nresolution = 5".to_vec(),
        b"\x00".repeat(4096),
        b"[[profiles]]\nid = 1".to_vec(),
    ];
    for (i, bytes) in cases.into_iter().enumerate() {
        let path = dir.join(format!("c{i}")).join("launcher.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let cfg = LauncherConfig::load_from(&path); // never panics
        assert_eq!(cfg, LauncherConfig::default(), "case {i}: the defaults came back");
        assert!(cfg.profile(&cfg.active_profile).is_some(), "case {i}: the active profile exists");
        // The damaged file is the player's only copy: it is set aside byte for byte, and a save never touches it.
        let bak = path.with_extension("toml.bak");
        assert_eq!(std::fs::read(&bak).ok().as_deref(), Some(bytes.as_slice()), "case {i}: kept aside");
        cfg.save_to(&path).unwrap();
        assert_eq!(std::fs::read(&bak).unwrap(), bytes, "case {i}: the save left the copy alone");
        assert_eq!(LauncherConfig::load_from(&path), cfg, "case {i}: the fresh file loads");
    }
    // A missing file is the default, and nothing is created for it.
    let missing = dir.join("nope").join("launcher.toml");
    assert_eq!(LauncherConfig::load_from(&missing), LauncherConfig::default());
    assert!(!missing.parent().unwrap().exists(), "loading writes nothing");
}

/// Behaviour: a mods folder and a profile settings folder whose paths hold spaces, parentheses and non-ASCII
/// letters (`José (x86)/My Cities/Mods`, `Perfis (José) 東京/ModSettings`) work like any other: a package named
/// `m (copy).citymod` installs there byte for byte, is listed under that folder, turns on through `choices.toml`
/// and reads back as on.
/// Why: these are ordinary Windows and macOS folder names; a path mangled between the launcher and the disk loses
/// the player's mods or their choices.
#[test]
fn mods_and_choices_round_trip_through_unicode_paths_with_spaces_and_parentheses() {
    let sb = Sandbox::new("unicode-paths");
    let mods_dir = sb.inner("José (x86)").join("My Cities").join("Mods");
    let settings = sb.inner("Perfis (José) 東京").join("ModSettings");
    std::fs::create_dir_all(&mods_dir).unwrap();
    let bytes = zip_of(&[("mod.toml", BASE.as_bytes())]);
    let src = write_pkg(&sb.inner("Downloads (1)"), "m (copy).citymod", &bytes);
    assert_eq!(mods::install_package(&src, &mods_dir).unwrap().id, "m");
    let list = mods::list(None, &mods_dir, &settings, true);
    assert!(list.problems.is_empty() && list.choices_error.is_none(), "{:?} {:?}", list.problems, list.choices_error);
    let info = mods::find(&list, "m").unwrap();
    let mods::Source::Archive { path } = &info.source else { panic!("a package: {:?}", info.source) };
    assert!(Path::new(path).starts_with(&mods_dir), "{path}");
    assert_eq!(std::fs::read(path).unwrap(), bytes, "installed byte for byte");
    mods::set_enabled(&list, &settings, "m", true, true).unwrap();
    assert_eq!(load_choices(&settings).unwrap().enabled, BTreeSet::from(["m".to_owned()]));
    let again = mods::list(None, &mods_dir, &settings, true);
    assert!(mods::find(&again, "m").unwrap().enabled, "on after a fresh read of both folders");
}

/// Behaviour: a config whose active profile was deleted (the window's Delete on the profile in use) makes the first
/// profile, Vanilla, the active one; a config with every profile deleted gets the built-in profiles back. Either
/// way the active profile resolves without a panic, and a launch naming the deleted profile is refused, not run on
/// another profile's mods.
/// Why: the window sends the profile list without the deleted one but may keep its id as the active one; a stale id
/// must never reach the engine or leave the launcher with no profile.
#[test]
fn deleting_the_active_or_every_profile_falls_back_to_a_real_one() {
    let mut cfg = LauncherConfig::default();
    cfg.active_profile = "custom".into();
    cfg.profiles.retain(|p| p.id != "custom");
    cfg.normalize();
    assert_eq!((cfg.active_profile.as_str(), cfg.active().id.as_str()), ("vanilla", "vanilla"));
    let paths = crate::config::Paths {
        mods_dir: "/m".into(),
        engine_settings_dir: "/s".into(),
        profiles_dir: "/p/LauncherProfiles".into(),
    };
    let stale = crate::launch::command_line(&cfg, &paths, "custom", None).unwrap_err();
    assert!(stale.contains("no profile"), "{stale}");

    cfg.profiles.clear();
    cfg.active_profile = "custom".into();
    cfg.normalize();
    let ids: Vec<_> = cfg.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["vanilla", "enhanced", "custom"]);
    assert_eq!(cfg.active().id, "custom", "the built-in profile of that id is back");
    let text = "version = 3\nactiveProfile = \"mine\"\nprofiles = []\n";
    let loaded = LauncherConfig::from_toml(text).expect("an empty profile list is repaired");
    assert!(!loaded.profiles.is_empty() && loaded.profile(&loaded.active_profile).is_some());
}

#[test]
fn config_with_hostile_profile_ids_and_duplicates_is_normalised() {
    let text = "version = 3\nactiveProfile = \"ghost\"\n\n[[profiles]]\nid = \"../../escape\"\nname = \"<b>x</b>\"\n\n[[profiles]]\nid = \"../../escape\"\nname = \"dup\"\n\n[[profiles]]\nid = \"\"\nname = \"\"\n";
    // The file is read; every id becomes a folder name of its own, and the unknown active profile falls back.
    let cfg = LauncherConfig::from_toml(text).expect("a config with bad ids is repaired, not refused");
    let ids: Vec<_> = cfg.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["vanilla", "------escape", "------escape-2", "profile"]);
    assert_eq!(cfg.active_profile, "vanilla");
    let unique: BTreeSet<_> = ids.iter().collect();
    assert_eq!(ids.len(), unique.len(), "profile ids are unique: {ids:?}");
    let paths = crate::config::Paths {
        mods_dir: "/m".into(),
        engine_settings_dir: "/s".into(),
        profiles_dir: "/p/LauncherProfiles".into(),
    };
    for p in &cfg.profiles {
        assert!(!p.id.contains(['/', '\\', '.']), "{:?}", p.id);
        let dir = paths.settings_dir(p);
        assert!(
            dir.starts_with(&paths.profiles_dir) && dir.components().all(|c| c != std::path::Component::ParentDir),
            "{dir:?}"
        );
    }
}
