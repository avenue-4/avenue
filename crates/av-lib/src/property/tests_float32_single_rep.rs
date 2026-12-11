use super::*;

/// Reading a Float32 property whose value is a one-element Float32 array returns element 0.
/// The 64-bit Mac build instead reads the array pointer as the value and crashes; the 32-bit build reads element 0, which is the behaviour implemented here.
#[test]
fn get_val_float32_one_element_array_reads_element() {
    let v = new_rz_variant();
    v.set_float32_values(&[1.5f32]);
    assert_eq!(v.get_val_float32_2(), 1.5);
}
