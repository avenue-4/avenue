use framework::cast::*;
use std::ffi::c_char;
impl Object for FakeVariant {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                unreachable!()
            }
            framework::refcount::Op::Release => {
                unreachable!()
            }
            framework::refcount::Op::Get => {
                unreachable!()
            }
        }
    }
}

impl VariantInterface for FakeVariant {
    fn get_type(&self) -> u32 {
        u32::from(self.ty.get())
    }
    fn get_count(&self) -> u32 {
        self.count.get()
    }
    fn erase(&self) -> bool {
        unreachable!("erase")
    }
    fn copy_from(&self, variant: &dyn VariantInterface) -> bool {
        self.dump(variant);
        true
    }
    fn create_copy(&self, _a0: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        unreachable!("create_copy")
    }
    fn can_get_val(&self, _a0: u32) -> bool {
        unreachable!("can_get_val")
    }
    fn get_val_bool(&self, _a0: &mut bool) -> u32 {
        unreachable!("get_val_bool")
    }
    fn get_val_bool_2(&self) -> bool {
        self.data.borrow()[0] != 0
    }
    fn set_val_bool(&self, val_bool: bool) -> u32 {
        self.scalar(1, &[u8::from(val_bool)]);
        1
    }
    fn get_val_uint8(&self, _a0: &mut u8) -> u32 {
        unreachable!("get_val_uint8")
    }
    fn get_val_uint8_2(&self) -> u8 {
        unreachable!("get_val_uint8_2")
    }
    fn set_val_uint8(&self, byte: u8) -> u32 {
        self.scalar(2, &[byte]);
        1
    }
    fn get_val_sint8(&self, _a0: &mut i8) -> u32 {
        unreachable!("get_val_sint8")
    }
    fn get_val_sint8_2(&self) -> i8 {
        unreachable!("get_val_sint8_2")
    }
    fn set_val_sint8(&self, signed_byte: i8) -> u32 {
        self.scalar(3, &[signed_byte.cast_unsigned()]);
        1
    }
    fn get_val_uint16(&self, _a0: &mut u16) -> u32 {
        unreachable!("get_val_uint16")
    }
    fn get_val_uint16_2(&self) -> u16 {
        unreachable!("get_val_uint16_2")
    }
    fn set_val_uint16(&self, _a0: u16) -> u32 {
        unreachable!("set_val_uint16")
    }
    fn get_val_sint16(&self, _a0: &mut i16) -> u32 {
        unreachable!("get_val_sint16")
    }
    fn get_val_sint16_2(&self) -> i16 {
        unreachable!("get_val_sint16_2")
    }
    fn set_val_sint16(&self, _a0: i16) -> u32 {
        unreachable!("set_val_sint16")
    }
    fn get_val_uint32(&self, _a0: &mut u32) -> u32 {
        unreachable!("get_val_uint32")
    }
    fn get_val_uint32_2(&self) -> u32 {
        u32::from_le_bytes(self.data.borrow()[..4].try_into().unwrap())
    }
    fn set_val_uint32(&self, number: u32) -> u32 {
        self.scalar(6, &number.to_le_bytes());
        1
    }
    fn get_val_sint32(&self, _a0: &mut i32) -> u32 {
        unreachable!("get_val_sint32")
    }
    fn get_val_sint32_2(&self) -> i32 {
        unreachable!("get_val_sint32_2")
    }
    fn set_val_sint32(&self, signed_number: i32) -> u32 {
        self.scalar(7, &signed_number.to_le_bytes());
        1
    }
    fn get_val_uint64(&self, _a0: &mut u64) -> u32 {
        unreachable!("get_val_uint64")
    }
    fn get_val_uint64_2(&self) -> u64 {
        unreachable!("get_val_uint64_2")
    }
    fn set_val_uint64(&self, _a0: u64) -> u32 {
        unreachable!("set_val_uint64")
    }
    fn get_val_sint64(&self, _a0: &mut i64) -> u32 {
        unreachable!("get_val_sint64")
    }
    fn get_val_sint64_2(&self) -> i64 {
        unreachable!("get_val_sint64_2")
    }
    fn set_val_sint64(&self, wide_number: i64) -> u32 {
        self.scalar(9, &wide_number.to_le_bytes());
        1
    }
    fn get_val_uint_ptr(&self, _a0: &mut usize) -> u32 {
        unreachable!("get_val_uint_ptr")
    }
    fn get_val_uint_ptr_2(&self) -> usize {
        unreachable!("get_val_uint_ptr_2")
    }
    fn set_val_uint_ptr(&self, _a0: usize) -> u32 {
        unreachable!("set_val_uint_ptr")
    }
    fn get_val_float32(&self, _a0: &mut f32) -> u32 {
        unreachable!("get_val_float32")
    }
    fn get_val_float32_2(&self) -> f32 {
        unreachable!("get_val_float32_2")
    }
    fn set_val_float32(&self, real: f32) {
        self.scalar(10, &real.to_le_bytes())
    }
    fn get_val_float64(&self, _a0: &mut f64) -> u32 {
        unreachable!("get_val_float64")
    }
    fn get_val_float64_2(&self) -> f64 {
        unreachable!("get_val_float64_2")
    }
    fn set_val_float64(&self, _a0: f64) {
        unreachable!("set_val_float64")
    }
    fn get_val_char(&self, _a0: &mut i8) -> u32 {
        unreachable!("get_val_char")
    }
    fn get_val_char_2(&self) -> i8 {
        unreachable!("get_val_char_2")
    }
    fn set_val_char(&self, _a0: i8) -> u32 {
        unreachable!("set_val_char")
    }
    fn get_val_rz_unicode_char(&self, _a0: &mut u16) -> u32 {
        unreachable!("get_val_rz_unicode_char")
    }
    fn get_val_rz_unicode_char_2(&self) -> u16 {
        unreachable!("get_val_rz_unicode_char_2")
    }
    fn set_val_rz_unicode_char(&self, _a0: u16) -> u32 {
        unreachable!("set_val_rz_unicode_char")
    }
    fn get_val_rz_char(&self, _a0: &mut i8) -> u32 {
        unreachable!("get_val_rz_char")
    }
    fn get_val_rz_char_2(&self) -> i8 {
        unreachable!("get_val_rz_char_2")
    }
    fn set_val_rz_char(&self, _a0: i8) -> u32 {
        unreachable!("set_val_rz_char")
    }
    fn get_val_void_ptr(&self, _a0: &mut *mut c_void) -> bool {
        unreachable!("get_val_void_ptr")
    }
    fn get_val_void_ptr_2(&self) -> *mut c_void {
        unreachable!("get_val_void_ptr_2")
    }
    fn set_val_void_ptr(&self, _a0: *mut c_void) -> u32 {
        unreachable!("set_val_void_ptr")
    }
    fn create_val_string(&self, _a0: &mut Option<EngineString>) -> bool {
        unreachable!("create_val_string")
    }
    fn get_val_string(&self, _a0: &mut EngineString) {
        unreachable!("get_val_string")
    }
    fn set_val_string(&self, string: &EngineString) {
        let b = string.as_str().as_bytes().to_vec();
        self.array(0x800e, b.len().trunc::<u32>(), &b)
    }
    fn get_val_void(&self, _a0: *mut c_void, _a1: &mut u32) -> bool {
        unreachable!("get_val_void")
    }
    fn set_val_void(&self, _a0: *const c_void, _a1: u32) {
        unreachable!("set_val_void")
    }
    fn get_val_unknown(&self, _a0: u32, _a1: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("get_val_unknown")
    }
    fn get_val_unknown_2(&self) -> Option<Rc<dyn Object>> {
        unreachable!("get_val_unknown_2")
    }
    fn set_val_unknown(&self, _a0: Option<&Rc<dyn Object>>) -> u32 {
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
    fn as_uint32(&self) -> *mut u32 {
        unreachable!("as_uint32")
    }
    fn as_uint32_2(&self) -> u32 {
        unreachable!("as_uint32_2")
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
        self.data.borrow_mut().as_mut_ptr().cast::<bool>()
    }
    fn ref_bool_2(&self, values: *const bool, count: u32) {
        self.array_from(0x8001, values.cast::<u8>(), count, 1)
    }
    fn ref_uint8(&self) -> *mut u8 {
        self.data.borrow_mut().as_mut_ptr()
    }
    fn ref_uint8_2(&self, values: *const u8, count: u32) {
        self.array_from(0x8002, values, count, 1)
    }
    fn ref_sint8(&self) -> *mut i8 {
        self.data.borrow_mut().as_mut_ptr().cast::<i8>()
    }
    fn ref_sint8_2(&self, values: *const i8, count: u32) {
        self.array_from(0x8003, values.cast::<u8>(), count, 1)
    }
    fn ref_uint16(&self) -> *mut u16 {
        unreachable!("ref_uint16")
    }
    fn ref_uint16_2(&self, _a0: *const u16, _a1: u32) {
        unreachable!("ref_uint16_2")
    }
    fn ref_sint16(&self) -> *mut i16 {
        unreachable!("ref_sint16")
    }
    fn ref_sint16_2(&self, _a0: *const i16, _a1: u32) {
        unreachable!("ref_sint16_2")
    }
    fn ref_uint32(&self) -> *mut u32 {
        self.data.borrow_mut().as_mut_ptr().cast::<u32>()
    }
    fn ref_uint32_2(&self, values: *const u32, count: u32) {
        self.array_from(0x8006, values.cast::<u8>(), count, 4)
    }
    fn ref_sint32(&self) -> *mut i32 {
        self.data.borrow_mut().as_mut_ptr().cast::<i32>()
    }
    fn ref_sint32_2(&self, values: *const i32, count: u32) {
        self.array_from(0x8007, values.cast::<u8>(), count, 4)
    }
    fn ref_uint64(&self) -> *mut u64 {
        unreachable!("ref_uint64")
    }
    fn ref_uint64_2(&self, _a0: *const u64, _a1: u32) {
        unreachable!("ref_uint64_2")
    }
    fn ref_uint_ptr(&self) -> *mut usize {
        unreachable!("ref_uint_ptr")
    }
    fn ref_uint_ptr_2(&self, _a0: *const usize, _a1: u32) {
        unreachable!("ref_uint_ptr_2")
    }
    fn ref_sint64(&self) -> *mut i64 {
        self.data.borrow_mut().as_mut_ptr().cast::<i64>()
    }
    fn ref_sint64_2(&self, values: *const i64, count: u32) {
        self.array_from(0x8009, values.cast::<u8>(), count, 8)
    }
    fn ref_float32(&self) -> *mut f32 {
        self.data.borrow_mut().as_mut_ptr().cast::<f32>()
    }
    fn ref_float32_2(&self, values: *const f32, count: u32) {
        self.array_from(0x800a, values.cast::<u8>(), count, 4)
    }
    fn ref_float64(&self) -> *mut f64 {
        unreachable!("ref_float64")
    }
    fn ref_float64_2(&self, _a0: *const f64, _a1: u32) {
        unreachable!("ref_float64_2")
    }
    fn ref_char(&self) -> *mut c_char {
        unreachable!("ref_char")
    }
    fn ref_char_2(&self, _a0: *const c_char, _a1: u32) {
        unreachable!("ref_char_2")
    }
    fn ref_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("ref_rz_unicode_char")
    }
    fn ref_rz_unicode_char_2(&self, _a0: *const u16, _a1: u32) {
        unreachable!("ref_rz_unicode_char_2")
    }
    fn ref_rz_char(&self) -> *mut c_char {
        unreachable!("ref_rz_char")
    }
    fn ref_rz_char_2(&self, _a0: *const c_char, _a1: u32) {
        unreachable!("ref_rz_char_2")
    }
    fn ref_void_ptr(&self) -> *mut c_void {
        unreachable!("ref_void_ptr")
    }
    fn ref_void_ptr_2(&self, _a0: *mut *const c_void, _a1: u32) {
        unreachable!("ref_void_ptr_2")
    }
    fn ref_void(&self) -> *mut c_void {
        unreachable!("ref_void")
    }
    fn ref_void_2(&self, _a0: *mut c_void, _a1: u32) {
        unreachable!("ref_void_2")
    }
    fn ref_igz_unknown(&self) -> *mut c_void {
        unreachable!("ref_igz_unknown")
    }
    fn ref_igz_unknown_2(&self, _a0: u32, _a1: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("ref_igz_unknown_2")
    }
    fn ref_igz_unknown_3(&self, _a0: Option<&Rc<dyn Object>>) -> u32 {
        unreachable!("ref_igz_unknown_3")
    }
}
