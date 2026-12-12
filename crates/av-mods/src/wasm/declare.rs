//! Decoding of what a guest declares while it registers.

use avenue_mod_api::provider::guest::{ROUTES_MAJOR, ROUTES_SLOT};
use avenue_mod_api::provider::schema::{COLUMNS_V1, PROVIDER_CONTRACT, ProviderDecl};
use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{DecisionSet, Hook, JobKind, Wire, object_events};

use crate::runtime::limits::{DECLARATION_BYTES, MAX_DECLARATIONS_PER_KIND, MEMORY_LIMIT};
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
    /// API 1.3: the provider the module implements for one of its replacements: a `ProviderDecl`.
    Provider,
    /// API 1.3: an object handler: an `ObjectHandlerSpec`.
    ObjectHandler,
    /// API 1.3: a versioned interface the mod takes messages on: its name and major, `(String, u16)`.
    InterfaceHandler,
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
            6 => Some(Declaration::Provider),
            7 => Some(Declaration::ObjectHandler),
            8 => Some(Declaration::InterfaceHandler),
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
        Declaration::Provider => registration.providers.len(),
        Declaration::ObjectHandler => registration.object_handlers.len(),
        Declaration::InterfaceHandler => registration.interface_handlers.len(),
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
        Declaration::Provider => {
            let decl = read::<ProviderDecl>(&mut input)?;
            if !input.is_empty() {
                return Err("a declaration has bytes left over".to_owned());
            }
            check_provider(registration, &decl)?;
            registration.providers.push(decl);
        }
        Declaration::ObjectHandler => {
            let spec = read::<ObjectHandlerSpec>(&mut input)?;
            if !input.is_empty() {
                return Err("a declaration has bytes left over".to_owned());
            }
            if spec.events == 0 || spec.events & !object_events::ALL != 0 {
                return Err(format!("the object handler {} selects changes {:#04x}", spec.handler, spec.events));
            }
            registration.add_object_handler(spec);
        }
        Declaration::InterfaceHandler => {
            let (interface, major) = read::<(String, u16)>(&mut input)?;
            let name_ok = !interface.is_empty()
                && interface.len() <= MAX_TEXT_BYTES
                && interface.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.'));
            if !name_ok {
                return Err(format!("{interface:?} is not an interface name"));
            }
            registration.add_interface_handler(interface, major);
        }
    }
    if input.is_empty() { Ok(()) } else { Err("a declaration has bytes left over".to_owned()) }
}

/// Refuses a provider declaration outside the contract this host speaks, or one not tied to a replacement the same
/// registration declared before it. The registered replacement is bound one to one with the manifest's
/// `[[providers]]`, so the declaration is checked against the manifest through it.
fn check_provider(registration: &Registration, decl: &ProviderDecl) -> Result<(), String> {
    let target = format!("{}@{}", decl.slot, decl.major);
    if decl.contract != PROVIDER_CONTRACT {
        return Err(format!(
            "the provider for {target} speaks contract {}, this game speaks {PROVIDER_CONTRACT}",
            decl.contract
        ));
    }
    if reads_route_projection(&decl.slot, decl.major) {
        if decl.columns == 0 || decl.columns & !COLUMNS_V1 != 0 {
            return Err(format!(
                "the provider for {target} reads columns {:#x}, outside {COLUMNS_V1:#x}",
                decl.columns
            ));
        }
    } else if decl.columns != 0 {
        return Err(format!(
            "the provider for {target} reads columns {:#x}, but its slot has no projection",
            decl.columns
        ));
    }
    let needed = u64::from(decl.workspace_bytes);
    let available = u64::try_from(MEMORY_LIMIT).unwrap_or(u64::MAX);
    if needed > available {
        return Err(format!("the provider for {target} needs {needed} workspace bytes, the store has {available}"));
    }
    if !registration.systems.iter().any(|(_, replaces)| replaces.as_deref() == Some(target.as_str())) {
        return Err(format!("the provider for {target} names no system this module registered as replacing it"));
    }
    if registration.providers.iter().any(|seen| seen.slot == decl.slot && seen.major == decl.major) {
        return Err(format!("the provider for {target} is declared twice"));
    }
    Ok(())
}

/// The slots whose provider reads the route projection, so selects its columns. Every other slot is light: its
/// provider is called with typed facts and reads no projection.
const PROJECTION_SLOTS: [(&str, u16); 1] = [(ROUTES_SLOT, ROUTES_MAJOR)];

/// Whether the provider of `slot@major` reads the route projection.
fn reads_route_projection(slot: &str, major: u16) -> bool {
    PROJECTION_SLOTS.iter().any(|&(name, projected)| name == slot && projected == major)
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

    fn router_decl() -> avenue_mod_api::provider::schema::ProviderDecl {
        avenue_mod_api::provider::schema::ProviderDecl {
            slot: "traffic.routes".to_owned(),
            major: 1,
            contract: 1,
            workspace_bytes: 4 << 20,
            columns: 0b1111,
        }
    }

    /// A registration that already declared the system `metro_router` replacing `traffic.routes@1`.
    fn claiming_routes() -> Registration {
        let mut registration = Registration::default();
        let mut system = Vec::new();
        "metro_router".to_owned().encode(&mut system);
        "traffic.routes@1".to_owned().encode(&mut system);
        assert_eq!(declare(&mut registration, 3, &system), Ok(()));
        registration
    }

    /// Behaviour: declaration 6 stores the module's provider when it names the slot and major of a replacement the
    /// same registration declared, speaks contract 1, reads only the v1 columns and asks a workspace within the store;
    /// a second provider for the slot is refused.
    /// Why: the loader binds the registered replacement one to one with the manifest's `[[providers]]`, so a
    /// declaration tied to that replacement is checked against the manifest at binding; a declaration for a slot
    /// the module never claimed would let a name alone claim a slot.
    #[test]
    fn a_provider_declaration_is_tied_to_a_registered_replacement() {
        let decl = router_decl();
        let mut registration = claiming_routes();
        assert_eq!(declare(&mut registration, 6, &avenue_mod_api::wire::to_bytes(&decl)), Ok(()));
        assert_eq!(registration.providers, std::slice::from_ref(&decl));
        let again = declare(&mut registration, 6, &avenue_mod_api::wire::to_bytes(&decl));
        assert!(again.as_ref().is_err_and(|why| why.contains("twice")), "{again:?}");
        assert_eq!(registration.providers.len(), 1);

        let unclaimed = declare(&mut Registration::default(), 6, &avenue_mod_api::wire::to_bytes(&decl));
        assert!(unclaimed.as_ref().is_err_and(|why| why.contains("traffic.routes@1")), "{unclaimed:?}");
        let other_major = avenue_mod_api::provider::schema::ProviderDecl { major: 2, ..decl.clone() };
        assert!(declare(&mut claiming_routes(), 6, &avenue_mod_api::wire::to_bytes(&other_major)).is_err());
    }

    /// Behaviour: a provider declaration with another contract, no columns or columns past v1, a workspace over the
    /// store limit, a slot name over its cap, or bytes left over is refused, and nothing is stored.
    #[test]
    fn a_provider_declaration_outside_the_contract_is_refused() {
        use avenue_mod_api::provider::schema::ProviderDecl;
        let decl = router_decl();
        let over_store = u32::try_from(crate::runtime::limits::MEMORY_LIMIT + 1).expect("fits");
        let refused = [
            ProviderDecl { contract: 2, ..decl.clone() },
            ProviderDecl { columns: 0, ..decl.clone() },
            ProviderDecl { columns: 0b1_0000, ..decl.clone() },
            ProviderDecl { workspace_bytes: over_store, ..decl.clone() },
            ProviderDecl { slot: "x".repeat(65), ..decl.clone() },
        ];
        for bad in refused {
            let mut registration = claiming_routes();
            assert!(declare(&mut registration, 6, &avenue_mod_api::wire::to_bytes(&bad)).is_err(), "{bad:?}");
            assert!(registration.providers.is_empty(), "{bad:?}");
        }
        let mut trailing = avenue_mod_api::wire::to_bytes(&decl);
        trailing.push(0);
        let mut registration = claiming_routes();
        assert!(declare(&mut registration, 6, &trailing).is_err());
        assert!(registration.providers.is_empty());
        let why = declare(&mut claiming_routes(), 6, &avenue_mod_api::wire::to_bytes(&refused_workspace(&decl)));
        assert!(why.as_ref().is_err_and(|why| why.contains("67108865") && why.contains("67108864")), "{why:?}");
    }

    /// A registration that already declared the system `housing` replacing `economy.demand@1`.
    fn claiming_demand() -> Registration {
        let mut registration = Registration::default();
        let mut system = Vec::new();
        "housing".to_owned().encode(&mut system);
        "economy.demand@1".to_owned().encode(&mut system);
        assert_eq!(declare(&mut registration, 3, &system), Ok(()));
        registration
    }

    /// Behaviour: the provider of a light slot (`economy.demand@1`, which reads no route projection) registers with
    /// no columns, as the SDK's `economy_decl` truthfully says; naming columns there is refused. The route slot,
    /// which reads the projection, still needs at least one v1 column.
    /// Why: the columns select route projection data; the rule is a property of the slot, so an economy guest is not
    /// refused for a projection it never reads, and a light provider cannot claim projection columns.
    #[test]
    fn the_columns_rule_applies_only_to_a_slot_that_reads_the_route_projection() {
        use avenue_mod_api::provider::economy::economy_decl;
        use avenue_mod_api::provider::schema::ProviderDecl;
        let light = economy_decl();
        assert_eq!(light.columns, 0);
        let mut registration = claiming_demand();
        assert_eq!(declare(&mut registration, 6, &avenue_mod_api::wire::to_bytes(&light)), Ok(()));
        assert_eq!(registration.providers, std::slice::from_ref(&light));

        let with_columns = ProviderDecl { columns: 0b1, ..light };
        let mut registration = claiming_demand();
        let why = declare(&mut registration, 6, &avenue_mod_api::wire::to_bytes(&with_columns));
        assert!(why.as_ref().is_err_and(|why| why.contains("economy.demand@1")), "{why:?}");
        assert!(registration.providers.is_empty());

        let route_without = ProviderDecl { columns: 0, ..router_decl() };
        let mut registration = claiming_routes();
        assert!(declare(&mut registration, 6, &avenue_mod_api::wire::to_bytes(&route_without)).is_err());
        assert!(registration.providers.is_empty());
    }

    fn refused_workspace(
        decl: &avenue_mod_api::provider::schema::ProviderDecl,
    ) -> avenue_mod_api::provider::schema::ProviderDecl {
        let workspace_bytes = u32::try_from(crate::runtime::limits::MEMORY_LIMIT + 1).expect("fits");
        avenue_mod_api::provider::schema::ProviderDecl { workspace_bytes, ..decl.clone() }
    }

    /// Behaviour: declaration 8, as the SDK encodes it (`(String, u16)`), keeps the interface once and subscribes the
    /// mod to `InterfaceMessages`; a name outside slot syntax is refused and stores nothing.
    /// Why: the host delivers interface messages only for the interfaces a mod opted in to.
    #[test]
    fn interface_handler_declaration_subscribes_and_keeps_the_interface() {
        let payload = avenue_mod_api::wire::to_bytes(&("transit.fares".to_owned(), 1u16));
        let mut registration = Registration::default();
        assert_eq!(declare(&mut registration, 8, &payload), Ok(()));
        assert_eq!(declare(&mut registration, 8, &payload), Ok(()), "a repeat adds nothing");
        assert_eq!(registration.interface_handlers, [("transit.fares".to_owned(), 1)]);
        assert!(registration.subscribed.contains(Hook::InterfaceMessages));
        let bad = avenue_mod_api::wire::to_bytes(&("Transit".to_owned(), 1u16));
        let mut registration = Registration::default();
        assert!(declare(&mut registration, 8, &bad).is_err());
        assert!(
            registration.interface_handlers.is_empty() && !registration.subscribed.contains(Hook::InterfaceMessages)
        );
    }

    /// Behaviour: declaration 7, as the SDK encodes it, stores the object handler and subscribes the mod to
    /// `ObjectChanged`; a byte left over, a kind no kind has, and a mask with no change or a bit past the four are
    /// refused and store nothing.
    /// Why: the host delivers object records only to the handlers it decoded, so a misread filter would deliver the
    /// wrong objects.
    #[test]
    fn object_handler_declaration_round_trips() {
        use avenue_mod_api::ObjectKind;
        let spec = ObjectHandlerSpec { handler: 7, kind: ObjectKind::Lot, type_filter: Some(0x1234), events: 0b0101 };
        let mut registration = Registration::default();
        assert_eq!(declare(&mut registration, 7, &avenue_mod_api::wire::to_bytes(&spec)), Ok(()));
        assert_eq!(registration.object_handlers, [spec]);
        assert!(registration.subscribed.contains(Hook::ObjectChanged));
        let mut trailing = avenue_mod_api::wire::to_bytes(&spec);
        trailing.push(0);
        let bad_kind = [7, 0, 0, 0, 9, 0, 1];
        let no_change = ObjectHandlerSpec { events: 0, ..spec };
        let past = ObjectHandlerSpec { events: 0b1_0001, ..spec };
        for payload in [trailing, bad_kind.to_vec(), to_bytes(&no_change), to_bytes(&past)] {
            let mut registration = Registration::default();
            assert!(declare(&mut registration, 7, &payload).is_err(), "{payload:?}");
            assert!(registration.object_handlers.is_empty() && !registration.subscribed.contains(Hook::ObjectChanged));
        }
    }

    fn to_bytes(spec: &ObjectHandlerSpec) -> Vec<u8> {
        avenue_mod_api::wire::to_bytes(spec)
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
