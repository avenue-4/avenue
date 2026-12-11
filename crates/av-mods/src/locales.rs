//! A mod's translations: the `locales/<tag>.toml` files next to `mod.toml` (inside a package, the entries
//! `locales/<tag>.toml`).
//!
//! `mod.toml` holds the English texts. Each locale file translates some of them into the language its file name
//! says (`pt-BR.toml`, `de.toml`, ...):
//!
//! ```toml
//! [mod]
//! name = "..."           # optional: the mod's name
//! summary = "..."        # optional: the mod's description
//!
//! [settings.interval]    # optional, one table per translated setting; the key must be declared in mod.toml
//! label = "..."          # optional
//! description = "..."    # optional
//! choices = ["...", "..."]   # optional, choice settings only: one text per option, in the order of `options`
//!
//! [groups.core]          # optional, one table per heading a setting's `group` names
//! label = "..."
//!
//! [strings]              # optional: the mod's runtime texts, looked up by key (`Manifest::string`)
//! "toast.saving" = "..."
//! ```
//!
//! `[strings]` keys are given by `en.toml`, which holds the English texts; another file may translate only those
//! keys (when several files are applied together, `en` goes first). A key is 1 to 64 ASCII letters, digits, `.`,
//! `_` or `-`.
//!
//! Anything a file leaves out stays in English. Unknown fields, a setting `mod.toml` does not declare, `choices` on
//! a setting that is not a choice or with another count than its options, a hidden or control character, a text over
//! its length, and a file name that is not a locale tag are errors. A locale file wins over a translation of the same
//! tag written inline in `mod.toml` (`label = { "pt-BR" = "..." }`). The file for `en` adds an `en` translation; the
//! English text of `mod.toml` stays the fallback of every language without one.
//!
//! A package's locale files are read when it is opened and are not part of its content files.

use std::collections::BTreeMap;
use std::path::Path;

use avenue_mod_api::LocalizedText;
use serde::Deserialize;

use crate::error::{ManifestError, ModError};
use crate::manifest::Manifest;
use crate::names::{LOCALE_EXTENSION, LOCALES_FOLDER, MANIFEST_FILE};
use crate::package::MANIFEST_LIMIT;
use crate::settings::declared::{check_line, is_locale_tag};
use crate::settings::{FieldKind, MAX_DESCRIPTION_CHARS, MAX_LABEL_CHARS, MAX_LOCALES};

/// The most characters of a setting key an error repeats.
const SHOWN_KEY_CHARS: usize = 64;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawLocaleMod {
    name: Option<String>,
    summary: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLocaleSetting {
    label: Option<String>,
    description: Option<String>,
    choices: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLocaleGroup {
    label: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLocale {
    #[serde(default, rename = "mod")]
    module: RawLocaleMod,
    #[serde(default)]
    settings: BTreeMap<String, RawLocaleSetting>,
    #[serde(default)]
    groups: BTreeMap<String, RawLocaleGroup>,
    #[serde(default)]
    strings: BTreeMap<String, String>,
}

/// The longest `[strings]` key, in characters.
pub const STRING_KEY_MAX_CHARS: usize = 64;

/// The locale whose `[strings]` give the keys and the English texts.
const ENGLISH: &str = "en";

/// Whether `key` may name a runtime text: 1 to [`STRING_KEY_MAX_CHARS`] ASCII letters, digits, `.`, `_` or `-`.
fn is_string_key(key: &str) -> bool {
    (1..=STRING_KEY_MAX_CHARS).contains(&key.len())
        && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// The tag a package entry name carries when it is a locale file (`locales/pt-BR.toml` gives `pt-BR`): one level
/// under the locales folder, with the locale extension. The tag is not checked here.
pub(crate) fn entry_tag(name: &str) -> Option<&str> {
    let file = name.strip_prefix(LOCALES_FOLDER)?.strip_prefix('/')?;
    let stem = file.strip_suffix(LOCALE_EXTENSION)?.strip_suffix('.')?;
    (!stem.is_empty() && !stem.contains('/')).then_some(stem)
}

/// Sets the translation of `text` under `tag` after checking it as one line of at most `max` characters; a
/// translation already there under the same tag (whatever its letter case) is replaced.
fn translate(text: &mut LocalizedText, tag: &str, value: String, what: &str, max: usize) -> Result<(), ManifestError> {
    let fail = |message: String| ManifestError::Locale { tag: tag.to_owned(), message };
    check_line(what, &value, max).map_err(fail)?;
    text.translations.retain(|existing, _| !existing.eq_ignore_ascii_case(tag));
    text.translations.insert(tag.to_owned(), value);
    if text.translations.len() > MAX_LOCALES {
        return Err(fail(format!("the {what} would have more than {MAX_LOCALES} translations")));
    }
    Ok(())
}

impl Manifest {
    /// Applies one locale file: `tag` is the file's name without its extension, `text` its content. On an error the
    /// manifest is left as it was.
    pub fn apply_locale(&mut self, tag: &str, text: &str) -> Result<(), ManifestError> {
        let fail = |message: String| ManifestError::Locale { tag: tag.to_owned(), message };
        if !is_locale_tag(tag) {
            return Err(fail(format!(
                "{:?} is not a locale tag (like `pt-BR` or `de`)",
                tag.chars().take(32).collect::<String>()
            )));
        }
        if text.len() as u64 > MANIFEST_LIMIT {
            return Err(fail(format!("the file is over {MANIFEST_LIMIT} bytes")));
        }
        let raw: RawLocale = toml::from_str(text).map_err(|error| fail(error.message().to_owned()))?;
        let mut next = self.clone();
        if let Some(name) = raw.module.name {
            translate(&mut next.name_text, tag, name, "[mod] name", MAX_LABEL_CHARS)?;
        }
        if let Some(summary) = raw.module.summary {
            translate(&mut next.summary, tag, summary, "[mod] summary", MAX_DESCRIPTION_CHARS)?;
        }
        for (key, translated) in raw.settings {
            let shown: String = key.chars().take(SHOWN_KEY_CHARS).collect();
            let setting = next
                .settings
                .iter_mut()
                .find(|setting| setting.field.key == key)
                .ok_or_else(|| fail(format!("[settings.{shown}] is not a setting that mod.toml declares")))?;
            if let Some(label) = translated.label {
                translate(&mut setting.label, tag, label, &format!("[settings.{shown}] label"), MAX_LABEL_CHARS)?;
            }
            if let Some(description) = translated.description {
                let what = format!("[settings.{shown}] description");
                translate(&mut setting.description, tag, description, &what, MAX_DESCRIPTION_CHARS)?;
            }
            if let Some(choices) = translated.choices {
                let FieldKind::Choice { options, .. } = &setting.field.kind else {
                    return Err(fail(format!("[settings.{shown}] choices are for choice settings")));
                };
                if choices.len() != options.len() {
                    return Err(fail(format!(
                        "[settings.{shown}] choices has {} texts, but the setting has {} options",
                        choices.len(),
                        options.len()
                    )));
                }
                for (index, choice) in choices.into_iter().enumerate() {
                    let what = format!("[settings.{shown}] choices[{index}]");
                    translate(&mut setting.choices[index], tag, choice, &what, MAX_LABEL_CHARS)?;
                }
            }
        }
        let english = tag.eq_ignore_ascii_case(ENGLISH);
        for (id, translated) in raw.groups {
            let shown: String = id.chars().take(SHOWN_KEY_CHARS).collect();
            let heading = next
                .groups
                .get_mut(&id)
                .ok_or_else(|| fail(format!("[groups.{shown}] is not a group a setting of mod.toml uses")))?;
            let Some(label) = translated.label else { continue };
            let what = format!("[groups.{shown}] label");
            if english {
                // mod.toml has no heading text, only the id: the English label is every language's fallback.
                check_line(&what, &label, MAX_LABEL_CHARS).map_err(fail)?;
                heading.default = label;
            } else {
                translate(heading, tag, label, &what, MAX_LABEL_CHARS)?;
            }
        }
        for (key, value) in raw.strings {
            let shown: String = key.chars().take(SHOWN_KEY_CHARS).collect();
            if !is_string_key(&key) {
                return Err(fail(format!(
                    "[strings] {shown:?} is not a key: 1 to {STRING_KEY_MAX_CHARS} ASCII letters, digits, '.', '_' or '-'"
                )));
            }
            let what = format!("[strings] {shown}");
            if english {
                check_line(&what, &value, MAX_DESCRIPTION_CHARS).map_err(fail)?;
                next.strings.insert(key, LocalizedText::new(value));
            } else {
                let text = next
                    .strings
                    .get_mut(&key)
                    .ok_or_else(|| fail(format!("[strings] {shown} is not a key that {ENGLISH}.toml gives")))?;
                translate(text, tag, value, &what, MAX_DESCRIPTION_CHARS)?;
            }
        }
        *self = next;
        Ok(())
    }

    /// The runtime text `key` in the language `locale` (else English): `None` for a key `locales/en.toml` does not
    /// give.
    #[must_use]
    pub fn string(&self, key: &str, locale: &str) -> Option<&str> {
        self.strings.get(key).map(|text| text.get(locale))
    }

    /// Applies several locale files, `(tag, text)` each, `en` first. The same tag twice (whatever its letter case) is
    /// an error; on an error the manifest is left as it was.
    pub fn apply_locales(&mut self, files: &[(&str, &str)]) -> Result<(), ManifestError> {
        let mut next = self.clone();
        for (index, (tag, _)) in files.iter().enumerate() {
            if files[..index].iter().any(|(earlier, _)| earlier.eq_ignore_ascii_case(tag)) {
                return Err(ManifestError::Locale {
                    tag: (*tag).to_owned(),
                    message: "the file is given twice".to_owned(),
                });
            }
        }
        // English first: its `[strings]` give the keys the other files translate.
        let english = files.iter().filter(|(tag, _)| tag.eq_ignore_ascii_case(ENGLISH));
        let others = files.iter().filter(|(tag, _)| !tag.eq_ignore_ascii_case(ENGLISH));
        for (tag, text) in english.chain(others) {
            next.apply_locale(tag, text)?;
        }
        *self = next;
        Ok(())
    }

    /// [`Manifest::parse`], then [`Manifest::apply_locales`].
    pub fn parse_with_locales(text: &str, locales: &[(&str, &str)]) -> Result<Manifest, ManifestError> {
        let mut manifest = Manifest::parse(text)?;
        manifest.apply_locales(locales)?;
        Ok(manifest)
    }

    /// Reads a mod's source folder: its `mod.toml` and every `locales/*.toml` file next to it (a missing locales
    /// folder, or a file that does not end in `.toml`, is simply nothing to apply).
    pub fn load_dir(dir: &Path) -> Result<Manifest, ModError> {
        let manifest_path = dir.join(MANIFEST_FILE);
        let origin = manifest_path.display().to_string();
        let text = std::fs::read_to_string(&manifest_path).map_err(|error| ModError::io(&manifest_path, error))?;
        let wrap = |source: ManifestError| ModError::Manifest { origin: origin.clone(), source };
        let mut manifest = Manifest::parse(&text).map_err(wrap)?;
        let folder = dir.join(LOCALES_FOLDER);
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(manifest),
            Err(error) => return Err(ModError::io(&folder, error)),
        };
        let mut files = Vec::new();
        for entry in entries {
            let path = entry.map_err(|error| ModError::io(&folder, error))?.path();
            if path.extension().is_none_or(|extension| extension != LOCALE_EXTENSION) || !path.is_file() {
                continue;
            }
            let tag = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default().to_owned();
            let content = std::fs::read_to_string(&path).map_err(|error| ModError::io(&path, error))?;
            files.push((tag, content));
        }
        files.sort();
        let files: Vec<(&str, &str)> = files.iter().map(|(tag, content)| (tag.as_str(), content.as_str())).collect();
        manifest.apply_locales(&files).map_err(wrap)?;
        Ok(manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOD: &str = "id = \"tinted\"\nname = \"Tinted\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n\
        description = \"Tints the overlay.\"\n\
        [settings.overlay]\nkind = \"bool\"\ndefault = false\nlabel = \"Overlay\"\ndescription = \"Shows the overlay.\"\n\
        [settings.style]\nkind = \"choice\"\noptions = [\"short\", \"long\"]\ndefault = \"short\"\nlabel = \"Style\"\n\
        [settings.plain]\nkind = \"int\"\ndefault = 3\nmin = 1\nmax = 9\nlabel = { en = \"Plain\", \"pt-BR\" = \"Simples\" }\n";

    const PT: &str = "[mod]\nname = \"Tingido\"\nsummary = \"Pinta a sobreposição.\"\n\
        [settings.overlay]\nlabel = \"Sobreposição\"\ndescription = \"Mostra a sobreposição.\"\n\
        [settings.style]\nlabel = \"Estilo\"\nchoices = [\"curto\", \"longo\"]\n";

    fn manifest() -> Manifest {
        Manifest::parse(MOD).unwrap()
    }

    fn apply(tag: &str, text: &str) -> Result<Manifest, ManifestError> {
        let mut m = manifest();
        m.apply_locale(tag, text).map(|()| m)
    }

    fn message(tag: &str, text: &str) -> String {
        apply(tag, text).expect_err("the file is refused").to_string()
    }

    /// Behaviour: without a locale file the mod's name and summary are its English `name` and `description`, a
    /// setting's choices are its option values. Why: every language falls back to `mod.toml`.
    #[test]
    fn a_manifest_without_locale_files_is_english_only() {
        let m = manifest();
        assert_eq!((m.name_text.get("pt-BR"), m.summary.get("de")), ("Tinted", "Tints the overlay."));
        assert!(m.name_text.translations.is_empty() && m.summary.translations.is_empty());
        assert_eq!(m.settings[1].choices, [LocalizedText::new("short"), LocalizedText::new("long")]);
        assert!(m.settings[0].choices.is_empty(), "a bool has no options");
    }

    /// Behaviour: a locale file adds its tag's translation of the name, the summary, a setting's label and
    /// description and a choice's option texts, and leaves what it does not give in English. Why: that is the file
    /// format modders write.
    #[test]
    fn a_locale_file_translates_what_it_gives() {
        let m = apply("pt-BR", PT).unwrap();
        assert_eq!((m.name_text.get("pt-BR"), m.name_text.get("fr")), ("Tingido", "Tinted"));
        assert_eq!((m.summary.get("pt-BR"), m.summary.get("fr")), ("Pinta a sobreposição.", "Tints the overlay."));
        let overlay = &m.settings[0];
        assert_eq!(
            (overlay.label.get("pt-BR"), overlay.description.get("pt-BR")),
            ("Sobreposição", "Mostra a sobreposição.")
        );
        assert_eq!((overlay.label.get("fr"), overlay.description.get("fr")), ("Overlay", "Shows the overlay."));
        let style = &m.settings[1];
        assert_eq!(style.label.get("pt-BR"), "Estilo");
        let texts = |tag: &str| style.choices.iter().map(|c| c.get(tag).to_owned()).collect::<Vec<_>>();
        assert_eq!(texts("pt-BR"), ["curto", "longo"]);
        assert_eq!(texts("fr"), ["short", "long"]);
        assert_eq!(style.description.get("pt-BR"), "", "no description was given, none is made up");
        // The setting the file does not mention keeps its inline translation.
        assert_eq!(m.settings[2].label.get("pt-BR"), "Simples");
        // The English texts and the values the settings file keeps are untouched.
        assert_eq!((m.name.as_str(), m.description.as_str()), ("Tinted", "Tints the overlay."));
        assert_eq!(
            m.settings[1].field.kind,
            FieldKind::Choice { default: 0, options: vec!["short".into(), "long".into()] }
        );
    }

    /// Behaviour: a locale file wins over a translation of the same tag written inline in `mod.toml`, and replaces
    /// it whatever the letter case of the tag. Why: the file is the place translations live; an old inline one must
    /// not shadow it.
    #[test]
    fn a_locale_file_wins_over_an_inline_translation() {
        let m = apply("pt-BR", "[settings.plain]\nlabel = \"Liso\"\n").unwrap();
        assert_eq!(m.settings[2].label.translations.len(), 1);
        assert_eq!(m.settings[2].label.get("pt-BR"), "Liso");
        let m = apply("pt-br", "[settings.plain]\nlabel = \"Liso\"\n").unwrap();
        assert_eq!(m.settings[2].label.translations.len(), 1, "one text per language");
        assert_eq!(m.settings[2].label.get("pt-BR"), "Liso");
    }

    /// Behaviour: the file for `en` is an `en` translation, and the `mod.toml` English stays the fallback. Why: a
    /// mod may ship an explicit `en.toml` next to the others.
    #[test]
    fn an_en_file_is_an_en_translation() {
        let m = apply("en", "[mod]\nname = \"Tinted Overlay\"\n").unwrap();
        assert_eq!(
            (m.name_text.get("en"), m.name_text.get("fr"), m.name.as_str()),
            ("Tinted Overlay", "Tinted", "Tinted")
        );
    }

    /// Behaviour: an empty file is valid and changes nothing. Why: a translator may have nothing to say yet.
    #[test]
    fn an_empty_file_changes_nothing() {
        assert_eq!(apply("de", "").unwrap(), manifest());
    }

    /// Behaviour: every rule a locale file breaks is an error that names the file (`locales/<tag>.toml`) and the
    /// key. Why: a modder must see which file and which setting to fix.
    #[test]
    fn the_rules_a_locale_file_breaks_are_errors_naming_the_file_and_key() {
        let cases: [(&str, &str, &str, &str); 12] = [
            ("pt-BR", "[mod]\ncolour = \"x\"\n", "colour", "an unknown field"),
            ("pt-BR", "[settings.overlay]\nhelp = \"x\"\n", "help", "an unknown field of a setting"),
            ("pt-BR", "titulo = \"x\"\n", "titulo", "an unknown table"),
            ("pt-BR", "[settings.ghost]\nlabel = \"x\"\n", "[settings.ghost]", "a setting mod.toml does not declare"),
            (
                "pt-BR",
                "[settings.overlay]\nchoices = [\"a\"]\n",
                "[settings.overlay] choices are for choice settings",
                "choices on a bool",
            ),
            (
                "pt-BR",
                "[settings.style]\nchoices = [\"a\"]\n",
                "choices has 1 texts, but the setting has 2 options",
                "too few choices",
            ),
            ("pt-BR", "[settings.style]\nchoices = [\"a\", \"b\", \"c\"]\n", "choices has 3 texts", "too many choices"),
            ("pt-BR", "[mod]\nname = \"\"\n", "[mod] name is empty", "an empty name"),
            (
                "pt-BR",
                "[settings.overlay]\nlabel = \"a\\u202Eb\"\n",
                "[settings.overlay] label holds the hidden or control character",
                "a hidden character",
            ),
            (
                "pt-BR",
                "[mod]\nsummary = \"two\\nlines\"\n",
                "[mod] summary holds the hidden or control character",
                "a line break",
            ),
            ("pt-BR", "[mod\nname = ", "", "not TOML"),
            ("pt-BR", "[mod]\nname = 3\n", "", "a wrong type"),
        ];
        for (tag, text, expected, why) in cases {
            let error = message(tag, text);
            assert!(error.starts_with("locales/pt-BR.toml: "), "{why}: {error}");
            assert!(error.contains(expected), "{why}: {error}");
        }
    }

    /// Behaviour: a file name that is not a locale tag is refused, naming it. Why: `locales/colour.toml` would be a
    /// language nobody can select.
    #[test]
    fn a_file_name_that_is_not_a_locale_tag_is_an_error() {
        for tag in ["", "x", "colour", "pt_BR", "pt-", "english-language-tag-too-long"] {
            assert!(
                matches!(apply(tag, ""), Err(ManifestError::Locale { tag: ref t, ref message }) if t == tag && message.contains("not a locale tag")),
                "{tag:?}"
            );
        }
        for tag in ["en", "de", "pt-BR", "zh-CN", "zh-Hant-TW"] {
            assert!(apply(tag, "").is_ok(), "{tag}");
        }
    }

    /// Behaviour: the texts are held to the lengths manifest texts have (128 characters for a name or a label, 512
    /// for a description or summary), counted in characters. Why: the settings page has room for no more.
    #[test]
    fn the_texts_keep_the_manifests_length_limits() {
        let fits = |what: &str, key: &str, max: usize| {
            let table = if what.is_empty() { "[mod]".to_owned() } else { format!("[settings.{what}]") };
            let text = |n: usize| format!("{table}\n{key} = \"{}\"\n", "é".repeat(n));
            (apply("de", &text(max)).is_ok(), message("de", &text(max + 1)))
        };
        for (what, key, max) in
            [("", "name", 128), ("overlay", "label", 128), ("", "summary", 512), ("overlay", "description", 512)]
        {
            let (ok, error) = fits(what, key, max);
            assert!(ok, "{key} of {max} characters fits");
            assert!(error.contains(&format!("has {} characters, over the {max} allowed", max + 1)), "{error}");
        }
        let long = "x".repeat(129);
        let error = message("de", &format!("[settings.style]\nchoices = [\"ok\", \"{long}\"]\n"));
        assert!(error.contains("choices[1] has 129 characters, over the 128 allowed"), "{error}");
    }

    /// Behaviour: a file over the manifest's size limit is refused before it is read. Why: a package's locale file
    /// is as untrusted as its manifest.
    #[test]
    fn a_file_over_the_size_limit_is_refused() {
        let big = format!("# {}\n", "x".repeat(usize::try_from(MANIFEST_LIMIT).unwrap()));
        assert!(message("de", &big).contains("over 65536 bytes"));
    }

    /// Behaviour: a file that fails leaves the manifest as it was, even when the error comes after valid parts. Why:
    /// half a translation would show a mixed-language page.
    #[test]
    fn a_failed_file_changes_nothing() {
        let mut m = manifest();
        let text = "[mod]\nname = \"Tingido\"\n[settings.overlay]\nlabel = \"Sobreposição\"\n[settings.ghost]\nlabel = \"x\"\n";
        assert!(m.apply_locale("pt-BR", text).is_err());
        assert_eq!(m, manifest());
        let files = [("de", "[mod]\nname = \"Getönt\"\n"), ("pt-BR", text)];
        assert!(m.apply_locales(&files).is_err());
        assert_eq!(m, manifest(), "the valid first file was not kept either");
    }

    /// Behaviour: the same tag twice (even in another letter case) is refused; several files apply together. Why:
    /// which of two files wins would depend on the order they were listed in.
    #[test]
    fn several_files_apply_together_and_a_tag_twice_is_refused() {
        let mut m = manifest();
        m.apply_locales(&[("de", "[mod]\nname = \"Getönt\"\n"), ("pt-BR", PT)]).unwrap();
        assert_eq!(
            (m.name_text.get("de"), m.name_text.get("pt-BR"), m.name_text.get("es")),
            ("Getönt", "Tingido", "Tinted")
        );
        let mut m = manifest();
        let error = m.apply_locales(&[("pt-BR", PT), ("pt-br", PT)]).unwrap_err();
        assert_eq!(error, ManifestError::Locale { tag: "pt-br".into(), message: "the file is given twice".into() });
    }

    /// Behaviour: `parse_with_locales` is the manifest with its translations, and a bad file fails the whole
    /// manifest. Why: the linked mods and the packages open through it.
    #[test]
    fn parse_with_locales_applies_every_file() {
        let m = Manifest::parse_with_locales(MOD, &[("pt-BR", PT), ("de", "[mod]\nname = \"Getönt\"\n")]).unwrap();
        assert_eq!((m.name_text.get("pt-BR"), m.name_text.get("de")), ("Tingido", "Getönt"));
        assert!(Manifest::parse_with_locales(MOD, &[("pt-BR", "[settings.ghost]\n")]).is_err());
        assert!(Manifest::parse_with_locales("not a manifest", &[]).is_err());
    }

    /// Behaviour: the choice texts reach the declared settings (`setting_defs`) as the options' labels, with the
    /// option value untouched. Why: the Mods tab and the launcher read the options from there.
    #[test]
    fn choice_texts_become_option_labels() {
        let defs = apply("pt-BR", PT).unwrap().setting_defs();
        let avenue_mod_api::SettingType::Choice { default, options } = &defs[1].kind else { panic!("a choice") };
        assert_eq!(default, "short");
        let shown: Vec<(&str, &str, &str)> =
            options.iter().map(|o| (o.value.as_str(), o.label.get("pt-BR"), o.label.get("fr"))).collect();
        assert_eq!(shown, [("short", "curto", "short"), ("long", "longo", "long")]);
        assert_eq!(defs[0].description.as_ref().map(|d| d.get("pt-BR")), Some("Mostra a sobreposição."));
    }

    #[test]
    fn entry_names_that_are_locale_files() {
        assert_eq!(entry_tag("locales/pt-BR.toml"), Some("pt-BR"));
        for name in [
            "locales/.toml",
            "locales/a/b.toml",
            "locales/de.txt",
            "locales",
            "locales/",
            "xlocales/de.toml",
            "mod.toml",
            "locales/de.toml/",
        ] {
            assert_eq!(entry_tag(name), None, "{name}");
        }
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("av-locales-{tag}-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(dir.join(LOCALES_FOLDER)).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), MOD).unwrap();
        dir
    }

    /// Behaviour: `load_dir` reads `mod.toml` and each `locales/*.toml` next to it, ignores other files, and a
    /// folder without `locales` is just the manifest. Why: tools and tests read a mod's source folder directly.
    #[test]
    fn load_dir_reads_the_manifest_and_its_locale_files() {
        let dir = scratch("ok");
        std::fs::write(dir.join("locales/pt-BR.toml"), PT).unwrap();
        std::fs::write(dir.join("locales/de.toml"), "[mod]\nname = \"Getönt\"\n").unwrap();
        std::fs::write(dir.join("locales/README.md"), "not a locale").unwrap();
        let m = Manifest::load_dir(&dir).unwrap();
        assert_eq!(
            (m.name_text.get("pt-BR"), m.name_text.get("de"), m.name_text.get("ru")),
            ("Tingido", "Getönt", "Tinted")
        );
        std::fs::remove_dir_all(dir.join(LOCALES_FOLDER)).unwrap();
        assert_eq!(Manifest::load_dir(&dir).unwrap(), manifest());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Behaviour: `load_dir` reports a bad locale file with its path's folder as the origin, and a missing
    /// `mod.toml` as an I/O error. Why: a broken translation must not pass silently.
    #[test]
    fn load_dir_reports_bad_files() {
        let dir = scratch("bad");
        std::fs::write(dir.join("locales/colour.toml"), "").unwrap();
        let error = Manifest::load_dir(&dir).unwrap_err().to_string();
        assert!(error.contains("locales/colour.toml: ") && error.contains("not a locale tag"), "{error}");
        std::fs::remove_file(dir.join(MANIFEST_FILE)).unwrap();
        assert!(matches!(Manifest::load_dir(&dir), Err(ModError::Io { .. })));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A 1.1 mod whose two settings are listed under the group `core`.
    fn grouped() -> Manifest {
        let text = "id = \"grouped\"\nname = \"Grouped\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"content\"\n\
            [settings.a]\nkind = \"bool\"\ndefault = true\ngroup = \"core\"\n\
            [settings.b]\nkind = \"bool\"\ndefault = true\ngroup = \"core\"\n";
        Manifest::parse_served(text, avenue_mod_api::ApiLine::new(1, 1)).unwrap()
    }

    /// Behaviour: `[strings]` of `en.toml` gives the mod's runtime texts, which other locale files translate; a
    /// lookup answers the text in the language asked, falls back to English, and is `None` for a key `en.toml`
    /// does not give. Why: a mod's toasts and panels must speak the player's language, as its settings do.
    #[test]
    fn strings_are_looked_up_by_key_and_language() {
        let mut m = manifest();
        assert_eq!(m.string("toast.saving", "en"), None, "no strings without a file");
        let en = "[strings]\n\"toast.saving\" = \"Saving the city\"\ngreeting = \"Hello\"\n";
        let pt = "[strings]\n\"toast.saving\" = \"Salvando a cidade\"\n";
        // Given in any order: English first.
        m.apply_locales(&[("pt-BR", pt), ("en", en)]).unwrap();
        assert_eq!(m.string("toast.saving", "pt-BR"), Some("Salvando a cidade"));
        assert_eq!(m.string("toast.saving", "pt"), Some("Salvando a cidade"), "the language without its region");
        assert_eq!(m.string("toast.saving", "de"), Some("Saving the city"), "English when untranslated");
        assert_eq!(m.string("greeting", "pt-BR"), Some("Hello"));
        assert_eq!(m.string("ghost", "en"), None);
    }

    /// Behaviour: a `[strings]` key that `en.toml` does not give, an empty or badly formed key, and a text with a
    /// control character or over the length are refused, naming the key. Why: a translation of nothing is a typo,
    /// and a key must be one a guest can ask for.
    #[test]
    fn strings_follow_the_english_keys_and_the_text_limits() {
        let error = message("pt-BR", "[strings]\nghost = \"x\"\n");
        assert!(error.contains("locales/pt-BR.toml") && error.contains("ghost"), "{error}");
        assert!(error.contains("en.toml"), "{error}");
        for bad in ["\"\" = \"x\"", "\"a b\" = \"x\"", &format!("{} = \"x\"", "k".repeat(STRING_KEY_MAX_CHARS + 1))] {
            assert!(apply("en", &format!("[strings]\n{bad}\n")).is_err(), "{bad}");
        }
        let fits = format!("[strings]\n{} = \"x\"\n", "k".repeat(STRING_KEY_MAX_CHARS));
        assert!(apply("en", &fits).is_ok(), "a key at the limit");
        assert!(message("en", "[strings]\nk = \"a\\u0007b\"\n").contains("[strings] k"));
        let long = format!("[strings]\nk = \"{}\"\n", "x".repeat(MAX_DESCRIPTION_CHARS + 1));
        assert!(apply("en", &long).is_err());
        let longest = format!("[strings]\nk = \"{}\"\n", "x".repeat(MAX_DESCRIPTION_CHARS));
        assert!(apply("en", &longest).is_ok());
    }

    /// Behaviour: `[groups.<id>] label` translates the heading of a group the settings use, `en` included; a group
    /// no setting uses and an unknown field are refused. Why: the heading is shown above its settings, so a label of
    /// no group is a typo.
    #[test]
    fn groups_translate_the_headings_the_settings_use() {
        let mut m = grouped();
        assert_eq!(m.groups["core"].get("pt-BR"), "core", "the id until a file labels it");
        m.apply_locales(&[
            ("en", "[groups.core]\nlabel = \"Core\"\n"),
            ("pt-BR", "[groups.core]\nlabel = \"Básico\"\n"),
        ])
        .unwrap();
        assert_eq!((m.groups["core"].get("pt-BR"), m.groups["core"].get("de")), ("Básico", "Core"));
        let unused = grouped().apply_locale("pt-BR", "[groups.extra]\nlabel = \"x\"\n").unwrap_err().to_string();
        assert!(unused.contains("[groups.extra]"), "{unused}");
        assert!(grouped().apply_locale("pt-BR", "[groups.core]\ntitle = \"x\"\n").is_err());
        let long = format!("[groups.core]\nlabel = \"{}\"\n", "x".repeat(MAX_LABEL_CHARS + 1));
        assert!(grouped().apply_locale("pt-BR", &long).is_err());
    }
}
