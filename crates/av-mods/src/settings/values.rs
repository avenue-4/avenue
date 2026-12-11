//! The values of a mod's settings, kept per user in `<settings folder>/<id>.toml`.
//!
//! Reading the file is lenient (a hand-edited file never stops the game): a missing file gives the
//! defaults, and a bad value falls back to its default or is clamped into its bounds, with an issue for
//! each. Setting a value from the page is strict. A `Choice` is `SettingValue::Int(index)` in memory and
//! the option's text in the file.

use crate::narrow::{lossy_f64, wrap_i64};
use std::collections::BTreeMap;
use std::path::Path;

use avenue_mod_api::SettingValue;

use super::schema::{Field, FieldKind, Schema};
use crate::choices::write_atomic;
use crate::error::{ModError, SettingError};

/// What a value of this kind is called in an error message.
fn type_name(value: &SettingValue) -> &'static str {
    match value {
        SettingValue::Bool(_) => "a boolean",
        SettingValue::Int(_) => "an integer",
        SettingValue::Float(_) => "a number",
        SettingValue::Text(_) => "a string",
    }
}

fn toml_type_name(value: &toml::Value) -> &'static str {
    match value {
        toml::Value::Boolean(_) => "a boolean",
        toml::Value::Integer(_) => "an integer",
        toml::Value::Float(_) => "a number",
        toml::Value::String(_) => "a string",
        toml::Value::Datetime(_) => "a date",
        toml::Value::Array(_) | toml::Value::Table(_) => "a table or array",
    }
}

/// Checks `value` against `field`: the value to store, or why it does not fit.
/// An integer is accepted for a float field (TOML writes `1` for `1.0` when edited by hand).
fn check(field: &Field, value: SettingValue) -> Result<SettingValue, SettingError> {
    let key = || field.key.clone();
    let wrong =
        |v: &SettingValue| SettingError::WrongType { key: key(), expected: field.kind.type_name(), got: type_name(v) };
    match (&field.kind, value) {
        (FieldKind::Bool { .. }, v @ SettingValue::Bool(_)) => Ok(v),
        (FieldKind::Text { max_len, .. }, SettingValue::Text(text)) => {
            let chars = text.chars().count();
            if chars > *max_len {
                Err(SettingError::TooLong { key: key(), chars, max: *max_len })
            } else {
                Ok(SettingValue::Text(text))
            }
        }
        (FieldKind::Int { min, max, .. }, SettingValue::Int(i)) => {
            if i < *min || i > *max {
                Err(SettingError::OutOfRange {
                    key: key(),
                    value: i.to_string(),
                    min: min.to_string(),
                    max: max.to_string(),
                })
            } else {
                Ok(SettingValue::Int(i))
            }
        }
        (FieldKind::Float { min, max, .. }, v @ (SettingValue::Float(_) | SettingValue::Int(_))) => {
            let x = match v {
                SettingValue::Float(x) => x,
                SettingValue::Int(i) => lossy_f64(i), // lossy on purpose
                other => return Err(wrong(&other)),
            };
            if !x.is_finite() || x < *min || x > *max {
                Err(SettingError::OutOfRange {
                    key: key(),
                    value: x.to_string(),
                    min: min.to_string(),
                    max: max.to_string(),
                })
            } else {
                Ok(SettingValue::Float(x))
            }
        }
        (FieldKind::Choice { options, .. }, SettingValue::Int(i)) => {
            if usize::try_from(i).is_ok_and(|i| i < options.len()) {
                Ok(SettingValue::Int(i))
            } else {
                Err(SettingError::NotAnOption { key: key(), value: i.to_string() })
            }
        }
        (_, v) => Err(wrong(&v)),
    }
}

/// Clamps an out-of-range number from the file into its field's bounds, and cuts a text over its length to it at a
/// character boundary (the lenient read).
fn clamp(field: &Field, raw: &toml::Value) -> Option<SettingValue> {
    match (&field.kind, raw) {
        (FieldKind::Text { max_len, .. }, toml::Value::String(text)) => {
            Some(SettingValue::Text(text.chars().take(*max_len).collect()))
        }
        (FieldKind::Int { min, max, .. }, toml::Value::Integer(i)) => Some(SettingValue::Int((*i).max(*min).min(*max))),
        (FieldKind::Float { min, max, .. }, toml::Value::Float(_) | toml::Value::Integer(_)) => {
            let x = match raw {
                toml::Value::Float(x) => *x,
                toml::Value::Integer(i) => lossy_f64(*i), // lossy on purpose
                _ => return None,
            };
            x.is_finite().then(|| SettingValue::Float(x.max(*min).min(*max)))
        }
        _ => None,
    }
}

/// A value as the file has it, checked against its field (also a pinned value of a manifest's dependency table).
pub(crate) fn read_value(field: &Field, raw: &toml::Value) -> Result<SettingValue, SettingError> {
    let key = || field.key.clone();
    if let FieldKind::Choice { options, .. } = &field.kind {
        return match raw {
            toml::Value::String(s) => options
                .iter()
                .position(|candidate| candidate == s)
                .map(|i| SettingValue::Int(wrap_i64(i))) // lossy on purpose
                .ok_or_else(|| SettingError::NotAnOption { key: key(), value: s.clone() }),
            other => Err(SettingError::WrongType { key: key(), expected: "a string", got: toml_type_name(other) }),
        };
    }
    let value = match raw {
        toml::Value::Boolean(b) => SettingValue::Bool(*b),
        toml::Value::Integer(i) => SettingValue::Int(*i),
        toml::Value::Float(f) => SettingValue::Float(*f),
        toml::Value::String(s) => SettingValue::Text(s.clone()),
        other => {
            return Err(SettingError::WrongType {
                key: key(),
                expected: field.kind.type_name(),
                got: toml_type_name(other),
            });
        }
    };
    check(field, value)
}

/// A value as the file writes it: a choice is its option's text.
fn file_value(field: &Field, value: &SettingValue) -> Option<toml::Value> {
    Some(match (&field.kind, value) {
        (FieldKind::Choice { options, .. }, SettingValue::Int(i)) => {
            toml::Value::String(options.get(usize::try_from(*i).ok()?)?.clone())
        }
        (_, SettingValue::Bool(b)) => toml::Value::Boolean(*b),
        (_, SettingValue::Int(i)) => toml::Value::Integer(*i),
        (_, SettingValue::Float(f)) => toml::Value::Float(*f),
        (_, SettingValue::Text(s)) => toml::Value::String(s.clone()),
    })
}

/// Moves a file that cannot be parsed (a settings file or the choices file that is not valid TOML) to
/// `<name>.corrupt` (replacing an older copy) and says so in `message`; when it cannot be moved, `message` says
/// that instead.
pub(crate) fn keep_aside(path: &Path, message: &mut String) {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".corrupt");
    let aside = path.with_file_name(name);
    // A rename onto an existing file fails on Windows; the older copy is the less recent mistake.
    let _ = std::fs::remove_file(&aside);
    match std::fs::rename(path, &aside) {
        Ok(()) => message.push_str(&format!(" (the file was kept as {})", aside.display())),
        Err(e) => message.push_str(&format!(" (the file could not be kept aside: {e})")),
    }
}

/// The values of a mod's settings: every key of the schema, always present.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Values {
    values: BTreeMap<String, SettingValue>,
}

impl Values {
    /// Every setting at its default.
    #[must_use]
    pub fn defaults(schema: &Schema) -> Values {
        Values { values: schema.fields.iter().map(|f| (f.key.clone(), f.kind.default_value())).collect() }
    }

    /// Reads a settings file's text against the schema. Never fails: what does not fit is reported
    /// in the issues and replaced (clamped into range, or the default); unknown keys are dropped.
    #[must_use]
    pub fn from_toml(schema: &Schema, text: &str) -> (Values, Vec<SettingError>) {
        let mut values = Values::defaults(schema);
        let mut issues = Vec::new();
        let table: toml::Table = match toml::from_str(text) {
            Ok(t) => t,
            Err(e) => return (values, vec![SettingError::Syntax(e.message().to_owned())]),
        };
        for (key, raw) in &table {
            let Some(field) = schema.field(key) else {
                issues.push(SettingError::UnknownKey(key.clone()));
                continue;
            };
            let repaired = match read_value(field, raw) {
                Ok(v) => Some(v),
                Err(e) => {
                    issues.push(e);
                    clamp(field, raw)
                }
            };
            if let Some(v) = repaired {
                values.values.insert(key.clone(), v);
            }
        }
        (values, issues)
    }

    /// The settings file's text: every key, in schema order.
    #[must_use]
    pub fn to_toml(&self, schema: &Schema) -> String {
        let mut text = String::new();
        for f in &schema.fields {
            let Some(value) = self.values.get(&f.key).and_then(|v| file_value(f, v)) else { continue };
            let mut line = toml::Table::new();
            line.insert(f.key.clone(), value);
            // A table of one scalar always serializes.
            text.push_str(&toml::to_string(&line).unwrap_or_default());
        }
        text
    }

    /// Reads `path`. A missing file is the defaults; an unreadable one is an error; a bad value is an issue.
    /// A file that is not valid TOML (including one that is not UTF-8) is moved to `<name>.corrupt` first (so the
    /// save that follows cannot wipe it), and the issue says where it went.
    pub fn load(path: &Path, schema: &Schema) -> Result<(Values, Vec<SettingError>), ModError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Values::defaults(schema), Vec::new())),
            Err(e) => return Err(ModError::io(path, e)),
        };
        let (values, mut issues) = match String::from_utf8(bytes) {
            Ok(text) => Values::from_toml(schema, &text),
            Err(e) => (Values::defaults(schema), vec![SettingError::Syntax(format!("not UTF-8: {}", e.utf8_error()))]),
        };
        if let Some(SettingError::Syntax(message)) = issues.first_mut() {
            keep_aside(path, message);
        }
        Ok((values, issues))
    }

    /// Writes `path` (and its folder) atomically: a crash mid-write leaves the old file.
    pub fn save(&self, path: &Path, schema: &Schema) -> Result<(), ModError> {
        write_atomic(path, &self.to_toml(schema))
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.values.get(key)
    }

    /// A copy with `pins` over the values: what a mod whose settings other mods pin reads. A key the schema does not
    /// have is left out (the load order checked the pins against the manifest already).
    #[must_use]
    pub fn overlaid<'a>(&self, pins: impl IntoIterator<Item = (&'a String, &'a SettingValue)>) -> Values {
        let mut shown = self.clone();
        for (key, value) in pins {
            if let Some(slot) = shown.values.get_mut(key) {
                slot.clone_from(value);
            }
        }
        shown
    }

    /// Sets one value, checked against the schema (the settings page).
    pub fn set(&mut self, schema: &Schema, key: &str, value: SettingValue) -> Result<(), SettingError> {
        let field = schema.field(key).ok_or_else(|| SettingError::UnknownKey(key.to_owned()))?;
        let value = check(field, value)?;
        self.values.insert(key.to_owned(), value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Schema {
        let fields = [
            ("enabled_overlay", FieldKind::Bool { default: true }),
            ("max_vehicles", FieldKind::Int { default: 2000, min: 0, max: 10000 }),
            ("speed_scale", FieldKind::Float { default: 1.0, min: 0.5, max: 2.0 }),
            ("mode", FieldKind::Choice { default: 0, options: vec!["commute".to_owned(), "ambient".to_owned()] }),
            ("note", FieldKind::Text { default: String::new(), max_len: 64 }),
        ];
        let mut schema = Schema::default();
        for (key, kind) in fields {
            schema.push(Field { key: key.to_owned(), label: String::new(), kind }).expect("valid field");
        }
        schema
    }

    #[test]
    fn defaults_come_from_the_schema() {
        let v = Values::defaults(&schema());
        assert_eq!(v.get("enabled_overlay"), Some(&SettingValue::Bool(true)));
        assert_eq!(v.get("max_vehicles"), Some(&SettingValue::Int(2000)));
        assert_eq!(v.get("speed_scale"), Some(&SettingValue::Float(1.0)));
        assert_eq!(v.get("mode"), Some(&SettingValue::Int(0)));
        assert_eq!(v.get("note"), Some(&SettingValue::Text(String::new())));
        assert_eq!(v.get("missing"), None);
    }

    #[test]
    fn round_trip_through_toml() {
        let s = schema();
        let mut v = Values::defaults(&s);
        v.set(&s, "max_vehicles", SettingValue::Int(42)).unwrap();
        v.set(&s, "mode", SettingValue::Int(1)).unwrap();
        let text = v.to_toml(&s);
        let (back, issues) = Values::from_toml(&s, &text);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(back, v);
    }

    #[test]
    fn a_choice_is_written_as_its_text_and_every_key_in_schema_order() {
        let s = schema();
        let mut v = Values::defaults(&s);
        v.set(&s, "mode", SettingValue::Int(1)).unwrap();
        let text = v.to_toml(&s);
        assert!(text.contains("mode = \"ambient\""), "{text}");
        let keys: Vec<_> = text.lines().filter_map(|l| l.split_once(" = ").map(|(k, _)| k)).collect();
        assert_eq!(keys, ["enabled_overlay", "max_vehicles", "speed_scale", "mode", "note"]);
    }

    #[test]
    fn lenient_read_reports_and_repairs() {
        let s = schema();
        let text = "max_vehicles = 99999\nspeed_scale = 3\nmode = \"teleport\"\nenabled_overlay = \"yes\"\nstale = 1\n";
        let (v, issues) = Values::from_toml(&s, text);
        assert_eq!(v.get("max_vehicles"), Some(&SettingValue::Int(10000)), "clamped");
        assert_eq!(v.get("speed_scale"), Some(&SettingValue::Float(2.0)), "an integer for a float, clamped");
        assert_eq!(v.get("mode"), Some(&SettingValue::Int(0)), "default");
        assert_eq!(v.get("enabled_overlay"), Some(&SettingValue::Bool(true)), "default");
        assert_eq!(issues.len(), 5, "{issues:?}");
        assert!(issues.contains(&SettingError::UnknownKey("stale".into())));
        assert!(issues.contains(&SettingError::NotAnOption { key: "mode".into(), value: "teleport".into() }));
        let (v, issues) = Values::from_toml(&s, "this is not toml = = =");
        assert_eq!(v, Values::defaults(&s));
        assert!(matches!(issues.as_slice(), [SettingError::Syntax(_)]));
    }

    #[test]
    fn strict_set_from_the_page() {
        let page_schema = schema();
        let mut page_values = Values::defaults(&page_schema);
        assert!(matches!(
            page_values.set(&page_schema, "max_vehicles", SettingValue::Int(-1)),
            Err(SettingError::OutOfRange { .. })
        ));
        assert!(matches!(
            page_values.set(&page_schema, "max_vehicles", SettingValue::Bool(true)),
            Err(SettingError::WrongType { .. })
        ));
        assert!(matches!(
            page_values.set(&page_schema, "mode", SettingValue::Int(2)),
            Err(SettingError::NotAnOption { .. })
        ));
        assert!(matches!(
            page_values.set(&page_schema, "mode", SettingValue::Int(-1)),
            Err(SettingError::NotAnOption { .. })
        ));
        assert!(matches!(
            page_values.set(&page_schema, "mode", SettingValue::Text("ambient".into())),
            Err(SettingError::WrongType { .. })
        ));
        assert!(matches!(
            page_values.set(&page_schema, "nope", SettingValue::Int(1)),
            Err(SettingError::UnknownKey(_))
        ));
        assert!(matches!(
            page_values.set(&page_schema, "speed_scale", SettingValue::Float(f64::INFINITY)),
            Err(SettingError::OutOfRange { .. })
        ));
        assert_eq!(page_values, Values::defaults(&page_schema), "a rejected value changes nothing");
        page_values.set(&page_schema, "speed_scale", SettingValue::Int(2)).unwrap();
        assert_eq!(page_values.get("speed_scale"), Some(&SettingValue::Float(2.0)));
    }

    /// Behaviour: a settings file with a syntax error is set aside as `<name>.corrupt` (its bytes untouched) when it
    /// is read, and the read reports the syntax issue with the defaults; the next save then writes a fresh file.
    /// Why: the read falls back to the defaults, and without the copy the save that follows would wipe what the
    /// player had written by hand.
    #[test]
    fn a_corrupt_file_is_kept_aside_before_a_save_can_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.toml");
        let s = schema();
        let original = "max_vehicles = 77\nnote = \"mine\"\nthis is = = broken\n";
        std::fs::write(&path, original).unwrap();
        let (v, issues) = Values::load(&path, &s).unwrap();
        assert_eq!(v, Values::defaults(&s));
        assert!(matches!(issues.as_slice(), [SettingError::Syntax(message)] if message.contains("m.toml.corrupt")));
        let aside = dir.path().join("m.toml.corrupt");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), original, "the player's bytes survive");
        assert!(!path.exists(), "the broken file is no longer in the way");
        v.save(&path, &s).unwrap();
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), original, "a save does not touch the kept copy");
        let (back, issues) = Values::load(&path, &s).unwrap();
        assert_eq!(back, Values::defaults(&s));
        assert!(issues.is_empty(), "{issues:?}");
    }

    /// Behaviour: a settings file that is not UTF-8 (saved as Latin-1 by a text editor) is read like a file with a
    /// syntax error: the defaults with a syntax issue, and the file set aside as `<name>.corrupt` with its bytes
    /// untouched. Why: TOML is UTF-8, so such a file is not valid TOML; it used to fail the read as an I/O error that
    /// left the file in place, and the next save of the settings page wiped what the player had written.
    #[test]
    fn a_file_that_is_not_utf8_is_kept_aside_before_a_save_can_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.toml");
        let s = schema();
        let original: &[u8] = b"max_vehicles = 77\nnote = \"caf\xe9\"\n";
        std::fs::write(&path, original).unwrap();
        let (v, issues) = Values::load(&path, &s).expect("a file that is not UTF-8 is read as the defaults");
        assert_eq!(v, Values::defaults(&s));
        assert!(matches!(issues.as_slice(), [SettingError::Syntax(message)] if message.contains("m.toml.corrupt")));
        assert_eq!(std::fs::read(dir.path().join("m.toml.corrupt")).unwrap(), original, "the player's bytes survive");
        assert!(!path.exists(), "the unreadable file is no longer in the way");
    }

    /// Behaviour: a file that parses (only some values are bad) is never moved aside.
    /// Why: its readable values are kept, so nothing is lost by the next save.
    #[test]
    fn a_file_with_only_bad_values_stays_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.toml");
        std::fs::write(&path, "max_vehicles = 99999\nnote = \"kept\"\n").unwrap();
        let (v, issues) = Values::load(&path, &schema()).unwrap();
        assert_eq!(v.get("max_vehicles"), Some(&SettingValue::Int(10000)));
        assert_eq!(v.get("note"), Some(&SettingValue::Text("kept".into())));
        assert_eq!(issues.len(), 1);
        assert!(path.exists());
        assert!(!dir.path().join("m.toml.corrupt").exists());
    }

    /// A schema with one text setting of at most `max_len` characters, as a mod declares it.
    fn text_schema(max_len: u32) -> Schema {
        let def = avenue_mod_api::SettingDef::text("title", "Title", "Ma", max_len);
        let mut schema = Schema::default();
        schema.push(crate::settings::field_of(&def)).expect("valid field");
        schema
    }

    /// A text setting's `max_len` counts characters, not bytes: the page refuses a longer text, and takes one of
    /// exactly that many characters even when they are several bytes each.
    #[test]
    fn a_text_longer_than_its_max_len_is_refused() {
        let s = text_schema(5);
        let mut v = Values::defaults(&s);
        assert!(v.set(&s, "title", SettingValue::Text("ABCDE".into())).is_ok());
        assert!(v.set(&s, "title", SettingValue::Text("çãõéü".into())).is_ok(), "five characters, ten bytes");
        assert_eq!(
            v.set(&s, "title", SettingValue::Text("ABCDEF".into())),
            Err(SettingError::TooLong { key: "title".into(), chars: 6, max: 5 })
        );
        assert_eq!(
            v.set(&s, "title", SettingValue::Text("çãõéüß".into())),
            Err(SettingError::TooLong { key: "title".into(), chars: 6, max: 5 })
        );
        assert_eq!(v.get("title"), Some(&SettingValue::Text("çãõéü".into())), "a refused text leaves the old one");
    }

    /// A hand-edited file with a text over the limit is read leniently: the text is cut to `max_len` characters, at
    /// a character boundary (never inside a multibyte one), with an issue.
    #[test]
    fn a_text_over_max_len_in_the_file_is_cut_to_it() {
        let s = text_schema(3);
        let (v, issues) = Values::from_toml(&s, "title = \"ãéîõü\"\n");
        assert_eq!(v.get("title"), Some(&SettingValue::Text("ãéî".into())));
        assert_eq!(issues, [SettingError::TooLong { key: "title".into(), chars: 5, max: 3 }]);
        let (v, issues) = Values::from_toml(&s, "title = \"abc\"\n");
        assert_eq!(v.get("title"), Some(&SettingValue::Text("abc".into())));
        assert!(issues.is_empty());
    }

    /// A setting a mod registers without a length has the cap every text setting has.
    #[test]
    fn a_text_registered_without_a_length_has_the_general_cap() {
        let field = Field::from(avenue_mod_api::SettingSpec {
            key: "note",
            label: "Note",
            kind: avenue_mod_api::SettingKind::Text { default: "" },
        });
        let mut s = Schema::default();
        s.push(field).expect("valid field");
        let cap = usize::try_from(crate::settings::declared::MAX_TEXT_LEN).unwrap();
        let mut v = Values::defaults(&s);
        assert!(v.set(&s, "note", SettingValue::Text("é".repeat(cap))).is_ok());
        assert!(matches!(
            v.set(&s, "note", SettingValue::Text("é".repeat(cap + 1))),
            Err(SettingError::TooLong { max, .. }) if max == cap
        ));
    }

    #[test]
    fn load_and_save_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("m.toml");
        let s = schema();
        let (v, issues) = Values::load(&path, &s).unwrap();
        assert_eq!(v, Values::defaults(&s));
        assert!(issues.is_empty());
        let mut v = v;
        v.set(&s, "note", SettingValue::Text("hi".into())).unwrap();
        v.save(&path, &s).unwrap();
        let (back, _) = Values::load(&path, &s).unwrap();
        assert_eq!(back.get("note"), Some(&SettingValue::Text("hi".into())));
        // A folder where the file should be: an error, not a panic.
        assert!(matches!(Values::load(dir.path(), &s), Err(ModError::Io { .. })));
    }
}
