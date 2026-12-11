//! Real game data through `PixelBuffer`: the `SimCity` 4 loading screen (PNG
//! 0x856DDBAC / 0x46A006B0 / 0x362B8543 in `SimCity_1.dat`), decoded by the
//! av_image factory into an ARGB8888 buffer and blitted to every other screen
//! format with the ported blitters.

use std::io::BufReader;

use framework::cast::*;
use framework::math::Rect;
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct};
use persist::dbpf::{DBPF, TGI};

pub fn load_loading_screen() -> Option<std::rc::Rc<PixelBuffer>> {
    let path = framework::install_dir::game_data_dir()?.join("SimCity_1.dat");
    let file = std::fs::File::open(&path).ok()?;
    let mut r = BufReader::new(file);
    let dbpf = DBPF::read(&mut r).ok()?;
    let tgi = TGI { type_id: 0x856DDBAC, group_id: 0x46A006B0, instance_id: 0x362B8543 };
    let entry = dbpf.get_entry(&tgi)?;
    let data = dbpf.read_entry(&mut r, entry).ok()?;
    let img = av_image::load(&data, 48, None, ct::ARGB8888)?;
    let b = PixelBuffer::new();
    assert!(b.init(img.width, img.height, BufferColorType::new(ct::ARGB8888, 32)));
    assert_eq!(b.get_color_surface_stride().wrap::<usize>(), img.stride);
    b.write_surface_bytes(&img.bits);
    Some(b)
}

#[test]
fn loading_screen_through_gzbuffer() {
    let Some(src) = load_loading_screen() else {
        eprintln!("SimCity 4 install not found, skipping");
        return;
    };
    assert_eq!((src.width(), src.height()), (800, 600));
    // The image is opaque: every ARGB8888 pixel has alpha 0xFF.
    let bytes = src.surface_bytes();
    assert!(bytes.chunks(4).all(|p| p[3] == 0xFF));
    // Blit into each screen format and back; the round trip through the
    // 16-bit formats keeps the top bits of each channel.
    for t in [ct::RGB555, ct::RGB565, ct::ARGB1555, ct::ARGB4444, ct::XRGB8888] {
        let dst = PixelBuffer::new();
        assert!(dst.init(800, 600, BufferColorType::of(t)));
        let r = Rect::new(0, 0, 800, 600);
        assert!(dst.blt(src.as_ref(), &r, &r, None));
        let back = PixelBuffer::new();
        back.init(800, 600, BufferColorType::of(ct::ARGB8888));
        back.blt(dst.as_ref(), &r, &r, None);
        let (keep_r, keep_g) = match t {
            ct::RGB565 => (0xF8, 0xFC),
            ct::ARGB4444 => (0xF0, 0xF0),
            ct::XRGB8888 => (0xFF, 0xFF),
            _ => (0xF8, 0xF8),
        };
        for (i, (a, b)) in bytes.chunks(4).zip(back.surface_bytes().chunks(4)).enumerate().step_by(997) {
            assert_eq!(a[2] & keep_r, b[2] & keep_r, "type {t} red at {i}");
            assert_eq!(a[1] & keep_g, b[1] & keep_g, "type {t} green at {i}");
        }
    }
}
