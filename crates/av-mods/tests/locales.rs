//! A mod's `locales/<tag>.toml` files: read from a package, from a linked mod, and reported when they are bad.

use std::io::Write;
use std::path::{Path, PathBuf};

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION};
use av_mods::{Linked, ManifestError, ModError, Package, Source, Timing, discover};
use avenue_mod_api::{Hooks, Registrar, SettingType};
use zip::write::SimpleFileOptions;

use crate::support::{entry, load};

const SETTINGS: &str = "[settings.interval]\nkind = \"int\"\ndefault = 6\nmin = 1\nmax = 120\n\
    label = \"Months between saves\"\ndescription = \"How many months pass between two saves.\"\n\
    [settings.style]\nkind = \"choice\"\noptions = [\"short\", \"long\"]\ndefault = \"short\"\nlabel = \"Style\"\n\
    [settings.plain]\nkind = \"bool\"\ndefault = true\nlabel = \"Plain\"\ndescription = \"Stays English.\"\n";

const PT_BR: &str = "[mod]\nname = \"Salvamento\"\nsummary = \"Salva a cidade.\"\n\
    [settings.interval]\nlabel = \"Meses entre salvamentos\"\ndescription = \"Quantos meses passam entre dois salvamentos.\"\n\
    [settings.style]\nlabel = \"Estilo\"\nchoices = [\"curto\", \"longo\"]\n";

const DE: &str = "[mod]\nname = \"Speichern\"\n\
    [settings.interval]\nlabel = \"Monate zwischen Speicherungen\"\n\
    [settings.style]\nchoices = [\"kurz\", \"lang\"]\n";

fn content_manifest() -> String {
    format!(
        "id = \"saver\"\nname = \"Saver\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n\
         description = \"Saves the city.\"\n{SETTINGS}"
    )
}

fn pack(dir: &Path, entries: &[(&str, &str)]) -> PathBuf {
    let path = dir.join(format!("saver.{PACKAGE_EXTENSION}"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("create"));
    for (name, text) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).expect("start");
        zip.write_all(text.as_bytes()).expect("write");
    }
    zip.finish().expect("finish");
    path
}

#[derive(Default)]
struct Quiet;
impl Hooks for Quiet {
    fn register(&self, _: &mut dyn Registrar) {}
}

/// The texts of a manifest in `tag`: name, summary, then label and description of each setting and the choice texts.
fn shown(manifest: &av_mods::Manifest, tag: &str) -> Vec<String> {
    let mut out = vec![manifest.name_text.get(tag).to_owned(), manifest.summary.get(tag).to_owned()];
    for setting in &manifest.settings {
        out.push(format!("{}: {} | {}", setting.field.key, setting.label.get(tag), setting.description.get(tag)));
        out.extend(setting.choices.iter().map(|choice| format!("  - {}", choice.get(tag))));
    }
    out
}

fn expected_pt_br() -> Vec<&'static str> {
    vec![
        "Salvamento",
        "Salva a cidade.",
        "interval: Meses entre salvamentos | Quantos meses passam entre dois salvamentos.",
        "style: Estilo | ",
        "  - curto",
        "  - longo",
        "plain: Plain | Stays English.",
    ]
}

fn expected_de() -> Vec<&'static str> {
    vec![
        "Speichern",
        "Saves the city.",
        "interval: Monate zwischen Speicherungen | How many months pass between two saves.",
        "style: Style | ",
        "  - kurz",
        "  - lang",
        "plain: Plain | Stays English.",
    ]
}

fn expected_english() -> Vec<&'static str> {
    vec![
        "Saver",
        "Saves the city.",
        "interval: Months between saves | How many months pass between two saves.",
        "style: Style | ",
        "  - short",
        "  - long",
        "plain: Plain | Stays English.",
    ]
}

/// Behaviour: opening a package reads its `locales/*.toml` entries, so each tag shows its own name, summary, labels,
/// descriptions and choice texts; a setting a file leaves out, a tag with no file and the language alone (`pt`) fall
/// back as the text type says, and the locale files are not among the content files. Why: this is how a mod author
/// ships translations in a `.citymod`.
#[test]
fn a_package_carries_its_translations() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = content_manifest();
    let path = pack(
        dir.path(),
        &[
            (MANIFEST_FILE, &manifest),
            ("locales/pt-BR.toml", PT_BR),
            ("locales/de.toml", DE),
            ("plugins/data.txt", "data"),
        ],
    );
    let package = Package::open(&path).expect("opens");
    let manifest = package.manifest();
    assert_eq!(shown(manifest, "pt-BR"), expected_pt_br());
    assert_eq!(shown(manifest, "pt"), expected_pt_br(), "the language alone");
    assert_eq!(shown(manifest, "de"), expected_de());
    assert_eq!(shown(manifest, "fr"), expected_english(), "an unknown tag is English");
    assert_eq!(shown(manifest, "es"), expected_english(), "a tag with no file is English");
    assert_eq!((manifest.name.as_str(), manifest.description.as_str()), ("Saver", "Saves the city."));
    assert_eq!(package.content_names(), ["plugins/data.txt"]);
}

/// Behaviour: `discover` lists a package with its translations applied, next to a linked mod with its own. Why: the
/// Mods screen and the launcher read the catalog, not the package.
#[test]
fn discovery_applies_the_translations_of_packages_and_linked_mods() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = content_manifest();
    let path = pack(dir.path(), &[(MANIFEST_FILE, &manifest), ("locales/pt-BR.toml", PT_BR), ("locales/de.toml", DE)]);
    let catalog = discover(Some(dir.path()), &[linked_saver("linked")]);
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let from_package = catalog.get("saver").expect("the package is listed");
    assert_eq!(from_package.source, Source::Archive(path));
    assert_eq!(shown(&from_package.manifest, "pt-BR"), expected_pt_br());
    assert_eq!(shown(&from_package.manifest, "de"), expected_de());
    assert_eq!(shown(&from_package.manifest, "fr"), expected_english());
    let from_linked = catalog.get("linked").expect("the linked mod is listed");
    assert_eq!(from_linked.source, Source::Linked(0));
    assert_eq!(shown(&from_linked.manifest, "pt-BR"), expected_pt_br());
    assert_eq!(shown(&from_linked.manifest, "de"), expected_de());
    assert_eq!(shown(&from_linked.manifest, "fr"), expected_english());
}

fn native_manifest(id: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"Saver\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = []\n\
         description = \"Saves the city.\"\n{SETTINGS}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

fn linked_saver(id: &str) -> Linked {
    Linked { manifest: native_manifest(id), locales: &[("pt-BR", PT_BR), ("de", DE)], entry: entry::<Quiet> }
}

/// Behaviour: a linked mod's `Linked.locales` reach the loaded mod: its Mods screen row has the translated name and
/// summary, and its declared settings the translated labels, descriptions and option labels (the option values, which
/// the settings file keeps, stay as `mod.toml` has them). Why: the game links its official mods this way.
#[test]
fn a_linked_mod_carries_its_translations_into_the_loaded_mod() {
    let dir = tempfile::tempdir().unwrap();
    let mods = load(dir.path(), vec![linked_saver("saver")], &["saver"], Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    let rows = mods.rows();
    let row = rows.iter().find(|row| row.id.as_str() == "saver").expect("listed");
    assert_eq!((row.name_text.get("pt-BR"), row.summary.get("pt-BR")), ("Salvamento", "Salva a cidade."));
    assert_eq!((row.name_text.get("de"), row.summary.get("de")), ("Speichern", "Saves the city."));
    assert_eq!((row.name_text.get("fr"), row.summary.get("fr")), ("Saver", "Saves the city."));
    assert_eq!((row.name.as_str(), row.description.as_str()), ("Saver", "Saves the city."));
    let defs = mods.setting_defs("saver").expect("loaded");
    let interval = defs.iter().find(|def| def.key == "interval").unwrap();
    assert_eq!(interval.label.get("pt-BR"), "Meses entre salvamentos");
    assert_eq!(interval.label.get("de"), "Monate zwischen Speicherungen");
    assert_eq!(interval.label.get("fr"), "Months between saves");
    assert_eq!(
        interval.description.as_ref().map(|d| (d.get("pt-BR"), d.get("de"))),
        Some(("Quantos meses passam entre dois salvamentos.", "How many months pass between two saves."))
    );
    let style = defs.iter().find(|def| def.key == "style").unwrap();
    let SettingType::Choice { default, options } = &style.kind else { panic!("a choice") };
    assert_eq!(default, "short");
    let by = |tag: &str| options.iter().map(|o| (o.value.as_str(), o.label.get(tag))).collect::<Vec<_>>();
    assert_eq!(by("pt-BR"), [("short", "curto"), ("long", "longo")]);
    assert_eq!(by("de"), [("short", "kurz"), ("long", "lang")]);
    assert_eq!(by("fr"), [("short", "short"), ("long", "long")]);
}

/// Behaviour: a bad locale file in a package (a setting the manifest does not declare, a name that is no locale tag)
/// is an error naming the file, `Package::open` refuses the package, and `discover` reports the problem and does not
/// list the mod. Why: a broken translation must not be silently dropped.
#[test]
fn a_bad_locale_file_in_a_package_is_reported() {
    let manifest = content_manifest();
    for (entry, text, expected) in [
        ("locales/pt-BR.toml", "[settings.ghost]\nlabel = \"x\"\n", "locales/pt-BR.toml: [settings.ghost]"),
        ("locales/colour.toml", "", "locales/colour.toml: \"colour\" is not a locale tag"),
        (
            "locales/de.toml",
            "[settings.style]\nchoices = [\"nur\"]\n",
            "locales/de.toml: [settings.style] choices has 1",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = pack(
            dir.path(),
            &[(MANIFEST_FILE, &manifest), ("locales/es.toml", "[mod]\nname = \"Ahorro\"\n"), (entry, text)],
        );
        let error = Package::open(&path).expect_err("refused");
        assert!(matches!(&error, ModError::Manifest { source: ManifestError::Locale { .. }, .. }), "{error:?}");
        assert!(error.to_string().contains(expected), "{error}");
        let catalog = discover(Some(dir.path()), &[]);
        assert!(catalog.mods.is_empty(), "the mod is not listed");
        assert_eq!(catalog.problems.len(), 1, "{:?}", catalog.problems);
        assert!(catalog.problems[0].to_string().contains(expected), "{}", catalog.problems[0]);
    }
}

/// Behaviour: a locale file that is not UTF-8 is a package error naming the file. Why: it is read as text.
#[test]
fn a_locale_file_that_is_not_utf8_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("saver.{PACKAGE_EXTENSION}"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file(MANIFEST_FILE, SimpleFileOptions::default()).unwrap();
    zip.write_all(content_manifest().as_bytes()).unwrap();
    zip.start_file("locales/de.toml", SimpleFileOptions::default()).unwrap();
    zip.write_all(&[0xff, 0xfe, 0x00]).unwrap();
    zip.finish().unwrap();
    let error = Package::open(&path).expect_err("refused");
    assert!(error.to_string().contains("locales/de.toml: "), "{error}");
}

/// Behaviour: a linked mod with a bad locale file is a reported problem for that mod (it is not listed) and the
/// other linked mods are untouched. Why: the same as a bad manifest.
#[test]
fn a_bad_locale_file_of_a_linked_mod_is_reported() {
    let bad = Linked {
        manifest: native_manifest("bad_one"),
        locales: &[("pt-BR", "[settings.ghost]\nlabel = \"x\"\n")],
        entry: entry::<Quiet>,
    };
    let catalog = discover(None, &[bad, linked_saver("good_one")]);
    assert_eq!(catalog.mods.len(), 1);
    assert_eq!(catalog.mods[0].manifest.id.as_str(), "good_one");
    assert_eq!(catalog.problems.len(), 1, "{:?}", catalog.problems);
    let problem = catalog.problems[0].to_string();
    assert!(
        problem.contains("locales/pt-BR.toml: [settings.ghost] is not a setting that mod.toml declares"),
        "{problem}"
    );
}
