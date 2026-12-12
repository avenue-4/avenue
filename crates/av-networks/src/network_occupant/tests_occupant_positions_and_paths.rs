//! Tests for the 21 method bodies of the network occupant. Pure methods run on a raw 672-byte object with its real vtable installed, so `IsUsable`, `IsIntersection` and `SetUsable` go through the real virtual calls.
//! Methods that touch the property holder or occupant use fakes: a property holder at offset 0x18, a property, a variant, and an occupant at offset 0x8. The variant fakes stand in for the variant type and print the dword at offset 0x8, as the test driver does.
use super::*;
use std::collections::BTreeSet;
use std::ffi::{c_char, c_void};
use std::fmt::Write as _;

// ---- holder / occupant fakes -----------------------------------------------------------
thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static VALUE: Cell<u32> = const { Cell::new(0) };
    static HAS_PROP: Cell<bool> = const { Cell::new(false) };
    static FLAGS: Cell<u32> = const { Cell::new(0) };
}
macro_rules! unknown {
    ($t:ty) => {
        impl Object for $t {}
    };
}
struct FakeVar(std::cell::Cell<u32>);
unknown!(FakeVar);
impl VariantInterface for FakeVar {
    fn as_uint32(&self) -> *mut u32 {
        self.0.as_ptr()
    }
    fn get_type(&self) -> u32 {
        unreachable!("get_type")
    }
    fn get_count(&self) -> u32 {
        unreachable!("get_count")
    }
    fn erase(&self) -> bool {
        unreachable!("erase")
    }
    fn copy_from(&self, _other: &dyn VariantInterface) -> bool {
        unreachable!("copy_from")
    }
    fn create_copy(&self, _out_variant: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        unreachable!("create_copy")
    }
    fn can_get_val(&self, _get_val: u32) -> bool {
        unreachable!("can_get_val")
    }
    fn get_val_bool(&self, _out_val_bool: &mut bool) -> u32 {
        unreachable!("get_val_bool")
    }
    fn get_val_bool_2(&self) -> bool {
        unreachable!("get_val_bool_2")
    }
    fn set_val_bool(&self, _val_bool: bool) -> u32 {
        unreachable!("set_val_bool")
    }
    fn get_val_uint8(&self, _out_val_uint8_ref: &mut u8) -> u32 {
        unreachable!("get_val_uint8")
    }
    fn get_val_uint8_2(&self) -> u8 {
        unreachable!("get_val_uint8_2")
    }
    fn set_val_uint8(&self, _val_uint8: u8) -> u32 {
        unreachable!("set_val_uint8")
    }
    fn get_val_sint8(&self, _out_val_sint8_ref: &mut i8) -> u32 {
        unreachable!("get_val_sint8")
    }
    fn get_val_sint8_2(&self) -> i8 {
        unreachable!("get_val_sint8_2")
    }
    fn set_val_sint8(&self, _val_sint8: i8) -> u32 {
        unreachable!("set_val_sint8")
    }
    fn get_val_uint16(&self, _out_val_uint16: &mut u16) -> u32 {
        unreachable!("get_val_uint16")
    }
    fn get_val_uint16_2(&self) -> u16 {
        unreachable!("get_val_uint16_2")
    }
    fn set_val_uint16(&self, _val_uint16: u16) -> u32 {
        unreachable!("set_val_uint16")
    }
    fn get_val_sint16(&self, _out_val_sint16: &mut i16) -> u32 {
        unreachable!("get_val_sint16")
    }
    fn get_val_sint16_2(&self) -> i16 {
        unreachable!("get_val_sint16_2")
    }
    fn set_val_sint16(&self, _val_sint16: i16) -> u32 {
        unreachable!("set_val_sint16")
    }
    fn get_val_uint32(&self, _out_val_uint32: &mut u32) -> u32 {
        unreachable!("get_val_uint32")
    }
    fn get_val_uint32_2(&self) -> u32 {
        unreachable!("get_val_uint32_2")
    }
    fn set_val_uint32(&self, _val_uint32: u32) -> u32 {
        unreachable!("set_val_uint32")
    }
    fn get_val_sint32(&self, _out_val_sint32: &mut i32) -> u32 {
        unreachable!("get_val_sint32")
    }
    fn get_val_sint32_2(&self) -> i32 {
        unreachable!("get_val_sint32_2")
    }
    fn set_val_sint32(&self, _val_sint32: i32) -> u32 {
        unreachable!("set_val_sint32")
    }
    fn get_val_uint64(&self, _out_val_uint64: &mut u64) -> u32 {
        unreachable!("get_val_uint64")
    }
    fn get_val_uint64_2(&self) -> u64 {
        unreachable!("get_val_uint64_2")
    }
    fn set_val_uint64(&self, _val_uint64: u64) -> u32 {
        unreachable!("set_val_uint64")
    }
    fn get_val_sint64(&self, _out_val_sint64: &mut i64) -> u32 {
        unreachable!("get_val_sint64")
    }
    fn get_val_sint64_2(&self) -> i64 {
        unreachable!("get_val_sint64_2")
    }
    fn set_val_sint64(&self, _val_sint64: i64) -> u32 {
        unreachable!("set_val_sint64")
    }
    fn get_val_uint_ptr(&self, _out_val_uint_ptr: &mut usize) -> u32 {
        unreachable!("get_val_uint_ptr")
    }
    fn get_val_uint_ptr_2(&self) -> usize {
        unreachable!("get_val_uint_ptr_2")
    }
    fn set_val_uint_ptr(&self, _val_uint_ptr: usize) -> u32 {
        unreachable!("set_val_uint_ptr")
    }
    fn get_val_float32(&self, _out_val_float32: &mut f32) -> u32 {
        unreachable!("get_val_float32")
    }
    fn get_val_float32_2(&self) -> f32 {
        unreachable!("get_val_float32_2")
    }
    fn set_val_float32(&self, _val_float32: f32) {
        unreachable!("set_val_float32")
    }
    fn get_val_float64(&self, _out_val_float64: &mut f64) -> u32 {
        unreachable!("get_val_float64")
    }
    fn get_val_float64_2(&self) -> f64 {
        unreachable!("get_val_float64_2")
    }
    fn set_val_float64(&self, _new_float64: f64) {
        unreachable!("set_val_float64")
    }
    fn get_val_char(&self, _out_char: &mut i8) -> u32 {
        unreachable!("get_val_char")
    }
    fn get_val_char_2(&self) -> i8 {
        unreachable!("get_val_char_2")
    }
    fn set_val_char(&self, _new_char: i8) -> u32 {
        unreachable!("set_val_char")
    }
    fn get_val_rz_unicode_char(&self, _out_unicode_char: &mut u16) -> u32 {
        unreachable!("get_val_rz_unicode_char")
    }
    fn get_val_rz_unicode_char_2(&self) -> u16 {
        unreachable!("get_val_rz_unicode_char_2")
    }
    fn set_val_rz_unicode_char(&self, _new_unicode_char: u16) -> u32 {
        unreachable!("set_val_rz_unicode_char")
    }
    fn get_val_rz_char(&self, _out_rz_char: &mut i8) -> u32 {
        unreachable!("get_val_rz_char")
    }
    fn get_val_rz_char_2(&self) -> i8 {
        unreachable!("get_val_rz_char_2")
    }
    fn set_val_rz_char(&self, _new_rz_char: i8) -> u32 {
        unreachable!("set_val_rz_char")
    }
    fn get_val_void_ptr(&self, _out_void_ptr: &mut *mut c_void) -> bool {
        unreachable!("get_val_void_ptr")
    }
    fn get_val_void_ptr_2(&self) -> *mut c_void {
        unreachable!("get_val_void_ptr_2")
    }
    fn set_val_void_ptr(&self, _new_void_ptr: *mut c_void) -> u32 {
        unreachable!("set_val_void_ptr")
    }
    fn create_val_string(&self, _out_string: &mut Option<EngineString>) -> bool {
        unreachable!("create_val_string")
    }
    fn get_val_string(&self, _out_string: &mut EngineString) {
        unreachable!("get_val_string")
    }
    fn set_val_string(&self, _string: &EngineString) {
        unreachable!("set_val_string")
    }
    fn get_val_void(&self, _out_data: *mut c_void, _out_val_void: &mut u32) -> bool {
        unreachable!("get_val_void")
    }
    fn set_val_void(&self, _value_ptr: *const c_void, _val_void_size: u32) {
        unreachable!("set_val_void")
    }
    fn get_val_unknown(&self, _iid: u32, _out_unknown: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("get_val_unknown")
    }
    fn get_val_unknown_2(&self) -> Option<Rc<dyn Object>> {
        unreachable!("get_val_unknown_2")
    }
    fn set_val_unknown(&self, _unknown_ref: Option<&Rc<dyn Object>>) -> u32 {
        unreachable!("set_val_unknown")
    }
    fn as_bool(&self) -> *mut bool {
        unreachable!("as_bool")
    }
    fn as_bool_2(&self) -> bool {
        unreachable!("as_bool_2")
    }
    fn as_uint8(&self) -> *mut u8 {
        unreachable!("as_uint8")
    }
    fn as_uint8_2(&self) -> u8 {
        unreachable!("as_uint8_2")
    }
    fn as_sint8(&self) -> *mut i8 {
        unreachable!("as_sint8")
    }
    fn as_sint8_2(&self) -> i8 {
        unreachable!("as_sint8_2")
    }
    fn as_uint16(&self) -> *mut u16 {
        unreachable!("as_uint16")
    }
    fn as_uint16_2(&self) -> u16 {
        unreachable!("as_uint16_2")
    }
    fn as_sint16(&self) -> *mut i16 {
        unreachable!("as_sint16")
    }
    fn as_sint16_2(&self) -> i16 {
        unreachable!("as_sint16_2")
    }
    fn as_uint32_2(&self) -> u32 {
        self.0.get()
    }
    fn as_sint32(&self) -> *mut i32 {
        unreachable!("as_sint32")
    }
    fn as_sint32_2(&self) -> i32 {
        unreachable!("as_sint32_2")
    }
    fn as_uint64(&self) -> *mut u64 {
        unreachable!("as_uint64")
    }
    fn as_uint64_2(&self) -> u64 {
        unreachable!("as_uint64_2")
    }
    fn as_sint64(&self) -> *mut i64 {
        unreachable!("as_sint64")
    }
    fn as_sint64_2(&self) -> i64 {
        unreachable!("as_sint64_2")
    }
    fn as_uint_ptr(&self) -> *mut usize {
        unreachable!("as_uint_ptr")
    }
    fn as_uint_ptr_2(&self) -> usize {
        unreachable!("as_uint_ptr_2")
    }
    fn as_float32(&self) -> *mut f32 {
        unreachable!("as_float32")
    }
    fn as_float32_2(&self) -> f32 {
        unreachable!("as_float32_2")
    }
    fn as_float64(&self) -> *mut f64 {
        unreachable!("as_float64")
    }
    fn as_float64_2(&self) -> f64 {
        unreachable!("as_float64_2")
    }
    fn as_char(&self) -> *mut c_char {
        unreachable!("as_char")
    }
    fn as_char_2(&self) -> i8 {
        unreachable!("as_char_2")
    }
    fn as_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("as_rz_unicode_char")
    }
    fn as_rz_unicode_char_2(&self) -> u16 {
        unreachable!("as_rz_unicode_char_2")
    }
    fn as_rz_char(&self) -> *mut c_char {
        unreachable!("as_rz_char")
    }
    fn as_rz_char_2(&self) -> i8 {
        unreachable!("as_rz_char_2")
    }
    fn as_void_ptr(&self) -> *mut c_void {
        unreachable!("as_void_ptr")
    }
    fn as_void_ptr_2(&self) -> *mut c_void {
        unreachable!("as_void_ptr_2")
    }
    fn ref_bool(&self) -> *mut bool {
        unreachable!("ref_bool")
    }
    fn ref_bool_2(&self, _value_ptr: *const bool, _count: u32) {
        unreachable!("ref_bool_2")
    }
    fn ref_uint8(&self) -> *mut u8 {
        unreachable!("ref_uint8")
    }
    fn ref_uint8_2(&self, _value_ptr: *const u8, _count: u32) {
        unreachable!("ref_uint8_2")
    }
    fn ref_sint8(&self) -> *mut i8 {
        unreachable!("ref_sint8")
    }
    fn ref_sint8_2(&self, _value_ptr: *const i8, _count: u32) {
        unreachable!("ref_sint8_2")
    }
    fn ref_uint16(&self) -> *mut u16 {
        unreachable!("ref_uint16")
    }
    fn ref_uint16_2(&self, _value_ptr: *const u16, _count: u32) {
        unreachable!("ref_uint16_2")
    }
    fn ref_sint16(&self) -> *mut i16 {
        unreachable!("ref_sint16")
    }
    fn ref_sint16_2(&self, _value_ptr: *const i16, _count: u32) {
        unreachable!("ref_sint16_2")
    }
    fn ref_uint32(&self) -> *mut u32 {
        unreachable!("ref_uint32")
    }
    fn ref_uint32_2(&self, _value_ptr: *const u32, _count: u32) {
        unreachable!("ref_uint32_2")
    }
    fn ref_sint32(&self) -> *mut i32 {
        unreachable!("ref_sint32")
    }
    fn ref_sint32_2(&self, _value_ptr: *const i32, _count: u32) {
        unreachable!("ref_sint32_2")
    }
    fn ref_uint64(&self) -> *mut u64 {
        unreachable!("ref_uint64")
    }
    fn ref_uint64_2(&self, _value_ptr: *const u64, _count: u32) {
        unreachable!("ref_uint64_2")
    }
    fn ref_uint_ptr(&self) -> *mut usize {
        unreachable!("ref_uint_ptr")
    }
    fn ref_uint_ptr_2(&self, _value_ptr: *const usize, _count: u32) {
        unreachable!("ref_uint_ptr_2")
    }
    fn ref_sint64(&self) -> *mut i64 {
        unreachable!("ref_sint64")
    }
    fn ref_sint64_2(&self, _value_ptr: *const i64, _count: u32) {
        unreachable!("ref_sint64_2")
    }
    fn ref_float32(&self) -> *mut f32 {
        unreachable!("ref_float32")
    }
    fn ref_float32_2(&self, _value_ptr: *const f32, _count: u32) {
        unreachable!("ref_float32_2")
    }
    fn ref_float64(&self) -> *mut f64 {
        unreachable!("ref_float64")
    }
    fn ref_float64_2(&self, _value_ptr: *const f64, _count: u32) {
        unreachable!("ref_float64_2")
    }
    fn ref_char(&self) -> *mut c_char {
        unreachable!("ref_char")
    }
    fn ref_char_2(&self, _text: *const c_char, _len: u32) {
        unreachable!("ref_char_2")
    }
    fn ref_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("ref_rz_unicode_char")
    }
    fn ref_rz_unicode_char_2(&self, _wide_text: *const u16, _len: u32) {
        unreachable!("ref_rz_unicode_char_2")
    }
    fn ref_rz_char(&self) -> *mut c_char {
        unreachable!("ref_rz_char")
    }
    fn ref_rz_char_2(&self, _text: *const c_char, _len: u32) {
        unreachable!("ref_rz_char_2")
    }
    fn ref_void_ptr(&self) -> *mut c_void {
        unreachable!("ref_void_ptr")
    }
    fn ref_void_ptr_2(&self, _out_ptr: *mut *const c_void, _count: u32) {
        unreachable!("ref_void_ptr_2")
    }
    fn ref_void(&self) -> *mut c_void {
        unreachable!("ref_void")
    }
    fn ref_void_2(&self, _out_buf: *mut c_void, _count: u32) {
        unreachable!("ref_void_2")
    }
    fn ref_igz_unknown(&self) -> *mut c_void {
        unreachable!("ref_igz_unknown")
    }
    fn ref_igz_unknown_2(&self, _id: u32, _out_unknown: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("ref_igz_unknown_2")
    }
    fn ref_igz_unknown_3(&self, _object: Option<&Rc<dyn Object>>) -> u32 {
        unreachable!("ref_igz_unknown_3")
    }
}
struct FakeProp;
unknown!(FakeProp);
impl PropertyInterface for FakeProp {
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        unreachable!()
    }
    fn get_property_id(&self) -> u32 {
        unreachable!()
    }
    fn set_property_id(&self, _a0: u32) {
        unreachable!()
    }
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        Rc::new(FakeVar(std::cell::Cell::new(VALUE.with(std::cell::Cell::get))))
    }
    /// The driver's `p_set`: the u32 held in the variant, read through `ref_void()`, which returns
    /// the raw value.
    fn set_property_value(&self, variant: &dyn VariantInterface) -> bool {
        LOG.with(|l| {
            let _ = write!(l.borrow_mut(), " set/type{:08x}", (variant.ref_void() as usize).trunc::<u32>());
        });
        true
    }
    fn write(&self, _a0: &dyn OStream) -> bool {
        unreachable!()
    }
    fn read(&self, _a0: &dyn IStream) -> bool {
        unreachable!()
    }
}
struct FakeHolder;
unknown!(FakeHolder);
impl PropertyHolderInterface for FakeHolder {
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        LOG.with(|l| {
            let _ = write!(l.borrow_mut(), " get{id:08x}");
        });
        HAS_PROP.with(std::cell::Cell::get).then(|| Rc::new(FakeProp) as Rc<dyn PropertyInterface>)
    }
    fn has_property(&self, _a0: u32) -> bool {
        unreachable!()
    }
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        unreachable!()
    }
    fn get_property_u32(&self, _a0: u32, _a1: &mut u32) -> bool {
        unreachable!()
    }
    fn get_property_string(&self, _a0: u32, _a1: &mut EngineString) -> bool {
        unreachable!()
    }
    fn get_property_ref(&self, _a0: u32, _a1: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        unreachable!()
    }
    fn get_property_data(&self, _a0: u32, _a1: *mut std::ffi::c_void, _a2: &mut u32) -> bool {
        unreachable!()
    }
    fn add_property(&self, _a0: Option<&Rc<dyn PropertyInterface>>, _a1: bool) {
        unreachable!()
    }
    /// The driver's `h_add`: id and the u32 held in the variant, read through `ref_void()`.
    fn add_property_variant(&self, id: u32, var: Option<&Rc<dyn VariantInterface>>, _a2: bool) {
        let v =
            (var.expect("AddProperty(id, cIGZVariant*) gets the new cRZVariant").ref_void() as usize).trunc::<u32>();
        LOG.with(|l| {
            let _ = write!(l.borrow_mut(), " add{id:08x}/type{v:08x}");
        });
    }
    fn add_property_u32(&self, _a0: u32, _a1: u32, _a2: bool) {
        unreachable!()
    }
    fn add_property_string(&self, _a0: u32, _a1: &EngineString, _a2: bool) {
        unreachable!()
    }
    fn add_property_unknown(&self, _a0: u32, _a1: Option<&Rc<dyn Object>>, _a2: bool) {
        unreachable!()
    }
    fn add_property_data(&self, _a0: u32, _a1: *mut std::ffi::c_void, _a2: u32, _a3: bool) {
        unreachable!()
    }
    fn copy_add_property(&self, _a0: Option<&Rc<dyn PropertyInterface>>, _a1: bool) {
        unreachable!()
    }
    fn remove_property(&self, _a0: u32, _a1: bool) -> bool {
        unreachable!()
    }
    fn remove_all_properties(&self, _a0: bool) {
        unreachable!()
    }
    fn enum_properties(&self, _a0: PropertyHolder_EnumFn, _a1: *mut std::ffi::c_void) {
        unreachable!()
    }
    fn enum_properties_filtered(
        &self,
        _a0: PropertyHolder_EnumFilterFn,
        _a1: PropertyHolder_EnumFn,
        _a2: *mut std::ffi::c_void,
    ) {
        unreachable!()
    }
    fn compact_properties(&self) {
        unreachable!()
    }
}
struct FakeOcc;
unknown!(FakeOcc);
impl OccupantInterface for FakeOcc {
    fn get_flags(&self) -> u32 {
        FLAGS.with(std::cell::Cell::get)
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn is_initialized(&self) -> bool {
        unreachable!("is_initialized")
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unreachable!("as_property_holder")
    }
    fn get_type(&self) -> u32 {
        unreachable!("get_type")
    }
    fn get_position(&self, _out_position: &mut [f32; 3]) {
        unreachable!("get_position")
    }
    fn set_position(&self, _vector: &[f32; 3]) {
        unreachable!("set_position")
    }
    fn get_bounding_box(&self, _out_min: &mut [f32; 3], _out_max: &mut [f32; 3]) {
        unreachable!("get_bounding_box")
    }
    fn get_bounding_city_cells(&self, _out_rect: &mut GridRect<i32>) {
        unreachable!("get_bounding_city_cells")
    }
    fn set_removal_flags(&self, _removal_flags: i32) {
        unreachable!("set_removal_flags")
    }
    fn unset_removal_flags(&self, _removal_flags: i32) {
        unreachable!("unset_removal_flags")
    }
    fn can_remove(&self, _remove_flags: i32) -> bool {
        unreachable!("can_remove")
    }
    fn post_occupant_message(&self, _msg_type: u32, _payload: u32) {
        unreachable!("post_occupant_message")
    }
    fn get_highlight(&self) -> i32 {
        unreachable!("get_highlight")
    }
    fn set_highlight(&self, _highlight: i32, _enabled: bool) {
        unreachable!("set_highlight")
    }
    fn set_visibility(&self, _visible: bool, _selectable: bool) {
        unreachable!("set_visibility")
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unreachable!("get_placeable_object")
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unreachable!("get_or_create_placeable_object")
    }
    fn set_placeable_object(&self, _placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        unreachable!("set_placeable_object")
    }
    fn is_occupant_group(&self, _group: u32) -> bool {
        unreachable!("is_occupant_group")
    }
    fn add_occupant_group(&self, _group: u32) {
        unreachable!("add_occupant_group")
    }
    fn get_occupant_groups(&self, _out_groups: &mut BTreeSet<u32>) -> bool {
        unreachable!("get_occupant_groups")
    }
    fn get_occupant_manager_b_box(&self, _out_box: &mut [u8; 4]) -> bool {
        unreachable!("get_occupant_manager_b_box")
    }
    fn set_occupant_manager_b_box(&self, _values: &[u8; 4]) {
        unreachable!("set_occupant_manager_b_box")
    }
    fn get_lot_tag(&self, _out_lot_tag: &mut u32) -> bool {
        unreachable!("get_lot_tag")
    }
    fn set_lot_tag(&self, _lot_tag: u32) {
        unreachable!("set_lot_tag")
    }
    fn set_flag(&self, _trip_settings: u32) {
        unreachable!("set_flag")
    }
    fn set_all_flags(&self, _all_flags: u32) {
        unreachable!("set_all_flags")
    }
    fn clear_flag(&self, _flag_to_clear: u32) {
        unreachable!("clear_flag")
    }
    fn is_flag_set(&self, _flag_set: u32) -> bool {
        unreachable!("is_flag_set")
    }
}

/// Runs `f` expecting either a normal return or a todo! whose message names `addr`
/// (the VariantValue constructors); returns whether it hit the todo!.
fn make() -> (Rc<NetworkOccupant>, Rc<FakeOcc>, Rc<FakeHolder>) {
    let o = NetworkOccupant::new_rc();
    let occ = Rc::new(FakeOcc);
    let holder = Rc::new(FakeHolder);
    let w: Rc<dyn OccupantInterface> = occ.clone();
    *o.occupant.borrow_mut() = Some(Rc::downgrade(&w));
    *o.props.borrow_mut() = Some(holder.clone() as Rc<dyn PropertyHolderInterface>);
    (o, occ, holder)
}

/// `HasProperty(unsigned int) const` returns true for property id 0x88696402 without consulting the property holder. For any other id it defers to the holder's `HasProperty`.
#[test]
fn has_property_always_present_0x88696402() {
    let (fake_o, _occ, _h) = make();
    assert!(fake_o.has_property(0x8869_6402));
    let real_o = crate::network_occupant_com::NetworkOccupantCom::new();
    assert!(real_o.net.has_property(0x8869_6402));
    assert!(!real_o.net.has_property(0x8869_0002));
}
