//! `CLASSES`: the CLSIDs of this crate's COM classes whose object is an `Rc` with its own faces,
//! and their `COM_Create<Class>` constructors, the entries the director registers for them ([`CLASS_TABLE`](crate::res_lib_com_director::CLASS_TABLE) keeps all 25, in
//! order, for the director). For the test facade (`World::builder().classes(av_res::CLASSES)`,
//! docs/CONTRACT-TESTS.md). Not listed: the three resource factories (avenue's class table
//! hands them to the resource manager) and the standard entry views, which are `av_win` windows
//! without an `Object` of their own yet.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

use crate::res_lib_com_director::{self as reslib, ResourceLibCOMDirector as Director};

/// (CLSID, `COM_Create<Class>`), in the order of the director's `AddCls`.
pub const CLASSES: &[ComClass] = &[
    ComClass::new(reslib::CLSID_SC_EXEMPLAR_CACHE, || -> Rc<dyn Object> { Director::create_sc_exemplar_cache() }),
    ComClass::new(reslib::CLSID_SC_RESOURCE_CATALOG_VIEW, || -> Rc<dyn Object> {
        Director::createc_sc_resource_catalog_view()
    }),
    ComClass::new(reslib::CLSID_SC_RES_CATALOG_PICKER_VIEW, || -> Rc<dyn Object> {
        Director::createc_sc_res_catalog_picker_view()
    }),
    // cSC24BitRGBColorCustomizer (cSC24BitRGBColorCustomizer::Create)
    ComClass::new(reslib::CLSID_SC24_BIT_RGB_COLOR_CUSTOMIZER, || -> Rc<dyn Object> {
        crate::sc24_bit_rgb_color_customizer::SC24BitRGBColorCustomizer::create()
    }),
    // cSCResKeyTable (cSCResKeyTable::Create)
    ComClass::new(reslib::CLSID_SC_RES_KEY_TABLE, || -> Rc<dyn Object> { crate::res_key_table::ResKeyTable::create() }),
    // cSCResKeyTableEntryView (cSCResKeyTableEntryView::Create)
    ComClass::new(reslib::CLSID_SC_RES_KEY_TABLE_ENTRY_VIEW, || -> Rc<dyn Object> {
        crate::res_key_table_entry_view::ResKeyTableEntryView::create()
    }),
    ComClass::new(reslib::CLSID_NSCRES_FILE_PARSER, || -> Rc<dyn Object> {
        crate::res_command_parser::FileParser::new()
    }),
];
