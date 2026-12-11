//! The schema of a mod's settings: what the mod declares with `Registrar::setting`, in page order.

use crate::narrow::wrap_i64;
use crate::settings::declared::text_cap;
use avenue_mod_api::{SettingKind, SettingSpec, SettingValue};

/// The type of a setting, with its default and bounds. A `Choice` default is an option index; a `Text` holds at most
/// `max_len` characters (not bytes).
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Bool { default: bool },
    Int { default: i64, min: i64, max: i64 },
    Float { default: f64, min: f64, max: f64 },
    Text { default: String, max_len: usize },
    Choice { default: usize, options: Vec<String> },
}

/// One setting of the schema.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
}

impl From<SettingSpec> for Field {
    fn from(spec: SettingSpec) -> Field {
        let kind = match spec.kind {
            SettingKind::Bool { default } => FieldKind::Bool { default },
            SettingKind::Int { default, min, max } => FieldKind::Int { default, min, max },
            SettingKind::Float { default, min, max } => FieldKind::Float { default, min, max },
            SettingKind::Text { default } => FieldKind::Text { default: default.to_owned(), max_len: text_cap() },
            SettingKind::Choice { default, options } => {
                FieldKind::Choice { default, options: options.iter().map(|o| (*o).to_owned()).collect() }
            }
        };
        Field { key: spec.key.to_owned(), label: spec.label.to_owned(), kind }
    }
}

impl FieldKind {
    /// The value a setting has before the player changes it. A choice is its option index.
    #[must_use]
    pub fn default_value(&self) -> SettingValue {
        match self {
            FieldKind::Bool { default } => SettingValue::Bool(*default),
            FieldKind::Int { default, .. } => SettingValue::Int(*default),
            FieldKind::Float { default, .. } => SettingValue::Float(*default),
            FieldKind::Text { default, .. } => SettingValue::Text(default.clone()),
            FieldKind::Choice { default, .. } => SettingValue::Int(wrap_i64(*default)), // lossy on purpose
        }
    }

    /// Whether a setting `register()` declares is this one. `register()` gives a text no length, so a text's
    /// `max_len` is the declaration's.
    #[must_use]
    pub fn matches_registered(&self, registered: &FieldKind) -> bool {
        match (self, registered) {
            (FieldKind::Text { default, .. }, FieldKind::Text { default: other, .. }) => default == other,
            _ => self == registered,
        }
    }

    /// How an error message names the type of value this kind takes.
    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            FieldKind::Bool { .. } => "a boolean",
            FieldKind::Int { .. } => "an integer",
            FieldKind::Float { .. } => "a number",
            FieldKind::Text { .. } => "a string",
            FieldKind::Choice { .. } => "an option index",
        }
    }

    /// Why this kind is not usable, if it is not.
    fn problem(&self) -> Option<&'static str> {
        match self {
            FieldKind::Bool { .. } => None,
            FieldKind::Text { default, max_len } => {
                (default.chars().count() > *max_len).then_some("the default is longer than max_len")
            }
            FieldKind::Int { default, min, max } => {
                if min > max {
                    Some("min is above max")
                } else if default < min || default > max {
                    Some("the default is outside min..=max")
                } else {
                    None
                }
            }
            FieldKind::Float { default, min, max } => {
                if !default.is_finite() || !min.is_finite() || !max.is_finite() {
                    Some("not a finite number")
                } else if min > max {
                    Some("min is above max")
                } else if default < min || default > max {
                    Some("the default is outside min..=max")
                } else {
                    None
                }
            }
            FieldKind::Choice { default, options } => {
                if options.is_empty() {
                    Some("a choice needs options")
                } else if *default >= options.len() {
                    Some("the default is not one of the options")
                } else {
                    None
                }
            }
        }
    }
}

/// The settings of a mod, in page order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Schema {
    pub fields: Vec<Field>,
}

impl Schema {
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.key == key)
    }

    /// Adds a field at the end of the page. Refuses a key that is empty, has a character other than a lowercase
    /// ASCII letter, a digit, `_`, `.` or `-`, or starts with `.` or `-`, a repeated key, a minimum above the
    /// maximum, a default out of range or not finite, a choice with no option and a default that is not an option.
    pub fn push(&mut self, field: Field) -> Result<(), SchemaError> {
        let key = field.key.clone();
        if is_bad_key(&key) {
            return Err(SchemaError::BadKey { key });
        }
        if self.field(&key).is_some() {
            return Err(SchemaError::Repeated { key });
        }
        if let Some(why) = field.kind.problem() {
            return Err(SchemaError::Unusable { key, why });
        }
        self.fields.push(field);
        Ok(())
    }
}

/// Whether a key is empty, has a character other than a lowercase ASCII letter, a digit, `_`, `.` or `-`, or
/// starts with `.` or `-` (the keys a declared schema may use, see `declared::is_key`, without its length cap).
fn is_bad_key(key: &str) -> bool {
    key.is_empty()
        || key.starts_with(['.', '-'])
        || !key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-'))
}

/// Why a setting could not be added to a schema.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchemaError {
    #[error(
        "setting {key:?}: a key is lowercase ASCII letters, digits, `_`, `.` and `-`, not empty and not starting with `.` or `-`"
    )]
    BadKey { key: String },
    #[error("setting {key:?}: declared twice")]
    Repeated { key: String },
    #[error("setting {key:?}: {why}")]
    Unusable { key: String, why: &'static str },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(key: &str, kind: FieldKind) -> Field {
        Field { key: key.to_owned(), label: String::new(), kind }
    }

    #[test]
    fn push_keeps_declaration_order() {
        let mut schema = Schema::default();
        schema.push(field("b", FieldKind::Bool { default: true })).unwrap();
        schema.push(field("a", FieldKind::Text { default: String::new(), max_len: 8 })).unwrap();
        let keys: Vec<_> = schema.fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["b", "a"]);
        assert!(schema.field("a").is_some() && schema.field("zz").is_none());
    }

    #[test]
    fn push_refuses_each_bad_field() {
        let cases = [
            ("", FieldKind::Bool { default: true }),
            ("Bad-Key", FieldKind::Bool { default: true }),
            (".lead", FieldKind::Bool { default: true }),
            ("-lead", FieldKind::Bool { default: true }),
            ("spa ce", FieldKind::Bool { default: true }),
            ("k", FieldKind::Int { default: 0, min: 3, max: 1 }),
            ("k", FieldKind::Int { default: 5, min: 10, max: 20 }),
            ("k", FieldKind::Int { default: 25, min: 10, max: 20 }),
            ("k", FieldKind::Float { default: 0.0, min: 2.0, max: 1.0 }),
            ("k", FieldKind::Float { default: 5.0, min: 0.0, max: 1.0 }),
            ("k", FieldKind::Float { default: f64::NAN, min: 0.0, max: 1.0 }),
            ("k", FieldKind::Float { default: 0.5, min: 0.0, max: f64::INFINITY }),
            ("k", FieldKind::Choice { default: 0, options: vec![] }),
            ("k", FieldKind::Choice { default: 1, options: vec!["a".to_owned()] }),
        ];
        for (key, kind) in cases {
            let mut schema = Schema::default();
            assert!(schema.push(field(key, kind.clone())).is_err(), "{key:?} {kind:?}");
            assert!(schema.fields.is_empty(), "a refused field is not added: {kind:?}");
        }
        let mut schema = Schema::default();
        schema.push(field("k", FieldKind::Bool { default: true })).unwrap();
        assert!(schema.push(field("k", FieldKind::Bool { default: false })).is_err(), "repeated key");
    }

    #[test]
    fn a_key_may_have_dots_and_dashes() {
        let mut schema = Schema::default();
        for key in ["city.name", "max-cars", "_x"] {
            schema.push(field(key, FieldKind::Bool { default: true })).unwrap();
        }
    }

    #[test]
    fn a_choice_default_is_its_index() {
        let kind = FieldKind::Choice { default: 1, options: vec!["a".to_owned(), "b".to_owned()] };
        assert_eq!(kind.default_value(), SettingValue::Int(1));
        assert_eq!(FieldKind::Float { default: 0.5, min: 0.0, max: 1.0 }.default_value(), SettingValue::Float(0.5));
    }

    #[test]
    fn a_spec_becomes_a_field() {
        let spec =
            SettingSpec { key: "mode", label: "Mode", kind: SettingKind::Choice { default: 1, options: &["a", "b"] } };
        assert_eq!(
            Field::from(spec),
            Field {
                key: "mode".to_owned(),
                label: "Mode".to_owned(),
                kind: FieldKind::Choice { default: 1, options: vec!["a".to_owned(), "b".to_owned()] },
            }
        );
    }
}
