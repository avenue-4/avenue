//! Decoding of what a guest declares while it registers.

use avenue_mod_api::{DecisionSet, Hook, JobKind, Wire};

use crate::runtime::limits::{DECLARATION_BYTES, MAX_DECLARATIONS_PER_KIND};
use crate::runtime::registration::Registration;
use crate::settings::{Field, FieldKind};

/// What a declaration declares. The number is what the guest passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Declaration {
    Attachment,
    Setting,
    JobKind,
    System,
    /// A hook the mod wants one call per event for: its wire id.
    Immediate,
    /// The decision sites the mod answers: a `DecisionSet`, every site declared so far.
    Decide,
}

impl Declaration {
    pub(super) fn from_raw(raw: u32) -> Option<Declaration> {
        match raw {
            0 => Some(Declaration::Attachment),
            1 => Some(Declaration::Setting),
            2 => Some(Declaration::JobKind),
            3 => Some(Declaration::System),
            4 => Some(Declaration::Immediate),
            5 => Some(Declaration::Decide),
            _ => None,
        }
    }
}

/// The longest key, label or name in a declaration, in bytes.
const MAX_TEXT_BYTES: usize = 256;
/// The most options a choice setting may have.
const MAX_CHOICE_OPTIONS: usize = 256;

/// Reads one declaration into `registration`. Text says what was wrong with a payload that does not decode.
pub(super) fn declare(registration: &mut Registration, what: u32, payload: &[u8]) -> Result<(), String> {
    if payload.len() > DECLARATION_BYTES {
        return Err(format!("a declaration of {} bytes is over the {DECLARATION_BYTES} byte cap", payload.len()));
    }
    let mut input = payload;
    let Some(what) = Declaration::from_raw(what) else { return Err(format!("declaration {what} does not exist")) };
    let made = match what {
        Declaration::Attachment => registration.attachments.len(),
        Declaration::Setting => registration.settings.len(),
        Declaration::JobKind => registration.job_kinds.len(),
        Declaration::System => registration.systems.len(),
        // Sets, not lists: a repeat adds nothing, so there is nothing to cap.
        Declaration::Immediate | Declaration::Decide => 0,
    };
    if made >= MAX_DECLARATIONS_PER_KIND {
        return Err(format!("more than {MAX_DECLARATIONS_PER_KIND} {what:?} declarations"));
    }
    match what {
        Declaration::Attachment => {
            let (mod_id, name) = (read_text(&mut input)?, read_text(&mut input)?);
            registration.attachments.push((mod_id, name));
        }
        Declaration::Setting => registration.settings.push(setting(&mut input)?),
        Declaration::JobKind => registration.job_kinds.push(read::<JobKind>(&mut input)?),
        Declaration::System => {
            let (name, replaces) = (read_text(&mut input)?, read_text(&mut input)?);
            registration.systems.push((name, (!replaces.is_empty()).then_some(replaces)));
        }
        Declaration::Immediate => {
            let id = read::<u32>(&mut input)?;
            let hook = Hook::from_index(id).ok_or_else(|| format!("hook {id} does not exist"))?;
            registration.immediate.insert(hook);
        }
        Declaration::Decide => registration.decisions = read::<DecisionSet>(&mut input)?,
    }
    if input.is_empty() { Ok(()) } else { Err("a declaration has bytes left over".to_owned()) }
}

fn read<T: Wire>(input: &mut &[u8]) -> Result<T, String> {
    T::decode(input).map_err(|e| format!("a declaration does not decode: {e:?}"))
}

/// A string no longer than [`MAX_TEXT_BYTES`].
fn read_text(input: &mut &[u8]) -> Result<String, String> {
    let text = read::<String>(input)?;
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!("a declared name of {} bytes is over the {MAX_TEXT_BYTES} byte cap", text.len()));
    }
    Ok(text)
}

/// Refuses a setting that a clamp or an index into its options would panic on.
fn check_kind(kind: &FieldKind) -> Result<(), String> {
    match kind {
        FieldKind::Int { default, min, max } if min > max || !(*min..=*max).contains(default) => {
            Err(format!("an int setting needs min <= default <= max, got {min} <= {default} <= {max}"))
        }
        FieldKind::Float { default, min, max } => {
            if ![default, min, max].iter().all(|value| value.is_finite()) {
                Err("a float setting must be finite".to_owned())
            } else if min > max || !(*min..=*max).contains(default) {
                Err(format!("a float setting needs min <= default <= max, got {min} <= {default} <= {max}"))
            } else {
                Ok(())
            }
        }
        FieldKind::Choice { default, options } => {
            if options.is_empty() || options.len() > MAX_CHOICE_OPTIONS {
                Err(format!("a choice setting has 1 to {MAX_CHOICE_OPTIONS} options, got {}", options.len()))
            } else if *default >= options.len() {
                Err(format!("a choice default {default} is not one of its {} options", options.len()))
            } else if options.iter().any(|option| option.len() > MAX_TEXT_BYTES) {
                Err(format!("a choice option is over the {MAX_TEXT_BYTES} byte cap"))
            } else {
                Ok(())
            }
        }
        FieldKind::Text { default, .. } if default.len() > DECLARATION_BYTES => {
            Err("a text default is too long".to_owned())
        }
        _ => Ok(()),
    }
}

fn setting(input: &mut &[u8]) -> Result<Field, String> {
    let key = read_text(input)?;
    let label = read_text(input)?;
    let kind = match read::<u8>(input)? {
        0 => FieldKind::Bool { default: read(input)? },
        1 => FieldKind::Int { default: read(input)?, min: read(input)?, max: read(input)? },
        2 => FieldKind::Float { default: read(input)?, min: read(input)?, max: read(input)? },
        3 => FieldKind::Text { default: read(input)?, max_len: crate::settings::declared::text_cap() },
        4 => {
            let default = read::<u32>(input)?;
            let options = read::<Vec<String>>(input)?;
            let default = usize::try_from(default).map_err(|_| "a choice default is too large".to_owned())?;
            FieldKind::Choice { default, options }
        }
        tag => return Err(format!("a setting kind {tag} does not exist")),
    };
    check_kind(&kind)?;
    Ok(Field { key, label, kind })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting_payload(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        "key".to_owned().encode(&mut out);
        "Label".to_owned().encode(&mut out);
        kind.encode(&mut out);
        out.extend_from_slice(body);
        out
    }

    fn declared(payload: &[u8]) -> Result<(), String> {
        declare(&mut Registration::default(), 1, payload)
    }

    #[test]
    fn a_setting_with_min_over_max_is_refused() {
        let mut body = Vec::new();
        // default, min, max
        5i64.encode(&mut body);
        10i64.encode(&mut body);
        1i64.encode(&mut body);
        assert!(declared(&setting_payload(1, &body)).is_err());
    }

    #[test]
    fn a_nan_float_setting_is_refused() {
        let mut body = Vec::new();
        f64::NAN.encode(&mut body);
        0.0f64.encode(&mut body);
        1.0f64.encode(&mut body);
        assert!(declared(&setting_payload(2, &body)).is_err());
    }

    #[test]
    fn a_choice_without_options_or_with_a_default_past_them_is_refused() {
        for (default, options) in [(0u32, Vec::<String>::new()), (2, vec!["a".to_owned(), "b".to_owned()])] {
            let mut body = Vec::new();
            default.encode(&mut body);
            options.encode(&mut body);
            assert!(declared(&setting_payload(4, &body)).is_err());
        }
    }

    /// Behaviour: declaration 4 marks a hook the mod wants one call per event for; a number no hook has is refused.
    /// Why: a host that gathers notices must know which ones a wasm mod wants one by one, as a native mod tells it.
    #[test]
    fn an_immediate_declaration_marks_the_hook() {
        let mut registration = Registration::default();
        let payload = avenue_mod_api::wire::to_bytes(&avenue_mod_api::Hook::CommuteTrip.wire_id());
        assert_eq!(declare(&mut registration, 4, &payload), Ok(()));
        assert!(registration.immediate.contains(avenue_mod_api::Hook::CommuteTrip));
        assert!(!registration.immediate.contains(avenue_mod_api::Hook::Month));
        assert!(declare(&mut registration, 4, &avenue_mod_api::wire::to_bytes(&9_999u32)).is_err());
        assert!(declare(&mut registration, 4, &[1, 2]).is_err(), "a short payload");
    }

    /// Behaviour: declaration 5 stores the decision sites the mod answers; each one replaces the last, since the
    /// guest declares every site so far; bits no site has are refused.
    #[test]
    fn a_decide_declaration_stores_the_sites() {
        use avenue_mod_api::{DecisionSet, DecisionSite};
        let mut registration = Registration::default();
        let first = DecisionSet::of(&[DecisionSite::CursorType]);
        assert_eq!(declare(&mut registration, 5, &avenue_mod_api::wire::to_bytes(&first)), Ok(()));
        assert_eq!(registration.decisions, first);
        let both = first.with(DecisionSite::FerryCanPass);
        assert_eq!(declare(&mut registration, 5, &avenue_mod_api::wire::to_bytes(&both)), Ok(()));
        assert_eq!(registration.decisions, both);
        assert!(declare(&mut registration, 5, &(1u64 << 40).to_le_bytes()).is_err());
        assert_eq!(registration.decisions, both, "a refused set changes nothing");
    }

    #[test]
    fn a_valid_setting_and_an_oversized_payload() {
        let mut body = Vec::new();
        1i64.encode(&mut body);
        0i64.encode(&mut body);
        3i64.encode(&mut body);
        assert_eq!(declared(&setting_payload(1, &body)), Ok(()));
        assert!(declared(&vec![0; DECLARATION_BYTES + 1]).is_err());
    }
}
