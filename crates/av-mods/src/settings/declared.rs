//! Settings a mod declares from code (`Hooks::settings_schema`, or a wasm guest's `avenue_describe_settings`): the
//! checks such a schema passes before the game or the registry shows it, the reading of the JSON a guest answers,
//! the conversion of the `[settings.*]` tables of `mod.toml` into the same shape, and the choice between the two.
//!
//! A schema comes from code nobody has reviewed and ends up on a public page, so every bound is strict: a count
//! for every list, a length for every text, an identifier for every key, no character that drives a terminal or
//! reorders or hides text, finite numbers, defaults inside their bounds.

use std::collections::BTreeSet;

use avenue_mod_api::{LocalizedText, SettingDef, SettingOption, SettingSchema, SettingType};

use super::schema::{Field, FieldKind};
use crate::manifest::{Manifest, ManifestSetting};

/// The most settings one mod declares.
pub const MAX_SETTINGS: usize = 64;
/// The most options of one choice.
pub const MAX_CHOICE_OPTIONS: usize = 32;
/// The longest key, label, group heading, option value and option label, in characters.
pub const MAX_LABEL_CHARS: usize = 128;
/// The longest description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 512;
/// The most translations of one text.
pub const MAX_LOCALES: usize = 16;
/// The longest locale tag, in characters.
pub const MAX_LOCALE_TAG_CHARS: usize = 16;
/// The largest `max_len` of a text setting, in characters.
pub const MAX_TEXT_LEN: u32 = 4096;

/// [`MAX_TEXT_LEN`] as a count of characters: the length of a text setting that declares none (a manifest's, a
/// registered one).
pub(crate) fn text_cap() -> usize {
    usize::try_from(MAX_TEXT_LEN).unwrap_or(usize::MAX)
}

/// The largest schema JSON read, in bytes.
pub const MAX_SCHEMA_JSON_BYTES: usize = 64 * 1024;

/// The most characters of a key or of a parser message an error repeats.
const SHOWN_CHARS: usize = 64;

/// Why a declared settings schema is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsSchemaError {
    #[error("the schema is {bytes} bytes, over the {max} allowed")]
    TooLarge { bytes: usize, max: usize },
    #[error("the schema is not settings JSON: {0}")]
    Json(String),
    #[error("the schema has version {found}; this game reads version {expected}")]
    Version { found: u32, expected: u32 },
    #[error("{count} settings, over the {max} allowed")]
    TooManySettings { count: usize, max: usize },
    #[error(
        "setting key {key:?}: 1 to 128 lowercase ASCII letters, digits, `_`, `.` and `-`, not starting with `.` or `-`"
    )]
    BadKey { key: String },
    #[error("setting {key:?}: declared twice")]
    Repeated { key: String },
    #[error("setting {key:?}: {why}")]
    Unusable { key: String, why: String },
}

/// Checks a declared schema against every bound of this module. The first problem found is returned.
pub fn validate_settings_schema(settings: &[SettingDef]) -> Result<(), SettingsSchemaError> {
    if settings.len() > MAX_SETTINGS {
        return Err(SettingsSchemaError::TooManySettings { count: settings.len(), max: MAX_SETTINGS });
    }
    let mut keys = BTreeSet::new();
    for setting in settings {
        if !is_key(&setting.key) {
            return Err(SettingsSchemaError::BadKey { key: shown(&setting.key) });
        }
        if !keys.insert(setting.key.as_str()) {
            return Err(SettingsSchemaError::Repeated { key: setting.key.clone() });
        }
        let unusable = |why: String| SettingsSchemaError::Unusable { key: setting.key.clone(), why };
        check_text("label", &setting.label, MAX_LABEL_CHARS).map_err(unusable)?;
        if let Some(description) = &setting.description {
            check_text("description", description, MAX_DESCRIPTION_CHARS).map_err(unusable)?;
        }
        if let Some(group) = &setting.group {
            check_text("group", group, MAX_LABEL_CHARS).map_err(unusable)?;
        }
        check_kind(&setting.kind).map_err(unusable)?;
    }
    Ok(())
}

/// Reads the JSON a guest answers (`SettingSchema::to_json`) and checks it: at most [`MAX_SCHEMA_JSON_BYTES`], the
/// exact shape with no unknown field, the version this game reads, then [`validate_settings_schema`].
pub fn parse_settings_schema(json: &[u8]) -> Result<Vec<SettingDef>, SettingsSchemaError> {
    if json.len() > MAX_SCHEMA_JSON_BYTES {
        return Err(SettingsSchemaError::TooLarge { bytes: json.len(), max: MAX_SCHEMA_JSON_BYTES });
    }
    let schema: SettingSchema =
        serde_json::from_slice(json).map_err(|error| SettingsSchemaError::Json(shown(&error.to_string())))?;
    if schema.version != SettingSchema::VERSION {
        return Err(SettingsSchemaError::Version { found: schema.version, expected: SettingSchema::VERSION });
    }
    validate_settings_schema(&schema.settings)?;
    Ok(schema.settings)
}

/// Where the settings a mod shows come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSource {
    /// `Hooks::settings_schema`.
    Programmatic,
    /// The `[settings.*]` tables of `mod.toml`.
    Manifest,
    /// The mod has no setting.
    None,
}

impl SettingsSource {
    /// The source as reports write it.
    pub fn as_str(self) -> &'static str {
        match self {
            SettingsSource::Programmatic => "programmatic",
            SettingsSource::Manifest => "manifest",
            SettingsSource::None => "none",
        }
    }
}

/// The settings a mod shows, where they come from, and why the code's declaration was refused when it was.
#[derive(Debug, Clone, PartialEq)]
pub struct UnifiedSettings {
    pub settings: Vec<SettingDef>,
    pub source: SettingsSource,
    pub refused: Option<SettingsSchemaError>,
}

/// The settings of a mod: what its code declares when it declares any and the declaration passes
/// [`validate_settings_schema`]; otherwise the `[settings.*]` tables of its manifest, as they always were.
pub fn unified_settings(programmatic: Vec<SettingDef>, manifest: &Manifest) -> UnifiedSettings {
    let refused = if programmatic.is_empty() {
        None
    } else {
        match validate_settings_schema(&programmatic) {
            Ok(()) => {
                return UnifiedSettings { settings: programmatic, source: SettingsSource::Programmatic, refused: None };
            }
            Err(error) => Some(error),
        }
    };
    let settings = manifest.setting_defs();
    let source = if settings.is_empty() { SettingsSource::None } else { SettingsSource::Manifest };
    UnifiedSettings { settings, source, refused }
}

/// A `[settings.*]` table of `mod.toml` in the declared shape: the label (the key when it has none) and the
/// description with the translations the manifest gives, integers in steps of 1, floats continuous, a choice's options
/// both value and label, text up to [`MAX_TEXT_LEN`].
pub fn manifest_setting_def(setting: &ManifestSetting) -> SettingDef {
    let field = &setting.field;
    let label = if setting.label.default.is_empty() {
        LocalizedText { default: field.key.clone(), translations: setting.label.translations.clone() }
    } else {
        setting.label.clone()
    };
    let kind = match &field.kind {
        FieldKind::Bool { default } => SettingType::Bool { default: *default },
        FieldKind::Int { default, min, max } => SettingType::Int { default: *default, min: *min, max: *max, step: 1 },
        FieldKind::Float { default, min, max } => {
            SettingType::Float { default: *default, min: *min, max: *max, step: 0.0 }
        }
        FieldKind::Text { default, max_len } => SettingType::Text {
            default: default.clone(),
            max_len: u32::try_from(*max_len).map_or(MAX_TEXT_LEN, |len| len.min(MAX_TEXT_LEN)),
        },
        FieldKind::Choice { default, options } => SettingType::Choice {
            default: options.get(*default).cloned().unwrap_or_default(),
            options: options
                .iter()
                .enumerate()
                .map(|(index, option)| SettingOption {
                    value: option.clone(),
                    label: setting.choices.get(index).cloned().unwrap_or_else(|| LocalizedText::new(option.as_str())),
                })
                .collect(),
        },
    };
    SettingDef {
        key: field.key.clone(),
        label,
        description: (!setting.description.default.is_empty()).then(|| setting.description.clone()),
        group: None,
        kind,
        requires_restart: false,
    }
}

/// A declared setting as a field of the game's settings page: the English label, a choice's option values (what
/// the settings file keeps) and its default as an index.
pub fn field_of(setting: &SettingDef) -> Field {
    let kind = match &setting.kind {
        SettingType::Bool { default } => FieldKind::Bool { default: *default },
        SettingType::Int { default, min, max, .. } => FieldKind::Int { default: *default, min: *min, max: *max },
        SettingType::Float { default, min, max, .. } => FieldKind::Float { default: *default, min: *min, max: *max },
        SettingType::Text { default, max_len } => {
            FieldKind::Text { default: default.clone(), max_len: usize::try_from(*max_len).unwrap_or(usize::MAX) }
        }
        SettingType::Choice { default, options } => FieldKind::Choice {
            default: options.iter().position(|option| option.value == *default).unwrap_or(0),
            options: options.iter().map(|option| option.value.clone()).collect(),
        },
    };
    Field { key: setting.key.clone(), label: setting.label.default.clone(), kind }
}

/// Whether a key is 1 to [`MAX_LABEL_CHARS`] of lowercase ASCII letters, digits, `_`, `.` and `-`, not starting
/// with `.` or `-`.
pub(crate) fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_LABEL_CHARS
        && !key.starts_with(['.', '-'])
        && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-'))
}

/// Whether a character drives a terminal or reorders, hides or joins the text around it: control characters, the
/// bidirectional embeddings, overrides, isolates and marks, zero-width characters, invisible operators, line and
/// paragraph separators, the byte order mark, interlinear annotations and tag characters.
pub fn is_hidden_or_control(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// A locale tag: a 2 or 3 letter language, then `-` and 1 to 8 letters or digits, any number of times, at most
/// [`MAX_LOCALE_TAG_CHARS`] in all (`pt-BR`, `zh-CN`, `zh-Hant-TW`, `de`).
pub(crate) fn is_locale_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    tag.len() <= MAX_LOCALE_TAG_CHARS
        && (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// One line of text the player reads: not empty, at most `max` characters, nothing hidden.
pub(crate) fn check_line(what: &str, text: &str, max: usize) -> Result<(), String> {
    if text.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    check_chars(what, text, max)
}

/// At most `max` characters, nothing hidden.
fn check_chars(what: &str, text: &str, max: usize) -> Result<(), String> {
    let chars = text.chars().count();
    if chars > max {
        return Err(format!("the {what} has {chars} characters, over the {max} allowed"));
    }
    if let Some(c) = text.chars().find(|&c| is_hidden_or_control(c)) {
        return Err(format!("the {what} holds the hidden or control character {}", c.escape_unicode()));
    }
    Ok(())
}

/// A localized text: its English line and every translation checked as a line, at most [`MAX_LOCALES`]
/// translations, each under a locale tag.
fn check_text(what: &str, text: &LocalizedText, max: usize) -> Result<(), String> {
    check_line(what, &text.default, max)?;
    if text.translations.len() > MAX_LOCALES {
        return Err(format!("the {what} has {} translations, over the {MAX_LOCALES} allowed", text.translations.len()));
    }
    for (locale, translation) in &text.translations {
        if !is_locale_tag(locale) {
            return Err(format!("the {what} has a translation under {:?}, which is not a locale tag", shown(locale)));
        }
        check_line(&format!("{what} ({locale})"), translation, max)?;
    }
    Ok(())
}

fn check_kind(kind: &SettingType) -> Result<(), String> {
    match kind {
        SettingType::Bool { .. } => Ok(()),
        SettingType::Int { default, min, max, step } => {
            if min > max {
                Err("min is above max".to_owned())
            } else if default < min || default > max {
                Err("the default is outside min..=max".to_owned())
            } else if *step < 1 {
                Err("the step of an integer is at least 1".to_owned())
            } else {
                Ok(())
            }
        }
        SettingType::Float { default, min, max, step } => {
            if ![default, min, max, step].iter().all(|value| value.is_finite()) {
                Err("not a finite number".to_owned())
            } else if min > max {
                Err("min is above max".to_owned())
            } else if default < min || default > max {
                Err("the default is outside min..=max".to_owned())
            } else if *step < 0.0 {
                Err("the step is negative".to_owned())
            } else {
                Ok(())
            }
        }
        SettingType::Choice { default, options } => {
            if options.is_empty() {
                return Err("a choice needs options".to_owned());
            }
            if options.len() > MAX_CHOICE_OPTIONS {
                return Err(format!("{} options, over the {MAX_CHOICE_OPTIONS} allowed", options.len()));
            }
            let mut values = BTreeSet::new();
            for option in options {
                check_line("option value", &option.value, MAX_LABEL_CHARS)?;
                if !values.insert(option.value.as_str()) {
                    return Err(format!("the option {:?} is listed twice", option.value));
                }
                check_text("option label", &option.label, MAX_LABEL_CHARS)?;
            }
            if values.contains(default.as_str()) {
                Ok(())
            } else {
                Err(format!("the default {:?} is not one of the options", shown(default)))
            }
        }
        SettingType::Text { default, max_len } => {
            if *max_len == 0 || *max_len > MAX_TEXT_LEN {
                return Err(format!("max_len {max_len} is not in 1..={MAX_TEXT_LEN}"));
            }
            check_chars("default", default, usize::try_from(*max_len).unwrap_or(usize::MAX))
        }
    }
}

/// Text from the schema, short enough to repeat in a message. `{:?}` in the messages escapes what is hidden.
fn shown(text: &str) -> String {
    text.chars().take(SHOWN_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn localized(en: &str, pt: &str) -> LocalizedText {
        LocalizedText::new(en).with("pt-BR", pt)
    }

    fn valid() -> Vec<SettingDef> {
        vec![
            SettingDef::toggle("enabled", localized("Enabled", "Ativado"), true),
            SettingDef::float("speed", localized("Speed", "Velocidade"), 1.0, 0.5, 4.0).group(localized("Sim", "Sim")),
            SettingDef::choice(
                "mode",
                localized("Mode", "Modo"),
                "fast",
                vec![
                    SettingOption::new("slow", localized("Slow", "Lento")),
                    SettingOption::new("fast", localized("Fast", "Rápido")),
                ],
            )
            .description(localized("How the sim runs", "Como a simulação roda"))
            .requires_restart(),
            SettingDef::text("city.name", "City name", "Avenue", 32),
            SettingDef::int("max-cars", "Most cars", 400, 50, 2000),
        ]
    }

    /// One change made to the valid schema.
    type Edit<'a> = &'a dyn Fn(&mut Vec<SettingDef>);

    fn refused(mut edit: impl FnMut(&mut Vec<SettingDef>)) -> SettingsSchemaError {
        let mut settings = valid();
        edit(&mut settings);
        validate_settings_schema(&settings).expect_err("refused")
    }

    #[test]
    fn a_valid_schema_passes_and_reads_back_from_its_json() {
        let settings = valid();
        validate_settings_schema(&settings).unwrap();
        let json = SettingSchema::new(settings.clone()).to_json();
        assert_eq!(parse_settings_schema(json.as_bytes()).unwrap(), settings);
    }

    #[test]
    fn the_hand_written_json_is_what_serde_writes() {
        let schema = SettingSchema::new(valid());
        let ours: serde_json::Value = serde_json::from_str(&schema.to_json()).unwrap();
        assert_eq!(ours, serde_json::to_value(&schema).unwrap());
    }

    #[test]
    fn counts_are_capped() {
        let many: Vec<_> = (0..=MAX_SETTINGS).map(|i| SettingDef::toggle(format!("k{i}"), "K", true)).collect();
        assert_eq!(validate_settings_schema(&many[..MAX_SETTINGS]), Ok(()));
        assert!(matches!(validate_settings_schema(&many), Err(SettingsSchemaError::TooManySettings { count: 65, .. })));
        let options: Vec<_> = (0..=MAX_CHOICE_OPTIONS).map(|i| SettingOption::new(format!("o{i}"), "O")).collect();
        let error = refused(|s| s.push(SettingDef::choice("c", "C", "o0", options.clone())));
        assert!(error.to_string().contains("33 options"), "{error}");
        let mut text = LocalizedText::new("L");
        for i in 0..=MAX_LOCALES {
            text = text.with(format!("l{i:02}"), "x");
        }
        assert!(refused(|s| s[0].label = text.clone()).to_string().contains("17 translations"));
    }

    #[test]
    fn lengths_are_capped() {
        let long = "a".repeat(MAX_LABEL_CHARS + 1);
        assert!(matches!(refused(|s| s[0].key.clone_from(&long)), SettingsSchemaError::BadKey { .. }));
        assert!(refused(|s| s[0].label = LocalizedText::new(long.as_str())).to_string().contains("129 characters"));
        let description = "d".repeat(MAX_DESCRIPTION_CHARS + 1);
        assert!(refused(|s| s[0].description = Some(description.as_str().into())).to_string().contains("513"));
        assert!(
            refused(|s| s[0].label = LocalizedText::new("L").with("pt-BR", long.as_str())).to_string().contains("129")
        );
        // Characters, not bytes: 128 three-byte characters fit.
        let wide = "界".repeat(MAX_LABEL_CHARS);
        let mut settings = valid();
        settings[0].label = LocalizedText::new(wide.as_str()).with("zh-CN", wide.as_str());
        validate_settings_schema(&settings).unwrap();
    }

    #[test]
    fn keys_are_identifiers_and_unique() {
        for bad in ["", "Upper", "spa ce", ".lead", "-lead", "a/b", "ação", "a\u{202e}b"] {
            assert!(matches!(refused(|s| s[0].key = bad.to_owned()), SettingsSchemaError::BadKey { .. }), "{bad:?}");
        }
        for good in ["_x", "a.b-c_d", "0"] {
            let mut settings = valid();
            settings[0].key = good.to_owned();
            validate_settings_schema(&settings).unwrap();
        }
        assert!(matches!(refused(|s| s[1].key = "enabled".to_owned()), SettingsSchemaError::Repeated { .. }));
    }

    #[test]
    fn hidden_and_control_characters_are_refused_everywhere() {
        for hidden in ['\u{202E}', '\u{2066}', '\u{200B}', '\u{FEFF}', '\n', '\u{7}', '\u{E0041}', '\u{2028}'] {
            let text = format!("Spe{hidden}ed");
            let cases: [Edit<'_>; 6] = [
                &|s| s[0].label = text.as_str().into(),
                &|s| s[0].label = LocalizedText::new("L").with("pt-BR", text.as_str()),
                &|s| s[0].description = Some(text.as_str().into()),
                &|s| s[0].group = Some(text.as_str().into()),
                &|s| s[3].kind = SettingType::Text { default: text.clone(), max_len: 32 },
                &|s| {
                    s[2].kind = SettingType::Choice {
                        default: text.clone(),
                        options: vec![SettingOption::new(text.as_str(), "x")],
                    };
                },
            ];
            for case in cases {
                let error = refused(case).to_string();
                assert!(error.contains("hidden or control character"), "{hidden:?}: {error}");
            }
        }
    }

    #[test]
    fn locale_tags_are_checked() {
        for good in ["pt-BR", "zh-CN", "zh-Hant-TW", "de", "es", "ru", "fil"] {
            assert!(is_locale_tag(good), "{good}");
        }
        for bad in ["", "p", "portuguese", "pt_BR", "pt-", "pt-BR-", "../x", "pt-\u{202e}", "pt-abcdefghi"] {
            assert!(!is_locale_tag(bad), "{bad:?}");
        }
        let error = refused(|s| s[0].label = LocalizedText::new("L").with("../etc", "x"));
        assert!(error.to_string().contains("not a locale tag"), "{error}");
    }

    #[test]
    fn bounds_and_defaults_are_checked() {
        let cases = [
            SettingType::Int { default: 0, min: 3, max: 1, step: 1 },
            SettingType::Int { default: 9, min: 0, max: 5, step: 1 },
            SettingType::Int { default: 1, min: 0, max: 5, step: 0 },
            SettingType::Float { default: f64::NAN, min: 0.0, max: 1.0, step: 0.0 },
            SettingType::Float { default: 0.5, min: 0.0, max: f64::INFINITY, step: 0.0 },
            SettingType::Float { default: 0.5, min: 1.0, max: 0.0, step: 0.0 },
            SettingType::Float { default: 2.0, min: 0.0, max: 1.0, step: 0.0 },
            SettingType::Float { default: 0.5, min: 0.0, max: 1.0, step: -0.1 },
            SettingType::Choice { default: "x".to_owned(), options: vec![] },
            SettingType::Choice { default: "z".to_owned(), options: vec![SettingOption::new("a", "A")] },
            SettingType::Choice {
                default: "a".to_owned(),
                options: vec![SettingOption::new("a", "A"), SettingOption::new("a", "B")],
            },
            SettingType::Text { default: String::new(), max_len: 0 },
            SettingType::Text { default: String::new(), max_len: MAX_TEXT_LEN + 1 },
            SettingType::Text { default: "toolong".to_owned(), max_len: 3 },
        ];
        for kind in cases {
            assert!(matches!(refused(|s| s[0].kind = kind.clone()), SettingsSchemaError::Unusable { .. }), "{kind:?}");
        }
    }

    #[test]
    fn hostile_json_is_refused() {
        let oversized = format!("{{\"version\":1,\"settings\":[],\"pad\":\"{}\"}}", "x".repeat(MAX_SCHEMA_JSON_BYTES));
        assert!(matches!(parse_settings_schema(oversized.as_bytes()), Err(SettingsSchemaError::TooLarge { .. })));
        let hundred: Vec<_> = (0..100).map(|i| SettingDef::toggle(format!("k{i}"), "K", true)).collect();
        let json = SettingSchema::new(hundred).to_json();
        assert!(matches!(
            parse_settings_schema(json.as_bytes()),
            Err(SettingsSchemaError::TooManySettings { count: 100, .. })
        ));
        let bidi = SettingSchema::new(vec![SettingDef::toggle("k", "evil\u{202e}txt.exe", true)]).to_json();
        assert!(parse_settings_schema(bidi.as_bytes()).unwrap_err().to_string().contains("hidden"));
        for bad in [
            &b"not json"[..],
            b"{\"version\":1}",
            b"{\"version\":1,\"settings\":[],\"extra\":1}",
            b"{\"version\":1,\"settings\":[{\"key\":\"k\",\"label\":{\"default\":\"K\"},\"kind\":{\"type\":\"exec\"}}]}",
            b"{\"version\":1,\"settings\":[{\"key\":\"k\",\"label\":{\"default\":\"K\"},\"kind\":{\"type\":\"int\",\
               \"default\":1.5,\"min\":0,\"max\":2,\"step\":1}}]}",
            b"{\"version\":1,\"settings\":[{\"key\":\"k\",\"label\":{\"default\":\"K\"},\"kind\":{\"type\":\"bool\",\
               \"default\":true,\"run\":\"rm\"}}]}",
            b"\xff\xfe",
        ] {
            assert!(matches!(parse_settings_schema(bad), Err(SettingsSchemaError::Json(_))), "{bad:?}");
        }
        let future = b"{\"version\":2,\"settings\":[]}";
        assert!(matches!(parse_settings_schema(future), Err(SettingsSchemaError::Version { found: 2, .. })));
        // Nesting past the parser's depth limit is an error, not a stack overflow.
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(parse_settings_schema(deep.as_bytes()).is_err());
    }

    #[test]
    fn a_parser_message_is_short() {
        let key = "k".repeat(10_000);
        let json = format!("{{\"version\":1,\"settings\":[],\"{key}\":1}}");
        let SettingsSchemaError::Json(message) = parse_settings_schema(json.as_bytes()).unwrap_err() else {
            panic!("a JSON error")
        };
        assert!(message.chars().count() <= SHOWN_CHARS, "{message}");
    }

    #[test]
    fn a_declared_setting_becomes_a_field() {
        let settings = valid();
        let mode = field_of(&settings[2]);
        assert_eq!(mode.label, "Mode");
        assert_eq!(mode.kind, FieldKind::Choice { default: 1, options: vec!["slow".to_owned(), "fast".to_owned()] });
        assert_eq!(field_of(&settings[4]).kind, FieldKind::Int { default: 400, min: 50, max: 2000 });
    }
}
