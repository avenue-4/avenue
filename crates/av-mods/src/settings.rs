//! A mod's settings: the schema it declares, the player's values and the page that edits them.

pub mod declared;
pub mod page;
pub mod schema;
pub mod values;

pub use declared::{
    MAX_CHOICE_OPTIONS, MAX_DESCRIPTION_CHARS, MAX_LABEL_CHARS, MAX_LOCALE_TAG_CHARS, MAX_LOCALES,
    MAX_SCHEMA_JSON_BYTES, MAX_SETTINGS, MAX_TEXT_LEN, SettingsSchemaError, SettingsSource, UnifiedSettings, field_of,
    is_hidden_or_control, manifest_setting_def, parse_settings_schema, unified_settings, validate_settings_schema,
};
pub use page::{Control, SettingsPage, Widget};
pub use schema::{Field, FieldKind, Schema, SchemaError};
pub use values::Values;
