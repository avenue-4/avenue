//! The dispatch view's float trigonometry must give the `x86_64` macOS libm's bits on every host.
use super::*;

/// Behaviour: the view's `sincosf` and `atan2f` give, for every input of a dense sweep, the bits of the `x86_64`
/// macOS libm (`framework::x86_libm`, checked bit for bit against that library), including the two pinned
/// `atan2f` results the 2D icon layout depends on. Why: the view's icon angles, call-number placement and fade
/// alpha come from these, and the host's libm (Apple arm64, glibc, the Microsoft runtime) rounds differently in the
/// last place on some inputs, so a result taken from the host differs between platforms and from the original.
#[test]
fn trig_matches_the_x86_64_libm_bit_for_bit() {
    let mut differ = Vec::new();
    let mut check = |what: &str, x: f32, got: f32, want: f32| {
        if got.to_bits() != want.to_bits() && differ.len() < 8 {
            differ.push(format!("{what}({x:e}): {:#010x} != {:#010x}", got.to_bits(), want.to_bits()));
        }
    };
    // Every 97th float bit pattern from -8 to 8 radians covers the angles the view passes (headings, the 72-degree
    // star points, the quarter-period fade) many times over.
    let mut bits = 0u32;
    while bits < 0x4100_0000 {
        for x in [f32::from_bits(bits), -f32::from_bits(bits)] {
            let (s, c) = sincosf_x86(x);
            let (ws, wc) = framework::x86_libm::sincosf(x);
            check("sin", x, s, ws);
            check("cos", x, c, wc);
        }
        bits += 97;
    }
    for i in 0..20_000u32 {
        let y = (i.to_f32_lossy() * 0.000_731).sin() * 1.7;
        let x = (i.to_f32_lossy() * 0.001_093).cos() * 1.3;
        check("atan2", y, atan2f_x86(y, x), framework::x86_libm::atan2f(y, x));
    }
    assert!(differ.is_empty(), "{differ:#?}");
    assert_eq!(atan2f_x86(0.948_177_75, 0.317_740_41).to_bits(), 0x3f9f_ac79);
    assert_eq!(atan2f_x86(0.0, -1.0).to_bits(), 0x4049_0fda);
    assert_eq!(atan2f_x86(-0.0, -1.0).to_bits(), 0xc049_0fda);
}
