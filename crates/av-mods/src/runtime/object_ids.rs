//! The host's saved identity of lots (and the buildings on them): an [`ObjectKey`] per live object. `saved` comes
//! from a counter that only grows within a city, so an id is never given twice; `generation` counts the objects made
//! at one anchor cell, so a guest can tell a rebuilt lot from the one that stood there. The live handles (`ObjRef`)
//! are per run and never saved: after a load, [`ObjectIds::rebind`] matches the live lots to the saved entries by
//! anchor and type.
//!
//! The table exists only in Avenue (the original game has no mods): it is allocated only while a mod listens to
//! objects, and saved (as the host record `avenue.object_ids`) only once it gave an id, so a vanilla save never
//! gains it.

use std::collections::BTreeMap;

use avenue_mod_api::{CellXZ, ObjRef, ObjectKey, Wire};

use super::attachments::RecordError;

/// The version of the encoded table.
const VERSION: u16 = 1;

/// A saved object no live object took after a load: its key, anchor and type.
pub type Gone = (ObjectKey, CellXZ, u32);

/// One saved object: its key and what it is matched by after a load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Saved {
    key: ObjectKey,
    type_id: u32,
}

/// The identities of a city's objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectIds {
    /// The key of each live object, by its live handle (this run only).
    by_live: BTreeMap<u64, ObjectKey>,
    /// The key of each live building, the key of its lot (this run only).
    aliases: BTreeMap<u64, ObjectKey>,
    /// The object standing at each anchor cell.
    by_anchor: BTreeMap<(i32, i32), Saved>,
    /// The next saved id; ids start at 1.
    next_saved: u64,
    /// How many objects were made at each anchor.
    gen_at: BTreeMap<(i32, i32), u32>,
}

impl Default for ObjectIds {
    fn default() -> Self {
        ObjectIds {
            by_live: BTreeMap::new(),
            aliases: BTreeMap::new(),
            by_anchor: BTreeMap::new(),
            next_saved: 1,
            gen_at: BTreeMap::new(),
        }
    }
}

impl ObjectIds {
    /// Whether no id was ever given: nothing to save.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.next_saved == 1
    }

    /// A new object `live` of `type_id` at `anchor`: a new saved id, the anchor's next generation. An object that
    /// already has a key keeps it.
    pub fn created(&mut self, live: ObjRef, anchor: CellXZ, type_id: u32) -> ObjectKey {
        if let Some(key) = self.get(live) {
            return key;
        }
        let at = (anchor.x, anchor.z);
        let generation = self.gen_at.entry(at).or_insert(0);
        *generation = generation.saturating_add(1);
        let key = ObjectKey { saved: self.next_saved, generation: *generation };
        self.next_saved += 1;
        self.by_live.insert(live.raw(), key);
        self.by_anchor.insert(at, Saved { key, type_id });
        key
    }

    /// The object `live` is gone: its key, never given again; `None` for an object with no key.
    pub fn removed(&mut self, live: ObjRef) -> Option<ObjectKey> {
        let key = self.by_live.remove(&live.raw())?;
        self.by_anchor.retain(|_, saved| saved.key != key);
        self.aliases.retain(|_, alias| *alias != key);
        Some(key)
    }

    /// Gives `live` (a building) the key of the lot it stands on, for this run; its removal is [`ObjectIds::unalias`].
    pub fn alias(&mut self, live: ObjRef, key: ObjectKey) {
        self.aliases.insert(live.raw(), key);
    }

    /// Forgets the alias of `live`, leaving the lot's key alone; the key it had.
    pub fn unalias(&mut self, live: ObjRef) -> Option<ObjectKey> {
        self.aliases.remove(&live.raw())
    }

    /// The key of the live object `live`.
    #[must_use]
    pub fn get(&self, live: ObjRef) -> Option<ObjectKey> {
        self.by_live.get(&live.raw()).or_else(|| self.aliases.get(&live.raw())).copied()
    }

    /// The type the live object `live` was given its key with; `None` for an object with no key.
    #[must_use]
    pub fn type_of(&self, live: ObjRef) -> Option<u32> {
        let key = self.by_live.get(&live.raw())?;
        self.by_anchor.values().find(|saved| saved.key == *key).map(|saved| saved.type_id)
    }

    /// The table as saved: the counter, the object at each anchor and the generations (no live handle).
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        VERSION.encode(&mut out);
        self.next_saved.encode(&mut out);
        u32::try_from(self.by_anchor.len()).unwrap_or(u32::MAX).encode(&mut out);
        for (&(x, z), saved) in &self.by_anchor {
            (x, z).encode(&mut out);
            (saved.key.saved, saved.key.generation, saved.type_id).encode(&mut out);
        }
        u32::try_from(self.gen_at.len()).unwrap_or(u32::MAX).encode(&mut out);
        for (&(x, z), &generation) in &self.gen_at {
            (x, z, generation).encode(&mut out);
        }
        out
    }

    /// A table read back from [`ObjectIds::encode`]'s bytes; no object is live until [`ObjectIds::rebind`].
    pub fn decode(bytes: &[u8]) -> Result<ObjectIds, RecordError> {
        let mut input = bytes;
        let version = u16::decode(&mut input)?;
        if version != VERSION {
            return Err(RecordError::Version(version));
        }
        let mut ids = ObjectIds { next_saved: u64::decode(&mut input)?, ..ObjectIds::default() };
        for _ in 0..u32::decode(&mut input)? {
            let (x, z) = <(i32, i32)>::decode(&mut input)?;
            let (saved, generation, type_id) = <(u64, u32, u32)>::decode(&mut input)?;
            ids.by_anchor.insert((x, z), Saved { key: ObjectKey { saved, generation }, type_id });
        }
        for _ in 0..u32::decode(&mut input)? {
            let (x, z, generation) = <(i32, i32, u32)>::decode(&mut input)?;
            ids.gen_at.insert((x, z), generation);
        }
        if !input.is_empty() {
            return Err(RecordError::Trailing);
        }
        Ok(ids)
    }

    /// After a load: each live `(handle, anchor, type)` takes the saved key of its anchor when the type matches,
    /// else a new key; every saved key no live object took is gone and forgotten. Gives (live with its key, in the
    /// order given; the keys gone with their anchor and type, in saved-id order).
    pub fn rebind(&mut self, live: &[(ObjRef, CellXZ, u32)]) -> (Vec<(ObjRef, ObjectKey)>, Vec<Gone>) {
        let mut unclaimed = std::mem::take(&mut self.by_anchor);
        self.by_live.clear();
        self.aliases.clear();
        let mut bound = Vec::with_capacity(live.len());
        let mut fresh = Vec::new();
        let mut gone = Vec::new();
        for &(object, anchor, type_id) in live {
            let at = (anchor.x, anchor.z);
            match unclaimed.remove(&at) {
                Some(saved) if saved.type_id == type_id => {
                    self.by_live.insert(object.raw(), saved.key);
                    self.by_anchor.insert(at, saved);
                    bound.push((object, saved.key));
                }
                other => {
                    // A different object stands there now: the saved one is gone.
                    gone.extend(other.map(|saved| (saved.key, anchor, saved.type_id)));
                    fresh.push(bound.len());
                    bound.push((object, ObjectKey::default()));
                }
            }
        }
        for at in fresh {
            let (object, _) = bound[at];
            let anchor = live[at].1;
            bound[at].1 = self.created(object, anchor, live[at].2);
        }
        gone.extend(unclaimed.into_iter().map(|((x, z), saved)| (saved.key, CellXZ { x, z }, saved.type_id)));
        gone.sort_by_key(|(key, ..)| key.saved);
        (bound, gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(x: i32, z: i32) -> CellXZ {
        CellXZ { x, z }
    }

    fn obj(raw: u64) -> ObjRef {
        ObjRef::from_raw(raw)
    }

    /// Behaviour: a lot made at (3,4) gets saved id 1, generation 1; once removed, the next lot at (3,4) gets saved
    /// id 2, generation 2; a removed object has no key and a second removal gives nothing.
    /// Why: a guest keys its state by the saved id; a reused id would hand a new station the old one's queue.
    #[test]
    fn object_ids_never_reuse_a_saved_id_and_bump_generation_at_an_anchor() {
        let mut ids = ObjectIds::default();
        assert!(ids.is_empty());
        let first = ids.created(obj(100), cell(3, 4), 0x1234);
        assert_eq!(first, ObjectKey { saved: 1, generation: 1 });
        assert_eq!(ids.created(obj(100), cell(3, 4), 0x1234), first, "an object keeps its key");
        assert_eq!(ids.get(obj(100)), Some(first));
        assert_eq!(ids.removed(obj(100)), Some(first));
        assert_eq!(ids.get(obj(100)), None);
        assert_eq!(ids.removed(obj(100)), None);
        let second = ids.created(obj(101), cell(3, 4), 0x1234);
        assert_eq!(second, ObjectKey { saved: 2, generation: 2 });
        let elsewhere = ids.created(obj(102), cell(9, 9), 0x1234);
        assert_eq!(elsewhere, ObjectKey { saved: 3, generation: 1 });
        assert!(!ids.is_empty());
        ids.alias(obj(200), second);
        assert_eq!(ids.get(obj(200)), Some(second), "a building has its lot's key");
        assert_eq!(ids.unalias(obj(200)), Some(second));
        assert_eq!(ids.get(obj(101)), Some(second), "the lot keeps it");
        ids.alias(obj(201), second);
        assert_eq!(ids.removed(obj(101)), Some(second));
        assert_eq!(ids.get(obj(201)), None, "the lot's removal takes its building's alias");
    }

    /// Behaviour: the table survives its bytes (with no live handle); rebinding with only one of the two lots
    /// restores that one's key and reports the other gone; a lot of another type at a saved anchor gets a new key
    /// and the saved one is gone; the counter and generations carry on after the load.
    /// Why: this is what keeps a guest's state across a save and drops ghosts of lots lost outside the game.
    #[test]
    fn object_ids_rebind_after_load_reports_gone() {
        let mut ids = ObjectIds::default();
        let a = ids.created(obj(1), cell(1, 1), 7);
        let b = ids.created(obj(2), cell(5, 5), 7);
        let c = ids.created(obj(3), cell(8, 8), 7);
        let bytes = ids.encode();
        let mut loaded = ObjectIds::decode(&bytes).expect("it decodes");
        assert_eq!(loaded.get(obj(1)), None, "live handles are not saved");
        let (restored, gone) = loaded.rebind(&[(obj(50), cell(1, 1), 7), (obj(52), cell(8, 8), 9)]);
        let fresh = ObjectKey { saved: 4, generation: 2 };
        assert_eq!(restored, [(obj(50), a), (obj(52), fresh)]);
        assert_eq!(gone, [(b, cell(5, 5), 7), (c, cell(8, 8), 7)]);
        assert_eq!(loaded.get(obj(50)), Some(a));
        assert_eq!(loaded.created(obj(60), cell(5, 5), 7), ObjectKey { saved: 5, generation: 2 });
        assert!(ObjectIds::decode(&[bytes.as_slice(), &[0]].concat()).is_err(), "trailing bytes");
        assert!(ObjectIds::decode(&[9, 0]).is_err(), "an unknown version");
        let reloaded = ObjectIds::decode(&loaded.encode()).expect("it decodes again");
        assert_eq!(reloaded.encode(), loaded.encode());
    }
}
