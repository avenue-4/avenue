//! Settings a mod declares from code, with their translations: the schema `Hooks::settings_schema` returns.
//!
//! A schema is plain data. The game builds the mod's settings page from it, and the registry reads it from a wasm
//! package without loading the mod: the guest's `avenue_describe_settings` export (made by `export!`) answers the
//! schema as JSON and calls nothing of the host. Every text a player reads is a [`LocalizedText`]: an English
//! default plus translations keyed by locale tag (`pt-BR`, `es`, `de`, `ru`, `zh-CN`, ...).
//!
//! The JSON is written here by hand, so a mod crate needs no dependency to produce it; the `serde` feature derives
//! `Serialize` and `Deserialize` with the same shape for the host side, which reads it back. The shape:
//!
//! ```json
//! {"version":1,"settings":[{"key":"speed","label":{"default":"Speed","translations":{"pt-BR":"Velocidade"}},
//!   "description":null,"group":null,"kind":{"type":"int","default":5,"min":0,"max":10,"step":1},
//!   "requires_restart":false}]}
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::registrar::SettingValue;

/// The export a wasm guest answers its settings schema through: no arguments, `(pointer << 32) | length` of the
/// JSON in its memory, or 0 when it declares no setting.
pub const DESCRIBE_SETTINGS_EXPORT: &str = "avenue_describe_settings";

/// A text the player reads, in English and in the translations the mod ships.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct LocalizedText {
    /// The English text, shown when no translation fits the player's language.
    pub default: String,
    /// Translations by locale tag (`pt-BR`, `zh-CN`, `de`, ...).
    #[cfg_attr(feature = "serde", serde(default))]
    pub translations: BTreeMap<String, String>,
}

impl LocalizedText {
    /// A text with no translation yet.
    pub fn new(default: impl Into<String>) -> LocalizedText {
        LocalizedText { default: default.into(), translations: BTreeMap::new() }
    }

    /// Adds (or replaces) the translation for one locale tag.
    #[must_use]
    pub fn with(mut self, locale: impl Into<String>, text: impl Into<String>) -> LocalizedText {
        self.translations.insert(locale.into(), text.into());
        self
    }

    /// The text for a locale: its exact translation, else one of the same language (`pt` for `pt-BR` and the other
    /// way round), else the English default. Locale tags compare without regard to ASCII case.
    pub fn get(&self, locale: &str) -> &str {
        if let Some(text) = self.translations.iter().find(|(tag, _)| tag.eq_ignore_ascii_case(locale)) {
            return text.1;
        }
        let language = |tag: &str| tag.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        let wanted = language(locale);
        self.translations
            .iter()
            .find(|(tag, _)| !wanted.is_empty() && language(tag) == wanted)
            .map_or(self.default.as_str(), |(_, text)| text.as_str())
    }
}

impl From<&str> for LocalizedText {
    fn from(default: &str) -> LocalizedText {
        LocalizedText::new(default)
    }
}

impl From<String> for LocalizedText {
    fn from(default: String) -> LocalizedText {
        LocalizedText::new(default)
    }
}

/// One option of a [`SettingType::Choice`]: the value kept in the settings file and the label the player reads.
#[derive(Clone, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct SettingOption {
    /// What the settings file stores; stable across translations.
    pub value: String,
    pub label: LocalizedText,
}

impl SettingOption {
    pub fn new(value: impl Into<String>, label: impl Into<LocalizedText>) -> SettingOption {
        SettingOption { value: value.into(), label: label.into() }
    }
}

/// The type of a setting, with its default and bounds. A `Choice` is read as `SettingValue::Int` holding the
/// index of the chosen option, like a choice declared with `Registrar::setting`.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "type", rename_all = "snake_case", deny_unknown_fields))]
pub enum SettingType {
    /// A toggle.
    Bool { default: bool },
    /// A whole number in `min..=max`, moved in steps of `step` (at least 1).
    Int { default: i64, min: i64, max: i64, step: i64 },
    /// A number in `min..=max`, moved in steps of `step`; a `step` of 0 is a continuous slider.
    Float { default: f64, min: f64, max: f64, step: f64 },
    /// One of `options`; `default` is the `value` of one of them.
    Choice { default: String, options: Vec<SettingOption> },
    /// A free text of at most `max_len` characters.
    Text { default: String, max_len: u32 },
}

/// One setting of a mod's settings page.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct SettingDef {
    /// The name the mod reads the value by and the settings file keeps it under: lowercase ASCII letters, digits,
    /// `_`, `.` and `-`.
    pub key: String,
    pub label: LocalizedText,
    /// A longer text the page shows under the label.
    #[cfg_attr(feature = "serde", serde(default))]
    pub description: Option<LocalizedText>,
    /// The heading the setting is listed under; settings without one come first.
    #[cfg_attr(feature = "serde", serde(default))]
    pub group: Option<LocalizedText>,
    pub kind: SettingType,
    /// A change takes effect only when the game starts again.
    #[cfg_attr(feature = "serde", serde(default))]
    pub requires_restart: bool,
}

impl SettingDef {
    pub fn new(key: impl Into<String>, label: impl Into<LocalizedText>, kind: SettingType) -> SettingDef {
        SettingDef {
            key: key.into(),
            label: label.into(),
            description: None,
            group: None,
            kind,
            requires_restart: false,
        }
    }

    /// A toggle.
    pub fn toggle(key: impl Into<String>, label: impl Into<LocalizedText>, default: bool) -> SettingDef {
        SettingDef::new(key, label, SettingType::Bool { default })
    }

    /// A whole number in `min..=max`, in steps of 1.
    pub fn int(
        key: impl Into<String>,
        label: impl Into<LocalizedText>,
        default: i64,
        min: i64,
        max: i64,
    ) -> SettingDef {
        SettingDef::new(key, label, SettingType::Int { default, min, max, step: 1 })
    }

    /// A number in `min..=max` on a continuous slider.
    pub fn float(
        key: impl Into<String>,
        label: impl Into<LocalizedText>,
        default: f64,
        min: f64,
        max: f64,
    ) -> SettingDef {
        SettingDef::new(key, label, SettingType::Float { default, min, max, step: 0.0 })
    }

    /// One of `options`, starting on the one whose value is `default`.
    pub fn choice(
        key: impl Into<String>,
        label: impl Into<LocalizedText>,
        default: impl Into<String>,
        options: Vec<SettingOption>,
    ) -> SettingDef {
        SettingDef::new(key, label, SettingType::Choice { default: default.into(), options })
    }

    /// A free text of at most `max_len` characters.
    pub fn text(
        key: impl Into<String>,
        label: impl Into<LocalizedText>,
        default: impl Into<String>,
        max_len: u32,
    ) -> SettingDef {
        SettingDef::new(key, label, SettingType::Text { default: default.into(), max_len })
    }

    /// Sets the longer text the page shows under the label.
    #[must_use]
    pub fn description(mut self, description: impl Into<LocalizedText>) -> SettingDef {
        self.description = Some(description.into());
        self
    }

    /// Sets the heading the setting is listed under.
    #[must_use]
    pub fn group(mut self, group: impl Into<LocalizedText>) -> SettingDef {
        self.group = Some(group.into());
        self
    }

    /// Marks the setting as taking effect only after a restart.
    #[must_use]
    pub fn requires_restart(mut self) -> SettingDef {
        self.requires_restart = true;
        self
    }

    /// The value the setting has before the player changes it. A choice is the index of its default option (0 when
    /// the default names no option, which a checked schema never has).
    pub fn default_value(&self) -> SettingValue {
        match &self.kind {
            SettingType::Bool { default } => SettingValue::Bool(*default),
            SettingType::Int { default, .. } => SettingValue::Int(*default),
            SettingType::Float { default, .. } => SettingValue::Float(*default),
            SettingType::Text { default, .. } => SettingValue::Text(default.clone()),
            SettingType::Choice { default, options } => {
                let index = options.iter().position(|option| option.value == *default).unwrap_or(0);
                SettingValue::Int(i64::try_from(index).unwrap_or(0))
            }
        }
    }
}

/// What `avenue_describe_settings` answers: the settings in page order, with the version of this shape.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct SettingSchema {
    pub version: u32,
    pub settings: Vec<SettingDef>,
}

impl SettingSchema {
    /// The version of the JSON shape this crate writes.
    pub const VERSION: u32 = 1;

    pub fn new(settings: Vec<SettingDef>) -> SettingSchema {
        SettingSchema { version: SettingSchema::VERSION, settings }
    }

    /// The schema as compact JSON, in the shape the module documentation shows. A float that is not finite is
    /// written as `null`, which the host refuses.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(256 + 256 * self.settings.len());
        out.push_str("{\"version\":");
        let _ = write!(out, "{}", self.version);
        out.push_str(",\"settings\":[");
        for (index, setting) in self.settings.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            write_setting(&mut out, setting);
        }
        out.push_str("]}");
        out
    }
}

fn write_setting(out: &mut String, setting: &SettingDef) {
    out.push_str("{\"key\":");
    write_string(out, &setting.key);
    out.push_str(",\"label\":");
    write_text(out, &setting.label);
    out.push_str(",\"description\":");
    write_optional_text(out, setting.description.as_ref());
    out.push_str(",\"group\":");
    write_optional_text(out, setting.group.as_ref());
    out.push_str(",\"kind\":");
    write_kind(out, &setting.kind);
    out.push_str(",\"requires_restart\":");
    out.push_str(if setting.requires_restart { "true" } else { "false" });
    out.push('}');
}

fn write_kind(out: &mut String, kind: &SettingType) {
    match kind {
        SettingType::Bool { default } => {
            out.push_str("{\"type\":\"bool\",\"default\":");
            out.push_str(if *default { "true" } else { "false" });
        }
        SettingType::Int { default, min, max, step } => {
            let _ = write!(out, "{{\"type\":\"int\",\"default\":{default},\"min\":{min},\"max\":{max},\"step\":{step}");
        }
        SettingType::Float { default, min, max, step } => {
            out.push_str("{\"type\":\"float\",\"default\":");
            write_float(out, *default);
            out.push_str(",\"min\":");
            write_float(out, *min);
            out.push_str(",\"max\":");
            write_float(out, *max);
            out.push_str(",\"step\":");
            write_float(out, *step);
        }
        SettingType::Choice { default, options } => {
            out.push_str("{\"type\":\"choice\",\"default\":");
            write_string(out, default);
            out.push_str(",\"options\":[");
            for (index, option) in options.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str("{\"value\":");
                write_string(out, &option.value);
                out.push_str(",\"label\":");
                write_text(out, &option.label);
                out.push('}');
            }
            out.push(']');
        }
        SettingType::Text { default, max_len } => {
            out.push_str("{\"type\":\"text\",\"default\":");
            write_string(out, default);
            let _ = write!(out, ",\"max_len\":{max_len}");
        }
    }
    out.push('}');
}

fn write_optional_text(out: &mut String, text: Option<&LocalizedText>) {
    match text {
        Some(text) => write_text(out, text),
        None => out.push_str("null"),
    }
}

fn write_text(out: &mut String, text: &LocalizedText) {
    out.push_str("{\"default\":");
    write_string(out, &text.default);
    out.push_str(",\"translations\":{");
    for (index, (locale, translation)) in text.translations.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_string(out, locale);
        out.push(':');
        write_string(out, translation);
    }
    out.push_str("}}");
}

/// A finite float in its shortest form that reads back to the same value; `null` otherwise.
fn write_float(out: &mut String, value: f64) {
    if value.is_finite() {
        let _ = write!(out, "{value:?}");
    } else {
        out.push_str("null");
    }
}

/// A JSON string: quotes, backslashes and control characters escaped, every other character as it is. Runs
/// without an escape are copied whole, which keeps the guest's work small.
fn write_string(out: &mut String, text: &str) {
    out.push('"');
    let mut copied = 0;
    for (at, byte) in text.bytes().enumerate() {
        if byte >= 0x20 && byte != b'"' && byte != b'\\' {
            continue;
        }
        // Every byte escaped here is ASCII, so `at` is on a character boundary.
        out.push_str(&text[copied..at]);
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            other => {
                let _ = write!(out, "\\u{other:04x}");
            }
        }
        copied = at + 1;
    }
    out.push_str(&text[copied..]);
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speed() -> SettingDef {
        SettingDef::int("speed", LocalizedText::new("Speed").with("pt-BR", "Velocidade"), 5, 0, 10)
    }

    #[test]
    fn the_json_has_the_documented_shape() {
        let json = SettingSchema::new(vec![speed()]).to_json();
        assert_eq!(
            json,
            "{\"version\":1,\"settings\":[{\"key\":\"speed\",\"label\":{\"default\":\"Speed\",\"translations\":\
             {\"pt-BR\":\"Velocidade\"}},\"description\":null,\"group\":null,\"kind\":{\"type\":\"int\",\
             \"default\":5,\"min\":0,\"max\":10,\"step\":1},\"requires_restart\":false}]}"
        );
    }

    #[test]
    fn every_kind_is_written() {
        let schema = SettingSchema::new(vec![
            SettingDef::toggle("on", "On", true).requires_restart(),
            SettingDef::float("ratio", "Ratio", 0.5, -1.0, 1e300).group("Advanced"),
            SettingDef::choice(
                "mode",
                "Mode",
                "fast",
                vec![SettingOption::new("slow", "Slow"), SettingOption::new("fast", "Fast")],
            ),
            SettingDef::text("name", "Name", "x", 32).description("Shown on the map"),
        ]);
        let json = schema.to_json();
        for part in [
            "{\"type\":\"bool\",\"default\":true},\"requires_restart\":true",
            "{\"type\":\"float\",\"default\":0.5,\"min\":-1.0,\"max\":1e300,\"step\":0.0}",
            "\"group\":{\"default\":\"Advanced\",\"translations\":{}}",
            "{\"type\":\"choice\",\"default\":\"fast\",\"options\":[{\"value\":\"slow\",",
            "{\"type\":\"text\",\"default\":\"x\",\"max_len\":32}",
            "\"description\":{\"default\":\"Shown on the map\",\"translations\":{}}",
        ] {
            assert!(json.contains(part), "{part} in {json}");
        }
    }

    #[test]
    fn strings_are_escaped() {
        let mut out = String::new();
        write_string(&mut out, "a\"b\\c\nd\u{1}é\u{202e}");
        assert_eq!(out, "\"a\\\"b\\\\c\\nd\\u0001é\u{202e}\"");
    }

    #[test]
    fn a_float_that_is_not_finite_is_null() {
        let mut out = String::new();
        write_float(&mut out, f64::NAN);
        write_float(&mut out, f64::INFINITY);
        assert_eq!(out, "nullnull");
    }

    #[test]
    fn a_text_falls_back_from_locale_to_language_to_english() {
        let text = LocalizedText::new("Speed").with("pt-BR", "Velocidade").with("de", "Tempo");
        assert_eq!(text.get("pt-BR"), "Velocidade");
        assert_eq!(text.get("pt-br"), "Velocidade");
        assert_eq!(text.get("pt-PT"), "Velocidade");
        assert_eq!(text.get("de-AT"), "Tempo");
        assert_eq!(text.get("zh-CN"), "Speed");
        assert_eq!(text.get(""), "Speed");
    }

    #[test]
    fn a_choice_default_is_its_index() {
        let options = vec![SettingOption::new("a", "A"), SettingOption::new("b", "B")];
        assert_eq!(SettingDef::choice("k", "K", "b", options.clone()).default_value(), SettingValue::Int(1));
        assert_eq!(SettingDef::choice("k", "K", "zz", options).default_value(), SettingValue::Int(0));
        assert_eq!(speed().default_value(), SettingValue::Int(5));
    }
}
