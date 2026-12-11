//! Persist-resource factory for exemplars (type `0x6534284a`). Its layout is the base
//! persist-resource factory, then the write mode (`write_mode`), the "names loaded" flag
//! (`names_loaded`), and an unordered set of u32 (`skipped_property_ids`, max load factor 1.0).
//! The settings INI path and the property-name map are thread-local statics: only the main
//! thread touches them.
//! The text branch of `serial_read` stops at the entry interpreter, which takes a variant and is
//! pending in `interpret_entry.rs`.
//! The base factory (reference counting and its critical section) is not covered here.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::{
    EngineString, IStream, OStream, Object, PersistDBSerialRecord, PersistResourceInterface, PersistResourceKey,
    PropertyHolderInterface, PropertyInterface, ResExemplarCohortInterface, ResExemplarInterface, ResPropertyInterface,
    VariantInterface,
};
use framework::ini::IniFile;
use framework::libcxx::UnorderedSet;

use crate::exemplar_reader::ExemplarReader;
use crate::interpret_entry::{interpret_entry_key, interpret_entry_u32, interpret_entry_variant};
use crate::property::{Property, ResProperty, VariantCom};
use crate::sc_res_exemplar::ResExemplar;
use crate::write_entry::{write_entry_key, write_entry_uint, write_entry_variant};
use framework::cast::*;

/// Class ID under which the library's COM director registers this factory.
pub const CLSID_SC_RES_EXEMPLAR_FACTORY: u32 = 0x453429b3;
/// Size of the factory object allocation.
pub const SIZEOF_SC_RES_EXEMPLAR_FACTORY: usize = 0x50;
/// The exemplar resource type (1697917002 decimal), checked by `create_instance`, `serial_read` and `serial_write`.
pub const EXEMPLAR_RESOURCE_TYPE: u32 = 0x6534_284a;
/// Name of the ini section that holds the property names (10 characters).
pub const SETTINGS_SECTION: &str = "Properties";

thread_local! {
    /// cSCResExemplarFactory::msSettingsIniFilePath (static EngineString).
    static SETTINGS_INI_FILE_PATH: RefCell<EngineString> = RefCell::new(EngineString::new());
    /// cSCResExemplarFactory::mSettingsMap (static `std::map<unsigned int, EngineString>`).
    static SETTINGS_MAP: RefCell<BTreeMap<u32, EngineString>> = const { RefCell::new(BTreeMap::new()) };
}

/// Sets `msSettingsIniFilePath` (the original's static is assigned by its owner, outside this sheet).
pub fn set_settings_ini_file_path(path: &EngineString) {
    SETTINGS_INI_FILE_PATH.with(|p| p.borrow_mut().copy_from(path));
}

// Same as the private copy in `interpret_entry.rs`; av_lib has no shared copy.
// Base 16 for a leading `0x`/`0X` or any byte of the bit table (A-F, a-f) before the first byte that is neither a digit nor in it; else base 10; then `strtoul` with a 64-bit result on every host.
fn convert_to_uint_ptr(s: &[u8]) -> u64 {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    let b = &s[..n];
    let mut base = 10;
    if b.first() == Some(&b'0') && b.get(1).map(|c| c | 0x20) == Some(b'x') {
        base = 16;
    } else {
        for &c in b {
            let v = c.wrapping_add(191);
            if v <= 37 && (270_582_939_711u64 >> (v & 63)) & 1 != 0 {
                base = 16;
                break;
            }
            if c.wrapping_sub(48) > 9 {
                break;
            }
        }
    }
    av_core::cstr::strtoul(b, base).0
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// The quote strip `ParseDelimitedText` applies to every token: a token starting with `"` whose
/// last byte is `"` loses its last byte, then (if anything is left) its first.
fn strip_quotes(t: &mut Vec<u8>) {
    if t.first() == Some(&b'"') && t.last() == Some(&b'"') {
        t.pop();
        if !t.is_empty() {
            t.remove(0);
        }
    }
}

// Same algorithm as av_win's `rz_parse_delimited_text`; av_lib does not depend on av_win.
// At most `max` tokens; leading blanks skipped; a delimiter inside an odd number of `"` does not split; tokens lose surrounding quotes; tokens ended by a delimiter lose trailing blanks (except with a space delimiter) and the blanks after the delimiter are skipped; the last token is taken as is.
fn parse_delimited_text(text: &[u8], delim: u8, max: u32) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut p = 0;
    while p < text.len() && is_blank(text[p]) {
        p += 1;
    }
    if p == text.len() {
        return out;
    }
    let s = &text[p..];
    let len = s.len();
    let mut count = 0u32;
    let mut start = 0usize;
    let mut i = 0usize;
    let mut room = max != 0;
    if len != 0 && max != 0 {
        let mut quotes = 0u32;
        loop {
            let c = s[i];
            let is_delim = if delim == b' ' { is_blank(c) } else { c == delim };
            if is_delim {
                if quotes & 1 == 0 {
                    let mut t = s[start..i].to_vec();
                    if delim != b' ' {
                        while t.last().is_some_and(|&b| is_blank(b)) {
                            t.pop();
                        }
                    }
                    strip_quotes(&mut t);
                    out.push(t);
                    start = i + 1;
                    while start < len && is_blank(s[start]) {
                        i = start;
                        start += 1;
                    }
                    count += 1;
                    quotes = 0;
                }
            } else {
                quotes += u32::from(c == b'"');
            }
            i += 1;
            room = count < max;
            if i >= len || !room {
                break;
            }
        }
    }
    if room && i > start {
        let mut t = s[start..i].to_vec();
        strip_quotes(&mut t);
        out.push(t);
    }
    out
}

/// cSCResExemplarFactory (sizeof 0x50). Not repr(C): offsets are comments.
pub struct ResExemplarFactory {
    /// Nonzero writes the text exemplar, zero the binary one (`serial_write`).
    pub write_mode: bool,
    /// The settings INI was enumerated into the property-name map (`get_property_readable_name`).
    pub names_loaded: bool,
    /// An unordered set of u32: the property IDs that `serial_read` skips (only `find` is used).
    pub skipped_property_ids: UnorderedSet<u32>,
}

impl Default for ResExemplarFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl ResExemplarFactory {
    /// Starts from the base factory, sets the write mode on (names not loaded), and creates an empty
    /// set with `max_load_factor` 1.0 (bit pattern 1065353216).
    pub fn new() -> Self {
        Self { write_mode: true, names_loaded: false, skipped_property_ids: UnorderedSet::new() }
    }

    /// Stores the flag as the write mode.
    pub fn set_write_mode(&mut self, text: bool) {
        self.write_mode = text;
    }

    /// Parses the key as a number (low 32 bits); ID 0 is ignored. Otherwise (id, value) is inserted into the property-name map only if the ID is not already present (first insert wins). The context is unused.
    pub fn property_name_enumeration_function(key: &EngineString, value: &EngineString, _context: *mut c_void) {
        let id = convert_to_uint_ptr(key.as_str().as_bytes()).trunc::<u32>();
        if id == 0 {
            return;
        }
        SETTINGS_MAP.with(|m| {
            m.borrow_mut().entry(id).or_insert_with(|| {
                let mut s = EngineString::new();
                s.copy_from(value);
                s
            });
        });
    }

    /// On the first call with a non-empty settings INI path, opens that file and loads the
    /// `Properties` section into the property-name map, then sets the loaded flag (`names_loaded`)
    /// (an empty path leaves it clear).
    /// Then looks up the exact ID (a greater key is a miss); its value is split at `,` into at most 6
    /// tokens. With 5 or more, `name` gets the fifth token (index 4) and the result is true.
    /// Otherwise returns false and leaves `name` untouched.
    /// The INI reader keeps a section as a sorted map (a repeated key keeps its last value), not in
    /// file order. Because the map is keyed by numeric ID with the first insert kept, it differs only
    /// when two different key strings give the same ID (e.g. `0x20` and `32`) or a key repeats.
    pub fn get_property_readable_name(&mut self, id: u32, name: &mut EngineString) -> bool {
        if !self.names_loaded {
            let path = SETTINGS_INI_FILE_PATH.with(|p| p.borrow().as_str().to_owned());
            if !path.is_empty() {
                // A file that does not open enumerates nothing (IniFile reads it in its ctor).
                let ini = IniFile::from_file(&path).unwrap_or_else(|_| IniFile::new());
                if let Some(entries) = ini.section_entries(SETTINGS_SECTION) {
                    for (k, v) in entries {
                        Self::property_name_enumeration_function(
                            &EngineString::from_str(k),
                            &EngineString::from_str(v),
                            std::ptr::from_mut::<Self>(self).cast::<c_void>(),
                        );
                    }
                }
                self.names_loaded = true;
            }
        }
        let value = SETTINGS_MAP.with(|m| m.borrow().get(&id).map(|v| v.as_str().as_bytes().to_vec()));
        let Some(value) = value else { return false };
        let tokens = parse_delimited_text(&value, b',', 6);
        if tokens.len() < 5 {
            return false;
        }
        name.copy_from(&EngineString::from_str(&String::from_utf8_lossy(&tokens[4])));
        true
    }

    /// For the exemplar type, creates a new exemplar and queries it for `iid`; a failed query drops the new exemplar.
    /// Any other type, or a failed query, returns `None`. The reference taken by the successful query belongs to the caller (the `Some`).
    pub fn create_instance(&self, type_id: u32, iid: u32) -> Option<Rc<ResExemplar>> {
        if type_id == EXEMPLAR_RESOURCE_TYPE {
            let ex = ResExemplar::new();
            if std::rc::Rc::clone(&ex).by_id(iid).is_some() {
                return Some(ex);
            }
        }
        None
    }

    /// Reads an exemplar from a persist record. The resource's type must be 0x6534284a. The header
    /// is read with a one-byte field read (result ignored):
    /// - `EQZB`: gets the parent cohort key with a resource key read; a nonzero key is resolved via
    ///   `rm_get` for the cohort type, and its result replaces the read's. Sets the cohort (or null,
    ///   false), releases it, removes all properties (false). A false ends it. The count (a 32-bit read)
    ///   reserves space in the property list (`reserve`). Then for each property it reads the ID (a
    ///   32-bit read) and the kind (a one-byte read): kind 0 reads a variant into a new property; kind 1
    ///   reads a resource key into a new resource property whose resource comes from `rm_get` for the
    ///   persist resource type (a miss fails the whole read); any other kind fails. IDs in
    ///   `skipped_property_ids` are read and skipped.
    /// - `EQZT`: skips two more bytes, then reads the rest with a text reader: the parent cohort (as
    ///   above, but the cohort is only set when one is found), removes all properties (false), then reads
    ///   `PropCount` and that many entry-interpreter results (taking an id and a variant) into one variant
    ///   copied into new properties. An ID in `skipped_property_ids` stops the loop (still true).
    /// - Otherwise false.
    ///   On success: generates the cached map with no argument, then compacts the properties.
    pub fn serial_read(&self, resource: &ResExemplar, record: &dyn PersistDBSerialRecord) -> bool {
        if resource.key.get().type_id != EXEMPLAR_RESOURCE_TYPE {
            return false;
        }
        let mut header = [0u8; 8];
        let mut key = ZERO_KEY;
        record.get_field_uint8(&mut header, 8);
        let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);

        let ok = if magic == HEADER_MAGIC_BINARY {
            let mut found = record.get_field_res_key(&mut key);
            let mut cohort: Option<Rc<dyn ResExemplarCohortInterface>> = None;
            if !key_is_zero(&key) {
                cohort = rm_get::<dyn ResExemplarCohortInterface>(&key);
                found = cohort.is_some();
            }
            ResExemplarInterface::set_cohort(resource, cohort.as_ref(), false);
            if let Some(c) = cohort {
                // The GetResource reference (Release, slot 2): the Rc's drop.
                drop(c);
            }
            PropertyHolderInterface::remove_all_properties(resource, false);
            if !found {
                return false;
            }
            let mut count = 0u32;
            let mut ok_ = record.get_field_uint32(&mut count);
            if ok_ {
                // Every stored property takes at least an ID and a kind byte (5 bytes): a larger
                // count cannot be satisfied by the rest of the record.
                let remaining = record.get_size().saturating_sub(record.get_position());
                if u64::from(count) > u64::from(remaining) / 5 {
                    return false;
                }
                reserve(resource, count);
            }
            if count != 0 && ok_ {
                // l208: the ID slot, reused across the iterations.
                let mut id = 0u32;
                loop {
                    let mut kind = 0u8;
                    ok_ = if record.get_field_uint32(&mut id) { record.get_field_uint8_ref(&mut kind) } else { false };
                    let read_ok = ok_;
                    match kind {
                        1 if read_ok && {
                            ok_ = record.get_field_res_key(&mut key);
                            ok_
                        } =>
                        {
                            if self.skipped_property_ids.contains(&id) {
                                ok_ = true;
                            } else {
                                let rp = ResProperty::new().into_rc();
                                framework::refcount::add_ref(&*rp);
                                ResPropertyInterface::set_property_id(&*rp, id);
                                rp.set_property_key(&key);
                                let res = rm_get::<dyn PersistResourceInterface>(&key);
                                ok_ = res.is_some();
                                if let Some(res) = res.as_ref() {
                                    ResPropertyInterface::set_property_value(&*rp, Some(res));
                                    let p: Rc<dyn PropertyInterface> = ResPropertyAsProperty::new(rp.clone());
                                    PropertyHolderInterface::add_property(resource, Some(&p), false);
                                }
                                drop(res);
                                framework::refcount::release(&*rp);
                            }
                        }
                        0 => {
                            let mut v: Option<Rc<dyn VariantInterface>> = None;
                            if read_ok {
                                ok_ = record.get_field_variant(&mut v);
                            }
                            if ok_ && !self.skipped_property_ids.contains(&id) {
                                let p = Property::new(0).into_rc();
                                framework::refcount::add_ref(&*p);
                                p.set_property_id(id);
                                let var = v.as_ref().expect("GetFieldVariant returned true without a variant");
                                p.set_property_value(&**var);
                                let pd: Rc<dyn PropertyInterface> = p.clone();
                                PropertyHolderInterface::add_property(resource, Some(&pd), false);
                                framework::refcount::release(&*p);
                            }
                            // The variant's Release: the drop of `v`.
                        }
                        _ => ok_ = false,
                    }
                    count -= 1;
                    if count == 0 || !ok_ {
                        break;
                    }
                }
            }
            ok_
        } else if magic == HEADER_MAGIC_TEXT {
            record.get_field_uint8(&mut header[..2], 2);
            let mut reader = ExemplarReader::new(record);
            let mut ok_ = interpret_entry_key(&mut reader, &EngineString::from_str(ENTRY_PARENT_COHORT), &mut key);
            if ok_ {
                if !key_is_zero(&key) {
                    let cohort = rm_get::<dyn ResExemplarCohortInterface>(&key);
                    ok_ = cohort.is_some();
                    if let Some(c) = cohort {
                        ResExemplarInterface::set_cohort(resource, Some(&c), false);
                    }
                }
                if ok_ {
                    PropertyHolderInterface::remove_all_properties(resource, false);
                    let mut count = 0u32;
                    ok_ = interpret_entry_u32(&mut reader, &EngineString::from_str(ENTRY_PROP_COUNT), &mut count);
                    if ok_ {
                        reserve(resource, count);
                        let var: Rc<dyn VariantInterface> = VariantCom::new().into_rc();
                        framework::refcount::add_ref(&*var);
                        let mut i = 0u32;
                        while i < count {
                            let mut id = 0u32;
                            ok_ = interpret_entry_variant(&mut reader, &mut id, &*var);
                            if !ok_ || self.skipped_property_ids.contains(&id) {
                                break;
                            }
                            let p = Property::new(0).into_rc();
                            framework::refcount::add_ref(&*p);
                            p.set_property_id(id);
                            p.set_property_value(&*var);
                            let pd: Rc<dyn PropertyInterface> = p.clone();
                            PropertyHolderInterface::add_property(resource, Some(&pd), false);
                            framework::refcount::release(&*p);
                            i += 1;
                        }
                        framework::refcount::release(&*var);
                    }
                }
            }
            ok_
        } else {
            return false;
        };
        if !ok {
            return false;
        }
        resource.generate_cached_map(None);
        resource.compact();
        true
    }

    /// Writes an exemplar to a persist record. The resource's type must be 0x6534284a. The cohort key
    /// is taken from the cohort's key, and is zero without a cohort.
    /// - Binary: writes the 8-byte binary header (false ends it), the cohort key as a resource key, and
    ///   the own property count. Each own property writes its ID; a resource property then writes 1 and
    ///   its resource key, any other property writes 0 and its variant value. The first false ends it and
    ///   is the result.
    /// - Text: writes the 10-byte text header, the `ParentCohort` entry (the key), `PropCount` (the
    ///   count), and per property an entry (id, name, value), with the name from
    ///   `get_property_readable_name` or `unknown`. The entry writes' results are ignored: the result is
    ///   true once the header is written.
    ///   Unlike the original game, the entry writer builds its text in a `persist::SerialRecord`, and each
    ///   entry's bytes go to the record in one call with the byte length rather than one call per piece.
    ///   The bytes are the same.
    pub fn serial_write(&mut self, resource: &ResExemplar, record: &dyn PersistDBSerialRecord) -> bool {
        if resource.key.get().type_id != EXEMPLAR_RESOURCE_TYPE {
            return false;
        }
        let mut key = ZERO_KEY;
        let props: Vec<Rc<dyn PropertyInterface>> =
            resource.holder.properties().iter().map(|d| d.property.clone()).collect();
        if !self.write_mode {
            if !record.set_field_uint8_array(&HEADER_BINARY) {
                return false;
            }
            if let Some(c) = ResExemplarInterface::get_cohort(resource) {
                c.get_key(&mut key);
            }
            if !record.set_field_res_key(&key) {
                return false;
            }
            let count = props.len().trunc::<u32>();
            let mut ok = record.set_field_uint32(count);
            if !ok || count == 0 {
                return ok;
            }
            for p in &props {
                let mut step = record.set_field_uint32(p.get_property_id());
                match framework::concrete_slot::role_of::<dyn ResPropertyInterface, _>(p) {
                    None => {
                        if step {
                            step = record.set_field_uint8(0);
                        }
                        ok = step && record.set_field_variant(&*p.get_property_value_mut());
                    }
                    Some(rp) => {
                        if step {
                            step = record.set_field_uint8(1);
                        }
                        ok = step && record.set_field_res_key(&rp.get_property_key());
                        // Release of the interface lookup: the drop of `rp`.
                    }
                }
                if !ok {
                    break;
                }
            }
            return ok;
        }
        if !record.set_field_uint8_array(&HEADER_TEXT) {
            return false;
        }
        if let Some(c) = ResExemplarInterface::get_cohort(resource) {
            c.get_key(&mut key);
        }
        forward(record, |r| write_entry_key(r, &EngineString::from_str(ENTRY_PARENT_COHORT), &key));
        let count = props.len().trunc::<u32>();
        forward(record, |r| write_entry_uint(r, &EngineString::from_str(ENTRY_PROP_COUNT), count));
        for p in &props {
            let mut name = EngineString::new();
            if !self.get_property_readable_name(p.get_property_id(), &mut name) {
                // l144: length byte 14 (7 chars), 0x6e6b6e75 "unkn", 0x776f "ow", 0x6e "n".
                name = EngineString::from_str("unknown");
            }
            let id = p.get_property_id();
            let value = p.get_property_value_mut();
            forward(record, |r| write_entry_variant(r, id, &name, &*value));
        }
        true
    }
}

/// The 12 zero bytes of the stack keys (`l120`/`l112` zeroed before use).
const ZERO_KEY: PersistResourceKey = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
/// `SerialRead`'s `cmpl $0x425a5145` ("EQZB").
const HEADER_MAGIC_BINARY: u32 = 0x425a_5145;
/// `SerialRead`'s `cmpl $0x545a5145` ("EQZT").
const HEADER_MAGIC_TEXT: u32 = 0x545a_5145;
/// Binary header written by `serial_write` (8 bytes).
pub const HEADER_BINARY: [u8; 8] = *b"EQZB1###";
/// Text header written by `serial_write` (10 bytes).
pub const HEADER_TEXT: [u8; 10] = *b"EQZT1###\r\n";
/// The stack EngineString of SerialRead/SerialWrite: 24 = 12 chars, "Pare" "ntCo" "hort".
const ENTRY_PARENT_COHORT: &str = "ParentCohort";
/// 18 = 9 chars, "Prop" "Coun" "t".
const ENTRY_PROP_COUNT: &str = "PropCount";

/// `(f8 | (f0 | f4)) != 0` of `SerialRead`, negated.
fn key_is_zero(k: &PersistResourceKey) -> bool {
    (k.type_id | k.group_id | k.instance_id) == 0
}

/// Reserves room for `n` property entries in the exemplar's property list.
fn reserve(resource: &ResExemplar, n: u32) {
    let mut v = resource.holder.properties_mut();
    let len = v.len();
    // The count comes from the file: reserve a bounded amount, the list grows as needed.
    let n = (n as usize).min(4096);
    if n > len {
        v.reserve(n - len);
    }
}

/// Gets the resource for `key` as `T` from the resource manager; `None` when it returns false.
fn rm_get<T: framework::object::InterfaceId + ?Sized>(key: &PersistResourceKey) -> Option<Rc<T>> {
    av_iface::sl::get_resource::<T>(key)
}

/// An entry written by av_lib (`persist::SerialRecord`) is handed to the real record as the raw
/// bytes it built, in one call with the buffer and its length. The result is ignored, as in the
/// original.
fn forward(record: &dyn PersistDBSerialRecord, f: impl FnOnce(&mut persist::SerialRecord)) {
    let mut w = persist::SerialRecord::new_writer();
    f(&mut w);
    let bytes = w.into_data();
    record.set_field_uint8_array(&bytes);
}

/// The concrete `SCResExemplar` view of the resource, handed to `serial_write`/`serial_read` as a cast of the persist-resource pointer.
/// The framework defines no IID for this view, so this ID is local to the port: a plain cast has no interface lookup. The `SCResExemplar` `com_class!` lists it as `struct SCResExemplar`.
pub const IID_CSC_RES_EXEMPLAR_CLASS: u32 = 0x4353_5245;

impl framework::object::InterfaceId for ResExemplar {
    const IID: u32 = IID_CSC_RES_EXEMPLAR_CLASS;
}
framework::role_slot!(ResExemplar);

/// The `ISCProperty` view of an `SCResProperty`: the view that `serial_read` passes to `AddProperty`.
/// `SCResProperty` answers only `ISCResProperty`, so this view carries its own interface table,
/// forwarding methods to `SCResProperty` and the base property's methods.
pub struct ResPropertyAsProperty {
    res: Rc<ResProperty>,
}

impl ResPropertyAsProperty {
    pub fn new(res: Rc<ResProperty>) -> Rc<Self> {
        let view = Rc::new(Self { res });
        framework::concrete_slot::publish_role(&(view.clone() as Rc<dyn PropertyInterface>));
        framework::concrete_slot::publish_role_as(&view, &(view.res.clone() as Rc<dyn ResPropertyInterface>));
        view
    }

    /// The cSCResProperty this view is part of.
    pub fn res_property(&self) -> &Rc<ResProperty> {
        &self.res
    }
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for ResPropertyAsProperty {
    // The interface lookup forwards to SCResProperty: ISCProperty returns this view, ISCResProperty
    // returns the SCResProperty, and other IIDs get SCResProperty's own answer.
    framework::interfaces! { ResPropertyAsProperty {
        dyn PropertyInterface,
        dyn ResPropertyInterface => |o| o.res.clone() as Rc<dyn ResPropertyInterface>,
        _ => |o| std::rc::Rc::clone(&o.res) as framework::DynObj,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // `AddRef` forwards to the SCResProperty's reference count.
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.res),
            // `Release` forwards to the SCResProperty's reference count.
            framework::refcount::Op::Release => framework::refcount::release(&*self.res),
            framework::refcount::Op::Get => framework::refcount::get(&*self.res),
        }
    }
}

impl PropertyInterface for ResPropertyAsProperty {
    fn get_property_id(&self) -> u32 {
        ResPropertyInterface::get_property_id(&*self.res)
    }
    fn set_property_id(&self, property_id: u32) {
        ResPropertyInterface::set_property_id(&*self.res, property_id);
    }
    /// Returns the base property's value (the variant).
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.res.property.get_property_value()
    }
    /// Returns the value through `SCResProperty`'s getter.
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        ResPropertyInterface::get_property_value(&*self.res)
    }
    /// Forwards the value update to `SCResProperty`'s `SetPropertyValue`.
    fn set_property_value(&self, variant_value: &dyn VariantInterface) -> bool {
        self.res.set_property_value_variant(variant_value)
    }
    framework::delegate! { to self.res.property;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
    }
}

/// Drops the set, then the base factory. Both happen through the fields' own `Drop`, so nothing else is needed.
impl Drop for ResExemplarFactory {
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_convert_to_uint {
    /// Behaviour: an exemplar number above 32 bits keeps its low 32 bits.
    /// Why: the original's `strtoul` returns 64 bits and the caller stores the low 32. A host
    /// `strtoul` with a 32-bit `long` (Windows) stops at 0xFFFFFFFF.
    #[test]
    fn a_number_above_32_bits_keeps_its_low_bits() {
        assert_eq!(super::convert_to_uint_ptr(b"0x100000001"), 0x1_0000_0001);
        assert_eq!(super::convert_to_uint_ptr(b"4294967298\0ff"), 0x1_0000_0002);
    }
}
