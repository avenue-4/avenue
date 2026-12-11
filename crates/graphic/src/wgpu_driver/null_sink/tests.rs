use super::*;
use crate::simgl::driver::GDriverInterface;
use crate::wgpu_driver::NullDriver;

#[test]
fn read_pixels_zeroes_the_rectangle_only() {
    let mut s = NullSink::new(4, 4);
    // GL_RGBA / GL_UNSIGNED_BYTE: 4 bytes per pixel; 2x2 in rows of 12.
    let mut dst = vec![0xaau8; 24];
    s.read_pixels(0, 0, 2, 2, 0x1908, 0x1401, &mut dst, 12);
    assert_eq!(&dst[0..8], &[0; 8]);
    assert_eq!(&dst[8..12], &[0xaa; 4]);
    assert_eq!(&dst[12..20], &[0; 8]);
    assert_eq!(s.counts.read_pixels, 1);
}

#[test]
fn null_driver_runs_the_real_driver_above_the_sink() {
    let d = NullDriver::new_null_ready(640, 480);
    assert!(d.is_device_ready());
    assert_eq!(d.size(), (640, 480));
    d.clear_color(1.0, 0.0, 0.0, 1.0);
    d.clear(crate::wgpu_driver::gdriver::clear_mask::COLOR);
    d.present();
    d.present();
    let c = d.with_state(|g| g.dev.sink.counts);
    assert!(c.presents >= 2, "Flush presents through the shim: {c:?}");
    assert!(c.clears >= 1, "the clear reached the sink: {c:?}");
    assert!(d.read_pixels().iter().all(|&b| b == 0));
    assert_eq!(d.read_pixels().len(), 640 * 480 * 4);
}
