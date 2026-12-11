//! Render properties: three vectors of bool, int and float properties, filled at construction.
//! Construction registers each property record, copies them into the three vectors, then for each record drops the leading 'k' from the name, derives the shortcut from it (every uppercase character, lowercased) and lowercases the name.
//! Each record's id equals its index.
//! Values below are in registration order (value, min, max).

use framework::cast::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The fixed part of a RenderProperty<T> record (the value lives in the
/// `bools`/`ints`/`floats` vectors, same index).
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyInfo<T> {
    pub id: u32,
    pub name: String,
    pub shortcut: String,
    pub min: T,
    pub max: T,
}

/// The three vectors and the base go with the struct.
pub struct RenderProperties {
    /// Values of the bool properties, one per record.
    pub bools: RefCell<Vec<bool>>,
    /// Values of the int properties.
    pub ints: RefCell<Vec<i32>>,
    /// Values of the float properties.
    pub floats: RefCell<Vec<f32>>,
    /// id, name, shortcut, min, max of the same records.
    pub bool_info: Vec<PropertyInfo<bool>>,
    pub int_info: Vec<PropertyInfo<i32>>,
    pub float_info: Vec<PropertyInfo<f32>>,
}

/// Bool index 0 (force software driver).
pub const BOOL_FORCE_SOFTWARE_DRIVER: u32 = 0;
/// Bool index 33 (prefer opaque).
pub const BOOL_PREFER_OPAQUE: u32 = 33;

/// Values below are in registration order (value, min, max).
const BOOLS: [(&str, bool); 38] = [
    ("kForceSoftwareDriver", false),
    ("kRenderDynamicView", true),
    ("kRenderStaticView", true),
    ("kRenderWaterEffects", true),
    ("kRenderCloudsAndFog", true),
    ("kForcePointSampling", false),
    ("kForceBilinear", false),
    ("kForceNoAlphaBlend", false),
    ("kForceNoAlphaTest", false),
    ("kRenderShadows", true),
    ("kRenderDecals", true),
    ("kUseSecondStage", true),
    ("kForceDebugTexture", false),
    ("kRenderParticleEffects", true),
    ("kRenderFloraShadows", true),
    ("kRenderTerrain", true),
    ("kShowUpdateRegions", false),
    ("kUseCursorEffects", true),
    ("kDrawLotTextures", true),
    ("kDrawLotFoundations", true),
    ("kDrawLotWalls", true),
    ("kForceTextureRepeat", false),
    ("kUseScreenShake", true),
    ("kRenderUI", true),
    ("kUseUpdateRectClipping", true),
    ("kUseVertexBuffers", true),
    ("kShowBoundingBoxes", false),
    ("kUseOverlayCulling", true),
    ("kRenderSnapshot", false),
    ("kNoAddSigned", false),
    ("kNoPartialBackingStoreCopies", false),
    ("kUseScreenFlash", true),
    ("kRenderAutomata", true),
    ("kPreferOpaque", false),
    ("kDisplayAlertBorders", true),
    ("kDrawLotOpaqueTextures", true),
    ("kUseViewCleanup", false),
    ("kDoAutoZoomAndRotationChanges", true),
];
const INTS: [(&str, i32, i32, i32); 24] = [
    ("kViewOffsetY", 0, 0, 0),
    ("kViewOffsetX", 0, 0, 0),
    ("kTextureBits", 32, 0, 0),
    ("kLODOffset", 0, 0, 0),
    ("kShadowDebug", 0, 0, 0),
    ("kMaxParticlesTarget", 10000, 0, 0),
    ("kParticleLODOffset", 0, 0, 0),
    ("kEffectPriorityLevel", 5, 1, 5),
    ("kBackingStoreMaxZoomAll", 5, 0, 5),
    ("kBackingStoreMaxZoomBuildingsProps", 5, 0, 5),
    ("kBackingStoreMaxZoomTerrain", 5, 0, 5),
    ("kBackingStoreMaxZoomFlora", 5, 0, 5),
    ("kShadowQuality", 2, 0, 0),
    ("kMinVehicleZoom", 3, 0, 0),
    ("kMinPedZoom", 4, 0, 0),
    ("kCursorType", 1, 0, 0),
    ("kDepthOffset", 2, 0, 0),
    ("kDebugTexture", 0, 0, 0),
    ("kDirtyRectMergeFrames", 4, 0, 0),
    ("kSoundDetail", 2, 0, 0),
    ("kBuildingVariety", 2, 0, 0),
    ("kBuildingLoaderSpeed", 1, 0, 0),
    ("kModelLODOffset", 0, 0, 0),
    ("kStringTextureCacheSize", 1024, 0, 0),
];
const FLOATS: [(&str, f32, f32, f32); 15] = [
    ("kParticleEffectsLOD", 5.0, 1.0, 10.0),
    ("kSplatTextureScale", 50.0, 1.0, 128.0),
    ("kTexBindMaxFree", 2.0, 0.0, 32.0),
    ("kParticleDensity", 1.0, 0.0, 0.0),
    ("kParticleDamping", 0.0, 0.0, 0.0),
    ("kParticleScale", 1.0, 0.0, 0.0),
    ("kLightingUpdateDelta", 0.0001, 0.0, 0.0),
    ("kShadowModelThreshold", 12.0, 0.0, 0.0),
    ("kDemolishModelThreshold", 12.0, 0.0, 0.0),
    ("kRenderModelThreshold", 6.0, 0.0, 0.0),
    ("kRenderModelThresholdScroll", 40.0, 0.0, 0.0),
    ("kParticleSizeThreshold", 300.0, 0.0, 0.0),
    ("kMaxVehiclePct", 1.0, 0.0, 0.0),
    ("kMaxPedPct", 1.0, 0.0, 0.0),
    ("kOpaqueUIAlphaValue", 0.55, 0.0, 0.0),
];

/// Clears the output, then appends the lowercase form of each uppercase character in the name. Bytes of 0x80 and above are never treated as uppercase.
/// The names are ASCII.
fn make_shortcut(name: &str) -> String {
    name.chars().filter(char::is_ascii_uppercase).map(|c| c.to_ascii_lowercase()).collect()
}

fn record<T>(id: usize, kname: &str, min: T, max: T) -> PropertyInfo<T> {
    // ctor: erase(0, 1), MakeShortcut(name, shortcut), tolower(name).
    let name = &kname[1..];
    PropertyInfo { id: id.trunc::<u32>(), shortcut: make_shortcut(name), name: name.to_ascii_lowercase(), min, max }
}

/// *`PropertyIDFromName` (:402/:532/:661): lowercase the argument, first record
/// whose name or (then) shortcut matches; -1 if none.
fn id_from_name<T>(v: &[PropertyInfo<T>], name: &str) -> i32 {
    let lc = name.to_ascii_lowercase();
    v.iter().position(|p| p.name == lc || p.shortcut == lc).map_or(-1, framework::cast::IntCast::trunc::<i32>)
}

impl RenderProperties {
    /// `new RenderProperties()` (`PreFrameWorkInit`; ctor :118).
    pub fn new() -> Rc<RenderProperties> {
        Rc::new(RenderProperties {
            bools: RefCell::new(BOOLS.iter().map(|b| b.1).collect()),
            ints: RefCell::new(INTS.iter().map(|r| r.1).collect()),
            floats: RefCell::new(FLOATS.iter().map(|r| r.1).collect()),
            bool_info: BOOLS.iter().enumerate().map(|(i, &(n, _))| record(i, n, false, false)).collect(),
            int_info: INTS.iter().enumerate().map(|(i, &(n, _, lo, hi))| record(i, n, lo, hi)).collect(),
            float_info: FLOATS.iter().enumerate().map(|(i, &(n, _, lo, hi))| record(i, n, lo, hi)).collect(),
        })
    }
    /// Returns the number of bool properties.
    pub fn num_bool_properties(&self) -> u32 {
        self.bool_info.len().trunc::<u32>()
    }
    /// Returns the number of int properties.
    pub fn num_int_properties(&self) -> u32 {
        self.int_info.len().trunc::<u32>()
    }
    /// Returns the number of float properties.
    pub fn num_float_properties(&self) -> u32 {
        self.float_info.len().trunc::<u32>()
    }
    /// Returns the bool property value at the given index, with no bounds check.
    pub fn bool_value(&self, id: u32) -> bool {
        self.bools.borrow()[id as usize]
    }
    /// Returns the int property value at the given index.
    pub fn int_value(&self, id: u32) -> i32 {
        self.ints.borrow()[id as usize]
    }
    /// Returns the float property value at the given index.
    pub fn float_value(&self, id: u32) -> f32 {
        self.floats.borrow()[id as usize]
    }
    /// Sets the bool property value at the given index.
    pub fn set_bool_value(&self, id: u32, v: bool) {
        self.bools.borrow_mut()[id as usize] = v;
    }
    /// Sets the int property value at the given index, without clamping to the property's min/max.
    pub fn set_int_value(&self, id: u32, v: i32) {
        self.ints.borrow_mut()[id as usize] = v;
    }
    /// Sets the float property value at the given index.
    pub fn set_float_value(&self, id: u32, v: f32) {
        self.floats.borrow_mut()[id as usize] = v;
    }
    /// Looks up the index of a bool property, checking each record's name and then its shortcut.
    pub fn bool_property_id_from_name(&self, name: &str) -> i32 {
        id_from_name(&self.bool_info, name)
    }
    /// Looks up the index of an int property, checking each record's name and then its shortcut.
    pub fn int_property_id_from_name(&self, name: &str) -> i32 {
        id_from_name(&self.int_info, name)
    }
    /// Looks up the index of a float property, checking each record's name and then its shortcut.
    pub fn float_property_id_from_name(&self, name: &str) -> i32 {
        id_from_name(&self.float_info, name)
    }
    /// Returns the name of the bool property with the given id.
    pub fn name_from_bool_property_id(&self, id: u32) -> String {
        self.bool_info[id as usize].name.clone()
    }
    /// Returns the name of the int property with the given id.
    pub fn name_from_int_property_id(&self, id: u32) -> String {
        self.int_info[id as usize].name.clone()
    }
    /// Returns the name of the float property with the given id.
    pub fn name_from_float_property_id(&self, id: u32) -> String {
        self.float_info[id as usize].name.clone()
    }
}

/// No static initialisation is needed: the constructor builds the properties from `BOOLS`, `INTS` and `FLOATS`.
pub fn render_properties_static_init() {}

impl framework::Object for RenderProperties {
    // Answers only interface ID 1 (the base unknown interface), adding a reference; other IDs are not answered.
    framework::interfaces! { RenderProperties {
        dyn framework::Object,
    } }
    // Reference counts are not tracked here: the `Rc` handles lifetime, and release takes no action on the last reference.
}

/// Implements the render properties interface; each method is the inherent method of the same name above.
impl av_iface::RenderPropertiesInterface for RenderProperties {
    fn num_bool_properties(&self) -> usize {
        RenderProperties::num_bool_properties(self) as usize
    }
    fn num_int_properties(&self) -> i32 {
        RenderProperties::num_int_properties(self).cast_signed()
    }
    fn num_float_properties(&self) -> i32 {
        RenderProperties::num_float_properties(self).cast_signed()
    }
    fn bool_value(&self, index: u32) -> bool {
        RenderProperties::bool_value(self, index)
    }
    fn int_value(&self, index: u32) -> i32 {
        RenderProperties::int_value(self, index)
    }
    fn float_value(&self, index: u32) -> f32 {
        RenderProperties::float_value(self, index)
    }
    fn set_bool_value(&self, index: u32, enabled: bool) {
        RenderProperties::set_bool_value(self, index, enabled);
    }
    fn set_int_value(&self, id: u32, int_value: i32) {
        RenderProperties::set_int_value(self, id, int_value);
    }
    fn set_float_value(&self, id: u32, float_value: f32) {
        RenderProperties::set_float_value(self, id, float_value);
    }
    fn bool_property_id_from_name(&self, name: &str) -> i32 {
        RenderProperties::bool_property_id_from_name(self, name)
    }
    fn int_property_id_from_name(&self, name: &str) -> i32 {
        RenderProperties::int_property_id_from_name(self, name)
    }
    fn float_property_id_from_name(&self, name: &str) -> i32 {
        RenderProperties::float_property_id_from_name(self, name)
    }
    fn name_from_bool_property_id(&self, id: u32) -> String {
        RenderProperties::name_from_bool_property_id(self, id)
    }
    fn name_from_int_property_id(&self, id: u32) -> String {
        RenderProperties::name_from_int_property_id(self, id)
    }
    fn name_from_float_property_id(&self, id: u32) -> String {
        RenderProperties::name_from_float_property_id(self, id)
    }
}
