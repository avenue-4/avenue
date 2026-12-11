//! A mod's settings page, generated from its schema.
//!
//! This is a description of the page, not a window: the Mods screen draws one control per entry and sends
//! edits back through `Mods::edit_setting`. Keeping the layout rule here means every mod's page looks the
//! same and needs no UI code from the mod.

use crate::narrow::lossy_f64;
use avenue_mod_api::SettingValue;

use super::schema::{FieldKind, Schema};
use super::values::Values;

/// The kind of control a setting gets.
#[derive(Debug, Clone, PartialEq)]
pub enum Widget {
    Checkbox,
    /// A number with both bounds: step 1 for an integer; 1/100 of the range for a float (1 when that
    /// is not positive).
    Slider {
        min: f64,
        max: f64,
        step: f64,
    },
    Dropdown {
        options: Vec<String>,
    },
    TextField,
}

/// One row of the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub key: String,
    /// The field's label, or the key when it has none.
    pub label: String,
    pub widget: Widget,
    pub value: SettingValue,
    pub default: SettingValue,
}

/// The page of one mod.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsPage {
    pub title: String,
    pub controls: Vec<Control>,
}

/// Number of slider steps across a float field's range (the step is the range divided by this).
const FLOAT_SLIDER_DIVISIONS: f64 = 100.0;

fn widget(kind: &FieldKind) -> Widget {
    match kind {
        FieldKind::Bool { .. } => Widget::Checkbox,
        FieldKind::Int { min, max, .. } => Widget::Slider { min: lossy_f64(*min), max: lossy_f64(*max), step: 1.0 }, // lossy on purpose
        FieldKind::Float { min, max, .. } => {
            // A range wider than f64 holds (no bounds declared) overflows to infinity: 1.0 then, as for an empty one.
            let step = (max - min) / FLOAT_SLIDER_DIVISIONS;
            Widget::Slider { min: *min, max: *max, step: if step.is_finite() && step > 0.0 { step } else { 1.0 } }
        }
        FieldKind::Choice { options, .. } => Widget::Dropdown { options: options.clone() },
        FieldKind::Text { .. } => Widget::TextField,
    }
}

impl SettingsPage {
    /// The page for `schema` showing `values`.
    #[must_use]
    pub fn build(title: &str, schema: &Schema, values: &Values) -> SettingsPage {
        let controls = schema
            .fields
            .iter()
            .map(|field| {
                let default = field.kind.default_value();
                Control {
                    key: field.key.clone(),
                    label: if field.label.is_empty() { field.key.clone() } else { field.label.clone() },
                    widget: widget(&field.kind),
                    value: values.get(&field.key).cloned().unwrap_or_else(|| default.clone()),
                    default,
                }
            })
            .collect();
        SettingsPage { title: title.to_owned(), controls }
    }

    /// Whether the mod has anything to set (the Mods screen hides the button otherwise).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::schema::Field;

    fn field(key: &str, label: &str, kind: FieldKind) -> Field {
        Field { key: key.into(), label: label.into(), kind }
    }

    fn schema() -> Schema {
        let mut schema = Schema::default();
        let fields = [
            field("overlay", "Route overlay", FieldKind::Bool { default: true }),
            field("max", "", FieldKind::Int { default: 5, min: 0, max: 10 }),
            field("scale", "Scale", FieldKind::Float { default: 1.0, min: 0.0, max: 2.0 }),
            field("flat", "Flat", FieldKind::Float { default: 1.0, min: 1.0, max: 1.0 }),
            field("mode", "Mode", FieldKind::Choice { default: 0, options: vec!["a".into(), "b".into()] }),
            field("name", "Name", FieldKind::Text { default: "x".into(), max_len: 16 }),
        ];
        for f in fields {
            schema.push(f).expect("valid field");
        }
        schema
    }

    #[test]
    fn one_control_per_field_in_schema_order() {
        let test_schema = schema();
        let page = SettingsPage::build("Traffic", &test_schema, &Values::defaults(&test_schema));
        assert_eq!(page.title, "Traffic");
        let widgets: Vec<_> = page.controls.iter().map(|control| control.widget.clone()).collect();
        assert_eq!(
            widgets,
            [
                Widget::Checkbox,
                Widget::Slider { min: 0.0, max: 10.0, step: 1.0 },
                Widget::Slider { min: 0.0, max: 2.0, step: 0.02 },
                Widget::Slider { min: 1.0, max: 1.0, step: 1.0 },
                Widget::Dropdown { options: vec!["a".into(), "b".into()] },
                Widget::TextField,
            ]
        );
        assert_eq!(page.controls[1].label, "max", "the key when there is no label");
        assert_eq!(page.controls[0].label, "Route overlay");
    }

    #[test]
    fn shows_current_values_and_defaults() {
        let s = schema();
        let mut v = Values::defaults(&s);
        v.set(&s, "max", SettingValue::Int(7)).unwrap();
        v.set(&s, "mode", SettingValue::Int(1)).unwrap();
        let page = SettingsPage::build("T", &s, &v);
        assert_eq!(page.controls[1].value, SettingValue::Int(7));
        assert_eq!(page.controls[1].default, SettingValue::Int(5));
        assert_eq!(page.controls[4].value, SettingValue::Int(1), "a choice is its index");
        assert_eq!(page.controls[4].default, SettingValue::Int(0));
    }

    /// Behaviour: a float setting declared without `min`/`max` (the range is all of `f64`) or with a range wider than
    /// `f64` can hold gets a slider step of 1.0, a finite number, like an empty range does; a finite range keeps its
    /// hundredth. Why: `f64::MAX - f64::MIN` overflows to infinity, and an infinite step reached the UI bridge, whose
    /// JSON writes it as `null`, so the slider had no step at all.
    #[test]
    fn an_unbounded_float_setting_gets_a_finite_slider_step() {
        let unbounded = FieldKind::Float { default: 1.0, min: f64::MIN, max: f64::MAX };
        assert_eq!(widget(&unbounded), Widget::Slider { min: f64::MIN, max: f64::MAX, step: 1.0 });
        let half = FieldKind::Float { default: 0.0, min: -f64::MAX, max: 0.0 };
        assert_eq!(widget(&half), Widget::Slider { min: -f64::MAX, max: 0.0, step: f64::MAX / 100.0 });
        let wide = FieldKind::Float { default: 0.0, min: -1.0e308, max: 1.0e308 };
        assert_eq!(widget(&wide), Widget::Slider { min: -1.0e308, max: 1.0e308, step: 1.0 });
    }

    #[test]
    fn a_mod_without_settings_has_an_empty_page() {
        let s = Schema::default();
        assert!(SettingsPage::build("T", &s, &Values::defaults(&s)).is_empty());
        let s = schema();
        assert!(!SettingsPage::build("T", &s, &Values::defaults(&s)).is_empty());
    }
}
