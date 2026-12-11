//! The resource key picker, used as a value editor. It wraps the catalog view as its `base` field
//! (an `Rc<SCResourceCatalogView>`) and keeps a variant whose data block holds three u32 values:
//! group, type and instance. Virtual calls go through `catalog`, which is the same object as
//! `base` unless a test injects another.
//! Unlike the original game, the interface lookup returns `base`, not the picker itself, for the
//! window and catalog-view interface IDs, since both are views of the same underlying object. The
//! variant comes from the `property_view::new_variant` seam because the framework has no concrete
//! `VariantInterface` yet.

use std::rc::Rc;

use av_iface::*;
use av_win::win::{WinInterface, WinRef};
use framework::string::EngineString;

use crate::property_view::new_variant;
use crate::resource_catalog_view::ResourceCatalogView;

/// Class ID under which the COM director registers the picker view.
pub const CLSID_SC_RES_CATALOG_PICKER_VIEW: u32 = 0x671e9725;
/// The IID that interface lookup accepts for this view before forwarding other IDs to the catalog.
pub const IID_SC_RES_CATALOG_PICKER_VIEW: u32 = 0x06c5ff7b;
/// Size in bytes of the picker object, as allocated by the factory.
pub const SIZEOF_SC_RES_CATALOG_PICKER_VIEW: usize = 0x1d8;

/// cSCResCatalogPickerView.
pub struct ResCatalogPickerView {
    /// The resource catalog view, with the window object embedded inside it.
    pub base: Rc<ResourceCatalogView>,
    /// The interface that `SetValue` and `GetValue` call through: `base`, or a fake injected by
    /// `with_parts`.
    catalog: Rc<dyn ResourceCatalogViewInterface>,
    /// The variant, whose data block is three u32 values: group, type and instance.
    pub value: Rc<dyn VariantInterface>,
}

impl ResCatalogPickerView {
    /// Constructs the base catalog view and a new empty variant to hold the selected key.
    pub fn new() -> Rc<ResCatalogPickerView> {
        let base = ResourceCatalogView::new();
        let catalog: Rc<dyn ResourceCatalogViewInterface> = base.clone();
        Self::with_parts(base, catalog, new_variant())
    }

    /// The same constructor with the given parts (test seam: a fake `catalog` and the VariantValue).
    pub fn with_parts(
        base: Rc<ResourceCatalogView>,
        catalog: Rc<dyn ResourceCatalogViewInterface>,
        value: Rc<dyn VariantInterface>,
    ) -> Rc<ResCatalogPickerView> {
        Rc::new(ResCatalogPickerView { base, catalog, value })
    }

    /// Initialises the base catalog view.
    pub fn init(&self) -> bool {
        WinInterface::init(&*self.base)
    }

    /// Copies the given value into the variant, then configures the base view: read-only off, standalone off, type filter set from `data[1]`, and, as the final call, group filter set from `data[0]`.
    /// The data pointer is reread at each use. If the variant has no data, this panics.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
        self.catalog.set_read_only(false);
        self.catalog.set_standalone(false);
        self.catalog.set_filter_for_type(self.data(1));
        self.catalog.set_filter_for_group(self.data(0));
    }

    /// Zeroes a local key and asks the base view for its selected key (the return value is ignored). Writes group, type and instance into the variant's data at indices 0, 1 and 2, then copies the variant into `out`.
    pub fn get_value(&self, out: &dyn VariantInterface) {
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        self.catalog.get_selected_key(&mut key);
        self.set_data(0, key.group_id);
        self.set_data(1, key.type_id);
        self.set_data(2, key.instance_id);
        out.copy_from(&*self.value);
    }

    /// Always writes -1 to the property ID.
    pub fn get_property_id(&self, out: &mut u32) {
        *out = u32::MAX;
    }

    /// Does nothing; the property ID cannot be set.
    pub fn set_property_id(&self, _id: u32) {}

    /// Does nothing; additional view parameters are ignored.
    pub fn set_additional_view_parameters(&self, _params: &EngineString) {}

    /// Returns the window interface of the base view, which `base` contains.
    pub fn as_igz_win(&self) -> WinRef {
        self.base.clone()
    }

    /// Reads the i-th u32 from the data block referenced by the variant.
    fn data(&self, i: usize) -> u32 {
        let values = self.value.uint32_values();
        assert!(!values.is_empty(), "cRZVariant without data (the original reads a null address)");
        // The variant holds 3 u32 (SetValue/GetValue only touch [0..3]) and `i < 3`.
        values[i]
    }

    fn set_data(&self, i: usize, v: u32) {
        let mut values = self.value.uint32_values();
        assert!(!values.is_empty(), "cRZVariant without data (the original reads a null address)");
        // As in `data`, `i < 3` keeps the index inside the variant's 3 u32.
        values[i] = v;
        self.value.set_uint32_values(&values);
    }
}

impl Drop for ResCatalogPickerView {
    /// Nothing extra to do; the variant and base view are dropped with their fields.
    fn drop(&mut self) {}
}

impl Object for ResCatalogPickerView {
    // The picker's own interface ID returns this object. All other IDs are forwarded to the base catalog view, which answers for the catalog and window interfaces. `AddRef` and `Release` use the base window's count through the `Rc`, with the default Object behaviour.
    framework::interfaces! { ResCatalogPickerView {
        dyn ValueEditView,
        dyn ResourceCatalogViewInterface => |o| o.base.clone() as Rc<dyn ResourceCatalogViewInterface>,
        // av_win's windows answer MessageTarget (0xe98b2f57, av_win's
        // IID_GZWIN_BASE) with the window itself; Window has no MessageTarget impl to face
        id <dyn av_win::rz::MessageTarget as framework::object::InterfaceId>::IID => |o| o.base.clone() as framework::DynObj,
        dyn Object,
        dyn WinInterface => |o| o.base.clone() as Rc<dyn WinInterface>,
    } }
}

impl ValueEditView for ResCatalogPickerView {
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        Some(ResCatalogPickerView::as_igz_win(self))
    }
    fn set_property_id(&self, id: u32) {
        ResCatalogPickerView::set_property_id(self, id);
    }
    fn get_property_id(&self, id: &mut u32) {
        ResCatalogPickerView::get_property_id(self, id);
    }
    fn set_value(&self, value: &dyn VariantInterface) {
        ResCatalogPickerView::set_value(self, value);
    }
    fn get_value(&self, value: &dyn VariantInterface) {
        ResCatalogPickerView::get_value(self, value);
    }
    fn set_additional_view_parameters(&self, params: &EngineString) {
        ResCatalogPickerView::set_additional_view_parameters(self, params);
    }
}
