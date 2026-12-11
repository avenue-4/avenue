//! Base state shared by every ordinance of this simple kind. Subclasses embed [`OrdinanceSimple::new_base`] and call the `*_as(this, ..)` methods wherever a hook may be overridden: `get_current_monthly_income` inside simulation, and `force_available` inside `set_available`.
//! `set_key` and `from_data` are overridable in the original design, but no subclass overrides them, so they are called directly.
//! The misc-properties holder is an `Rc`, and its interface lookup answers through this object, which also takes a reference on the ordinance.
//! Releasing the last reference drops the object. Only the zero-count case is kept.
//! The resource manager is `::av_res::exemplar_cache::sp_rm_slots()`.
//! The string lookup in av_iface (`get_val_string`) returns nothing, so a string property counts as found whenever the property exists.

use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::property::ExemplarPropertyHolder;
use ::av_lib::sl_string::SLString;
use av_iface::*;

/// Interface ID of the base ordinance interface, as reported by `GetCLSID`.
pub const CLSID_ORDINANCE_SIMPLE: u32 = 0x8bd4_fc74;
/// A second interface ID that the interface lookup also answers with this object.
pub const IID_ORDINANCE_SIMPLE_ALT: u32 = 0xaa5e_2247;

/// Property read by `FromData` into a local that nothing uses (16).
const PROP_UNUSED_16: u32 = 0x10;
/// Ordinance ID.
pub const PROP_ORDINANCE_ID: u32 = 0x28eb_bc30;
/// LTEXT key of the name.
pub const PROP_NAME_KEY: u32 = 0x6a41_6b21;
/// Name as a string (when the LTEXT gives nothing).
pub const PROP_NAME: u32 = 0x28eb_bc32;
/// LTEXT key of the description (-901682390).
pub const PROP_DESCRIPTION_KEY: u32 = 0xca41_6b2a;
/// Description as a string.
pub const PROP_DESCRIPTION: u32 = 0x28eb_bc34;
/// Year first available.
pub const PROP_YEAR_FIRST_AVAILABLE: u32 = 0x28eb_bc35;
/// Chance of availability (`Percentage`).
pub const PROP_CHANCE_AVAILABILITY: u32 = 0x28eb_bc36;
/// Enactment income.
pub const PROP_ENACTMENT_INCOME: u32 = 0x28eb_bc37;
/// Retracment income.
pub const PROP_RETRACMENT_INCOME: u32 = 0x28eb_bc38;
/// Monthly constant income.
pub const PROP_MONTHLY_CONSTANT_INCOME: u32 = 0x28eb_bc39;
/// Monthly income factor.
pub const PROP_MONTHLY_INCOME_FACTOR: u32 = 0x28eb_bc3a;
/// Advisor ID.
pub const PROP_ADVISOR_ID: u32 = 0x28eb_bc3b;
/// Is income ordinance.
pub const PROP_IS_INCOME_ORDINANCE: u32 = 0x28eb_bc3c;
/// Ordinance ID that version-1 saves mark as the income ordinance.
pub const LEGACY_INCOME_ORDINANCE_ID: u32 = 0xa0d0_7129;

use framework::x86::cvttss2si64 as cvttss2si_i64;

// ---------------------------------------------------------------------------------------------
// Reads a property value (the av_lib has only the setters). Inlined here as in
// `av_advisors::my_sim_pool`: check the property first. Without the property, return false and
// leave the output untouched. Otherwise read the property value, then the variant's getter
// (its return value).
// ---------------------------------------------------------------------------------------------

use av_iface::get_property_value as get_property_bool;

use av_iface::get_property_value as get_property_u32;

use av_iface::get_property_value as get_property_i64;

use av_iface::get_property_value as get_property_f32;

/// Reads a string property by ID from the holder into `out`. Returns true when the property is found.
fn get_property_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value().get_val_string(out);
            true
        }
        None => false,
    }
}

/// Reads a resource key property by ID, filling type, group and instance from the referenced u32 values. Returns true.
fn get_property_key(h: &dyn PropertyHolderInterface, id: u32, out: &mut PersistResourceKey) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    let values = v.uint32_values();
    // The count is not checked: a short array reads as 0.
    out.type_id = values.first().copied().unwrap_or_default();
    out.group_id = values.get(1).copied().unwrap_or_default();
    out.instance_id = values.get(2).copied().unwrap_or_default();
    true
}

/// Reads a percentage property by ID via `av_lib::property::SCPropertyHelp`.
fn get_property_percentage(h: &dyn PropertyHolderInterface, id: u32) -> Option<Percentage> {
    let mut out = Percentage::default();
    ::av_lib::property::PropertyHelp::get_property_value_percentage(h, id, &mut out).then_some(out)
}

// ---------------------------------------------------------------------------------------------
// OrdinanceSimple
// ---------------------------------------------------------------------------------------------

/// Plain-data members of [`OrdinanceSimple`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrdinanceSimpleState {
    /// Init ran (cleared by Shutdown).
    pub initialized: bool,
    /// The exemplar key.
    pub key: PersistResourceKey,
    /// `id`.
    pub id: u32,
    /// `year_first_available`.
    pub year_first_available: u32,
    /// `chance_availability`.
    pub chance_availability: f32,
    /// `enactment_income`.
    pub enactment_income: i64,
    /// `retracment_income`.
    pub retracment_income: i64,
    /// `monthly_constant_income`.
    pub monthly_constant_income: i64,
    /// `monthly_income_factor`.
    pub monthly_income_factor: f32,
    /// `advisor_id`.
    pub advisor_id: u32,
    /// `is_income_ordinance`.
    pub is_income_ordinance: bool,
    /// `available`.
    pub available: bool,
    /// `on`.
    pub on: bool,
    /// `enabled`.
    pub enabled: bool,
    /// `monthly_adjusted_income`.
    pub monthly_adjusted_income: i64,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<OrdinanceSimpleState>();
};

plain_state_accessors!(OrdinanceSimple, st, {
    initialized / put_initialized: bool,
    id / put_id: u32,
    year_first_available / put_year_first_available: u32,
    chance_availability / put_chance_availability: f32,
    enactment_income / put_enactment_income: i64,
    retracment_income / put_retracment_income: i64,
    monthly_constant_income / put_monthly_constant_income: i64,
    monthly_income_factor / put_monthly_income_factor: f32,
    advisor_id / put_advisor_id: u32,
    is_income_ordinance / put_is_income_ordinance: bool,
    available / put_available: bool,
    on / put_on: bool,
    enabled / put_enabled: bool,
    monthly_adjusted_income / put_monthly_adjusted_income: i64,
});

/// OrdinanceSimple (sizeof 0xe8).
pub struct OrdinanceSimple {
    /// The misc properties (`SCExemplarPropertyHolder`).
    holder: Rc<ExemplarPropertyHolder>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<OrdinanceSimpleState>,
    name: RefCell<EngineString>,
    description: RefCell<EngineString>,
}

impl OrdinanceSimple {
    /// Creates the base state: an empty misc-properties holder, a zero reference count, a zero key and ID, two empty strings, and all fields from the first-available year through the flags (44 bytes) zeroed, along with the adjusted monthly income.
    /// For subclasses.
    pub fn new_base() -> Self {
        Self {
            holder: ExemplarPropertyHolder::new_rc(),
            name: RefCell::new(EngineString::new()),
            description: RefCell::new(EngineString::new()),
            st: RefCell::new(OrdinanceSimpleState {
                initialized: false,
                key: PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
                id: 0,
                year_first_available: 0,
                chance_availability: 0.0,
                enactment_income: 0,
                retracment_income: 0,
                monthly_constant_income: 0,
                monthly_income_factor: 0.0,
                advisor_id: 0,
                is_income_ordinance: false,
                available: false,
                on: false,
                enabled: false,
                monthly_adjusted_income: 0,
            }),
        }
    }

    /// Creates a standalone ordinance as a shared, reference-counted object.
    pub fn new() -> Rc<Self> {
        Rc::new(Self::new_base())
    }

    /// The `SCExemplarPropertyHolder` held in `holder`.
    pub fn holder(&self) -> &Rc<ExemplarPropertyHolder> {
        &self.holder
    }

    /// The exemplar key (`key`).
    pub fn key(&self) -> PersistResourceKey {
        self.st.borrow().key
    }

    /// Sets the key identifying this ordinance's exemplar.
    pub fn set_key(&self, key: &PersistResourceKey) -> bool {
        self.st.borrow_mut().key = *key;
        true
    }

    /// Loads this ordinance from the exemplar stored under the given key. Fetches the exemplar from the resource manager; without it, returns false.
    /// Otherwise sets the key and default exemplar, then reads the exemplar's properties: the ID; the name from its localized text key (only when the type is non-zero) and, if still empty, from the string property or from `0x%08x` of the ID; the same for the description, using its key without the type check; then year, chance, the three incomes, factor, advisor and the income flag.
    /// Releases the exemplar and returns true.
    pub fn from_data(&self, key: &PersistResourceKey) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM is null (the original crashes)");
        let exemplar: Option<Rc<dyn ResExemplarInterface>> =
            rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>());
        let Some(exemplar) = exemplar else { return false };
        self.set_key(key);
        self.holder.set_default_exemplar(Some(&exemplar));
        let h: &dyn PropertyHolderInterface = &*self.holder;

        let mut text = EngineString::new();
        let mut text_key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let mut unused = 0u32;
        get_property_u32(h, PROP_UNUSED_16, &mut unused);
        let mut id = self.id();
        get_property_u32(h, PROP_ORDINANCE_ID, &mut id);
        self.put_id(id);

        let found = get_property_key(h, PROP_NAME_KEY, &mut text_key);
        if text_key.type_id != 0 && found {
            let sl = SLString::from_key(&text_key, true);
            *self.name.borrow_mut() = EngineString::from_str(sl.string.as_str());
        }
        if self.name.borrow().as_str().is_empty() {
            if !get_property_string(h, PROP_NAME, &mut text) {
                text = EngineString::from_str(&format!("0x{:08x}", self.id()));
            }
            *self.name.borrow_mut() = EngineString::from_str(text.as_str());
        }

        if get_property_key(h, PROP_DESCRIPTION_KEY, &mut text_key) {
            let sl = SLString::from_key(&text_key, true);
            *self.description.borrow_mut() = EngineString::from_str(sl.string.as_str());
        }
        if self.description.borrow().as_str().is_empty() {
            if !get_property_string(h, PROP_DESCRIPTION, &mut text) {
                text = EngineString::from_str(&format!("0x{:08x}", self.id()));
            }
            *self.description.borrow_mut() = EngineString::from_str(text.as_str());
        }

        let mut year = self.year_first_available();
        get_property_u32(h, PROP_YEAR_FIRST_AVAILABLE, &mut year);
        self.put_year_first_available(year);
        let mut chance = Percentage(self.chance_availability());
        if let Some(v) = get_property_percentage(h, PROP_CHANCE_AVAILABILITY) {
            chance = v;
        }
        self.put_chance_availability(chance.0);
        let mut v = self.enactment_income();
        get_property_i64(h, PROP_ENACTMENT_INCOME, &mut v);
        self.put_enactment_income(v);
        let mut v = self.retracment_income();
        get_property_i64(h, PROP_RETRACMENT_INCOME, &mut v);
        self.put_retracment_income(v);
        let mut v = self.monthly_constant_income();
        get_property_i64(h, PROP_MONTHLY_CONSTANT_INCOME, &mut v);
        self.put_monthly_constant_income(v);
        let mut factor = self.monthly_income_factor();
        get_property_f32(h, PROP_MONTHLY_INCOME_FACTOR, &mut factor);
        self.put_monthly_income_factor(factor);
        let mut advisor = self.advisor_id();
        get_property_u32(h, PROP_ADVISOR_ID, &mut advisor);
        self.put_advisor_id(advisor);
        let mut income = self.is_income_ordinance();
        get_property_bool(h, PROP_IS_INCOME_ORDINANCE, &mut income);
        self.put_is_income_ordinance(income);
        true
    }

    /// Sets availability through the overridable force-available hook, then zeroes the adjusted monthly income.
    pub fn set_available_as(&self, this: &dyn Ordinance, available: bool) -> bool {
        this.force_available(available);
        self.put_monthly_adjusted_income(0);
        true
    }

    /// Simulation step: stores the current monthly income, from the overridable income hook, as the adjusted monthly income.
    pub fn simulate_as(&self, this: &dyn Ordinance) -> bool {
        self.put_monthly_adjusted_income(this.get_current_monthly_income());
        true
    }

    /// Reads the ordinance from a stream: version (not checked), the ID, name, description, year and the chance. Versions before 4 store the chance as a percent, converted by 0.01.
    /// Then reads the incomes, factor and advisor, the available, on and enabled flags, the adjusted income, and the income flag. For versions before 2 the income flag is set when the ID equals 0xa0d07129. Then reads the property holder (result ignored).
    /// Then loads the localized name and description when they are non-empty, gets the key from the default exemplar and calls `from_data` (overridable).
    /// Fails only when the stream reports an error. The byte used for all u8 reads starts as zero.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        let mut b = 0u8;
        s.get_uint8(&mut b);
        self.put_initialized(b != 0);
        let mut id = self.id();
        s.get_uint32(&mut id);
        self.put_id(id);
        s.get_gz_str(&mut self.name.borrow_mut());
        s.get_gz_str(&mut self.description.borrow_mut());
        let mut year = self.year_first_available();
        s.get_uint32(&mut year);
        self.put_year_first_available(year);
        let mut chance = 0f32;
        s.get_float32(&mut chance);
        if version >= 4 {
            self.put_chance_availability(chance);
        } else {
            self.put_chance_availability(chance * 0.01f32);
        }
        let mut v = self.enactment_income();
        s.get_sint64(&mut v);
        self.put_enactment_income(v);
        let mut v = self.retracment_income();
        s.get_sint64(&mut v);
        self.put_retracment_income(v);
        let mut v = self.monthly_constant_income();
        s.get_sint64(&mut v);
        self.put_monthly_constant_income(v);
        let mut factor = self.monthly_income_factor();
        s.get_float32(&mut factor);
        self.put_monthly_income_factor(factor);
        let mut advisor = self.advisor_id();
        s.get_uint32(&mut advisor);
        self.put_advisor_id(advisor);
        s.get_uint8(&mut b);
        self.put_available(b != 0);
        s.get_uint8(&mut b);
        self.put_on(b != 0);
        s.get_uint8(&mut b);
        self.put_enabled(b != 0);
        let mut adjusted = self.monthly_adjusted_income();
        s.get_sint64(&mut adjusted);
        self.put_monthly_adjusted_income(adjusted);
        if version >= 2 {
            // Reads one byte from the stream; any non-zero value is true.
            let mut v = 0u8;
            s.get_uint8(&mut v);
            self.put_is_income_ordinance(v != 0);
        } else {
            self.put_is_income_ordinance(self.id() == LEGACY_INCOME_ORDINANCE_ID);
        }
        self.holder.read(s);

        let h: &dyn PropertyHolderInterface = &*self.holder;
        let mut text_key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if get_property_key(h, PROP_NAME_KEY, &mut text_key) {
            let sl = SLString::from_key(&text_key, true);
            if !sl.string.as_str().is_empty() {
                *self.name.borrow_mut() = EngineString::from_str(sl.string.as_str());
            }
        }
        if get_property_key(h, PROP_DESCRIPTION_KEY, &mut text_key) {
            let sl = SLString::from_key(&text_key, true);
            if !sl.string.as_str().is_empty() {
                *self.description.borrow_mut() = EngineString::from_str(sl.string.as_str());
            }
        }
        if let Some(exemplar) = self.holder.get_default_exemplar() {
            let mut key = self.key();
            exemplar.get_key(&mut key);
            self.st.borrow_mut().key = key;
        }
        self.from_data(&self.key());
        if s.get_error() { Err(::av_lib::load_save_help::LoadError::StreamError) } else { Ok(()) }
    }
}

impl Default for OrdinanceSimple {
    fn default() -> Self {
        Self::new_base()
    }
}

impl Drop for OrdinanceSimple {
    /// Shuts the ordinance down, clearing its initialized and enabled flags. The strings and property holder are then dropped.
    fn drop(&mut self) {
        if self.initialized() {
            self.put_initialized(false);
            self.put_enabled(false);
        }
    }
}

/// Interface lookup shared by this ordinance and its subclasses. The ordinance interface and this class's own ID return this object; the serializable interface returns its serializable part.
/// Any other interface is delegated to the misc-properties holder, which answers the exemplar-property and property-holder interfaces.
/// Reference counting is handled by the `Rc`, so the count is not behaviour here.
macro_rules! ordinance_simple_faces {
    ($t:ty, $o:ident => $base:expr) => {
        framework::interfaces! { $t {
            dyn Ordinance,
            id $crate::ordinance_simple::IID_ORDINANCE_SIMPLE_ALT => |$o| {
                let m = ::std::rc::Rc::clone($o);
                let m: ::std::rc::Rc<dyn Ordinance> = m;
                (m as framework::DynObj)
            },
            dyn Serializable,
            dyn Object,
            dyn ExemplarPropertyHolderInterface => |$o| $base.holder().clone() as Rc<dyn ExemplarPropertyHolderInterface>,
            dyn PropertyHolderInterface => |$o| $base.holder().clone() as Rc<dyn PropertyHolderInterface>,
        } }
    };
}
use framework::cast::*;
pub(crate) use ordinance_simple_faces;

impl Object for OrdinanceSimple {
    ordinance_simple_faces!(OrdinanceSimple, o => o);
}

impl Ordinance for OrdinanceSimple {
    /// Initializes the ordinance once: marks it initialized and enabled, then loads it from its key (result ignored). Returns true.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        self.put_enabled(true);
        self.from_data(&self.key());
        true
    }

    /// Clears the initialized and enabled flags when the ordinance was initialized. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        self.put_enabled(false);
        true
    }

    /// Income for this month: the residential population, multiplied by the income factor and plus the constant, truncated to a whole number.
    fn get_current_monthly_income(&self) -> i64 {
        let constant = self.monthly_constant_income().to_f32_lossy();
        let factor = self.monthly_income_factor();
        let sim = ctx().residential_sim();
        let population = sim.get_population();
        cvttss2si_i64(population.to_f32_lossy() * factor + constant)
    }

    /// Returns the ordinance ID.
    fn get_id(&self) -> u32 {
        self.id()
    }

    /// Returns a copy of the name.
    fn get_name(&self) -> EngineString {
        EngineString::from_str(self.name.borrow().as_str())
    }

    /// Returns a copy of the description.
    fn get_description(&self) -> EngineString {
        EngineString::from_str(self.description.borrow().as_str())
    }

    /// Returns the first year this ordinance can be available.
    fn get_year_first_available(&self) -> i32 {
        self.year_first_available().cast_signed()
    }

    /// Returns the chance of availability, as a percentage.
    fn get_chance_availability(&self) -> Percentage {
        Percentage(self.chance_availability())
    }

    /// Returns the one-time income gained when the ordinance is enacted.
    fn get_enactment_income(&self) -> i64 {
        self.enactment_income()
    }

    /// Returns the one-time income charged when the ordinance is retracted.
    fn get_retracment_income(&self) -> i64 {
        self.retracment_income()
    }

    /// Returns the constant monthly income.
    fn get_monthly_constant_income(&self) -> i64 {
        self.monthly_constant_income()
    }

    /// Returns the monthly income factor, applied to population.
    fn get_monthly_income_factor(&self) -> f32 {
        self.monthly_income_factor()
    }

    /// Returns the advisor ID.
    fn get_advisor_id(&self) -> i32 {
        self.advisor_id().cast_signed()
    }

    /// Returns a shared handle to the misc-properties holder.
    fn get_misc_properties(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone() as Rc<dyn PropertyHolderInterface>)
    }

    /// Returns whether the ordinance is available.
    fn is_available(&self) -> bool {
        self.available()
    }

    /// Returns true when the ordinance is both available and on.
    fn is_on(&self) -> bool {
        self.available() && self.on()
    }

    /// Returns whether the ordinance is enabled.
    fn is_enabled(&self) -> bool {
        self.enabled()
    }

    /// Returns the adjusted monthly income, as set by simulation and by turning the ordinance on or off.
    fn get_monthly_adjusted_income(&self) -> i64 {
        self.monthly_adjusted_income()
    }

    /// Returns true when the ordinance is enabled, a simulator exists, and the current simulated year is at least the first-available year. The year is compared as unsigned.
    fn check_conditions(&self) -> bool {
        if !self.enabled() {
            return false;
        }
        let mut year = 0i32;
        let Some(sim) = ctx().try_simulator() else { return false };
        sim.get_sim_date_fields(Some(&mut year), None, None, None, None);
        year.cast_unsigned() >= self.year_first_available()
    }

    /// Returns whether this ordinance is an income ordinance.
    fn is_income_ordinance(&self) -> bool {
        self.is_income_ordinance()
    }

    /// Runs one simulation step via [`OrdinanceSimple::simulate_as`].
    fn simulate(&self) -> bool {
        self.simulate_as(self)
    }

    /// Sets availability via [`OrdinanceSimple::set_available_as`].
    fn set_available(&self, available: bool) -> bool {
        self.set_available_as(self, available)
    }

    /// Switches the ordinance on or off. Nothing changes if it is already in that state.
    /// Turning on adds the absolute value of the enactment income to the adjusted monthly income. Turning off subtracts the absolute value of the retracment income from it.
    /// Then records the new state. Returns true.
    fn set_on(&self, on: bool) -> bool {
        if self.on() == on {
            return true;
        }
        let adjusted = self.monthly_adjusted_income().to_f32_lossy();
        let v = if on {
            (self.enactment_income().to_f32_lossy()).abs() + adjusted
        } else {
            adjusted - (self.retracment_income().to_f32_lossy()).abs()
        };
        self.put_monthly_adjusted_income(cvttss2si_i64(v));
        self.put_on(on);
        true
    }

    fn set_enabled(&self, enabled: bool) -> bool {
        self.put_enabled(enabled);
        true
    }

    fn force_available(&self, available: bool) -> bool {
        self.put_available(available);
        true
    }

    fn force_on(&self, on: bool) -> bool {
        self.put_on(on);
        true
    }

    fn force_monthly_adjusted_income(&self, value: i64) -> bool {
        self.put_monthly_adjusted_income(value);
        true
    }

    fn set_key(&self, key: &PersistResourceKey) -> bool {
        OrdinanceSimple::set_key(self, key)
    }
}

impl Serializable for OrdinanceSimple {
    /// Serializes the ordinance. Writes a version tag of 4 as a u16, then the ID, name, description, year, chance, the three incomes, factor, advisor, available, on, enabled, and the monthly adjusted income value.
    /// The income flag is written as a single byte, followed by the exemplar property holder.
    /// Returns true only if the stream reports no error.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(4);
        ostream.set_uint8(u8::from(self.initialized()));
        ostream.set_uint32(self.id());
        ostream.set_gz_str(&self.name.borrow());
        ostream.set_gz_str(&self.description.borrow());
        ostream.set_uint32(self.year_first_available());
        ostream.set_float32(self.chance_availability());
        ostream.set_sint64(self.enactment_income());
        ostream.set_sint64(self.retracment_income());
        ostream.set_sint64(self.monthly_constant_income());
        ostream.set_float32(self.monthly_income_factor());
        ostream.set_uint32(self.advisor_id());
        ostream.set_uint8(u8::from(self.available()));
        ostream.set_uint8(u8::from(self.on()));
        ostream.set_uint8(u8::from(self.enabled()));
        ostream.set_sint64(self.monthly_adjusted_income());
        ostream.set_uint8(u8::from(self.is_income_ordinance()));
        self.holder.write(ostream);
        !ostream.get_error()
    }

    /// Deserializes the ordinance; see [`OrdinanceSimple::read_as`].
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }

    framework::gzclsid! {
        return CLSID_ORDINANCE_SIMPLE
    }
}

#[cfg(test)]
mod tests_state;
