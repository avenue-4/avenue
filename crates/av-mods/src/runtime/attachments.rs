//! A mod's own records: the store that holds them in memory, the bytes they are saved as, and the four city
//! methods the game calls around a save.

use std::collections::BTreeMap;

use avenue_mod_api::{Holder, Wire, WireError};

use super::generator::Generator;
use super::limits::ATTACHMENT_BYTES;
use super::mods::Mods;
use crate::id::ModId;
use crate::screen::ModStatus;
use crate::world::{HolderKind, WorldView};

/// The longest attachment name, in bytes.
pub const MAX_ATTACHMENT_NAME_BYTES: usize = 256;
/// The most attachments one mod may hold.
pub const MAX_ATTACHMENTS: usize = 4096;

/// The record type id of the host's records in a save.
pub const RECORD_TYPE: u32 = 0x5c40_d001;
/// The version of the record's layout.
pub const RECORD_VERSION: u16 = 1;

/// The name the host's compatibility stamp is keyed by; its record sits under [`RECORD_TYPE`] like a mod's.
pub const COMPAT_STAMP_NAME: &str = "avenue.compat";
/// The version of the compatibility stamp's layout.
pub const COMPAT_STAMP_VERSION: u16 = 1;
/// The version of the stamp's layout that also names the ruleset the city was saved under: the entries of version 1,
/// then the ruleset. A stamp with no ruleset is written as version 1, byte for byte as before rulesets.
pub const COMPAT_STAMP_RULESET_VERSION: u16 = 2;
/// The longest id, version or reason the stamp accepts when read; a damaged save must not decide what is allocated.
const COMPAT_TEXT_MAX: usize = 1024;
/// The widest city of the original game, in cells along one axis; a city within it on both axes has the original's
/// save layout.
pub const ORIGINAL_MAX_CITY_CELLS: u32 = 256;

/// The key the compatibility stamp is saved under.
#[must_use]
pub fn compat_stamp_key() -> u32 {
    record_key(COMPAT_STAMP_NAME)
}

/// One mod that changed the city's save in a way the original game may not read: what the stamp names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompatEntry {
    pub mod_id: String,
    pub version: String,
    pub reason: String,
}

/// `text` cut to at most [`COMPAT_TEXT_MAX`] bytes, on a character boundary, so what is written is always readable.
fn clip(text: &str) -> &str {
    if text.len() <= COMPAT_TEXT_MAX {
        return text;
    }
    let mut end = COMPAT_TEXT_MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The ruleset a city was saved under (`[ruleset]` of a running package), as the save's compatibility stamp names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRuleset {
    /// The ruleset's id.
    pub id: String,
    /// The ruleset's version; the city opens under this version of the ruleset or a later one.
    pub version: u32,
    /// The id of the package that brought it.
    pub package: String,
}

impl SavedRuleset {
    /// Why the city saved under this ruleset cannot open while `running` is the session's ruleset (package and
    /// ruleset), or `None` when it can: the same ruleset id at this version or a later one.
    #[must_use]
    pub fn refusal(&self, running: Option<(&ModId, &crate::manifest::Ruleset)>) -> Option<String> {
        if running.is_some_and(|(_, ruleset)| ruleset.id == self.id && ruleset.version >= self.version) {
            return None;
        }
        let SavedRuleset { id, version, package } = self;
        let now = match running {
            Some((owner, ruleset)) => {
                format!(" The ruleset running now is '{}' version {} from '{owner}'.", ruleset.id, ruleset.version)
            }
            None => String::new(),
        };
        Some(format!(
            "This city was saved under the ruleset '{id}' version {version} from mod '{package}'. Enable '{package}' \
             (ruleset version {version} or later) before opening this city.{now}"
        ))
    }
}

/// The stamp's bytes: a `u16` version, a `u16` count, then each entry's id, version and reason as length-prefixed
/// UTF-8, sorted by mod id (one entry per id) so the same set always gives the same bytes. Empty for no entries.
#[must_use]
pub fn encode_compat_stamp(entries: &[CompatEntry]) -> Vec<u8> {
    encode_compat_descriptor(entries, None)
}

/// [`encode_compat_stamp`], naming `ruleset` too: version [`COMPAT_STAMP_RULESET_VERSION`], the entries, then the
/// ruleset's id, version (`u32`) and package as length-prefixed UTF-8. Without a ruleset, version 1 as before.
pub(crate) fn encode_compat_descriptor(entries: &[CompatEntry], ruleset: Option<&SavedRuleset>) -> Vec<u8> {
    let mut sorted: BTreeMap<&str, &CompatEntry> = BTreeMap::new();
    for entry in entries {
        sorted.insert(entry.mod_id.as_str(), entry);
    }
    let mut out = Vec::new();
    let layout = if ruleset.is_some() { COMPAT_STAMP_RULESET_VERSION } else { COMPAT_STAMP_VERSION };
    layout.encode(&mut out);
    u16::try_from(sorted.len()).unwrap_or(u16::MAX).encode(&mut out);
    for entry in sorted.values().take(usize::from(u16::MAX)) {
        clip(&entry.mod_id).to_owned().encode(&mut out);
        clip(&entry.version).to_owned().encode(&mut out);
        clip(&entry.reason).to_owned().encode(&mut out);
    }
    if let Some(ruleset) = ruleset {
        clip(&ruleset.id).to_owned().encode(&mut out);
        ruleset.version.encode(&mut out);
        clip(&ruleset.package).to_owned().encode(&mut out);
    }
    out
}

/// Reads a stamp. Any damage (unknown version, short bytes, bad UTF-8, an over-long text, bytes left over) is an
/// error and never a panic or a large allocation.
pub(crate) fn decode_compat_stamp(bytes: &[u8]) -> Result<Vec<CompatEntry>, RecordError> {
    decode_compat_descriptor(bytes).map(|(entries, _ruleset)| entries)
}

/// [`decode_compat_stamp`] with the ruleset a version-2 stamp names.
pub(crate) fn decode_compat_descriptor(bytes: &[u8]) -> Result<(Vec<CompatEntry>, Option<SavedRuleset>), RecordError> {
    let mut input = bytes;
    let version = u16::decode(&mut input)?;
    if version != COMPAT_STAMP_VERSION && version != COMPAT_STAMP_RULESET_VERSION {
        return Err(RecordError::Version(version));
    }
    let count = u16::decode(&mut input)?;
    let mut entries = Vec::with_capacity(usize::from(count).min(64));
    for _ in 0..count {
        let mut text = || -> Result<String, RecordError> {
            let text = String::decode(&mut input)?;
            if text.len() > COMPAT_TEXT_MAX { Err(RecordError::TooLong) } else { Ok(text) }
        };
        entries.push(CompatEntry { mod_id: text()?, version: text()?, reason: text()? });
    }
    let ruleset = if version == COMPAT_STAMP_RULESET_VERSION {
        let mut text = || -> Result<String, RecordError> {
            let text = String::decode(&mut input)?;
            if text.len() > COMPAT_TEXT_MAX { Err(RecordError::TooLong) } else { Ok(text) }
        };
        let id = text()?;
        let ruleset_version = u32::decode(&mut input)?;
        let package = String::decode(&mut input)?;
        if package.len() > COMPAT_TEXT_MAX {
            return Err(RecordError::TooLong);
        }
        Some(SavedRuleset { id, version: ruleset_version, package })
    } else {
        None
    };
    if !input.is_empty() {
        return Err(RecordError::Trailing);
    }
    Ok((entries, ruleset))
}

/// One mod's saved record, as the game stores it.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedRecord {
    pub key: u32,
    pub bytes: Vec<u8>,
}

/// The key a mod's record is saved under.
#[must_use]
pub fn record_key(id: &str) -> u32 {
    id.bytes().fold(0, |key: u32, byte| key.rotate_left(5) ^ u32::from(byte))
}

/// What kind of holder a record is on. The number is what the record's bytes hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HolderTag {
    City = 0,
    Lot = 1,
    Occupant = 2,
}

impl HolderTag {
    pub fn from_raw(raw: u8) -> Option<HolderTag> {
        match raw {
            0 => Some(HolderTag::City),
            1 => Some(HolderTag::Lot),
            2 => Some(HolderTag::Occupant),
            _ => None,
        }
    }
}

/// The (kind, saved id) a holder is stored under, or `None` for an object the game does not save.
pub(crate) fn holder_key(world: &dyn WorldView, holder: Holder) -> Option<(HolderTag, u64)> {
    match holder {
        Holder::City => Some((HolderTag::City, 0)),
        Holder::Lot(object) => world.saved_id(object).map(|id| (HolderTag::Lot, id)),
        Holder::Occupant(object) => world.saved_id(object).map(|id| (HolderTag::Occupant, id)),
    }
}

/// The records of one mod, by (name, holder kind, saved id).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Store {
    entries: BTreeMap<(String, HolderTag, u64), Vec<u8>>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RecordError {
    #[error("the bytes do not decode: {0:?}")]
    Wire(WireError),
    #[error("version {0} is not known")]
    Version(u16),
    #[error("holder kind {0} is not known")]
    Holder(u8),
    #[error("bytes follow the record")]
    Trailing,
    #[error("a text in the record is too long")]
    TooLong,
}

impl From<WireError> for RecordError {
    fn from(error: WireError) -> Self {
        RecordError::Wire(error)
    }
}

/// A record read back.
struct Decoded {
    pub mod_id: String,
    pub state: [u32; 2],
    pub store: Store,
}

impl Store {
    pub fn get(&self, name: &str, kind: HolderTag, id: u64) -> Option<&[u8]> {
        self.entries.get(&(name.to_owned(), kind, id)).map(Vec::as_slice)
    }

    /// Keeps `bytes` under `(name, kind, id)`. A name over [`MAX_ATTACHMENT_NAME_BYTES`], a value over
    /// [`ATTACHMENT_BYTES`], or a new entry past [`MAX_ATTACHMENTS`] is refused and the store is unchanged.
    pub fn set(&mut self, name: &str, kind: HolderTag, id: u64, bytes: Vec<u8>) -> Result<(), String> {
        if name.len() > MAX_ATTACHMENT_NAME_BYTES {
            return Err(format!(
                "an attachment name of {} bytes is over the {MAX_ATTACHMENT_NAME_BYTES} byte cap",
                name.len()
            ));
        }
        if bytes.len() > ATTACHMENT_BYTES {
            return Err(format!("an attachment of {} bytes is over the {ATTACHMENT_BYTES} byte cap", bytes.len()));
        }
        let key = (name.to_owned(), kind, id);
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_ATTACHMENTS {
            return Err(format!("the mod already holds {MAX_ATTACHMENTS} attachments"));
        }
        self.entries.insert(key, bytes);
        Ok(())
    }

    pub fn clear(&mut self, name: &str, kind: HolderTag, id: u64) {
        self.entries.remove(&(name.to_owned(), kind, id));
    }

    fn remove_holder(&mut self, kind: HolderTag, id: u64) {
        self.entries.retain(|(_, k, i), _| !(*k == kind && *i == id));
    }

    /// The record: version, mod id, the generator's two words, the count, then the entries in key order.
    pub fn encode_record(&self, mod_id: &str, generator: &Generator) -> Vec<u8> {
        let mut out = Vec::new();
        RECORD_VERSION.encode(&mut out);
        mod_id.to_owned().encode(&mut out);
        let [first, second] = generator.state();
        first.encode(&mut out);
        second.encode(&mut out);
        u32::try_from(self.entries.len()).unwrap_or(u32::MAX).encode(&mut out);
        for ((name, kind, id), bytes) in &self.entries {
            name.encode(&mut out);
            (*kind as u8).encode(&mut out);
            id.encode(&mut out);
            bytes.encode(&mut out);
        }
        out
    }

    fn decode_record(bytes: &[u8]) -> Result<Decoded, RecordError> {
        let mut input = bytes;
        let version = u16::decode(&mut input)?;
        if version != RECORD_VERSION {
            return Err(RecordError::Version(version));
        }
        let mod_id = String::decode(&mut input)?;
        let state = [u32::decode(&mut input)?, u32::decode(&mut input)?];
        let count = u32::decode(&mut input)?;
        let mut store = Store::default();
        for _ in 0..count {
            let name = String::decode(&mut input)?;
            let raw = u8::decode(&mut input)?;
            let kind = HolderTag::from_raw(raw).ok_or(RecordError::Holder(raw))?;
            let saved_id = u64::decode(&mut input)?;
            let data = Vec::<u8>::decode(&mut input)?;
            store.entries.insert((name, kind, saved_id), data);
        }
        if !input.is_empty() {
            return Err(RecordError::Trailing);
        }
        Ok(Decoded { mod_id, state, store })
    }
}

impl Mods {
    /// A city was opened with the records its save held (none for a new city).
    pub fn city_opened(&mut self, records: Vec<SavedRecord>) {
        let mut records = records;
        // The host's own stamp is not a mod's record: it is read here and written again by `city_saving`.
        self.compat_stamp.clear();
        self.saved_ruleset = None;
        let stamp_key = compat_stamp_key();
        if let Some(at) = records.iter().position(|record| record.key == stamp_key) {
            let record = records.remove(at);
            match decode_compat_descriptor(&record.bytes) {
                Ok((entries, ruleset)) => (self.compat_stamp, self.saved_ruleset) = (entries, ruleset),
                Err(error) => eprintln!("av-mods: the save's compatibility stamp could not be read: {error}"),
            }
        }
        // Nothing painted on another city's ground carries over.
        self.session.ground.clear();
        self.session.domain.clear_overlays();
        // What mods unloaded live kept belonged to the city before; their records in this save stay in `kept`.
        self.parked.clear();
        for loaded in self.loaded.values_mut() {
            let key = record_key(loaded.id.as_str());
            loaded.store = Store::default();
            loaded.generator = Generator::seeded(key);
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                continue;
            }
            let Some(at) = records.iter().position(|record| record.key == key) else { continue };
            match Store::decode_record(&records[at].bytes) {
                Ok(decoded) if decoded.mod_id == loaded.id.as_str() => {
                    records.remove(at);
                    loaded.store = decoded.store;
                    loaded.generator = Generator::from_state(decoded.state);
                }
                Ok(_) => {}
                Err(error) => loaded.push_log(format!("its saved record could not be read: {error}")),
            }
        }
        self.kept = records;
    }

    /// The records to save when the city's size is not known: as [`Self::city_saving_sized`], with every
    /// save-breaking mod stamped whatever the size.
    #[must_use]
    pub fn city_saving(&self) -> Vec<SavedRecord> {
        self.records_to_save(None)
    }

    /// The records to save for a city of `city_cells` (x, z): every loaded mod's, the ones of mods unloaded live (as
    /// they were when unloaded), and the kept ones of absent mods unchanged, by key. A size-bound mod (see
    /// [`Self::stamp_when_city_exceeds_original_size`]) is stamped only when the city is larger than the original's.
    #[must_use]
    pub fn city_saving_sized(&self, city_cells: (u32, u32)) -> Vec<SavedRecord> {
        self.records_to_save(Some(city_cells))
    }

    /// Declares that the save-breaking mod `id` only breaks the saves of cities larger than the original game's
    /// ([`ORIGINAL_MAX_CITY_CELLS`] cells on an axis): saves of original sizes do not name it in their stamp, and
    /// an entry for it that such a save already carries is dropped. Declaring it again changes nothing.
    pub fn stamp_when_city_exceeds_original_size(&mut self, id: &str) {
        if !self.size_bound_stamps.contains(id) {
            self.size_bound_stamps.insert(id.to_owned());
        }
    }

    /// Whether `id` is size-bound: declared so ([`Self::stamp_when_city_exceeds_original_size`]) or by its manifest
    /// (`breaks_original_saves = "beyond-original-size"`). It breaks only the saves of cities larger than the original
    /// game's.
    #[must_use]
    pub fn stamps_only_beyond_original_size(&self, id: &str) -> bool {
        self.size_bound_stamps.contains(id)
            || self.catalog.get(id).is_some_and(|available| available.manifest.compatibility.only_beyond_original_size)
    }

    fn records_to_save(&self, city_cells: Option<(u32, u32)>) -> Vec<SavedRecord> {
        let mut records: Vec<SavedRecord> = Vec::new();
        // The host's stamp goes first: a key is written once and the first wins, so no mod id that hashes to the
        // stamp's key can push the stamp out.
        let stamp = self.merged_compat_stamp(city_cells);
        if !stamp.is_empty() {
            let ruleset = self.ruleset_to_save();
            let bytes = encode_compat_descriptor(&stamp, ruleset.as_ref());
            records.push(SavedRecord { key: compat_stamp_key(), bytes });
        }
        for (_, loaded) in self.loaded.iter().filter(|(_, loaded)| matches!(loaded.status, ModStatus::Loaded(_))) {
            let id = loaded.id.as_str();
            records.push(SavedRecord { key: record_key(id), bytes: loaded.store.encode_record(id, &loaded.generator) });
        }
        for (id, parked) in &self.parked {
            let id = id.as_str();
            records.push(SavedRecord { key: record_key(id), bytes: parked.store.encode_record(id, &parked.generator) });
        }
        // A key is written once. The stamp wins over everything, what a mod holds now wins over a kept record under the same key (an absent mod's
        // record whose key another mod's id also hashes to, or a save that carried the key twice); among kept
        // records the first stays.
        let mut seen: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
        records.retain(|record| seen.insert(record.key));
        records.extend(self.kept.iter().filter(|record| seen.insert(record.key)).cloned());
        records.sort_by_key(|record| record.key);
        records
    }

    /// The save-breaking mods a save made now names: the stamp the open city came with (turning a mod off does not
    /// repair a save), plus every mod that is running or was unloaded live in this city and declares
    /// `breaks_original_saves`. For a city of known size within the original's on both axes, the size-bound mods
    /// are left out. Sorted by id; empty for a city no such mod ever touched.
    fn merged_compat_stamp(&self, city_cells: Option<(u32, u32)>) -> Vec<CompatEntry> {
        let mut merged: BTreeMap<String, CompatEntry> =
            self.compat_stamp.iter().map(|entry| (entry.mod_id.clone(), entry.clone())).collect();
        let running = self
            .loaded
            .iter()
            .filter(|(_, loaded)| matches!(loaded.status, ModStatus::Loaded(_)))
            .map(|(_, loaded)| loaded.id.as_str());
        let parked = self.parked.keys().map(ModId::as_str);
        for id in running.chain(parked) {
            let Some(available) = self.catalog.get(id) else { continue };
            let manifest = &available.manifest;
            let behaviour = self.behaviour_changes(id);
            // A ruleset package is stamped whatever it declares: its city must not open without its rules.
            let ruleset = manifest.ruleset.as_ref();
            if manifest.compatibility.breaks_original_saves || !behaviour.is_empty() || ruleset.is_some() {
                let declared = manifest.compatibility.reason.clone().unwrap_or_default();
                let reason = match (declared.is_empty(), behaviour.is_empty(), ruleset) {
                    (false, ..) => declared,
                    (true, false, _) => format!("changes the simulation through {}", behaviour.join(", ")),
                    (true, true, Some(ruleset)) => {
                        format!("it is the ruleset {} version {}", ruleset.id, ruleset.version)
                    }
                    (true, true, None) => String::new(),
                };
                merged.insert(
                    id.to_owned(),
                    CompatEntry { mod_id: id.to_owned(), version: manifest.version.to_string(), reason },
                );
            }
        }
        let original_size =
            city_cells.is_some_and(|(x, z)| x <= ORIGINAL_MAX_CITY_CELLS && z <= ORIGINAL_MAX_CITY_CELLS);
        if original_size {
            merged.retain(|id, _| !self.stamps_only_beyond_original_size(id));
        }
        merged.into_values().collect()
    }

    /// What the mod `id` does that changes the game's behaviour: the behaviour-changing hooks it subscribes to, as
    /// the names a player can read. Empty for a mod that only observes or draws. A `[network_policy]` or
    /// `[resources]` table is not counted: no part of the game reads them yet, so they change nothing (the load
    /// warns with `ModWarning::NotWired`).
    fn behaviour_changes(&self, id: &str) -> Vec<String> {
        let Some((_, loaded)) = self.find(id) else { return Vec::new() };
        avenue_mod_api::Hook::ALL
            .into_iter()
            .filter(|hook| hook.changes_behaviour() && loaded.registration.subscribed.contains(*hook))
            .map(|hook| format!("{hook:?}"))
            .collect()
    }

    /// The ruleset a save made now names: the session's, else the one the open city's save named (turning a
    /// ruleset off does not repair a save).
    fn ruleset_to_save(&self) -> Option<SavedRuleset> {
        let running = self.active_ruleset().map(|(package, ruleset)| SavedRuleset {
            id: ruleset.id.clone(),
            version: ruleset.version,
            package: package.as_str().to_owned(),
        });
        running.or_else(|| self.saved_ruleset.clone())
    }

    /// The ruleset the `records` of a save name; `None` when the save has no stamp, a stamp without a ruleset or a
    /// damaged one.
    #[must_use]
    pub fn saved_ruleset_in(records: &[SavedRecord]) -> Option<SavedRuleset> {
        let key = compat_stamp_key();
        let record = records.iter().find(|record| record.key == key)?;
        decode_compat_descriptor(&record.bytes).ok()?.1
    }

    /// Why a city whose save holds `records` cannot open under the session's ruleset ([`SavedRuleset::refusal`]), or
    /// `None` when it can or the save names no ruleset (every vanilla save).
    #[must_use]
    pub fn ruleset_refusal(&self, records: &[SavedRecord]) -> Option<String> {
        Self::saved_ruleset_in(records)?.refusal(self.active_ruleset())
    }

    /// The save-breaking mods the `records` of a save name, as (id, version, reason); empty when the save has no
    /// stamp or its stamp is damaged.
    #[must_use]
    pub fn compat_stamp_in(records: &[SavedRecord]) -> Vec<(String, String, String)> {
        let key = compat_stamp_key();
        let Some(record) = records.iter().find(|record| record.key == key) else { return Vec::new() };
        decode_compat_stamp(&record.bytes)
            .unwrap_or_default()
            .into_iter()
            .map(|entry| (entry.mod_id, entry.version, entry.reason))
            .collect()
    }

    /// The city was closed: nothing of it stays, its objects' identities included (the next city, new or loaded,
    /// starts from its own).
    pub fn city_closed(&mut self) {
        self.parts.objects.reset(super::object_ids::ObjectIds::default());
        self.session.ground.clear();
        self.session.domain.clear_overlays();
        self.session.interfaces.city_closed();
        self.session.grid_pages.city_closed();
        self.parked.clear();
        for loaded in self.loaded.values_mut() {
            loaded.store = Store::default();
            loaded.generator = Generator::seeded(record_key(loaded.id.as_str()));
        }
        self.kept.clear();
        self.compat_stamp.clear();
        self.saved_ruleset = None;
    }

    /// An object was removed from the city: no mod keeps a record on it.
    pub fn object_removed(&mut self, kind: HolderKind, saved_id: u64) {
        let kind = match kind {
            HolderKind::Lot => HolderTag::Lot,
            HolderKind::Occupant => HolderTag::Occupant,
        };
        for loaded in self.loaded.values_mut() {
            loaded.store.remove_holder(kind, saved_id);
        }
        for parked in self.parked.values_mut() {
            parked.store.remove_holder(kind, saved_id);
        }
    }

    /// The saved state a mod starts with when it is enabled live: what it had when it was unloaded in this city, else
    /// its record in the open city's save, else nothing.
    pub(crate) fn restore_state(&mut self, id: &str) -> Option<Parked> {
        if let Some(parked) = self.parked.remove(id) {
            return Some(parked);
        }
        let key = record_key(id);
        let at = self.kept.iter().position(|record| record.key == key)?;
        match Store::decode_record(&self.kept[at].bytes) {
            Ok(decoded) if decoded.mod_id == id => {
                self.kept.remove(at);
                Some(Parked { store: decoded.store, generator: Generator::from_state(decoded.state) })
            }
            _ => None,
        }
    }
}

/// The saved state of a mod that was unloaded live: its records and its generator, given back when it is enabled or
/// reloaded so the city keeps what the mod stored.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Parked {
    pub store: Store,
    pub generator: Generator,
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::{API, Hooks, NativeMod, Registrar};

    use super::*;
    use crate::choices::{ChoiceStore, Choices};
    use crate::discovery::Linked;
    use crate::paths::ModPaths;
    use crate::runtime::limits::{Timing, run_inline};
    use crate::runtime::mods::LoadOptions;

    struct Quiet;

    impl Hooks for Quiet {
        fn register(&self, _r: &mut dyn Registrar) {}
    }

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Quiet) } }
    }

    const BREAKER: &str = "id = \"breaker\"\nname = \"breaker\"\nversion = \"1.2.3\"\napi = \"1.0\"\nkind = \"native\"\n\
        [native]\nbuild = \"test\"\n[compatibility]\nbreaks_original_saves = true\nreason = \"Adds zones\"\n";
    const PLAIN: &str = "id = \"plain\"\nname = \"plain\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";

    /// A host with the `breaker` and `plain` native mods, each on or off.
    fn host(dir: &std::path::Path, breaker_on: bool, plain_on: bool) -> Mods {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        for (id, on) in [("breaker", breaker_on), ("plain", plain_on)] {
            choices.set_enabled(ModId::new(id).unwrap(), on);
        }
        choices.set_trusted("breaker@1.2.3".to_owned(), true);
        choices.set_trusted("plain@1.0.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![
                Linked { locales: &[], manifest: BREAKER, entry },
                Linked { locales: &[], manifest: PLAIN, entry },
            ],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        })
    }

    fn stamp_of(records: &[SavedRecord]) -> Vec<(String, String, String)> {
        Mods::compat_stamp_in(records)
    }

    fn sample() -> Vec<CompatEntry> {
        let entry = |id: &str| CompatEntry { mod_id: id.into(), version: "1.0.0".into(), reason: "é why".into() };
        vec![entry("zeta"), entry("alpha")]
    }

    /// Behaviour: the stamp's bytes are the same for the same set in any order, sorted by id, and read back whole.
    #[test]
    fn the_stamp_is_sorted_and_round_trips() {
        let bytes = encode_compat_stamp(&sample());
        let mut reversed = sample();
        reversed.reverse();
        assert_eq!(bytes, encode_compat_stamp(&reversed));
        assert_eq!(&bytes[..4], &[1, 0, 2, 0], "version 1, count 2, little endian");
        let read = decode_compat_stamp(&bytes).unwrap();
        assert_eq!(read.iter().map(|e| e.mod_id.as_str()).collect::<Vec<_>>(), ["alpha", "zeta"]);
        assert_eq!(read[0].reason, "é why");
    }

    /// Behaviour: damaged stamp bytes (cut anywhere, a wrong version, a huge length, bad UTF-8, leftovers) are an
    /// error, never a panic or a huge allocation.
    #[test]
    fn a_damaged_stamp_fails_safely() {
        let bytes = encode_compat_stamp(&sample());
        for cut in 0..bytes.len() {
            assert!(decode_compat_stamp(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut wrong = bytes.clone();
        wrong[0] = 9;
        assert!(matches!(decode_compat_stamp(&wrong), Err(RecordError::Version(9))));
        let huge = [1, 0, 1, 0, 0xff, 0xff, 0xff, 0xff];
        assert!(decode_compat_stamp(&huge).is_err());
        let bad_utf8 = vec![1, 0, 1, 0, 1, 0, 0, 0, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(decode_compat_stamp(&bad_utf8).is_err());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(matches!(decode_compat_stamp(&trailing), Err(RecordError::Trailing)));
        let many = [1, 0, 0xff, 0xff];
        assert!(decode_compat_stamp(&many).is_err(), "a count with no entries behind it");
        // The writer clips, so an over-long text can only come from a damaged save: build its bytes by hand.
        let mut long = vec![1, 0, 1, 0];
        "x".repeat(COMPAT_TEXT_MAX + 1).encode(&mut long);
        String::new().encode(&mut long);
        String::new().encode(&mut long);
        assert!(matches!(decode_compat_stamp(&long), Err(RecordError::TooLong)));
    }

    /// Behaviour: a reason of 280 four-byte characters (1,120 bytes) is cut on a character boundary, so the
    /// stamp always reads back; a short text is untouched.
    #[test]
    fn a_multibyte_reason_never_makes_an_unreadable_stamp() {
        let reason = "😀".repeat(280);
        assert!(reason.len() > COMPAT_TEXT_MAX);
        let entry = CompatEntry { mod_id: "m".into(), version: "1.0.0".into(), reason: reason.clone() };
        let read = decode_compat_stamp(&encode_compat_stamp(&[entry])).expect("the stamp reads back");
        assert!(read[0].reason.len() <= COMPAT_TEXT_MAX && reason.starts_with(&read[0].reason));
        assert_eq!(read[0].reason.chars().count(), COMPAT_TEXT_MAX / 4);
        assert_eq!(clip("short"), "short");
    }

    /// Behaviour: the stamp's name is not the key of any valid mod id (the id is reserved).
    #[test]
    fn the_stamp_name_is_reserved() {
        assert!(ModId::new(COMPAT_STAMP_NAME).is_err());
    }

    /// Behaviour: with no save-breaking mod a save gets no stamp record at all (a vanilla save has no added byte).
    #[test]
    fn a_save_without_a_breaking_mod_has_no_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let mut mods = host(dir.path(), false, true);
        mods.city_opened(Vec::new());
        assert!(mods.city_saving().iter().all(|r| r.key != compat_stamp_key()));
    }

    /// Behaviour: a running save-breaking mod puts its id, version and reason in the stamp; the stamp stays when the
    /// mod is off in a later session that re-saves the city, and a city opened without any stamp stays without.
    #[test]
    fn a_breaking_mod_is_stamped_and_the_stamp_is_sticky() {
        let dir = tempfile::tempdir().unwrap();
        let mut mods = host(dir.path(), true, true);
        mods.city_opened(Vec::new());
        let saved = mods.city_saving();
        assert_eq!(stamp_of(&saved), [("breaker".to_owned(), "1.2.3".to_owned(), "Adds zones".to_owned())]);
        assert_eq!(saved.iter().filter(|r| r.key == compat_stamp_key()).count(), 1);

        let dir = tempfile::tempdir().unwrap();
        let mut off = host(dir.path(), false, true);
        off.city_opened(saved.clone());
        assert!(!off.is_running("breaker"));
        let again = off.city_saving();
        assert_eq!(stamp_of(&again), stamp_of(&saved), "the stamp outlives the mod being off");
        assert_eq!(again.iter().filter(|r| r.key == compat_stamp_key()).count(), 1, "one stamp, not two");
        off.city_closed();
        off.city_opened(Vec::new());
        assert!(stamp_of(&off.city_saving()).is_empty(), "another city does not inherit it");
    }

    /// Behaviour: a damaged stamp in a save is ignored with no panic and names nobody.
    #[test]
    fn a_damaged_stamp_in_a_save_names_nobody() {
        let records = [SavedRecord { key: compat_stamp_key(), bytes: vec![1, 0, 5] }];
        assert!(Mods::compat_stamp_in(&records).is_empty());
        let dir = tempfile::tempdir().unwrap();
        let mut mods = host(dir.path(), false, false);
        mods.city_opened(records.to_vec());
        assert!(mods.city_saving().is_empty());
    }

    /// Behaviour: a save key is written once: a record kept under the key a running mod writes now (a damaged record
    /// of the same key) gives way to the mod's, and a save that carried a key twice keeps the first.
    #[test]
    fn a_key_is_never_saved_twice() {
        let dir = tempfile::tempdir().unwrap();
        let mut mods = host(dir.path(), false, true);
        let plain = record_key("plain");
        mods.city_opened(vec![
            SavedRecord { key: plain, bytes: vec![0xff, 0xee] },
            SavedRecord { key: 7, bytes: vec![1] },
            SavedRecord { key: 7, bytes: vec![2] },
            SavedRecord { key: 9, bytes: vec![3] },
        ]);
        let saved = mods.city_saving();
        let keys: Vec<u32> = saved.iter().map(|r| r.key).collect();
        let mut unique = keys.clone();
        unique.dedup();
        assert_eq!(keys, unique, "sorted and without a repeat: {keys:?}");
        assert_eq!(keys.len(), 3);
        let record = |key| saved.iter().find(|r| r.key == key).unwrap().bytes.clone();
        assert_eq!(record(7), [1], "the first of two kept records stays");
        assert_eq!(record(9), [3]);
        assert!(Store::decode_record(&record(plain)).is_ok(), "the running mod's own record won");
    }

    /// Behaviour: a mod whose id hashes to the stamp's key cannot push the stamp out of a save: the stamp is
    /// written first and wins the key.
    #[test]
    fn a_mod_id_colliding_with_the_stamp_key_cannot_suppress_the_stamp() {
        const CLASH: &str = "pqebvfbaaa";
        assert_eq!(record_key(CLASH), compat_stamp_key());
        let clash_manifest = format!(
            "id = \"{CLASH}\"\nname = \"clash\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n"
        );
        let dir = tempfile::tempdir().unwrap();
        let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        for id in ["breaker", CLASH] {
            choices.set_enabled(ModId::new(id).unwrap(), true);
        }
        choices.set_trusted("breaker@1.2.3".to_owned(), true);
        choices.set_trusted(format!("{CLASH}@1.0.0"), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let clash_manifest: &'static str = Box::leak(clash_manifest.into_boxed_str());
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![
                Linked { locales: &[], manifest: BREAKER, entry },
                Linked { locales: &[], manifest: clash_manifest, entry },
            ],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        mods.city_opened(Vec::new());
        let saved = mods.city_saving();
        assert_eq!(stamp_of(&saved), [("breaker".to_owned(), "1.2.3".to_owned(), "Adds zones".to_owned())]);
    }
    /// Behaviour: a mod whose manifest says `breaks_original_saves = "beyond-original-size"` is stamped only into
    /// the saves of cities larger than the original game's, as one the game declares size-bound; the same mod with
    /// `true` stamps every size. Why: the manifest form replaces the engine's call, so the two must agree.
    #[test]
    fn a_beyond_original_size_manifest_stamps_only_large_cities() {
        let dir = tempfile::tempdir().unwrap();
        let mut mods = host(dir.path(), true, false);
        assert_eq!(stamp_of(&mods.city_saving_sized((128, 128))).len(), 1, "`true` stamps an original size");
        let breaker = mods.catalog.mods.iter_mut().find(|available| available.manifest.id.as_str() == "breaker");
        // The 1.1 form, as a 1.1 manifest parses it.
        breaker.expect("in the catalog").manifest.compatibility.only_beyond_original_size = true;
        for cells in [(64, 64), (256, 256)] {
            assert!(stamp_of(&mods.city_saving_sized(cells)).is_empty(), "{cells:?}");
        }
        for cells in [(257, 64), (64, 512)] {
            let stamp = stamp_of(&mods.city_saving_sized(cells));
            assert_eq!(stamp.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["breaker"], "{cells:?}");
        }
        assert_eq!(stamp_of(&mods.city_saving()).len(), 1, "an unknown size keeps the stamp");
        assert!(mods.stamps_only_beyond_original_size("breaker"));
    }
}
