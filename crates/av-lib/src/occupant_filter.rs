//! The occupant filters of this module: the default, network, occupant-group, occupant-type, string-specification, view-level and realistic filters, all built on one common base filter.
//! The city, lot manager and occupant manager handles come from `av_iface::sl`.
//! The `Rc` owns the memory, so releasing the last reference returns 0 without a separate destructor.
//! A bool is read into a byte initialised to 0, so a failed read without writing leaves it false.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;
use framework::libcxx::UnorderedSet;

/// interface answers for `Serializable`, Object and `OccupantFilterInterface`, and every subclass keeps these.
/// The reference count has no other effect, so the `Rc` serves as the count. The class is not counted.
/// One shared COM shell serves the base filter for all crates: subclasses use `occupant_filter_com!(T, base)` rather than their own copy.
#[macro_export]
macro_rules! occupant_filter_com {
    ($t:ident) => {
        $crate::occupant_filter_com!($t {});
    };
    // `{ extra arms }`: faces the class adds after OccupantFilter's (a port-only concrete one).
    ($t:ident { $($extra:tt)* }) => {
        impl av_iface::Object for $t {
            framework::interfaces! { $t {
                dyn av_iface::Serializable,
                dyn av_iface::Object,
                dyn av_iface::OccupantFilterInterface,
                $($extra)*
            } }
        }

        impl $t {
            /// The filter as a COM object: in its `Rc`, which interface lookup hands out.
            pub fn into_rc(self) -> std::rc::Rc<Self> {
                let rc = std::rc::Rc::new(self);
                rc.me.set(&rc);
                rc
            }
        }
    };
    // As the `{ extra arms }` form, and `into_rc` also records the object in its `concrete_slot!`
    // so the type can be found again from a `dyn OccupantFilterInterface` handle.
    ($t:ident { $($extra:tt)* }, concrete) => {
        impl av_iface::Object for $t {
            framework::interfaces! { $t {
                dyn av_iface::Serializable,
                dyn av_iface::Object,
                dyn av_iface::OccupantFilterInterface,
                $($extra)*,
            } }
        }

        impl $t {
            /// The filter as a COM object: in its `Rc`, which interface lookup hands out.
            pub fn into_rc(self) -> std::rc::Rc<Self> {
                let rc = std::rc::Rc::new(self);
                rc.me.set(&rc);
                Self::publish_concrete(&rc);
                rc
            }
        }
    };
    // A subclass that keeps the base in `self.base` and does not override write, read or get_gzclsid uses the same interfaces, and its serializable interface is the base's.
    ($t:ident, base) => {
        impl av_iface::Object for $t {
            framework::interfaces! { $t {
                dyn av_iface::Serializable,
                dyn av_iface::Object,
                dyn av_iface::OccupantFilterInterface,
            } }
        }
        impl av_iface::Serializable for $t {
            /// Writes the filter to the output stream.
            fn write(&self, s: &dyn av_iface::OStream) -> bool {
                av_iface::Serializable::write(&self.base, s)
            }
            /// Reads the filter from the input stream.
            fn read(&self, s: &dyn av_iface::IStream) -> bool {
                av_iface::Serializable::read(&self.base, s)
            }
            /// Returns the class ID of the base filter.
            fn get_gzclsid(&self) -> u32 {
                av_iface::Serializable::get_gzclsid(&self.base)
            }
        }
    };
    // `base` plus `into_rc`, the way to build the filter's `Rc` (the original's `*ppv = this`).
    ($t:ident, base, into_rc) => {
        $crate::occupant_filter_com!($t, base);
        impl $t {
            /// The filter as a COM object: in its `Rc`, which interface lookup hands out.
            pub fn into_rc(self) -> std::rc::Rc<Self> {
                std::rc::Rc::new(self)
            }
        }
    };
    // `base, into_rc` for a struct that still keeps `me: ComSelf<Self>` ([`ComSelf`]): `into_rc`
    // points it back at the `Rc` (the faces do not read it).
    ($t:ident, base, into_rc me) => {
        $crate::occupant_filter_com!($t, base);
        impl $t {
            /// The filter in its `Rc` with `me` pointing back at it.
            pub fn into_rc(self) -> std::rc::Rc<Self> {
                let rc = std::rc::Rc::new(self);
                rc.me.set(&rc);
                rc
            }
        }
    };
    // The subclasses with no Serializable body (av_networks' network placement filters,
    // av_automata's): Object and OccupantFilterInterface only.
    ($t:ident, unknown) => {
        impl av_iface::Object for $t {
            framework::interfaces! { $t {
                dyn av_iface::Object,
                dyn av_iface::OccupantFilterInterface,
            } }
        }
    };
}

/// The `this` a filter's the interface lookup hands out: a weak link to the filter's own `Rc`, set by
/// `into_rc` (the original's `*ppv = this`).
pub struct ComSelf<T>(std::cell::OnceCell<std::rc::Weak<T>>);

impl<T> Default for ComSelf<T> {
    fn default() -> Self {
        ComSelf(std::cell::OnceCell::new())
    }
}

impl<T> ComSelf<T> {
    /// Links the object to its own `Rc`.
    pub fn set(&self, rc: &Rc<T>) {
        let _ = self.0.set(Rc::downgrade(rc));
    }
    /// The object's `Rc` (None before `set`).
    pub fn get(&self) -> Option<Rc<T>> {
        self.0.get().and_then(std::rc::Weak::upgrade)
    }
    /// The same as [`ComSelf::get`], under the name `interfaces!` arms call on `me`.
    pub fn upgrade(&self) -> Option<Rc<T>> {
        self.get()
    }
}

/// Interface ID of the network occupant interface, which the network filter queries. The old name is kept for callers in other crates.
pub const IID_C_NETWORK_OCCUPANT: u32 = IID_NETWORK_OCCUPANT;
/// Second interface ID the default filter queries, after the underground occupant interface: the class ID of the underground connection occupant (-1978429052), which that object answers its query with.
pub const CLSID_UNDERGROUND_CONNECTION_OCCUPANT: u32 = 0x8a13_9184;

/// Occupant groups the default filter excludes: 16919, 16904 and 16925.
const DEFAULT_EXCLUDED_GROUPS: [u32; 3] = [0x4217, 0x4208, 0x421d];
/// Property IDs that cause a property holder to be rejected (1230055945, -1978273347, -895199632).
const PROP_EXCLUDED_1: u32 = 0x49512a09;
const PROP_EXCLUDED_2: u32 = 0x8a15f1bd;
const PROP_EXCLUDED_BOOL: u32 = 0xcaa45670;
/// Occupant group the realistic filter tests when its flag is false: 20481.
const REALISTIC_GROUP: u32 = 0x5001;
/// Occupant types the realistic filter checks: the lot base texture type (1233087901) and the prop type (-1474067938).
const TYPE_LOT_BASE_TEXTURE: u32 = 0x497f6d9d;
const TYPE_PROP: u32 = 0xa823821e;

/// Reads the boolean value of property `id` from `holder` into `out`.
fn get_property_value_bool(holder: &Rc<dyn PropertyHolderInterface>, id: u32, out: &mut bool) -> bool {
    crate::property::PropertyHelp::get_property_value_bool(&**holder, id, out)
}

// Bools are stored as one byte: written as 1 or 0, and read back as true when the byte is non-zero.
fn write_bool(s: &dyn OStream, b: bool) {
    s.set_uint8(u8::from(b));
}
fn read_bool(s: &dyn IStream, b: &Cell<bool>) {
    let mut v = 0u8;
    s.get_uint8(&mut v);
    b.set(v != 0);
}

/// The occupant the original dereferences without a null check.
fn occ_ref(o: Option<&Rc<dyn OccupantInterface>>) -> &Rc<dyn OccupantInterface> {
    o.expect("null cISC4Occupant* (the original crashes)")
}

/// Base check for an occupant: includes it when the filter's type check accepts the occupant's type. Dispatches virtually to the filter's own type check.
fn base_is_occupant_included(f: &dyn OccupantFilterInterface, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
    f.is_occupant_type_included(occ_ref(o).get_type())
}

/// Writes the base version (3) and reports success when the stream has no error.
fn base_write(s: &dyn OStream) -> bool {
    s.set_uint16(3);
    !s.get_error()
}

/// Reads the base version and checks it is 3. Reports success only when the stream has no error.
fn base_read(s: &dyn IStream) -> bool {
    let mut v = 0u16;
    s.get_uint16(&mut v);
    if v != 3 {
        return false;
    }
    !s.get_error()
}

/// Writes the two version words every subclass writes: 3 for the base, then 3 for the subclass.
fn write_versions(s: &dyn OStream) {
    s.set_uint16(3);
    s.set_uint16(3);
}

/// The two version words every subclass reads: None when the first is not 3, else the second
/// (each subclass treats it differently).
fn read_versions(s: &dyn IStream) -> Option<u16> {
    let mut v = 0u16;
    s.get_uint16(&mut v);
    if v != 3 {
        return None;
    }
    let mut w = 0u16;
    s.get_uint16(&mut w);
    Some(w)
}

// ---------------------------------------------------------------------------------------------
// OccupantFilter

/// OccupantFilter (sizeof 0x18).
#[derive(Default)]
pub struct OccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
}

impl OccupantFilter {
    /// Creates a new base filter with a zero reference count.
    pub fn new() -> Self {
        Self { me: crate::occupant_filter::ComSelf::default() }
    }
}

// Nothing to clean up; the filter has no custom Drop.

occupant_filter_com!(OccupantFilter);

impl OccupantFilterInterface for OccupantFilter {
    /// Returns whether the occupant is included, based on its type.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        base_is_occupant_included(self, occupant)
    }
    /// Base type check: accepts every type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Base property check: accepts every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for OccupantFilter {
    /// Writes the filter to the output stream.
    fn write(&self, output_stream: &dyn OStream) -> bool {
        base_write(output_stream)
    }
    /// Reads the filter from the input stream.
    fn read(&self, input_stream: &dyn IStream) -> bool {
        base_read(input_stream)
    }
    framework::gzclsid! {
        /// Returns the class ID of the base filter, `0xa9c74dc9`.
        return 0xa9c74dc9
    }
}

// ---------------------------------------------------------------------------------------------
// DefaultOccupantFilter

/// DefaultOccupantFilter (sizeof 0x18). Its constructor is inlined at the callers.
#[derive(Default)]
pub struct DefaultOccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
}

// Nothing to clean up beyond the default drop.

/// Default inclusion check. `f` is the filter itself. The last step is the filter's property-holder check, applied to the occupant's property-holder view.
fn default_is_occupant_included(f: &dyn OccupantFilterInterface, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
    let occ = occ_ref(o);
    let mut included = true;
    // An underground piece or the surface connection of one is excluded.
    if occ.as_underground_occupant().is_some() {
        included = false;
    }
    if occ.underground_piece_kind().is_some_and(av_iface::UndergroundPieceKind::is_connection) {
        included = false;
    }
    for g in DEFAULT_EXCLUDED_GROUPS {
        if occ.is_occupant_group(g) {
            return false;
        }
    }
    if !included {
        return false;
    }
    let holder = occ.as_property_holder();
    f.is_property_holder_included(holder.as_ref())
}

/// Default property-holder check: rejects holders that carry one of the excluded properties.
fn default_is_property_holder_included(h: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
    let h = h.expect("null cISCPropertyHolder* (the original crashes)");
    if h.has_property(PROP_EXCLUDED_1) {
        return false;
    }
    if h.has_property(PROP_EXCLUDED_2) {
        return false;
    }
    let mut b = false;
    get_property_value_bool(h, PROP_EXCLUDED_BOOL, &mut b);
    !b
}

/// Reads the default filter's data. Both version words must be 3.
fn default_read(s: &dyn IStream) -> bool {
    match read_versions(s) {
        Some(3) => !s.get_error(),
        _ => false,
    }
}

/// Writes the default filter's data to the output stream.
fn default_write(s: &dyn OStream) -> bool {
    write_versions(s);
    !s.get_error()
}

occupant_filter_com!(DefaultOccupantFilter);

impl OccupantFilterInterface for DefaultOccupantFilter {
    /// Returns whether the occupant is included under the default rules.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        default_is_occupant_included(self, occupant)
    }
    /// Base type check: accepts every type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Default property-holder check: rejects holders that carry one of the excluded properties.
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        default_is_property_holder_included(holder)
    }
}

impl Serializable for DefaultOccupantFilter {
    /// Writes the default filter to the output stream.
    fn write(&self, output_stream: &dyn OStream) -> bool {
        default_write(output_stream)
    }
    /// Reads the default filter from the input stream.
    fn read(&self, input_stream: &dyn IStream) -> bool {
        default_read(input_stream)
    }
    framework::gzclsid! {
        /// Returns the class ID of the default filter, `0xc9c75eae`.
        return 0xc9c75eae
    }
}

// ---------------------------------------------------------------------------------------------
// RealisticOccupantFilter

/// RealisticOccupantFilter (sizeof 0x18): a DefaultOccupantFilter with three flags.
/// Its constructor is inlined at the callers.
#[derive(Default)]
pub struct RealisticOccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// Whether buildings are always included, with no lot-state check.
    pub always_buildings: Cell<bool>,
    /// Whether the occupant group 0x5001 is not excluded.
    pub realistic_group_allowed: Cell<bool>,
    /// Props are always included, with no signpost or text decal check.
    /// Version 3 copies `realistic_group_allowed`.
    pub always_props: Cell<bool>,
}

// Nothing to clean up beyond the default drop.

/// This interface ID exists only in Avenue and is not in the original game.
/// Unlike the original game, the view's filter toggles read the flags of
/// [`RealisticOccupantFilter`] through this interface, where the original casts
/// the pointer after checking the class ID.
pub const IID_PORT_REALISTIC_OCCUPANT_FILTER: u32 = 0xffff_0d86;
impl framework::object::InterfaceId for RealisticOccupantFilter {
    const IID: u32 = IID_PORT_REALISTIC_OCCUPANT_FILTER;
}
framework::role_slot!(RealisticOccupantFilter);

framework::concrete_slot!(RealisticOccupantFilter);
occupant_filter_com!(RealisticOccupantFilter { struct RealisticOccupantFilter }, concrete);

impl OccupantFilterInterface for RealisticOccupantFilter {
    /// Realistic occupant check: the default rules must pass first, then the realistic-specific tests apply.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        // Runs the default inclusion check first, as a direct call rather than dynamic dispatch. Its property-holder check is virtual, and this filter keeps the default implementation.
        if !default_is_occupant_included(self, occupant) {
            return false;
        }
        let occ = occ_ref(occupant);
        if !self.realistic_group_allowed.get() && occ.is_occupant_group(REALISTIC_GROUP) {
            return false;
        }
        let ty = occ.get_type();
        if ty == TYPE_LOT_BASE_TEXTURE {
            if self.always_buildings.get() {
                return true;
            }
            let mut r = true;
            // The answer is held to the end and released there (B0339: the whole
            // The interface lookup, not only the object's own faces).
            if let Some(_texture) = occ.as_lot_base_texture_occupant() {
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let city = ctx().city();
                let (mut x, mut z) = (0i32, 0i32);
                city.position_to_cell(pos[0], pos[2], &mut x, &mut z);
                let lm = ctx().lot_manager();
                r = match lm.get_lot(x, z, false) {
                    None => true,
                    Some(lot) => lot.get_state().0 != 1,
                };
            }
            r
        } else {
            if ty != TYPE_PROP || self.always_props.get() {
                return true;
            }
            if let Some(_signpost) = occ.as_signpost_occupant() {
                return false;
            }
            occ.as_text_decal_occupant().is_none()
        }
    }
    /// Includes every occupant type: always returns `true`.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        default_is_property_holder_included(holder)
    }
}

impl Serializable for RealisticOccupantFilter {
    /// Writes format version 4, then the three flags, then the default filter's data (written as version 3 with flags 3). Succeeds only if the stream reports no error.
    fn write(&self, output_stream: &dyn OStream) -> bool {
        output_stream.set_uint16(4);
        write_bool(output_stream, self.always_buildings.get());
        write_bool(output_stream, self.realistic_group_allowed.get());
        write_bool(output_stream, self.always_props.get());
        default_write(output_stream)
    }
    /// Accepts format version 3 or later. Version 3 streams lack the second flag, which is set from the first one. Then reads the default filter's data.
    fn read(&self, input_stream: &dyn IStream) -> bool {
        let mut v = 0u16;
        input_stream.get_uint16(&mut v);
        if v < 3 {
            return false;
        }
        read_bool(input_stream, &self.always_buildings);
        read_bool(input_stream, &self.realistic_group_allowed);
        if v <= 3 {
            self.always_props.set(self.realistic_group_allowed.get());
        } else {
            read_bool(input_stream, &self.always_props);
        }
        default_read(input_stream)
    }
    framework::gzclsid! {
        /// Returns the class ID 0x8a7a1c2c.
        return 0x8a7a1c2c
    }
}

// ---------------------------------------------------------------------------------------------
// NetworkOccupantFilter

/// NetworkOccupantFilter (sizeof 0x18). Its constructor is inlined at the callers.
#[derive(Default)]
pub struct NetworkOccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// The network flag mask.
    pub flags: Cell<u32>,
}

occupant_filter_com!(NetworkOccupantFilter);

impl OccupantFilterInterface for NetworkOccupantFilter {
    /// Uses the occupant's network flags, masked by this filter's mask, to decide inclusion.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        let Some(net) = occ.as_network_occupant() else {
            return false;
        };
        net.get_network_flag() & self.flags.get() != 0
    }
    /// Includes every occupant type: always returns `true`.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Includes every property holder: always returns `true`.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for NetworkOccupantFilter {
    /// Writes format version 1, followed by the mask.
    fn write(&self, output_stream: &dyn OStream) -> bool {
        output_stream.set_uint16(1);
        output_stream.set_uint32(self.flags.get());
        !output_stream.get_error()
    }
    fn read(&self, input_stream: &dyn IStream) -> bool {
        let mut v = 0u16;
        input_stream.get_uint16(&mut v);
        if v != 1 {
            return false;
        }
        let mut f = self.flags.get();
        input_stream.get_uint32(&mut f);
        self.flags.set(f);
        !input_stream.get_error()
    }
    framework::gzclsid! {
        /// Returns the class ID 0xeac3a3d2.
        return 0xeac3a3d2
    }
}

// ---------------------------------------------------------------------------------------------
// OccupantTypeFilter

/// OccupantTypeFilter (sizeof 0x18). Its constructor is inlined at the callers.
#[derive(Default)]
pub struct OccupantTypeFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// The one occupant type included.
    pub ty: Cell<u32>,
}

occupant_filter_com!(OccupantTypeFilter);

impl OccupantFilterInterface for OccupantTypeFilter {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        base_is_occupant_included(self, occupant)
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.ty.get() == occupant_type
    }
    /// Includes every property holder: always returns `true`.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for OccupantTypeFilter {
    fn write(&self, output_stream: &dyn OStream) -> bool {
        write_versions(output_stream);
        if !output_stream.get_error() {
            output_stream.set_uint32(self.ty.get());
        }
        !output_stream.get_error()
    }
    /// Reads the occupant type only for format version 3. For other versions it reads nothing and still reports whether the stream is error-free.
    fn read(&self, input_stream: &dyn IStream) -> bool {
        let Some(w) = read_versions(input_stream) else { return false };
        if w == 3 && !input_stream.get_error() {
            let mut t = self.ty.get();
            input_stream.get_uint32(&mut t);
            self.ty.set(t);
        }
        !input_stream.get_error()
    }
    framework::gzclsid! {
        /// Returns the class ID 0xe9c75ed1.
        return 0xe9c75ed1
    }
}

// ---------------------------------------------------------------------------------------------
// OccupantTypesFilter

/// OccupantTypesFilter (sizeof 0x30). Its constructor is inlined at the callers.
#[derive(Default)]
pub struct OccupantTypesFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// A list of unsigned integers.
    pub types: RefCell<Vec<u32>>,
}

// Frees the list of types on drop.

occupant_filter_com!(OccupantTypesFilter);

impl OccupantFilterInterface for OccupantTypesFilter {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        base_is_occupant_included(self, occupant)
    }
    /// An empty list includes every occupant type.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        let v = self.types.borrow();
        v.is_empty() || v.contains(&occupant_type)
    }
    /// Includes every property holder: always returns `true`.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for OccupantTypesFilter {
    /// Writes the number of types, then each type.
    fn write(&self, output_stream: &dyn OStream) -> bool {
        write_versions(output_stream);
        if !output_stream.get_error() {
            let v = self.types.borrow();
            output_stream.set_uint32(v.len().trunc::<u32>());
            // `(int)size > 0` guards the loop.
            let n = (v.len().trunc::<i32>()).max(0).wrap::<usize>();
            for &t in &v[..n] {
                output_stream.set_uint32(t);
            }
        }
        !output_stream.get_error()
    }
    /// Resizes the list to the stored count, keeping existing elements. Each type is then read in place, so a failed read leaves the previous value.
    fn read(&self, input_stream: &dyn IStream) -> bool {
        let Some(w) = read_versions(input_stream) else { return false };
        if w == 3 && !input_stream.get_error() {
            let mut count = 0u32;
            input_stream.get_uint32(&mut count);
            if count > crate::load_save_help::MAX_VECTOR_COUNT || input_stream.get_error() {
                return false;
            }
            let mut v = self.types.borrow_mut();
            v.resize(count as usize, 0);
            for t in v.iter_mut() {
                input_stream.get_uint32(t);
                if input_stream.get_error() {
                    return false;
                }
            }
        }
        !input_stream.get_error()
    }
    framework::gzclsid! {
        /// Returns the class ID 0xe9c75ee8.
        return 0xe9c75ee8
    }
}

// ---------------------------------------------------------------------------------------------
// OccupantTypesFilterHashed

/// OccupantTypesFilterHashed (sizeof 0x40). Its constructor is inlined at the callers.
#[derive(Default)]
pub struct OccupantTypesFilterHashed {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// An unordered set of unsigned integers, iterated in the library's node list order:
    /// Write walks the node list.
    pub types: RefCell<UnorderedSet<u32>>,
}

impl OccupantTypesFilterHashed {
    /// Inserts the type as `unordered_set::insert` does, growing the buckets to `ceil((size+1)/max_load_factor)`, computed in f32.
    pub fn add_occupant_type(&self, type_id: u32) {
        self.types.borrow_mut().insert(type_id);
    }
}

// Frees the set on drop.

occupant_filter_com!(OccupantTypesFilterHashed);

impl OccupantFilterInterface for OccupantTypesFilterHashed {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        base_is_occupant_included(self, occupant)
    }
    /// Looks the type up in the set. Unlike the list version, an empty set includes nothing.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.types.borrow().contains(&occupant_type)
    }
    /// Includes every property holder: always returns `true`.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for OccupantTypesFilterHashed {
    /// Writes the element count, then each type in the set's internal list order.
    fn write(&self, ostream: &dyn OStream) -> bool {
        write_versions(ostream);
        if !ostream.get_error() {
            let s = self.types.borrow();
            ostream.set_uint32(s.len().trunc::<u32>());
            for t in s.iter() {
                ostream.set_uint32(*t);
            }
        }
        !ostream.get_error()
    }
    /// Reads each type and inserts it. The existing contents are not cleared first.
    fn read(&self, istream: &dyn IStream) -> bool {
        let Some(w) = read_versions(istream) else { return false };
        if w == 3 && !istream.get_error() {
            let mut count = 0u32;
            istream.get_uint32(&mut count);
            // l72.f4 (the type) keeps the previous value when a read fails.
            let mut t = 0u32;
            for _ in 0..count {
                istream.get_uint32(&mut t);
                self.types.borrow_mut().insert(t);
            }
        }
        !istream.get_error()
    }
    framework::gzclsid! {
        /// Returns the class ID 0xaa25cb90.
        return 0xaa25cb90
    }
}

// ---------------------------------------------------------------------------------------------
// OccupantGroupOccupantFilter

/// OccupantGroupOccupantFilter (sizeof 0x30). Write/Read/GetCLSID are the base's.
#[derive(Default)]
pub struct OccupantGroupOccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// A list of unsigned integers.
    pub groups: RefCell<Vec<u32>>,
}

impl OccupantGroupOccupantFilter {
    /// A group of 0 leaves the list empty.
    pub fn new(group: u32) -> Self {
        let s = Self::default();
        if group != 0 {
            s.groups.borrow_mut().push(group);
        }
        s
    }
    /// Copies the given list, keeping zero entries.
    pub fn from_vec(groups: &[u32]) -> Self {
        let s = Self::default();
        s.groups.borrow_mut().extend_from_slice(groups);
        s
    }
    /// A group ID of 0 is ignored.
    pub fn add_group_id(&self, group_id: u32) {
        if group_id == 0 {
            return;
        }
        self.groups.borrow_mut().push(group_id);
    }
    /// Replaces the whole list with the given IDs. Self-assignment cannot arise, because a `&[u32]` cannot alias the filter's own `RefCell` storage.
    pub fn set_group_id_vector(&self, groups: &[u32]) {
        let mut v = self.groups.borrow_mut();
        v.clear();
        v.extend_from_slice(groups);
    }
}

// Frees the list on drop.

occupant_filter_com!(OccupantGroupOccupantFilter);

impl OccupantFilterInterface for OccupantGroupOccupantFilter {
    /// A missing occupant (null) is never included. Otherwise the occupant is included if it belongs to any group in the list.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occupant else { return false };
        // IsOccupantGroup does not touch the filter; a copy keeps the RefCell free anyway.
        let groups = self.groups.borrow().clone();
        groups.iter().any(|&g| occ.is_occupant_group(g))
    }
    /// Accepts every occupant type; this filter never excludes one by type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder; this filter never excludes one.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for OccupantGroupOccupantFilter {
    fn write(&self, ostream: &dyn OStream) -> bool {
        base_write(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        base_read(istream)
    }
    framework::gzclsid! {
        /// Class ID for this filter: `0xa9c74dc9`.
        return 0xa9c74dc9
    }
}

// ---------------------------------------------------------------------------------------------
// GetOccupantViewLevel

/// Property ID that makes the view level 3 instead of 1.
const PROP_VIEW_LEVEL_3: u32 = 0x49512a09;
/// Property ID that forces view level 2.
const PROP_VIEW_LEVEL_2: u32 = 0x8a15f1bd;
/// The three bool properties read when the level is still 1.
const PROP_VIEW_LEVEL_BOOLS: [u32; 3] = [0xcaa45672, 0xcaa45671, 0xcaa45670];

/// Returns the view level of an occupant: 1 surface, 2 subway, 3 plumbing.
/// Precedence: a subway piece or subway connection gives 2, over a pipe or pipe connection giving 3, over property `0x49512a09` giving 3, otherwise 1.
/// The three groups and property `0x8a15f1bd` force 2. A level still at 1 is decided by the three bool properties.
pub fn get_occupant_view_level(occ: &dyn OccupantInterface) -> i32 {
    let holder = occ.as_property_holder().expect("AsPropertyHolder is null (the original crashes)");
    let underground = occ.underground_piece_kind();
    let has3 = holder.has_property(PROP_VIEW_LEVEL_3);
    let mut level = if has3 { 3 } else { 1 };
    match underground {
        Some(kind) if kind.is_subway() => level = 2,
        Some(_) => level = 3,
        None => {}
    }
    if DEFAULT_EXCLUDED_GROUPS.iter().any(|&g| occ.is_occupant_group(g)) {
        level = 2;
    }
    if holder.has_property(PROP_VIEW_LEVEL_2) {
        level = 2;
    }
    if level == 1 {
        let mut b = [false; 3];
        for (i, id) in PROP_VIEW_LEVEL_BOOLS.into_iter().enumerate() {
            get_property_value_bool(&holder, id, &mut b[i]);
        }
        let bool_level = if b[1] {
            2
        } else if b[0] {
            3
        } else {
            1
        };
        level = if b[2] { bool_level } else { 1 };
    }
    level
}

// ---------------------------------------------------------------------------------------------
// ViewLevelOccupantFilter

/// ViewLevelOccupantFilter (sizeof 0x18). Its constructor is inlined at the callers.
#[derive(Default)]
pub struct ViewLevelOccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// The view level included (1 surface, 2 subway, 3 plumbing).
    pub level: Cell<u32>,
}

impl ViewLevelOccupantFilter {
    /// The constructor: sets the base, the vtables, and `level`.
    pub fn new(level: u32) -> Self {
        Self { me: crate::occupant_filter::ComSelf::default(), level: Cell::new(level) }
    }
}

// Teardown needs no extra cleanup beyond the default.

occupant_filter_com!(ViewLevelOccupantFilter);

impl OccupantFilterInterface for ViewLevelOccupantFilter {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        get_occupant_view_level(&**occ_ref(occupant)).cast_unsigned() == self.level.get()
    }
    /// Accepts every occupant type; this filter never excludes one by type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder; this filter never excludes one.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for ViewLevelOccupantFilter {
    /// Writes version 1, then the level's low byte.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(1);
        ostream.set_uint8(self.level.get().trunc::<u8>());
        !ostream.get_error()
    }
    /// Reads version 1, then one byte zero-extended into the level.
    /// If the read fails without writing a byte, the level stays at 0 rather than being left undefined.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut v = 0u16;
        istream.get_uint16(&mut v);
        if v != 1 {
            return false;
        }
        let mut b = 0u8;
        istream.get_uint8(&mut b);
        self.level.set(u32::from(b));
        !istream.get_error()
    }
    framework::gzclsid! {
        /// Class ID for this filter: `0xaac3c01d`.
        return 0xaac3c01d
    }
}

// ---------------------------------------------------------------------------------------------
// StringSpecificationOccupantFilter

/// Occupant type names matched by `build_specification`, in this order.
/// The first name that matches at the start of the string (case-insensitive) wins.
const SPEC_TYPES: [(&str, u32); 16] = [
    ("Network", 0xc772bf98),
    ("PowerPole", 0x2890d4de),
    ("PowerLine", 0x0990b2ea),
    ("Building", 0x278128a0),
    ("Flora", 0x74758926),
    ("Prop", 0xa823821e),
    ("Vehicle", 0xc7cc75f1),
    ("Pedestrian", 0x496e5783),
    ("Aircraft", 0x480e6151),
    ("Watercraft", 0x897f7ec2),
    ("Pylon", 0xa9b6d7de),
    ("Fire", 0x69d25c5f),
    ("Automaton", 0x49d57875),
    ("Construction", 0x096e763c),
    ("Foundation", 0x68fd0c69),
    ("LotBaseTexture", 0x497f6d9d),
];
/// The last name of the chain (-1990389399).
const SPEC_TYPE_LOT_RETAINING_WALL: (&str, u32) = ("LotRetainingWall", 0x895d1169);

/// Case-insensitive check that `needle` appears at the start of `s`.
fn find_ci_at_start(s: &[u8], needle: &str) -> bool {
    s.len() >= needle.len() && s[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

/// `atoi` of the libc (macOS: `(int)strtol`, so an overflow saturates to `LONG_MAX` and truncates),
/// called through FFI to keep it bit for bit.
fn c_atoi(s: &[u8]) -> i32 {
    unsafe extern "C" {
        fn atoi(p: *const std::ffi::c_char) -> std::ffi::c_int;
    }
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    let c = std::ffi::CString::new(&s[..end]).expect("no NUL");
    // SAFETY: `c` is a NUL-terminated C string that lives through the call.
    unsafe { atoi(c.as_ptr()) }
}

/// The string specification occupant filter: a bounding box and three lists of unsigned
/// integers: occupant types, groups and view levels. Write and Read keep only the version:
/// the specification is not serialized.
pub struct StringSpecificationOccupantFilter {
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ComSelf<Self>,
    /// Minimum x, y, z, then maximum x, y, z (the two pointers to floats used by the
    /// bounding box occupant lookup).
    pub bbox: Cell<[f32; 6]>,
    pub types: RefCell<Vec<u32>>,
    pub groups: RefCell<Vec<u32>>,
    pub levels: RefCell<Vec<u32>>,
}

impl StringSpecificationOccupantFilter {
    fn blank(bbox: [f32; 6]) -> Self {
        Self {
            me: crate::occupant_filter::ComSelf::default(),
            bbox: Cell::new(bbox),
            types: RefCell::default(),
            groups: RefCell::default(),
            levels: RefCell::default(),
        }
    }

    /// Starts with the box at `-f32::MAX`, empty lists, then applies an empty specification.
    pub fn new() -> Self {
        let f = Self::blank([-f32::MAX; 6]);
        f.build_specification_str(&EngineString::new());
        f
    }

    /// Starts with the box at (1, 1, 1, 0, 0, 0), which is overwritten immediately by the build from `specs`.
    pub fn from_specs(specs: &[EngineString]) -> Self {
        let f = Self::blank([1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        f.build_specification(specs);
        f
    }

    /// Splits the string on spaces into at most 64 parts, then builds from those parts.
    pub fn build_specification_str(&self, s: &EngineString) {
        let tokens = av_win::controls::grid::script::parse_delimited_text(s.as_str().as_bytes(), b' ', 64);
        let specs: Vec<EngineString> =
            tokens.iter().map(|t| EngineString::from_str(&String::from_utf8_lossy(t))).collect();
        self.build_specification(&specs);
    }

    /// Resets the box to `-f32::MAX` and clears the lists. Each string is then checked by case-insensitive prefix match:
    /// - `Position:`, `Rect:`, `BBox:`, `Cell:`, `CellRect:`: the rest is split on spaces and each token is parsed with `atoi` into the box (Cell/CellRect are divided by 16 as int). Splitting returns an empty token when no space remains, so the last number needs a trailing space, otherwise it is 0. This is kept as is.
    /// - the first matching occupant type name sets the type.
    /// - `0x`: a hex group is parsed from the key `0x` itself, so it always yields group 0. This quirk is kept as is.
    /// - `SurfaceLevel`, `SubwayLevel`, `PlumbingLevel`: levels 1, 2, 3.
    pub fn build_specification(&self, specs: &[EngineString]) {
        let max = f32::MAX;
        self.bbox.set([-max; 6]);
        self.types.borrow_mut().clear();
        self.groups.borrow_mut().clear();
        self.levels.borrow_mut().clear();
        for spec in specs {
            let s = spec.as_str().as_bytes();
            // The tokens after `key`: std::string(spec, len(key), size - len(key)) then SplitToken.
            let numbers = |key: &str, n: usize, div: i32| -> Option<Vec<f32>> {
                if !find_ci_at_start(s, key) {
                    return None;
                }
                let mut rest = s[key.len()..].to_vec();
                Some(
                    (0..n)
                        .map(|_| {
                            (c_atoi(&av_win::controls::tooltip::split_token(&mut rest, b" ")) / div).to_f32_lossy()
                        })
                        .collect(),
                )
            };
            let mut b = self.bbox.get();
            if let Some(v) = numbers("Position:", 2, 1) {
                b = [v[0], -max, v[1], v[0], max, v[1]];
            }
            if let Some(v) = numbers("Rect:", 4, 1) {
                b = [v[0], -max, v[1], v[2], max, v[3]];
            }
            if let Some(v) = numbers("BBox:", 6, 1) {
                b = [v[0], v[1], v[2], v[3], v[4], v[5]];
            }
            if let Some(v) = numbers("Cell:", 2, 16) {
                b = [v[0], -max, v[1], v[0], max, v[1]];
            }
            if let Some(v) = numbers("CellRect:", 4, 16) {
                b = [v[0], -max, v[1], v[2], max, v[3]];
            }
            self.bbox.set(b);
            if let Some(&(_, t)) = SPEC_TYPES
                .iter()
                .chain(std::iter::once(&SPEC_TYPE_LOT_RETAINING_WALL))
                .find(|(name, _)| find_ci_at_start(s, name))
            {
                self.types.borrow_mut().push(t);
            }
            if find_ci_at_start(s, "0x") {
                let g = av_win::controls::grid::script::ato_uint32_hex_a(b"0x");
                self.groups.borrow_mut().push(g);
            }
            for (key, level) in [("SurfaceLevel", 1), ("SubwayLevel", 2), ("PlumbingLevel", 3)] {
                if find_ci_at_start(s, key) {
                    self.levels.borrow_mut().push(level);
                }
            }
        }
    }

    /// Returns false if there is no occupant manager.
    /// Otherwise asks the manager for occupants within the box, filtered by this filter.
    pub fn get_occupants_by_bbox(this: &Rc<Self>, list: &mut Vec<Rc<dyn OccupantInterface>>, max_count: u32) -> bool {
        let Some(om) = ctx().try_occupant_manager() else {
            return false;
        };
        let b = this.bbox.get();
        let (min, max) = ([b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        let f: Rc<dyn OccupantFilterInterface> = this.clone();
        om.get_occupants_by_b_box_filter(list, Some(&min), Some(&max), Some(&f), max_count)
    }
}

impl Default for StringSpecificationOccupantFilter {
    fn default() -> Self {
        Self::new()
    }
}

// Dropping frees the three lists.

occupant_filter_com!(StringSpecificationOccupantFilter);

impl OccupantFilterInterface for StringSpecificationOccupantFilter {
    /// Each non-empty list must match; an empty list passes.
    /// Types: the occupant's type must be in the type list.
    /// Groups: each group is checked in turn until one answers true.
    /// Levels: the occupant's view level must be in the level list.
    /// All three are always evaluated, in this order.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        let types = self.types.borrow();
        let type_ok = types.is_empty() || {
            let t = occ.get_type();
            types.contains(&t)
        };
        let groups = self.groups.borrow();
        let group_ok = groups.is_empty() || groups.iter().any(|&g| occ.is_occupant_group(g));
        let levels = self.levels.borrow();
        let level_ok = levels.is_empty() || {
            let l = get_occupant_view_level(&**occ).cast_unsigned();
            levels.contains(&l)
        };
        type_ok & group_ok & level_ok
    }
    /// Accepts every occupant type; this filter never excludes one by type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder; this filter never excludes one.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for StringSpecificationOccupantFilter {
    /// Writes version 1 only.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(1);
        !ostream.get_error()
    }
    /// Reads version 1 only.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut v = 0u16;
        istream.get_uint16(&mut v);
        if v != 1 {
            return false;
        }
        !istream.get_error()
    }
    framework::gzclsid! {
        /// Class ID for this filter: `0x0bceb6c2`.
        return 0x0bceb6c2
    }
}

// ---------------------------------------------------------------------------------------------
// COM_Create<Class>: the factories the COMDirector registers (`new` with refcount 0).

impl OccupantFilter {
    /// Creates a new filter with the count at 0.
    pub fn gzcom_create() -> Rc<Self> {
        Self::new().into_rc()
    }
}

impl DefaultOccupantFilter {
    /// Creates a new filter with the count at 0.
    pub fn gzcom_create() -> Rc<Self> {
        Self::default().into_rc()
    }
}

impl OccupantTypeFilter {
    /// Creates a new filter with count 0 and the type at 0.
    pub fn gzcom_create() -> Rc<Self> {
        Self::default().into_rc()
    }
}

impl OccupantTypesFilter {
    /// Creates a new filter with count 0 and an empty, zeroed list.
    pub fn gzcom_create() -> Rc<Self> {
        Self::default().into_rc()
    }
}

impl OccupantTypesFilterHashed {
    /// Creates a new filter with count 0 and an empty hashed set whose maximum load factor is 1.0.
    pub fn gzcom_create() -> Rc<Self> {
        Self::default().into_rc()
    }
}

impl RealisticOccupantFilter {
    /// Creates a new filter with count 0 and its flags cleared (false).
    pub fn gzcom_create() -> Rc<Self> {
        Self::default().into_rc()
    }
}

impl NetworkOccupantFilter {
    /// Creates a new filter with count 0 and the flag mask set to `0x1fff`.
    pub fn gzcom_create() -> Rc<Self> {
        let f = Self::default();
        f.flags.set(0x1fff);
        f.into_rc()
    }
}

impl ViewLevelOccupantFilter {
    /// Creates a new filter with count 0 and level 1.
    pub fn gzcom_create() -> Rc<Self> {
        Self::new(1).into_rc()
    }
}

impl StringSpecificationOccupantFilter {
    /// Creates a new string-specification occupant filter: allocates its 120-byte (0x78) storage and runs the default constructor.
    pub fn gzcom_create() -> Rc<Self> {
        Self::new().into_rc()
    }
}

#[cfg(test)]
mod tests;
