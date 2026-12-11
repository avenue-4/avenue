use super::*;
use graphic::BufferInterface as _;

fn argb_bytes(px: &[u32]) -> Vec<u8> {
    px.iter().flat_map(|p| p.to_le_bytes()).collect()
}
fn argb_pixels(b: &[u8]) -> Vec<u32> {
    b.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// Scale 1 on both axes: kernels of 4 taps whose phase 0 is (0, 16384, 0, 0) (the cubic at
/// -1, 0, 1, 2), origins at -1 pixel, so every output pixel is its source pixel; the clamped first line and the window of 4 lines do not change that.
#[test]
fn resample_at_scale_one_copies_the_image() {
    let (w, h) = (5usize, 3usize);
    let px: Vec<u32> =
        (0..w * h).map(|i| 0x8000_0000u32.wrapping_add((i.trunc::<u32>()).wrapping_mul(0x0103_0507))).collect();
    let src = argb_bytes(&px);
    let mut dst = vec![0xabu8; w * h * 4];
    resample_surface(
        &src,
        (w * 4).trunc::<u32>(),
        9,
        w.trunc::<i32>(),
        h.trunc::<i32>(),
        &mut dst,
        (w * 4).trunc::<u32>(),
        9,
        w.trunc::<i32>(),
        h.trunc::<i32>(),
    );
    assert_eq!(argb_pixels(&dst), px);
}

/// A solid image: every tap is the same colour, so each channel is the clamp of the colour
/// times the sum of the kernel phase, horizontally then vertically (the sums come from
/// `GenerateKernelArray`, checked against the original); X8R8G8B8 (8) gets alpha 0xff from
/// the converter.
#[test]
fn resample_solid_downscale_follows_the_kernel_sums() {
    let (sw, sh, dw, dh) = (8i32, 6i32, 3i32, 2i32);
    let src = argb_bytes(&vec![0x0012_80ffu32; (sw * sh).wrap::<usize>()]);
    let mut dst = vec![0u8; (dw * dh * 4).wrap::<usize>()];
    resample_surface(&src, (sw * 4).cast_unsigned(), 8, sw, sh, &mut dst, (dw * 4).cast_unsigned(), 9, dw, dh);
    let sums = |n: i32, step: f32| -> Vec<i32> {
        let mut k = vec![0i32; 16 * n.wrap::<usize>()];
        generate_kernel_array(n, step, &mut k);
        k.chunks(n.wrap::<usize>()).map(|c| c.iter().sum()).collect()
    };
    let (rx, ry) = (dw.to_f32_lossy() / sw.to_f32_lossy(), dh.to_f32_lossy() / sh.to_f32_lossy());
    let nx = (cvttss2si((4.0f32 / rx).ceil()) + 1) & !1;
    let ny = (cvttss2si((4.0f32 / ry).ceil()) + 1) & !1;
    let (sx, sy) = (sums(nx, rx), sums(ny, ry));
    let step_x = cvttss2si(65536.0 / rx);
    let step_y = cvttss2si(65536.0 / ry);
    let half = (cvttss2si((4.0f32 / rx).ceil()) + 1) >> 1;
    let base = 0x1_0000 - (half << 16);
    let got = argb_pixels(&dst);
    for y in 0..dh {
        let fy = (step_y >> 1) + base - 0x8000 + y * step_y;
        for x in 0..dw {
            let fx = (step_x >> 1) + base - 0x8000 + x * step_x;
            let (kx, ky) =
                (sx[((fx.cast_unsigned() >> 12) & 15) as usize], sy[((fy.cast_unsigned() >> 12) & 15) as usize]);
            let ch = |c: i32| clamp_channel(clamp_channel(c * kx).cast_signed() * ky);
            let want = ch(0xff) << 24 | ch(0x12) << 16 | ch(0x80) << 8 | ch(0xff);
            assert_eq!(got[(y * dw + x).wrap::<usize>()], want, "pixel {x},{y}");
        }
    }
    assert!(got.iter().all(|p| p >> 24 >= 0xfe));
}

/// The fixed-point channel: `(v + 0x2000) >> 14`, negative sums 0, past 255 0xff.
#[test]
fn clamp_channel_rounds_and_saturates() {
    assert_eq!(clamp_channel(200 * 16384), 200);
    assert_eq!(clamp_channel(0x1fff), 0);
    assert_eq!(clamp_channel(0x2000), 1);
    assert_eq!(clamp_channel(-1), 0);
    assert_eq!(clamp_channel(-0x4000_0000), 0);
    assert_eq!(clamp_channel(300 * 16384), 0xff);
    assert_eq!(clamp_channel(i32::MAX), 0);
    assert_eq!(weigh([(0xff00_00ffu32, 16384), (0x0000_ff00, -16384)].into_iter()), 0xff00_00ff);
}

/// A source type without a converter (a format of zeros: Convert does nothing) leaves the
/// line as it was (zeros), and the destination rows still get the converted line; a
/// 16-bit destination (5, R5G6B5) goes through RGBColorConverter(5, A8R8G8B8).
#[test]
fn resample_unconvertible_source_and_16_bit_destination() {
    let src = vec![0x55u8; 4 * 4 * 4];
    let mut dst = vec![0xabu8; 2 * 2 * 4];
    resample_surface(&src, 16, 1, 4, 4, &mut dst, 8, 9, 2, 2);
    assert_eq!(dst, vec![0u8; 16]);
    let white = argb_bytes(&[0xffff_ffffu32; 4]);
    let mut d16 = vec![0u8; 2 * 2 * 2 + 3];
    resample_surface(&white, 8, 9, 2, 2, &mut d16, 6, 5, 2, 2);
    let conv = framework::rgb_color_converter::RGBColorConverter::new(
        &framework::rgb_color_converter::Format::from_color_type(5),
        &ARGB_FORMAT,
    );
    let mut one = [0u8; 2];
    conv.convert(&mut one, 0, &0xffff_ffffu32.to_le_bytes(), 0, 1, 1);
    assert_eq!(&d16[0..4], &[one[0], one[1], one[0], one[1]]);
    assert_eq!(&d16[6..10], &[one[0], one[1], one[0], one[1]]);
    assert_eq!(&d16[4..6], &[0, 0], "the stride gap is not written");
}

fn gbuf(w: u32, h: u32, ct: u32, px: impl Fn(u32, u32) -> u32) -> Rc<dyn BufferInterface> {
    let b = graphic::buffer::PixelBuffer::new();
    assert!(b.init(w, h, graphic::color_type::BufferColorType::of(ct)));
    assert!(b.lock(0x8000));
    for y in 0..h {
        for x in 0..w {
            b.set_pixel(x, y, px(x, y));
        }
    }
    b.unlock(0x8000);
    Rc::new(GBuf(b))
}

/// `resample_into` on two Buffers: the surfaces, strides, types and sizes it reads give
/// the same pixels as the surface routine.
#[test]
fn resample_into_reads_the_graphic_surfaces() {
    let src = gbuf(6, 4, 9, |x, y| 0xff00_0000 | (x * 40) << 16 | (y * 60) << 8 | 0x33);
    let dst = gbuf(3, 2, 9, |_, _| 0);
    assert!(src.lock(0x8040) && dst.lock(0x8040));
    WinBMPView::resample_into(&*src, &*dst);
    let got: Vec<u32> = (0..2).flat_map(|y| (0..3).map(move |x| (x, y))).map(|(x, y)| dst.get_pixel(x, y)).collect();
    let s = graphic_buffer(&*src);
    // SAFETY: the surface is locked and holds stride * 4 bytes for the two rows being read; the copy is made before unlocking.
    let bytes = unsafe {
        std::slice::from_raw_parts(s.get_color_surface_bits(), (s.get_color_surface_stride() * 4).wrap::<usize>())
    }
    .to_vec();
    dst.unlock(0x8040);
    src.unlock(0x8040);
    let mut want = vec![0u8; 3 * 2 * 4];
    resample_surface(&bytes, s.get_color_surface_stride().cast_unsigned(), 9, 6, 4, &mut want, 12, 9, 3, 2);
    assert_eq!(got, argb_pixels(&want));
    assert!(got.iter().any(|&p| p != 0));
}

/// SaveToFile(path, buffer, q) with the whole buffer, the file opened for writing, the writer of the extension and its bool; the file reads back with the same pixels. No writer for the extension: 0 (the file was already created by the open call); a path that cannot open: 0.
#[test]
fn save_to_file_default_writes_and_reads_back() {
    let dir = std::env::temp_dir().join(format!("f32_save_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let buf = gbuf(3, 2, 9, |x, y| 0xff00_0000 | (x * 80) << 16 | (y * 100) << 8 | 7);
    let bmp = EngineString::from_str(dir.join("a.bmp").to_str().unwrap());
    assert_eq!(gimex_factory_save_to_file(&bmp, &buf, 100), 1);
    let back = gimex_factory_load_from_file(&bmp, 9).expect("loaded");
    assert_eq!((back.width(), back.height()), (3, 2));
    for (x, y) in [(0, 0), (2, 0), (1, 1), (2, 1)] {
        assert_eq!(back.get_pixel(x, y) & 0xff_ffff, buf.get_pixel(x, y) & 0xff_ffff, "pixel {x},{y}");
    }
    let odd = dir.join("b.zzz");
    assert_eq!(gimex_factory_save_to_file(&EngineString::from_str(odd.to_str().unwrap()), &buf, 100), 0);
    assert!(odd.exists());
    let nowhere = EngineString::from_str(dir.join("missing/c.bmp").to_str().unwrap());
    assert_eq!(gimex_factory_save_to_file(&nowhere, &buf, 100), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
