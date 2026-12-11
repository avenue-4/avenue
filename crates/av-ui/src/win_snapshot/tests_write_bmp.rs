//! Hands the capture's buffer to [`WinBMPView::write_bmp_to_file`], whose extension rule and save result the caller checks: `true` keeps the photo, `false` removes the file.
use super::*;
use graphic::BufferInterface as _;

struct Cap(Rc<dyn av_win::draw::BufferInterface>);
impl SnapshotBuffer for Cap {
    fn lock(&self, f: u32) -> bool {
        self.0.lock(f)
    }
    fn unlock(&self, f: u32) -> bool {
        self.0.unlock(f)
    }
    fn with_data(&self, _: &mut dyn FnMut(&mut [u8])) {}
    fn get_stride(&self) -> i32 {
        0
    }
    fn get_buffer_area(&self) -> av_win::types::Rect {
        self.0.get_buffer_area()
    }
    fn get_color_type(&self) -> u32 {
        self.0.get_color_type()
    }
    fn graphic_buffer(&self) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
        Some(self.0.clone())
    }
}

/// Type 1 appends ".png" (`EndsWith` false), the file is written (`SaveToFile` true) and `path` holds the new
/// name; the file reads back. With a null buffer (no spGDriver, which `TakeSnapshot` passes on) the
/// port reports failure where the original crashes.
#[test]
fn write_bmp_to_file_saves_with_the_png_extension_and_null_fails() {
    let dir = std::env::temp_dir().join(format!("snap_wbmp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let g = graphic::buffer::PixelBuffer::new();
    assert!(g.init(3, 2, graphic::color_type::BufferColorType::of(9)));
    assert!(g.lock(0x8000));
    for y in 0..2 {
        for x in 0..3 {
            g.set_pixel(x, y, 0xff00_0000 | (x * 80));
        }
    }
    g.unlock(0x8000);
    let buf: Rc<dyn SnapshotBuffer> = Rc::new(Cap(Rc::new(av_win::graphic_bind::GBuf(g))));
    let mut path = EngineString::from_str(dir.join("shot").to_str().unwrap());
    assert!(write_bmp_to_file(Some(&buf), 1, &mut path, 100, &EngineString::new()));
    assert!(path.as_str().ends_with("shot.png"));
    assert!(std::path::Path::new(path.as_str()).exists());
    let mut p2 = EngineString::from_str("x.png");
    assert!(!write_bmp_to_file(None, 1, &mut p2, 100, &EngineString::new()));
    let _ = std::fs::remove_dir_all(&dir);
}
