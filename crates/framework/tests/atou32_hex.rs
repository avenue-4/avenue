//! Parses an unsigned 32-bit hex number: skips leading blanks, accepts an optional "0x"/"0X" prefix, reads at most 8 hex digits, and stops at the first non-hex byte. Returns 0 when there is no digit.
//! The expected values are the results this parser must produce for the given inputs.

use framework::xglobal::atou32_hex;

/// Spaces, "0x"/"0X", 8-digit cap (with and without the prefix), upper/lower case, stop at a
/// non-hex byte, no digit, and a "0x" after spaces.
#[test]
fn atou32_hex_parsing_rules() {
    let cases: &[(&str, u32)] = &[
        ("", 0),
        ("0", 0),
        ("1A2b", 6699),
        ("  \t\nff", 255),
        ("0x1F", 31),
        ("0XcafeBABE", 3_405_691_582),
        // Only the first 8 digits are read, with or without the prefix.
        ("123456789", 0x1234_5678),
        ("0x123456789", 0x1234_5678),
        ("zz", 0),
        ("0x", 0),
        ("0xg1", 0),
        ("  0x10", 16),
        ("ffffffff", u32::MAX),
        ("deadbeefcafe", 0xdead_beef),
        ("7g", 7),
        // Signs, a lone 'x' and a "0" before the prefix are not accepted.
        ("-12", 0),
        ("+12", 0),
        ("x12", 0),
        ("00x12", 0),
        ("0a63df8c", 174_317_452),
    ];
    for (input, want) in cases {
        assert_eq!(atou32_hex(input.as_bytes()), *want, "input {input:?}");
    }
}
