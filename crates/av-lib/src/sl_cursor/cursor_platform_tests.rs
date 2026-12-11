use super::*;
use crate::mac_cursor::{self as mc, CursorShape, SystemCursor};
use av_iface::prelude::ctx;

/// `GS()` / `SL::spGS`: `CreateBuffer` hands out a PixelBuffer; `SetCursorBuffer` is logged.
#[derive(Default)]
struct Gs {
    cursor: RefCell<Vec<(bool, i32, i32)>>,
    no_buffer: bool,
}
impl av_iface::sl::GraphicSystemInterface for Gs {
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        (!self.no_buffer).then(|| graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>)
    }
    fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        unreachable!()
    }
    fn is_full_screen_mode(&self) -> bool {
        unreachable!()
    }
    fn draw(&self) -> bool {
        unreachable!()
    }
    fn pause_draw(&self) -> i32 {
        unreachable!()
    }
    fn unpause_draw(&self) -> i32 {
        unreachable!()
    }
    fn show_cursor(&self, _show: bool) {
        unreachable!()
    }
    fn set_cursor_buffer(&self, buffer: Option<&Rc<dyn BufferInterface>>, hot_x: i32, hot_y: i32) {
        self.cursor.borrow_mut().push((buffer.is_some(), hot_x, hot_y));
    }
    fn convert_rgb_value_to_native(&self, _r: u8, _g: u8, _b: u8) -> u32 {
        unreachable!()
    }
    fn convert_native_value_to_rgb(&self, _value: u32) -> (u8, u8, u8) {
        unreachable!()
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    mc::TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn with_gs(gs: Option<Rc<Gs>>) {
    ctx().set_gs(gs.map(|g| g as Rc<dyn av_iface::sl::GraphicSystemInterface>));
}

/// A .cur/.ico file: header, one entry, BITMAPINFOHEADER with `bits`, the palette quads
/// (B, G, R, 0), the XOR rows and the AND rows (both bottom-up, as given).
fn cur(
    kind: u16,
    w: u8,
    h: u8,
    colors: u8,
    hot: (u16, u16),
    bits: u16,
    palette: &[(u8, u8, u8)],
    xor: &[u8],
    and: &[u8],
) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&0u16.to_le_bytes());
    f.extend_from_slice(&kind.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&[w, h, colors, 0]);
    f.extend_from_slice(&hot.0.to_le_bytes());
    f.extend_from_slice(&hot.1.to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&22u32.to_le_bytes());
    let mut info = [0u8; 40];
    info[0] = 40;
    info[14..16].copy_from_slice(&bits.to_le_bytes());
    f.extend_from_slice(&info);
    for &(r, g, b) in palette {
        f.extend_from_slice(&[b, g, r, 0]);
    }
    f.extend_from_slice(xor);
    f.extend_from_slice(and);
    f
}

fn write_tmp(tag: &str, bytes: &[u8]) -> EngineString {
    let p = std::env::temp_dir().join(format!("sc4_rzcursor_{tag}_{}.cur", std::process::id()));
    std::fs::write(&p, bytes).unwrap();
    EngineString::from_str(p.to_str().unwrap())
}

fn rows(words: &[(usize, u32)]) -> Vec<u8> {
    let mut v = vec![0u8; 32 * 4];
    for &(r, w) in words {
        v[r * 4..r * 4 + 4].copy_from_slice(&w.to_be_bytes());
    }
    v
}

/// A loaded cursor registered with `AddCursor(CursorInterface*, id)`, as app setup does for each cursor, is the one `SetCursor(id)` later shows: the platform cursor setter takes its named-cursor branch and looks up the "%d-SC4" name.
/// Before this, the manager held an empty cursor for that ID, so cursors such as the bulldozer and zone brushes never appeared.
#[test]
fn a_loaded_cursor_in_the_manager_is_the_named_cursor_set_by_id() {
    let _g = lock();
    mc::reset_for_test();
    with_gs(Some(Rc::new(Gs::default())));
    crate::view_input_control::install_cursor_platform();
    let xor = rows(&[(0, 0x8000_0001)]);
    let and = rows(&[(0, 0x0000_0001)]);
    let path = write_tmp("manager", &cur(2, 32, 32, 2, (3, 4), 1, &[(0, 0, 0), (0x30, 0x20, 0x10)], &xor, &and));
    let loaded: Rc<dyn CursorInterface> = Cursor::new(&path);
    assert!(loaded.is_loaded());
    let m = av_win::rz::CursorManager::new();
    assert!(m.init());
    assert_eq!(mc::platform_cursor().shape, Some(CursorShape::System(SystemCursor::Arrow)));
    assert!(m.add_cursor_object(0x4a70_0001, Some(loaded.clone() as Rc<dyn framework::Object>)));
    assert!(m.set_cursor_id(0x4a70_0001));
    let Some(CursorShape::Named(img)) = mc::platform_cursor().shape else {
        panic!("the loaded cursor is the named cursor")
    };
    assert_eq!(img.hot_spot, (3.0, 4.0));
    assert!(img.to_rgba().chunks(4).any(|p| p[3] == 0xff), "opaque pixels: ConvertRGBValueToNative sets alpha");
    assert!(mc::mac_hardware_cursor_set());
    // The stock arrow (handle 1) is still the system cursor.
    assert!(m.set_cursor_id(1));
    assert_eq!(mc::platform_cursor().shape, Some(CursorShape::System(SystemCursor::Arrow)));
    let _ = std::fs::remove_file(path.as_str());
    av_win::rz::set_cursor_platform(None);
    with_gs(None);
}

#[test]
fn load_cursor_a_two_colours() {
    let _g = lock();
    mc::reset_for_test();
    with_gs(Some(Rc::new(Gs::default())));
    // First row read is y = 31: bits 31 (x = 0) and 0 (x = 31) of the XOR, bit 0 of the AND.
    let xor = rows(&[(0, 0x8000_0001)]);
    let and = rows(&[(0, 0x0000_0001)]);
    let path = write_tmp("two", &cur(2, 32, 32, 2, (5, 40), 1, &[(0, 0, 0), (0x30, 0x20, 0x10)], &xor, &and));
    let c = Cursor::new_default();
    c.set_cursor_handle(9 as *mut c_void);
    assert_eq!(c.load_cursor_a(&path), 1);
    assert!(c.handle().is_null(), "SetCursorHandle(NULL)");
    assert_eq!(c.hot_spot(), (5, 0), "the hot spot y above the height becomes 0");
    let b = c.get_cursor_buffer().expect("+0x40");
    let t = b.convert_rgb_value_to_native(255, 0, 255);
    let p1 = b.convert_rgb_value_to_native(0x30, 0x20, 0x10);
    let p0 = b.convert_rgb_value_to_native(0, 0, 0);
    assert_eq!((b.width(), b.height()), (32, 32));
    assert_eq!(b.get_pixel(0, 31), p1);
    assert_eq!(b.get_pixel(1, 31), p0);
    assert_eq!(b.get_pixel(31, 31), t, "the AND bit is the transparent colour");
    assert_eq!(b.get_pixel(5, 0), p0);
    assert!(c.system_has_cursor_support(), "+0xc after MacAddNamedCursor");
    let name = c.name.borrow().as_str().to_string();
    assert!(name.ends_with("-SC4"), "{name}");
    // The named cursor: the file's hot spot (not clamped) and the transparent pixel's alpha 0.
    c.set_cursor(true);
    let Some(CursorShape::Named(img)) = mc::platform_cursor().shape else { panic!("named cursor set") };
    assert_eq!(img.hot_spot, (5.0, 40.0));
    assert_eq!((img.width, img.height), (32, 32));
    let at = |x: usize, y: usize| {
        u32::from_le_bytes(img.bgra[y * img.bytes_per_row as usize + x * 4..][..4].try_into().unwrap())
    };
    assert_eq!(at(31, 31), t & 0x00ff_ffff);
    assert_eq!(at(0, 31), p1);
    // A second load takes the next sID.
    let c2 = Cursor::new_default();
    c2.load_cursor_a(&path);
    let n1: i32 = name.trim_end_matches("-SC4").parse().unwrap();
    assert_eq!(c2.name.borrow().as_str(), format!("{}-SC4", n1 + 1));
    let _ = std::fs::remove_file(path.as_str());
    with_gs(None);
}

#[test]
fn load_cursor_a_sixteen_colours_and_raw() {
    let _g = lock();
    mc::reset_for_test();
    with_gs(Some(Rc::new(Gs::default())));
    let pal: Vec<(u8, u8, u8)> = (0..16).map(|i| (i * 10, i, 255 - i)).collect();
    // 16 bytes per row (two pixels a byte, high nibble first); only the first row read.
    let mut xor = vec![0u8; 32 * 16];
    xor[0] = 0x3a;
    // Type 1 (icon): no hot spot. The AND mask is cut short: no mask row is read.
    let path = write_tmp("sixteen", &cur(1, 32, 32, 16, (7, 7), 4, &pal, &xor, &[0, 0]));
    let c = Cursor::new_default();
    assert_eq!(c.load_cursor_a(&path), 1);
    assert_eq!(c.hot_spot(), (0, 0));
    let b = c.get_cursor_buffer().unwrap();
    let col = |i: usize| b.convert_rgb_value_to_native(pal[i].0, pal[i].1, pal[i].2);
    assert_eq!(b.get_pixel(0, 31), col(3));
    assert_eq!(b.get_pixel(1, 31), col(10));
    assert_eq!(b.get_pixel(2, 31), col(0));
    let _ = std::fs::remove_file(path.as_str());

    // Count 0 and 32 bits: `1 << 32` is 1 (x86 shift count), one palette quad, then raw u32s.
    let mut raw = vec![0u8; 32 * 32 * 4];
    raw[..4].copy_from_slice(&0x0012_3456u32.to_le_bytes());
    let path = write_tmp("raw", &cur(2, 32, 32, 0, (1, 2), 32, &[(9, 9, 9)], &raw, &rows(&[])));
    let c = Cursor::new_default();
    assert_eq!(c.load_cursor_a(&path), 1);
    let b = c.get_cursor_buffer().unwrap();
    assert_eq!(b.get_pixel(0, 31), 0x0012_3456);
    let _ = std::fs::remove_file(path.as_str());
    with_gs(None);
}

#[test]
fn load_cursor_a_rejects() {
    let _g = lock();
    mc::reset_for_test();
    with_gs(Some(Rc::new(Gs::default())));
    let c = Cursor::new_default();
    assert_eq!(c.load_cursor_a(&EngineString::from_str("/nonexistent/sc4/x.cur")), 0, "no file and no buffer");
    let xor = rows(&[]);
    let mut bad = cur(2, 32, 32, 2, (0, 0), 1, &[(0, 0, 0), (1, 1, 1)], &xor, &xor);
    bad[0] = 1;
    for (tag, bytes) in [
        ("reserved", bad),
        ("kind", cur(3, 32, 32, 2, (0, 0), 1, &[], &[], &[])),
        ("width", cur(2, 16, 32, 2, (0, 0), 1, &[], &[], &[])),
        ("colours", cur(2, 32, 32, 4, (0, 0), 1, &[], &[], &[])),
    ] {
        let p = write_tmp(tag, &bytes);
        let c = Cursor::new_default();
        assert_eq!(c.load_cursor_a(&p), 0, "{tag}");
        assert!(c.get_cursor_buffer().is_none(), "{tag}");
        let _ = std::fs::remove_file(p.as_str());
    }
    let mut none = cur(2, 32, 32, 2, (0, 0), 1, &[], &[], &[]);
    none[4] = 0;
    let p = write_tmp("count", &none);
    assert_eq!(Cursor::new_default().load_cursor_a(&p), 0, "no images");
    let _ = std::fs::remove_file(p.as_str());
    // CreateBuffer failing: false.
    with_gs(Some(Rc::new(Gs { no_buffer: true, ..Default::default() })));
    let p = write_tmp("nobuf", &cur(2, 32, 32, 2, (0, 0), 1, &[(0, 0, 0), (1, 1, 1)], &xor, &xor));
    assert_eq!(Cursor::new_default().load_cursor_a(&p), 0);
    let _ = std::fs::remove_file(p.as_str());
    with_gs(None);
}

#[test]
fn set_cursor_paths() {
    let _g = lock();
    mc::reset_for_test();
    // No GS at construction: the handle path sets the flag and skips the GS.
    with_gs(None);
    let c = Cursor::new_default();
    mc::set_mac_hardware_cursor_set(true);
    c.set_cursor(false);
    assert!(mc::mac_hardware_cursor_set(), "false does nothing");
    c.set_cursor_handle(5 as *mut c_void);
    c.set_cursor(true);
    assert_eq!(
        mc::platform_cursor().shape,
        Some(CursorShape::System(SystemCursor::IBeam)),
        "handle 5: system cursor 4"
    );
    assert!(mc::mac_hardware_cursor_set());
    // Neither named nor handle nor buffer: the flag, no GS.
    let c = Cursor::new_default();
    mc::set_mac_hardware_cursor_set(false);
    c.set_cursor(true);
    assert!(mc::mac_hardware_cursor_set());

    // With a GS: a buffer goes to SetCursorBuffer with the hot spot, and returns there.
    let gs = Rc::new(Gs::default());
    with_gs(Some(gs.clone()));
    let c = Cursor::new_default();
    let b: Rc<dyn BufferInterface> = graphic::buffer::PixelBuffer::new();
    c.set_cursor_buffer(Some(&b));
    c.set_cursor_hot_spot(3, -4);
    c.set_cursor(true);
    assert_eq!(*gs.cursor.borrow(), vec![(true, 3, -4)]);
    assert!(!mc::mac_hardware_cursor_set());
    // No buffer: the flag, then SetCursorBuffer(NULL, 0, 0).
    gs.cursor.borrow_mut().clear();
    let c = Cursor::new_default();
    c.set_cursor(true);
    assert_eq!(*gs.cursor.borrow(), vec![(false, 0, 0)]);
    // A handle: the system cursor and SetCursorBuffer(NULL, 0, 0).
    gs.cursor.borrow_mut().clear();
    c.set_cursor_handle(11 as *mut c_void);
    c.set_cursor(true);
    assert_eq!(mc::platform_cursor().shape, Some(CursorShape::System(SystemCursor::PointingHand)));
    assert_eq!(*gs.cursor.borrow(), vec![(false, 0, 0)]);
    with_gs(None);
}

#[test]
fn show_cursor_counts() {
    let _g = lock();
    mc::reset_for_test();
    let c = Cursor::new_default();
    assert_eq!(c.show_cursor(false), 0);
    assert_eq!(mc::hide_count(), 1);
    assert_eq!(mc::platform_cursor().hide_level, 1);
    c.show_cursor(true);
    assert_eq!(mc::hide_count(), 0);
    assert_eq!(mc::platform_cursor().hide_level, 0);
}

#[test]
fn sl_cursor_load_asks_sp_rm() {
    let keys: Rc<RefCell<Vec<PersistResourceKey>>> = Rc::default();
    let k2 = keys.clone();
    ctx().set_rm(Some(Rc::new(av_iface::sl::FnResourceManager {
        find_db_segment: Some(Box::new(move |k| {
            k2.borrow_mut().push(*k);
            None
        })),
        ..Default::default()
    })));
    let c = SLCursor::from_key(&PersistResourceKey { type_id: 0, group_id: 2, instance_id: 3 });
    assert!(c.cursor.is_none());
    assert_eq!(c.key.type_id, 0xaa5c_3144, "type 0 becomes 0xaa5c3144 (movl)");
    let c = SLCursor::from_ids(7, 8);
    assert!(c.cursor.is_none());
    assert_eq!(
        *keys.borrow(),
        vec![
            PersistResourceKey { type_id: K_CURSOR_TYPE, group_id: 2, instance_id: 3 },
            PersistResourceKey { type_id: K_CURSOR_TYPE, group_id: 7, instance_id: 8 },
        ]
    );
    ctx().set_rm(None);
}
