//! Formatter and checker for a 24-bit RGB colour property (an array of three `uint8`s).
//! Layout: reference count at offset 0, formatter at offset 0x10, checker at offset 0x18, 32 bytes total. CLSID 0xa73b81f0.

use std::rc::Rc;

use av_iface::*;
use framework::string::EngineString;

/// CLSID of the 24-bit RGB colour customizer.
pub const CLSID_SC24_BIT_RGB_COLOR_CUSTOMIZER: u32 = 0xa73b81f0;

/// `GetType()` de um array de `uint8` (VariantValue: 0x8000 | tipo 2), o único aceito por
/// `ValueIsValid` (`cmpl $0x8002`).
const VARIANT_UINT8_ARRAY: u32 = 32770;

pub struct SC24BitRGBColorCustomizer {
    // The reference count is not stored here; see the Object implementation.
}

impl SC24BitRGBColorCustomizer {
    /// Allocates a 32-byte object with reference count 0 and the three interface tables, and returns the checker sub-object (offset 0x18) without calling `AddRef`.
    pub fn create() -> Rc<SC24BitRGBColorCustomizer> {
        Rc::new(SC24BitRGBColorCustomizer {})
    }
}

/// Only the base reference-count teardown runs; in this port, the implicit `Drop` handles it.
impl Drop for SC24BitRGBColorCustomizer {
    fn drop(&mut self) {}
}

impl Object for SC24BitRGBColorCustomizer {
    // Answers the checker IID 0x873b785a (and 1) with the checker sub-object at offset 0x18, and the formatter IID 0x273b784c with the formatter sub-object at offset 0x10, each calling AddRef.
    // Any other IID clears the out pointer and returns false.
    // AddRef and Release are the base reference-count versions (Release deletes the object when the count reaches zero and does nothing else), i.e. the Object defaults.
    framework::interfaces! { SC24BitRGBColorCustomizer {
        dyn ValueChecker,
        dyn Object,
        dyn ValueFormatter,
    } }
}

impl ValueFormatter for SC24BitRGBColorCustomizer {
    /// Reads the three channels, then formats them into the string as "Color: R:%d G:%d B:%d" and returns true.
    fn get_property_value_string(
        &self,
        _property_id: u32,
        value: &dyn VariantInterface,
        out: &mut EngineString,
    ) -> bool {
        // The three channels are read without checking the size; a short array reads as 0.
        let bytes = value.uint8_values();
        let at = |i: usize| bytes.get(i).copied().unwrap_or_default();
        let (r, g, b) = (at(0), at(1), at(2));
        *out = EngineString::from_str(&format!("Color: R:{} G:{} B:{}", i32::from(r), i32::from(g), i32::from(b)));
        true
    }
}

impl ValueChecker for SC24BitRGBColorCustomizer {
    /// Valid only when the value's type is 32770 and its count is 3.
    fn value_is_valid(&self, _property_id: u32, value: &dyn VariantInterface) -> bool {
        if value.get_type() != VARIANT_UINT8_ARRAY {
            return false;
        }
        value.get_count() == 3
    }
}

#[cfg(test)]
mod tests;
