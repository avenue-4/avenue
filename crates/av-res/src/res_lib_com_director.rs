//! Director for the resource library. Its constructor registers 25 classes with the base director. `OnStart` fetches the exemplar cache from the COM registry, installs it as a service, and registers the director as a framework hook. `PreAppInit` registers the exemplar and cohort factories with the resource manager.
//! `GetFramework()` and `COM()` map to the game context: `ctx().fw()`, `ctx().create`, `ctx().service` and `ctx().add_system_service`.
//! The base class table holds `fn() -> Box<dyn Object>`. Each Create function returns the Rust object (`Rc<T>` or `T`), and an adapter ([`ComRc`], [`ComWin`], [`ComPersistFactory`]) performs the interface lookup for `GetClassObject`.

use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;

use av_lib::sc_res_exemplar_factory::ResExemplarFactory;
use av_scene3d::res_sprite_anim::ResSpriteAnimFactory;
use av_win::win::{WinInterface, Window};
use framework::Object;
use framework::class_registry::COMDllDirector;
use framework::class_registry::ClsId;

use crate::color_sequence_entry_view::ColorSequenceEntryView;
use crate::exemplar_cache::ExemplarCache;
use crate::happiness_curve_entry_view::{GeneralResponseCurveEntryView, HappinessCurveEntryView};
use crate::property_view::new_variant;
use crate::res_catalog_picker_view::ResCatalogPickerView;
use crate::res_command_parser::FileParser;
use crate::res_exemplar::ResExemplarCohortFactory;
use crate::res_key_table::ResKeyTable;
use crate::res_key_table_entry_view::ResKeyTableEntryView;
use crate::resource_catalog_view::ResourceCatalogView;
use crate::sc24_bit_rgb_color_customizer::SC24BitRGBColorCustomizer;
use crate::standard_type_entry_views::{
    SC16ColumnGridEntryView, SCBoolTextEntryView, SCFloat32TextEntryView, SCSint8TextEntryView, SCSint32TextEntryView,
    SCSint64TextEntryView, SCStringEntryView, SCUint8ComboBoxEntryView, SCUint8TextEntryView,
    SCUint32ComboBoxEntryView, SCUint32SpinnerEntryView, SCUint32TextEntryView, StandardTypeEntryView,
};

/// Director ID returned by `GetDirectorID()`: 0x84fe3294 (-2063715692 as a signed value).
pub const DIRECTOR_ID: u32 = 0x84fe_3294;
/// Size in bytes of the director object.
pub const SIZEOF_RESOURCE_LIB_COM_DIRECTOR: usize = 0x50;

/// Class ID of the resource exemplar factory, registered with the director.
pub const CLSID_SC_RES_EXEMPLAR_FACTORY: u32 = 0x4534_29b3;
/// Class ID of the resource exemplar cohort factory, registered with the director.
pub const CLSID_SC_RES_EXEMPLAR_COHORT_FACTORY: u32 = 0x0534_29c8;
/// Class ID of the exemplar cache, registered with the director.
pub const CLSID_SC_EXEMPLAR_CACHE: u32 = 0x252e_a0df;
/// Class ID of the resource catalog view, registered with the director.
pub const CLSID_SC_RESOURCE_CATALOG_VIEW: u32 = 0x1a36_8ed8;
/// Class ID of the uint32 combo-box entry view, registered with the director.
pub const CLSID_SC_UINT32_COMBO_BOX_ENTRY_VIEW: u32 = 0x8739_dfc1;
/// Class ID of the uint8 combo-box entry view, registered with the director.
pub const CLSID_SC_UINT8_COMBO_BOX_ENTRY_VIEW: u32 = 0x87c3_4eda;
/// Class ID of the color sequence entry view, registered with the director.
pub const CLSID_SC_COLOR_SEQUENCE_ENTRY_VIEW: u32 = 0xca0c_b10f;
/// Class ID of the happiness curve entry view, registered with the director.
pub const CLSID_SC_HAPPINESS_CURVE_ENTRY_VIEW: u32 = 0x071e_971b;
/// Class ID of the general response curve entry view, registered with the director.
pub const CLSID_SC_GENERAL_RESPONSE_CURVE_ENTRY_VIEW: u32 = 0xe8dd_a013;
/// Class ID of the resource catalog picker view, registered with the director.
pub const CLSID_SC_RES_CATALOG_PICKER_VIEW: u32 = 0x671e_9725;
/// Class ID of the string entry view, registered with the director.
pub const CLSID_SC_STRING_ENTRY_VIEW: u32 = 0x671e_972a;
/// Class ID of the sint64 text entry view, registered with the director.
pub const CLSID_SC_SINT64_TEXT_ENTRY_VIEW: u32 = 0x490e_01a7;
/// Class ID of the uint32 text entry view, registered with the director.
pub const CLSID_SC_UINT32_TEXT_ENTRY_VIEW: u32 = 0xc71e_972f;
/// Class ID of the sint32 text entry view, registered with the director.
pub const CLSID_SC_SINT32_TEXT_ENTRY_VIEW: u32 = 0x471e_9733;
/// Class ID of the sint8 text entry view, registered with the director.
pub const CLSID_SC_SINT8_TEXT_ENTRY_VIEW: u32 = 0x471e_9737;
/// Class ID of the uint8 text entry view, registered with the director.
pub const CLSID_SC_UINT8_TEXT_ENTRY_VIEW: u32 = 0xc71e_973c;
/// Class ID of the float32 text entry view, registered with the director.
pub const CLSID_SC_FLOAT32_TEXT_ENTRY_VIEW: u32 = 0xc71e_9740;
/// Class ID of the uint32 spinner entry view, registered with the director.
pub const CLSID_SC_UINT32_SPINNER_ENTRY_VIEW: u32 = 0x871e_9744;
/// Class ID of the 24-bit RGB color customizer, registered with the director.
pub const CLSID_SC24_BIT_RGB_COLOR_CUSTOMIZER: u32 = 0xa73b_81f0;
/// Class ID of the resource key table, registered with the director.
pub const CLSID_SC_RES_KEY_TABLE: u32 = 0x6733_6285;
/// Class ID of the resource key table entry view, registered with the director.
pub const CLSID_SC_RES_KEY_TABLE_ENTRY_VIEW: u32 = 0xa784_7d6a;
/// Class ID of the bool text entry view, registered with the director.
pub const CLSID_SC_BOOL_TEXT_ENTRY_VIEW: u32 = 0x47c3_5afc;
/// Class ID of the 16-column grid entry view, registered with the director.
pub const CLSID_SC16_COLUMN_GRID_ENTRY_VIEW: u32 = 0x0a09_ac46;
/// Class ID of the sprite animation factory, registered with the director.
pub const CLSID_S3D_RES_SPRITE_ANIM_FACTORY: u32 = 0x69b6_f01c;
/// Class ID of the resource file parser.
pub const CLSID_NSCRES_FILE_PARSER: u32 = 0x5cf9_459a;

/// `PreAppInit`: o SysServPtr<PersistResourceManagerInterface, 1701547772, 90935406>.
pub const SERVICE_PERSIST_RESOURCE_MANAGER: u32 = 0x056b_906e;
pub const IID_IGZ_PERSIST_RESOURCE_MANAGER: u32 = 0x656b_8efc;
/// `PreAppInit`: o tipo de recurso do exemplar (1697917002) e do cohort (87304289).
pub const TYPE_EXEMPLAR: u32 = 0x6534_284a;
pub const TYPE_EXEMPLAR_COHORT: u32 = 0x0534_2861;
/// `OnStart`: GetClassObject(623812831, 679458455): o SystemServiceInterface do cache.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287f_b697;
/// Interface ID of the persist resource factory interface.
pub const IID_IGZ_PERSIST_RESOURCE_FACTORY: u32 = 0xa56b_8f17;

// // ---------------------------------------------------------------------------------------------
// Adapters for the base class table
// // ---------------------------------------------------------------------------------------------

/// A port COM object (`Rc<T: Object>`) as the table's `Box<dyn Object>`: every face is the
/// object's (its interface lookup), the count the `Rc`'s.
pub struct ComRc(pub Rc<dyn Object>);

impl Object for ComRc {
    // The box is the boundary of the director's `Box<dyn Object>` factories: its
    // The interface lookup asks the object through its `Rc` (the T: Rc classes answer only there).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        Rc::clone(&self.0).by_id(iid)
    }
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        std::rc::Rc::clone(&self.0).sync_role(handle, want)
    }
}

/// A value-edit window exposed as a COM object, answering the unknown and window interfaces.
/// Used for views that have no interfaces of their own. The standard entry views answer the value-edit view interface themselves.
pub struct ComWin {
    win: Rc<dyn WinInterface>,
}

impl ComWin {
    pub fn new(win: Rc<dyn WinInterface>) -> Rc<ComWin> {
        Rc::new(ComWin { win })
    }
    /// The window.
    pub fn window(&self) -> Rc<dyn WinInterface> {
        self.win.clone()
    }
}

impl Object for ComWin {
    framework::interfaces! { ComWin {
        dyn Object,
        dyn WinInterface => |o| o.win.clone(),
    } }
}

/// A persist resource factory wrapper, which has no unknown interface of its own, exposed as a COM object with the unknown interface.
/// Its persist-factory interface comes from the avenue adapter in `com/classes_misc.rs`, which the director's table registers in place of these three entries.
pub struct ComPersistFactory<T: 'static> {
    pub factory: T,
}

impl<T: 'static> ComPersistFactory<T> {
    pub fn new(factory: T) -> Rc<Self> {
        Rc::new(ComPersistFactory { factory })
    }
}

impl<T: 'static> Object for ComPersistFactory<T> {
    framework::interfaces! { ComPersistFactory<T> {
        dyn Object,
    } }
}

fn com_rc<T: Object>(o: Rc<T>) -> Box<dyn Object> {
    Box::new(ComRc(o))
}

fn com_win<T: WinInterface>(o: Rc<T>) -> Box<dyn Object> {
    Box::new(ComRc(ComWin::new(o)))
}

// ---------------------------------------------------------------------------------------------
// As fábricas estáticas (AddCls tipo 1)
// ---------------------------------------------------------------------------------------------

/// Shared body of the default view factories. Allocates a 384-byte object, builds the standard type entry view, and returns its value-edit view part as an `Rc`.
/// The variant comes from `property_view::new_variant`.
macro_rules! standard_entry_view_factory {
    ($(#[$m:meta])* $f:ident -> $t:ty) => {
        $(#[$m])*
        pub fn $f() -> Rc<$t> {
            <$t>::with_base(Window::default(), StandardTypeEntryView::new(), new_variant())
        }
    };
}

impl ResourceLibCOMDirector {
    /// Creates a new exemplar factory instance.
    pub fn create_sc_res_exemplar_factory() -> ResExemplarFactory {
        ResExemplarFactory::new()
    }

    /// Creates a new exemplar cohort factory instance.
    pub fn create_sc_res_exemplar_cohort_factory() -> ResExemplarCohortFactory {
        ResExemplarCohortFactory::new()
    }

    /// Creates a new exemplar cache, returned as an `Rc`.
    pub fn create_sc_exemplar_cache() -> Rc<ExemplarCache> {
        ExemplarCache::new()
    }

    /// Creates a new resource catalog view, returned as an `Rc`.
    pub fn createc_sc_resource_catalog_view() -> Rc<ResourceCatalogView> {
        ResourceCatalogView::new()
    }

    /// Constructs the happiness curve entry view inline, via [`HappinessCurveEntryView::new`].
    pub fn createc_sc_happiness_curve_entry_view() -> Rc<HappinessCurveEntryView> {
        HappinessCurveEntryView::new()
    }

    /// Creates a general response curve entry view and returns its value-edit view part.
    pub fn createc_sc_general_response_curve_entry_view() -> Rc<GeneralResponseCurveEntryView> {
        GeneralResponseCurveEntryView::new()
    }

    /// Creates a new resource catalog picker view.
    pub fn createc_sc_res_catalog_picker_view() -> Rc<ResCatalogPickerView> {
        ResCatalogPickerView::new()
    }

    standard_entry_view_factory! {
        createc_sc_string_entry_view -> SCStringEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for signed 64-bit integers (`SCSint64TextEntryView`).
        createc_sc_sint64_text_entry_view -> SCSint64TextEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for unsigned 32-bit integers (`SCUint32TextEntryView`).
        createc_sc_uint32_text_entry_view -> SCUint32TextEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for signed 32-bit integers (`SCSint32TextEntryView`).
        createc_sc_sint32_text_entry_view -> SCSint32TextEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for signed 8-bit integers (`SCSint8TextEntryView`).
        createc_sc_sint8_text_entry_view -> SCSint8TextEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for unsigned 8-bit integers (`SCUint8TextEntryView`).
        createc_sc_uint8_text_entry_view -> SCUint8TextEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for 32-bit floats (`SCFloat32TextEntryView`).
        createc_sc_float32_text_entry_view -> SCFloat32TextEntryView
    }
    standard_entry_view_factory! {
        /// Creates a spinner entry view for unsigned 32-bit integers (`SCUint32SpinnerEntryView`).
        createc_sc_uint32_spinner_entry_view -> SCUint32SpinnerEntryView
    }
    standard_entry_view_factory! {
        /// Creates a text entry view for booleans (`SCBoolTextEntryView`).
        createc_sc_bool_text_entry_view -> SCBoolTextEntryView
    }

    /// Returns a freshly constructed sprite animation factory.
    pub fn create_res_sprite_anim_factory() -> ResSpriteAnimFactory {
        ResSpriteAnimFactory::new()
    }
}

/// Creates one registered class.
type ClassFactory = fn() -> Box<dyn Object>;

/// The class table: 25 (CLSID, factory) pairs, registered in this order.
pub const CLASS_TABLE: [(ClsId, ClassFactory); 25] = [
    (CLSID_SC_RES_EXEMPLAR_FACTORY, || {
        com_rc(ComPersistFactory::new(ResourceLibCOMDirector::create_sc_res_exemplar_factory()))
    }),
    (CLSID_SC_RES_EXEMPLAR_COHORT_FACTORY, || {
        com_rc(ComPersistFactory::new(ResourceLibCOMDirector::create_sc_res_exemplar_cohort_factory()))
    }),
    (CLSID_SC_EXEMPLAR_CACHE, || com_rc(ResourceLibCOMDirector::create_sc_exemplar_cache())),
    (CLSID_SC_RESOURCE_CATALOG_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_resource_catalog_view())),
    (CLSID_SC_UINT32_COMBO_BOX_ENTRY_VIEW, || com_rc(SCUint32ComboBoxEntryView::create())),
    (CLSID_SC_UINT8_COMBO_BOX_ENTRY_VIEW, || com_rc(SCUint8ComboBoxEntryView::create())),
    (CLSID_SC_COLOR_SEQUENCE_ENTRY_VIEW, || com_win(ColorSequenceEntryView::create())),
    (CLSID_SC_HAPPINESS_CURVE_ENTRY_VIEW, || com_win(ResourceLibCOMDirector::createc_sc_happiness_curve_entry_view())),
    (CLSID_SC_GENERAL_RESPONSE_CURVE_ENTRY_VIEW, || {
        com_win(ResourceLibCOMDirector::createc_sc_general_response_curve_entry_view())
    }),
    (CLSID_SC_RES_CATALOG_PICKER_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_res_catalog_picker_view())),
    (CLSID_SC_STRING_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_string_entry_view())),
    (CLSID_SC_SINT64_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_sint64_text_entry_view())),
    (CLSID_SC_UINT32_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_uint32_text_entry_view())),
    (CLSID_SC_SINT32_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_sint32_text_entry_view())),
    (CLSID_SC_SINT8_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_sint8_text_entry_view())),
    (CLSID_SC_UINT8_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_uint8_text_entry_view())),
    (CLSID_SC_FLOAT32_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_float32_text_entry_view())),
    (CLSID_SC_UINT32_SPINNER_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_uint32_spinner_entry_view())),
    (CLSID_SC24_BIT_RGB_COLOR_CUSTOMIZER, || com_rc(SC24BitRGBColorCustomizer::create())),
    (CLSID_SC_RES_KEY_TABLE, || com_rc(ResKeyTable::create())),
    (CLSID_SC_RES_KEY_TABLE_ENTRY_VIEW, || com_rc(ResKeyTableEntryView::create())),
    (CLSID_SC_BOOL_TEXT_ENTRY_VIEW, || com_rc(ResourceLibCOMDirector::createc_sc_bool_text_entry_view())),
    (CLSID_SC16_COLUMN_GRID_ENTRY_VIEW, || com_rc(SC16ColumnGridEntryView::create())),
    (CLSID_S3D_RES_SPRITE_ANIM_FACTORY, || {
        com_rc(ComPersistFactory::new(ResourceLibCOMDirector::create_res_sprite_anim_factory()))
    }),
    // Factory for the file parser: constructs a new `FileParser` and wraps it with `com_rc`.
    (CLSID_NSCRES_FILE_PARSER, || com_rc(FileParser::new())),
];

// ---------------------------------------------------------------------------------------------
// O director
// ---------------------------------------------------------------------------------------------

/// The resource library's COM director: a plain DLL director with no members of its own.
pub struct ResourceLibCOMDirector {
    me: Weak<ResourceLibCOMDirector>,
    /// Base COM DLL director: the reference count, the path, the COM object, the framework
    /// object, the list of child directories, and the table of classes.
    pub base: COMDllDirector,
}

impl ResourceLibCOMDirector {
    /// Builds the director: runs the base constructor, then registers each of the 25 class-table entries in order, the file parser CLSID last.
    pub fn new() -> Rc<Self> {
        let mut base = COMDllDirector::new();
        for (clsid, f) in CLASS_TABLE {
            base.add_class(clsid, f);
        }
        Rc::new_cyclic(|me| Self { me: me.clone(), base })
    }

    /// Looks up the class object for the system service and registers it with the framework as a system service, then releases the local reference.
    /// Then registers this director as a framework hook and returns true.
    /// The argument is unused. The COM and framework handles are not null-checked; `ctx().fw()` panics if the framework is absent.
    pub fn on_start(&self) -> bool {
        let fw = ctx().fw();
        if let Some(cache) = ctx().create::<ExemplarCache>(CLSID_SC_EXEMPLAR_CACHE) {
            // Registered system services are kept in the framework's lists and an ID map, which is what the exemplar cache service lookup reads.
            let unknown: Rc<dyn Object> = cache.clone();
            ctx().add_system_service(&fw, cache, unknown);
        }
        let me: Rc<dyn av_base::FrameWorkHooks> = self.me.upgrade().expect("the director is alive");
        fw.add_hook(me);
        true
    }

    /// Returns the director's fixed ID, `0x84fe3294`.
    pub fn get_director_id(&self) -> u32 {
        DIRECTOR_ID
    }

    /// Returns true without doing any work.
    pub fn pre_frame_work_init(&self) -> bool {
        true
    }

    /// Looks up the persist resource manager among the framework's system services.
    /// If there is no framework or no resource manager, returns false.
    /// Otherwise registers two object factories, ignoring their results: ID `0x453429b3` with type `0x6534284a` (exemplar), and ID `0x53429c8` with type `0x5342861` (cohort). Returns true.
    /// The resource manager reference is released when the pointer goes out of scope.
    pub fn pre_app_init(&self) -> bool {
        if ctx().try_fw().is_none() {
            return false;
        }
        let Some(rm) = ctx().try_rm_service() else {
            return false;
        };
        rm.register_object_factory(CLSID_SC_RES_EXEMPLAR_FACTORY, TYPE_EXEMPLAR, None);
        rm.register_object_factory(CLSID_SC_RES_EXEMPLAR_COHORT_FACTORY, TYPE_EXEMPLAR_COHORT, None);
        true
    }

    /// Returns true without doing any work. This exists only in Avenue: when a mod turns exemplar patching on,
    /// the patch index is built here, once every plugin file is registered ([`crate::exemplar_patches::load`]).
    pub fn post_app_init(&self) -> bool {
        crate::exemplar_patches::load();
        true
    }

    /// Returns true without doing any work.
    pub fn pre_app_shutdown(&self) -> bool {
        true
    }

    /// Returns true without doing any work.
    pub fn post_app_shutdown(&self) -> bool {
        true
    }

    /// Returns true without doing any work.
    pub fn post_system_service_shutdown(&self) -> bool {
        true
    }

    /// Returns true without doing any work.
    pub fn abortive_quit(&self) -> bool {
        true
    }

    /// Returns true without doing any work.
    pub fn on_install(&self) -> bool {
        true
    }
}

/// The framework hooks subobject that `OnStart` registers: the three hooks that the
/// `av_base::Framework` calls.
impl av_base::FrameWorkHooks for ResourceLibCOMDirector {
    fn pre_framework_init(&self) {
        self.pre_frame_work_init();
    }
    fn pre_app_init(&self) {
        ResourceLibCOMDirector::pre_app_init(self);
    }
    fn post_app_init(&self) {
        ResourceLibCOMDirector::post_app_init(self);
    }
}

/// The destructor body is empty; the base director's destructor runs automatically when the base field is dropped.
impl Drop for ResourceLibCOMDirector {
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests;
