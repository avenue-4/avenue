use super::*;

/// Init registers the draw system on the framework's tick list, so each framework tick reaches its tick handler (the buffer cache clock). Shutdown removes it from that list.
#[test]
fn the_draw_system_is_ticked_by_the_framework_between_init_and_shutdown() {
    let fw = av_base::Framework::new();
    let ds = DrawSystemImpl::new();
    wire_draw_system_tick(&ds);
    fw.on_tick(0);
    assert_eq!(graphic::draw::DrawSystemInterface::get_buffer_cache_clock(&*ds), 0);
    ds.init();
    fw.on_tick(0);
    fw.on_tick(1);
    assert_eq!(graphic::draw::DrawSystemInterface::get_buffer_cache_clock(&*ds), 2);
    // A second Init does not list it twice (AddToTick finds the service).
    ds.init();
    fw.on_tick(2);
    assert_eq!(graphic::draw::DrawSystemInterface::get_buffer_cache_clock(&*ds), 3);
    ds.shutdown();
    fw.on_tick(3);
    assert_eq!(graphic::draw::DrawSystemInterface::get_buffer_cache_clock(&*ds), 3);
}

/// The draw system is one of the framework's system services (service id -349264949 = 0xeb2ea3cb, priority 1500000, added at startup), and the framework's own Init call does not run Init a second time.
#[test]
fn the_draw_system_is_a_framework_service() {
    let fw = av_base::Framework::new();
    let ds = DrawSystemImpl::new();
    wire_draw_system_tick(&ds);
    let svc = fw.get_system_service(0xeb2e_a3cb).expect("listed");
    assert_eq!((svc.service_id(), svc.service_priority()), (0xeb2e_a3cb, 1_500_000));
    ds.init();
    assert!(svc.init());
    fw.on_tick(0);
    fw.on_tick(1);
    // One factory, one tick registration.
    assert_eq!(graphic::draw::DrawSystemInterface::get_buffer_cache_clock(&*ds), 2);
}

/// Without a framework (the window tests) Init registers nothing.
#[test]
fn the_draw_system_tick_needs_a_framework() {
    let ds = DrawSystemImpl::new();
    wire_draw_system_tick(&ds);
    assert!(av_base::Framework::current().is_none());
    assert!(ds.init());
    assert!(ds.shutdown());
}
use crate::controls::graph::rzdraw::{self, lock};
use crate::draw::{color_type, lock_flags};
use graphic::font::DEFAULT_COLOR;

/// The game's fonts, or a skip written to the process's stderr (the
/// test harness captures eprintln!).
fn game_fonts(test: &str) -> bool {
    if game_fonts_dir().is_some() {
        return true;
    }
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "SKIPPED {test}: game fonts not found (set AVENUE_FONTS_DIR)");
    false
}

fn pixels(b: &dyn GBufferTrait) -> Vec<u32> {
    let mut v = Vec::with_capacity((b.width() * b.height()) as usize);
    b.lock(lock_flags::READ);
    for y in 0..b.height() {
        for x in 0..b.width() {
            v.push(b.get_pixel(x, y));
        }
    }
    b.unlock(lock_flags::READ);
    v
}

fn assert_same(what: &str, got: &[u32], want: &[u32], w: u32) {
    assert_eq!(got.len(), want.len(), "{what}: sizes");
    let diff: Vec<(u32, u32)> =
        (0..want.len()).filter(|&i| got[i] != want[i]).map(|i| (i.trunc::<u32>() % w, i.trunc::<u32>() / w)).collect();
    assert!(diff.is_empty(), "{what}: {} pixels differ, first {:?}", diff.len(), &diff[..diff.len().min(8)]);
}

fn graphic_font(f: &dyn FontInterface) -> Rc<Font> {
    f.graphic_font().expect("a Graphic cGZFont")
}

/// The UI font set up by the window control manager is acquired as "Arta", size 12, style 2, shared, and drawn through the `Window` font interface: `DrawTextLine` with a pen position inside `LockSurfaceForFontUse` / `UnlockSurfaceForFontUse` (as the text ticker's draw brackets it), then a centred, clipped `DrawTextParagraph`. The pixels and pen positions match the same calls made on Graphic's font, on a draw system private buffer (a font renderer that locks its software target and hands glyphs to its buffer renderer) and on a plain buffer. The measuring slots answer what the Graphic font answers.
#[test]
fn text_through_the_bound_font_is_graphics_text() {
    let gs = GGraphicSystem::install(16, 16).expect("graphic system");
    if !game_fonts("text_through_the_bound_font_is_graphics_text") {
        return;
    }
    let font =
        crate::services::font_sys().expect("font service").font_acquire("Arta", 0, 12, 2, true).expect("Arta 12");
    let inner = graphic_font(&*font);
    let line: &[u8] = b"Population: 1.024";
    let para: &[u8] = b"Residential demand is rising in the north  ";
    let (n_line, n_para) = (line.len().trunc::<u32>(), para.len().trunc::<u32>());

    assert_eq!(font.get_line_height(), inner.get_line_height());
    assert_eq!(font.get_size_above_baseline(), inner.get_size_above_baseline());
    assert_eq!(font.char_height(&[]), inner.char_height(&[], 0));
    assert_eq!(font.char_width(b"W"), inner.char_width(b"W", 1));
    assert_eq!(font.get_string_width(line), inner.get_string_width(line, n_line).cast_signed());
    let mut vis = 99;
    let w = font.get_string_visible_width(para, &mut vis);
    assert_eq!((w.cast_unsigned(), vis), inner.get_string_visible_width(para, n_para));
    let (mut a, mut b) = (0, 0);
    let k = font.calculate_words_to_fit_in_width(para, 90, &mut a, 2);
    assert_eq!((k, a), (inner.calculate_words_to_fit_in_width(para, n_para, 90, Some(&mut b), 2), b));
    assert_eq!(font.calculate_number_of_lines(para, 90), inner.calculate_number_of_lines(para, n_para, 90));
    let (mut ra, mut rb) = (Rect::new(0, 0, 0, 0), Rect::new(0, 0, 0, 0));
    font.text_area(line, &mut ra);
    inner.text_area(line, n_line, &mut rb);
    assert_eq!(ra, rb);

    let (w, h) = (160u32, 48u32);
    let private = crate::services::draw_system()
        .unwrap()
        .create_private_buffer(w.cast_signed(), h.cast_signed(), color_type::NATIVE)
        .unwrap();
    let plain = gs.create_buffer().unwrap();
    assert!(plain.init(w, h, color_type::XRGB8888));
    let rect = Rect::new(4, 16, 150, 48);
    let clip = Rect::new(0, 0, 120, 44);
    for target in [private, plain] {
        let g = unwrap_src(target.as_ref()).expect("a Graphic buffer");
        let surface = || Some(FontSurface::Buffer(g.as_ref()));
        let bg = g.convert_rgb_value_to_native(10, 20, 30);
        let fg = g.convert_rgb_value_to_native(250, 240, 0);
        // The glyphs are in the font's cache before either draw.
        inner.draw_text_line(surface(), 0, 0, line, n_line, fg, DEFAULT_COLOR, None, None);
        inner.draw_text_paragraph(surface(), &rect, para, n_para, 1, fg, DEFAULT_COLOR, None, None);

        g.fill_all(bg, None);
        let mut end = Point::new(5, 2);
        assert!(font.lock_surface_for_font_use(&target));
        assert!(font.draw_text_line(&target, 3, 1, line, fg, DEFAULT_COLOR, None, Some(&mut end)));
        assert!(font.unlock_surface_for_font_use(&target));
        let mut para_end = Point::new(9, 0);
        assert!(font.draw_text_paragraph(&target, &rect, para, 1, fg, DEFAULT_COLOR, Some(&clip), Some(&mut para_end)));
        let bound = pixels(g.as_ref());

        g.fill_all(bg, None);
        let mut pos = (5, 2);
        assert!(inner.lock_surface_for_font_use(FontSurface::Buffer(g.as_ref())));
        assert!(inner.draw_text_line(surface(), 3, 1, line, n_line, fg, DEFAULT_COLOR, None, Some(&mut pos)));
        assert!(inner.unlock_surface_for_font_use(FontSurface::Buffer(g.as_ref())));
        let mut para_pos = (9, 0);
        assert!(inner.draw_text_paragraph(
            surface(),
            &rect,
            para,
            n_para,
            1,
            fg,
            DEFAULT_COLOR,
            Some(&clip),
            Some(&mut para_pos)
        ));
        let direct = pixels(g.as_ref());

        assert!(direct.iter().filter(|&&p| p != bg).count() > 100, "no text drawn");
        assert_same("bound font vs cGZFont", &bound, &direct, w);
        assert_eq!((end.x, end.y), pos);
        assert_eq!((para_end.x, para_end.y), para_pos);
    }
    // A target that is no Graphic buffer is not drawn on.
    let mem: Rc<dyn BufferInterface> = crate::testing::MemBuffer::new(8, 8);
    assert!(!font.draw_text_line(&mem, 0, 0, line, 0, DEFAULT_COLOR, None, None));
    assert!(!font.draw_text_paragraph(&mem, &rect, para, 0, 0, DEFAULT_COLOR, None, None));
    assert!(!font.lock_surface_for_font_use(&mem));
}

/// `FontAcquire` goes through `Window`'s font system. The name/type/size/style/share lookup with ("Arta", 0, 12, 2, true) picks "Arta (Italic).mxf". The id/size/style/colour lookup with font ID 9 at size 15, as the folder row init asks, also applies a colour. The fonts are shared: the same font object the Graphic font system returns for the same call, set up by install (antialiasing 3, the draw font renderer), with one `Window` font per font object. The release slot answers the count left after Release.
#[test]
fn font_acquire_by_name_and_id_through_gzwin() {
    GGraphicSystem::install(16, 16).expect("graphic system");
    if !game_fonts("font_acquire_by_name_and_id_through_gzwin") {
        return;
    }
    let fs = crate::services::font_sys().expect("font service");
    let sys = graphic::services::font_system().expect("cGZFontSys service");

    let arta = fs.font_acquire("Arta", 0, 12, 2, true).expect("Arta 12");
    assert_eq!(arta.get_name(), "Arta");
    assert_eq!(arta.get_size(), 12);
    assert_eq!(arta.get_antialiasing(), 3);
    assert!(graphic_font(&*arta).get_file_path().ends_with("Arta (Italic).mxf"));
    let renderer = graphic_font(&*arta).get_renderer().expect("the default renderer");
    assert!(
        Rc::clone(&renderer).by_id(1).is_some()
            && (Rc::clone(&renderer) as Rc<dyn std::any::Any>).is::<DrawFontRenderer>()
    );
    framework::refcount::release(&*renderer);
    let direct = sys.font_acquire_by_name("Arta", 0, 12, 2, true).unwrap();
    assert!(Rc::ptr_eq(&graphic_font(&*arta), &direct));
    let again = fs.font_acquire("Arta", 0, 12, 2, true).unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&arta), Rc::as_ptr(&again)));

    let row = fs.font_acquire_by_id(9, 15, 0, 0x0012_3456, true).expect("font 9");
    let direct = sys.font_acquire_by_id(9, 15, 0, 0x0012_3456, true).unwrap();
    assert!(Rc::ptr_eq(&graphic_font(&*row), &direct));
    assert_eq!(row.get_size(), 15);
    assert_eq!(row.get_font_color(), 0x0012_3456);
    assert_eq!(row.get_font_background_color(), DEFAULT_COLOR);

    let count = framework::refcount::get(&*direct);
    assert!(fs.font_release(&row));
    assert_eq!(framework::refcount::get(&*direct), count - 1);
    let other: Rc<dyn FontInterface> = crate::testing::MonoFont::new(6, 10);
    assert!(!fs.font_release(&other));
    // FontAcquire by path makes no font of size 0.
    assert!(fs.font_acquire("Arta", 0, 0, 2, true).is_none());
}

/// `FillEllipse`, `DrawDrawCircle` and `DrawFloodFill` (inside the ring of a circle), called the way the graph controls call them (the rzdraw helpers, pointed at `GraphicDrawSupport` by install, with the locks the pie graph takes around them), draw on a Graphic buffer what Graphic's ports draw on an identical one and return the same result. A buffer that is not a Graphic buffer gets false, for `DrawBltTiled` too, and is not drawn on.
#[test]
fn draw_calls_are_graphics_ports() {
    GGraphicSystem::install(16, 16).expect("graphic system");
    let (w, h) = (48u32, 40u32);
    let bg = 0xFF10_2030;
    let make = || {
        let b = PixelBuffer::new();
        assert!(GBufferTrait::init(&*b, w, h, BufferColorType::of(color_type::XRGB8888)));
        assert!(b.fill_all(bg, None));
        b
    };
    let ring = |b: &dyn GBufferTrait| {
        b.lock(lock::CIRCLE);
        graphic::blt::draw_circle::draw_draw_circle(b, 4, 4, 36, 36, 0xFF00_00FF, 2);
        b.unlock(lock::CIRCLE);
    };
    type Bound<'a> = &'a dyn Fn(&Rc<dyn BufferInterface>) -> bool;
    type Direct<'a> = &'a dyn Fn(&dyn GBufferTrait) -> bool;
    let cases: [(&str, bool, Bound, Direct); 3] = [
        ("FillEllipse", false, &|g| rzdraw::fill_ellipse(g, 3, 5, 30, 24, 0xFFFF_0000), &|b| {
            graphic::blt::buffer_extra::fill_ellipse(b, 3, 5, 30, 24, 0xFFFF_0000);
            true
        }),
        (
            "RZDrawDrawCircle",
            false,
            &|g| {
                g.lock(lock::CIRCLE);
                let r = rzdraw::draw_draw_circle(g, 6, 2, 40, 36, 0xFF00_FF00, 3);
                g.unlock(lock::CIRCLE);
                r
            },
            &|b| {
                b.lock(lock::CIRCLE);
                let r = graphic::blt::draw_circle::draw_draw_circle(b, 6, 2, 40, 36, 0xFF00_FF00, 3);
                b.unlock(lock::CIRCLE);
                r
            },
        ),
        (
            "RZDrawFloodFill",
            true,
            &|g| {
                g.lock(lock::FLOOD);
                let r = rzdraw::draw_flood_fill(g, 20, 20, 0xFFFF_FF00);
                g.unlock(lock::FLOOD);
                r
            },
            &|b| {
                b.lock(lock::FLOOD);
                let r = graphic::blt::flood_fill::draw_flood_fill(b, 20, 20, 0xFFFF_FF00);
                b.unlock(lock::FLOOD);
                r
            },
        ),
    ];
    for (name, inside_ring, bound, direct) in cases {
        let (a, b) = (make(), make());
        if inside_ring {
            ring(&*a);
            ring(&*b);
        }
        let before = pixels(&*a);
        let ga: Rc<dyn BufferInterface> = Rc::new(GBuf(a.clone()));
        assert_eq!(bound(&ga), direct(&*b), "{name}: result");
        let (pa, pb) = (pixels(&*a), pixels(&*b));
        assert!(pa != before, "{name} drew nothing");
        assert_same(name, &pa, &pb, w);
    }

    // the typed face: Graphic's own buffer, and none for another implementation
    let gb = GBuf(make());
    assert!(Rc::ptr_eq(&gb.graphic_buffer().unwrap(), &gb.0));
    assert!(crate::testing::MemBuffer::new(8, 8).graphic_buffer().is_none());
    let mem_buf = crate::testing::MemBuffer::new(8, 8);
    let mem: Rc<dyn BufferInterface> = mem_buf.clone();
    mem.fill_all(0, None);
    let blank = mem_buf.to_rgba();
    let g: Rc<dyn BufferInterface> = Rc::new(GBuf(make()));
    let r = Rect::new(0, 0, 4, 4);
    assert!(!rzdraw::fill_ellipse(&mem, 0, 0, 6, 6, 0xFFFF_FFFF));
    assert!(!rzdraw::draw_draw_circle(&mem, 0, 0, 6, 6, 0xFFFF_FFFF, 1));
    assert!(!rzdraw::draw_flood_fill(&mem, 3, 3, 0xFFFF_FFFF));
    assert!(!rzdraw::draw_blt_tiled(&mem, &g, &r, &r, 0, 0, None));
    assert!(!rzdraw::draw_blt_tiled(&g, &mem, &r, &r, 0, 0, None));
    assert_eq!(mem_buf.to_rgba(), blank);
}

// ---- HD UI ----------------------------------------------------------

/// The physical pixels behind a `Window` buffer that is a Graphic one
/// (the buffer a scaled private buffer wraps, else the buffer), and
/// their row length.
fn physical_pixels(b: &Rc<dyn BufferInterface>) -> (Vec<u32>, u32) {
    let g = unwrap_src(b.as_ref()).expect("a Graphic buffer");
    let p = g.as_draw_context_buffer().and_then(|a| a.buffer().filter(|_| a.scale() > 1)).unwrap_or(g);
    (pixels(p.as_ref()), p.width())
}

/// Every pixel (of `n`-byte items in `v`) as an `s` × `s` block.
fn upscale<T: Copy>(v: &[T], w: u32, s: u32) -> Vec<T> {
    let h = v.len().trunc::<u32>() / w;
    (0..h * s).flat_map(|y| (0..w * s).map(move |x| (x, y))).map(|(x, y)| v[((y / s) * w + x / s) as usize]).collect()
}

/// A scale-1 image from `GS()->CreateBuffer` (a PixelBuffer), a
/// different colour in every pixel.
fn image(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    let img = crate::services::gs().unwrap().create_buffer().unwrap();
    assert!(img.init(w, h, color_type::XRGB8888));
    img.lock(lock_flags::WRITE_DISCARD);
    for y in 0..h {
        for x in 0..w {
            img.set_pixel(
                x,
                y,
                img.convert_rgb_value_to_native(
                    (x * 40 + 15).trunc::<u8>(),
                    (y * 50 + 5).trunc::<u8>(),
                    (x * 7 + y * 11).trunc::<u8>(),
                ),
            );
        }
    }
    img.unlock(lock_flags::WRITE_DISCARD);
    img
}

struct Painter {
    win: crate::win::Window,
    color: u32,
}
impl crate::win::WinInterface for Painter {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
}

/// A border of Line calls and a diagonal (strokes of the software
/// engine), over a fill.
struct Liner {
    win: crate::win::Window,
}
impl crate::win::WinInterface for Liner {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            let (r, b) = (a.width() - 1, a.height() - 1);
            dc.set_color(0xFF30_3030);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
            dc.set_color(0xFFFF_FFFF);
            dc.line(0, 0, r, 0);
            dc.line(r, 0, r, b);
            dc.line(r, b, 0, b);
            dc.line(0, b, 0, 0);
            dc.set_color(0xFFFF_8000);
            dc.line(2, 3, r - 2, b - 4);
        }
        true
    }
}

/// A scale-1 image blitted plain and tiled (with a phase).
struct Imager {
    win: crate::win::Window,
    image: Rc<dyn BufferInterface>,
}
impl crate::win::WinInterface for Imager {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.blt(&self.image, &Rect::new(0, 0, 7, 5), &Rect::new(1, 1, 8, 6));
            dc.blt_tiled(&self.image, &Rect::new(1, 1, 4, 4), &Rect::new(0, 8, a.width(), a.height()), 2, 1);
        }
        true
    }
}

fn add(parent: &crate::win::WinRef, w: crate::win::WinRef, l: i32, t: i32, r: i32, b: i32) -> crate::win::WinRef {
    w.init();
    w.set_area(l, t, r, b);
    parent.child_add(&w);
    w.show_window();
    w
}

/// The window tree drawn through `setup_scaled(W, H, scale)`: the
/// screen's RGBA, its physical size and the windows' areas.
fn render_tree(scale: u32) -> (Vec<[u8; 4]>, (u32, u32), Vec<Rect>) {
    use crate::win::{WinRef, Window, finish_new};
    let (wm, gs) = setup_scaled(120, 80, scale).expect("graphic setup");
    let main = wm.get_main_window().unwrap();
    let img = image(7, 5);
    let mut keep: Vec<WinRef> = Vec::new();
    keep.push(add(&main, finish_new(Painter { win: Window::new(), color: 0xFFFF_0000 }), 4, 4, 50, 30));
    keep.push(add(&main, finish_new(Painter { win: Window::new(), color: 0xFF00_00FF }), 30, 20, 70, 60));
    let pb = add(&main, finish_new(Painter { win: Window::new(), color: 0xFF00_FF00 }), 75, 5, 115, 45);
    pb.set_flag(crate::flags::PRIVATE_BUFFER, true);
    keep.push(add(&pb, finish_new(Liner { win: Window::new() }), 4, 6, 36, 30));
    keep.push(pb);
    keep.push(add(&main, finish_new(Imager { win: Window::new(), image: img }), 8, 40, 60, 76));
    keep.push(add(&main, finish_new(Liner { win: Window::new() }), 72, 50, 118, 78));
    wm.invalidate_all_windows();
    wm.plot();
    let rgba = gs.screen_rgba().chunks(4).map(|p| [p[0], p[1], p[2], p[3]]).collect();
    let areas = keep.iter().map(|w| w.get_area()).collect();
    (rgba, gs.physical_size(), areas)
}

/// A window tree through `setup_scaled(…, 2)`: the windows have the same
/// (logical) areas as at scale 1 and the screen, twice as large, is the
/// scale-1 screen with every pixel a 2×2 block — fills, a private
/// buffer with a child, Line borders and diagonals (the software
/// engine's strokes are logical pixels), plain and tiled blts of a
/// scale-1 image.
#[test]
fn a_window_tree_at_scale_2_is_the_scale_1_layout_doubled() {
    let (lo, lo_size, lo_areas) = render_tree(1);
    let (hd, hd_size, hd_areas) = render_tree(2);
    assert_eq!(lo_size, (120, 80));
    assert_eq!(hd_size, (240, 160));
    assert_eq!(hd_areas, lo_areas);
    assert!(lo.iter().filter(|p| **p != lo[0]).count() > 4000, "nothing drawn");
    let want = upscale(&lo, 120, 2);
    let diff: Vec<(usize, usize)> = (0..want.len()).filter(|&i| hd[i] != want[i]).map(|i| (i % 240, i / 240)).collect();
    assert!(diff.is_empty(), "{} pixels differ, first {:?}", diff.len(), &diff[..diff.len().min(8)]);
    // setup() is setup_scaled(…, 1).
    let (wm, gs) = setup(120, 80).unwrap();
    assert_eq!((gs.scale, gs.physical_size()), (1, (120, 80)));
    drop(wm);
}

/// `FillEllipse`, `DrawDrawCircle`, `DrawFloodFill` (inside a ring and
/// from (0, 0), the shipped code's single-row case) and `DrawBltTiled`
/// (a scale-1 image, and a 1×1 source, which is a fill) on a scale-2
/// private buffer take logical coordinates: the physical pixels are
/// those of the same calls on a scale-1 private buffer, as 2×2 blocks.
#[test]
fn draw_calls_take_logical_pixels_on_scaled_buffers() {
    let gs = GGraphicSystem::install_scaled(16, 16, 2).expect("graphic system");
    let hd_ds = crate::services::draw_system().expect("draw system");
    let lo_ds = GDrawSystem { system: gs.draw_system.clone(), scale: 1 };
    let (w, h) = (48, 40);
    let img = image(7, 5);
    let make = |ds: &dyn DrawSystemInterface| {
        let b = ds.create_private_buffer(w, h, color_type::NATIVE).expect("private buffer");
        assert!(b.draw_context().is_some());
        b.fill_all(b.convert_rgb_value_to_native(16, 32, 48), None);
        b
    };
    let ring = |g: &Rc<dyn BufferInterface>| {
        g.lock(lock::CIRCLE);
        assert!(rzdraw::draw_draw_circle(g, 4, 4, 36, 36, 0xFF00_00FF, 2));
        g.unlock(lock::CIRCLE);
    };
    type Call<'a> = &'a dyn Fn(&Rc<dyn BufferInterface>) -> bool;
    let cases: [(&str, Call); 6] = [
        ("FillEllipse", &|g| rzdraw::fill_ellipse(g, 3, 5, 30, 24, 0xFFFF_0000)),
        ("RZDrawDrawCircle", &|g| {
            g.lock(lock::CIRCLE);
            let r = rzdraw::draw_draw_circle(g, 6, 2, 40, 36, 0xFF00_FF00, 3);
            g.unlock(lock::CIRCLE);
            r
        }),
        ("RZDrawFloodFill", &|g| {
            ring(g);
            g.lock(lock::FLOOD);
            let r = rzdraw::draw_flood_fill(g, 20, 20, 0xFFFF_FF00);
            g.unlock(lock::FLOOD);
            r
        }),
        ("RZDrawFloodFill (0, 0)", &|g| {
            ring(g);
            g.lock(lock::FLOOD);
            let r = rzdraw::draw_flood_fill(g, 0, 0, 0xFF80_8080);
            g.unlock(lock::FLOOD);
            r
        }),
        ("RZDrawBltTiled", &|g| {
            rzdraw::draw_blt_tiled(
                g,
                &img,
                &Rect::new(1, 1, 4, 4),
                &Rect::new(2, 3, 46, 38),
                1,
                2,
                Some(&Rect::new(0, 0, 40, 36)),
            )
        }),
        ("RZDrawBltTiled 1×1", &|g| {
            rzdraw::draw_blt_tiled(g, &img, &Rect::new(3, 2, 4, 3), &Rect::new(5, 6, 20, 14), 0, 0, None)
        }),
    ];
    for (name, call) in cases {
        let (hd, lo) = (make(&*hd_ds), make(&lo_ds));
        let before = physical_pixels(&lo).0;
        assert_eq!(call(&hd), call(&lo), "{name}: result");
        let ((ph, pw), (pl, lw)) = (physical_pixels(&hd), physical_pixels(&lo));
        assert_eq!((pw, lw), (2 * w.cast_unsigned(), w.cast_unsigned()));
        assert!(pl != before, "{name} drew nothing");
        assert_same(name, &ph, &upscale(&pl, lw, 2), pw);
    }
}

/// `Window` text on a scale-2 private buffer: the bound font draws what
/// Graphic's Font draws there, with the 12-point metrics, and the
/// glyphs are finer than the scale-1 ones (not 2×2 blocks), ending
/// where twice the logical width ends.
#[test]
fn the_bound_font_draws_hd_text_on_scaled_buffers() {
    GGraphicSystem::install_scaled(16, 16, 2).expect("graphic system");
    if !game_fonts("the_bound_font_draws_hd_text_on_scaled_buffers") {
        return;
    }
    let font =
        crate::services::font_sys().expect("font service").font_acquire("Arta", 0, 12, 2, true).expect("Arta 12");
    let inner = graphic_font(&*font);
    let line: &[u8] = b"Population: 1.024";
    let n = line.len().trunc::<u32>();
    let ds = crate::services::draw_system().expect("draw system");
    let (bound, direct) = (
        ds.create_private_buffer(160, 24, color_type::NATIVE).unwrap(),
        ds.create_private_buffer(160, 24, color_type::NATIVE).unwrap(),
    );
    for b in [&bound, &direct] {
        assert!(b.draw_context().is_some());
        b.fill_all(b.convert_rgb_value_to_native(10, 20, 30), None);
    }
    let fg = bound.convert_rgb_value_to_native(250, 240, 0);
    assert!(font.draw_text_line(&bound, 3, 1, line, fg, DEFAULT_COLOR, None, None));
    let g = unwrap_src(direct.as_ref()).unwrap();
    assert!(inner.draw_text_line(Some(FontSurface::Buffer(g.as_ref())), 3, 1, line, n, fg, DEFAULT_COLOR, None, None));
    let ((a, pw), (b, _)) = (physical_pixels(&bound), physical_pixels(&direct));
    assert_eq!(pw, 320);
    assert_same("bound font vs cGZFont at scale 2", &a, &b, pw);
    assert_eq!(font.get_string_width(line), inner.get_string_width(line, n).cast_signed());
    let blocky = (0..24u32).all(|y| {
        (0..160u32).all(|x| {
            let p = |dx: u32, dy: u32| a[((2 * y + dy) * pw + 2 * x + dx) as usize];
            p(0, 0) == p(1, 0) && p(0, 0) == p(0, 1) && p(0, 0) == p(1, 1)
        })
    });
    assert!(!blocky, "the text is upscaled, not drawn at 24 points");
    let bg = a[0];
    let right = (0..a.len()).filter(|&i| a[i] != bg).map(|i| i.trunc::<u32>() % pw).max().expect("text drawn");
    let end = 2 * (3 + font.get_string_width(line)).cast_unsigned();
    assert!(right + 8 >= end && right <= end + 4, "ink ends at {right}, the doubled layout at {end}");
}

/// Port plumbing: the screen's damage is the union of what the draw contexts and buffer calls wrote, so the compositor's commit can compare only that area. Each drawing call of the draw context is clipped to the clip rect (the Clip family), so the clip rect bounds what a call changes. A buffer call on the screen draws through its draw context too, so its area is placed the same way: moved by the context's origin (here none), with one pixel of margin ([`bounded_damage`]). The first take is All; a take with no write in between is None.
#[test]
fn screen_damage_is_the_union_of_the_writes() {
    let gs = GGraphicSystem::install(64, 48).unwrap();
    assert_eq!(gs.take_damage(), Damage::All);
    assert_eq!(gs.take_damage(), Damage::None);
    let screen: Rc<dyn BufferInterface> = Rc::new(GBuf(gs.screen()));
    let other = GBuf(gs.draw_system.create_private_buffer_scaled(8, 8, crate::draw::color_type::XRGB8888, 1).unwrap());
    other.fill(0, &Rect::new(0, 0, 4, 4), None);
    assert_eq!(gs.take_damage(), Damage::None, "a private buffer is not the screen");
    screen.fill(0xff, &Rect::new(2, 3, 10, 8), None);
    screen.fill(0xff, &Rect::new(20, 1, 30, 5), None);
    assert_eq!(gs.take_damage(), Damage::Rect(Rect::new(1, 0, 31, 9)));
    let ctx = screen.lock_context().unwrap();
    ctx.clip(&Rect::new(5, 5, 9, 9));
    ctx.fill(&Rect::new(0, 0, 64, 48));
    screen.unlock_context();
    assert_eq!(gs.take_damage(), Damage::Rect(Rect::new(5, 5, 9, 9)));
}

/// Port plumbing (damage only feeds the front end's frame commit; the pixels are the same either way): presenting a window resets the clip to the whole canvas before it blits the window's private buffer to the screen. The damage of that blit is its destination (moved by the origin, one pixel of margin), not the canvas. Reporting the clip made every present a full-screen damage, so the frame path cleared the whole 3D hole and compared the whole screen every city frame. Every pixel a Blt, `BltTiled` or Fill changes stays inside the reported damage, at the HD UI scale too (the rectangles are physical pixels).
#[test]
fn a_present_after_clip_reset_damages_only_its_destination() {
    for scale in [1u32, 2] {
        let gs = GGraphicSystem::install_scaled(160, 120, scale).unwrap();
        let mut rects = Vec::new();
        assert_eq!(gs.take_damage_rects(&mut rects), Damage::All);
        let screen: Rc<dyn BufferInterface> = Rc::new(GBuf(gs.screen()));
        let src: Rc<dyn BufferInterface> = Rc::new(GBuf(
            gs.draw_system.create_private_buffer_scaled(24, 16, crate::draw::color_type::XRGB8888, scale).unwrap(),
        ));
        assert!(src.fill_all(src.convert_rgb_value_to_native(200, 40, 90), None));
        let before = gs.screen_rgba();
        let ctx = screen.lock_context().unwrap();
        // PlotPresent: ClipReset, OffsetAbsolute(0, 0), then the blit to the window's absolute area.
        ctx.clip_reset();
        ctx.offset_absolute(Point::new(0, 0));
        ctx.blt(&src, &Rect::new(0, 0, 24, 16), &Rect::new(100, 90, 124, 106));
        // A tiled blit and a fill under an origin, clipped by the canvas only.
        ctx.offset_absolute(Point::new(7, 3));
        ctx.blt_tiled(&src, &Rect::new(0, 0, 8, 8), &Rect::new(0, 0, 20, 12), 0, 0);
        ctx.set_color(0xff00_ff00);
        ctx.fill(&Rect::new(40, 50, 44, 53));
        screen.unlock_context();
        let after = gs.screen_rgba();
        let d = gs.take_damage_rects(&mut rects);
        assert!(matches!(d, Damage::Rect(_)), "scale {scale}: {d:?}");
        let s = scale.cast_signed();
        let mut want = vec![
            Rect::new(99 * s, 89 * s, 125 * s, 107 * s),
            Rect::new(6 * s, 2 * s, 28 * s, 16 * s),
            Rect::new(46 * s, 52 * s, 52 * s, 57 * s),
        ];
        want.sort_by_key(|r| (r.top, r.left));
        rects.sort_by_key(|r| (r.top, r.left));
        assert_eq!(rects, want, "scale {scale}: the destinations, not the 160x120 canvas");
        let (pw, ph) = gs.physical_size();
        let mut changed = 0;
        for y in 0..ph {
            for x in 0..pw {
                let i = ((y * pw + x) * 4) as usize;
                if before[i..i + 4] != after[i..i + 4] {
                    changed += 1;
                    let (x, y) = (x.cast_signed(), y.cast_signed());
                    assert!(
                        rects.iter().any(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom),
                        "scale {scale}: pixel ({x}, {y}) changed outside the damage {rects:?}"
                    );
                }
            }
        }
        assert!(changed > 0, "scale {scale}: the draws wrote pixels");
    }
}

/// Port plumbing: [`bounded_damage`] is the destination moved by the origin, grown by one pixel, inside the clip;
/// a destination outside the clip gives an empty rectangle (nothing reported).
#[test]
fn bounded_damage_is_the_moved_destination_inside_the_clip() {
    let clip = Rect::new(0, 0, 100, 80);
    assert_eq!(bounded_damage(&clip, (10, 5), &Rect::new(2, 3, 12, 13)), Rect::new(11, 7, 23, 19));
    assert_eq!(bounded_damage(&clip, (0, 0), &Rect::new(-50, -50, 500, 500)), clip);
    let out = bounded_damage(&clip, (0, 0), &Rect::new(200, 10, 210, 20));
    assert!(out.left >= out.right, "outside the clip: {out:?}");
}

/// Port plumbing (no original address; damage only feeds the front end's frame commit): writes far apart stay
/// apart in [`GGraphicSystem::take_damage_rects`], so a clock in one corner and a tooltip in the opposite one are
/// two small rectangles instead of one box over the whole 2056×1164 screen. Overlapping and touching writes merge;
/// the bounding box `take_damage` returns is unchanged; the rectangles are physical pixels at the HD UI scale. Each
/// buffer fill is placed through the screen's draw context, one logical pixel of margin around it ([`bounded_damage`]).
#[test]
fn screen_damage_keeps_opposite_corners_apart() {
    let gs = GGraphicSystem::install_scaled(1028, 582, 2).unwrap();
    let mut rects = Vec::new();
    assert_eq!(gs.take_damage_rects(&mut rects), Damage::All);
    assert!(rects.is_empty());
    let screen = GBuf(gs.screen());
    screen.fill(0xff, &Rect::new(4, 560, 104, 578), None); // the clock, bottom left
    screen.fill(0xff, &Rect::new(940, 2, 1020, 22), None); // a tooltip, top right
    screen.fill(0xff, &Rect::new(104, 560, 120, 578), None); // touching the clock: merged into it
    let d = gs.take_damage_rects(&mut rects);
    assert_eq!(d, Damage::Rect(Rect::new(6, 2, 2042, 1158)), "the bounding box, as take_damage gives");
    rects.sort_by_key(|r| r.top);
    assert_eq!(rects, vec![Rect::new(1878, 2, 2042, 46), Rect::new(6, 1118, 242, 1158)]);
    let covered: i64 = rects.iter().map(|r| i64::from(r.right - r.left) * i64::from(r.bottom - r.top)).sum();
    assert!(covered * 100 < 2056 * 1164 * 2, "under 2% of the screen ({covered} px)");
    assert_eq!(gs.take_damage_rects(&mut rects), Damage::None);
    assert!(rects.is_empty());
}

/// Port plumbing: the rectangle list stays disjoint and bounded; past the cap the pair that grows the least
/// merges, so two far-apart rectangles survive a busy frame; every added rectangle stays covered.
#[test]
fn damage_rects_stay_disjoint_and_bounded() {
    let mut v = Vec::new();
    add_damage_rect(&mut v, Rect::new(0, 0, 10, 10), 0, 4);
    add_damage_rect(&mut v, Rect::new(2, 2, 5, 5), 0, 4); // contained: nothing new
    add_damage_rect(&mut v, Rect::new(10, 0, 20, 10), 0, 4); // touching: merged
    assert_eq!(v, vec![Rect::new(0, 0, 20, 10)]);
    add_damage_rect(&mut v, Rect::new(5, 5, 5, 9), 0, 4); // empty: ignored
    assert_eq!(v.len(), 1);
    // Five small rects along the top and one far corner, cap 4.
    let mut v = Vec::new();
    let added: Vec<Rect> =
        (0..5).map(|i| Rect::new(i * 30, 0, i * 30 + 10, 10)).chain([Rect::new(2000, 1100, 2010, 1110)]).collect();
    for r in &added {
        add_damage_rect(&mut v, *r, 0, 4);
    }
    assert!(v.len() <= 4);
    assert!(v.contains(&Rect::new(2000, 1100, 2010, 1110)), "the far corner is not merged into the top: {v:?}");
    for r in &added {
        assert!(v.iter().any(|o| o.left <= r.left && o.top <= r.top && o.right >= r.right && o.bottom >= r.bottom));
    }
    for (i, a) in v.iter().enumerate() {
        for b in &v[i + 1..] {
            assert!(!rects_near(a, b, 0), "{a:?} and {b:?} touch");
        }
    }
}
