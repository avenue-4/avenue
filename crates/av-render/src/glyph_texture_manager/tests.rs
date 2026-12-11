use super::*;
use framework::math::Rect;
use framework::object::RoleLookup as _;
use graphic::font::{FontRenderer, FontSurface};

/// A font with zero metrics: every query answers its default value.
struct StubFont;
impl Object for StubFont {}
impl FontInterface for StubFont {
    fn init(&self) -> bool {
        Default::default()
    }
    fn shutdown(&self) -> bool {
        Default::default()
    }
    fn get_name(&self) -> String {
        String::default()
    }
    fn get_style(&self) -> u32 {
        Default::default()
    }
    fn has_style(&self, _style: u32) -> bool {
        Default::default()
    }
    fn set_style(&self, _style: u32, _on: bool) {}
    fn get_type(&self) -> u32 {
        Default::default()
    }
    fn get_size(&self) -> u32 {
        Default::default()
    }
    fn set_size(&self, _size: u32) -> bool {
        Default::default()
    }
    fn get_font_color(&self) -> u32 {
        Default::default()
    }
    fn get_font_background_color(&self) -> u32 {
        Default::default()
    }
    fn set_font_color(&self, _color: u32, _background: u32) {}
    fn get_antialiasing(&self) -> u32 {
        Default::default()
    }
    fn set_antialiasing(&self, _mode: u32) {}
    fn get_antialiasing_gamma_correction(&self) -> f32 {
        Default::default()
    }
    fn set_antialiasing_gamma_correction(&self, _gamma: f32) {}
    fn get_antialiasing_sharpness(&self) -> f32 {
        Default::default()
    }
    fn set_antialiasing_sharpness(&self, _sharpness: f32) {}
    fn get_file_path(&self) -> String {
        String::default()
    }
    fn set_file_path(&self, _path: &str) {}
    fn get_code_page(&self) -> i32 {
        Default::default()
    }
    fn set_code_page(&self, _code_page: i32) -> bool {
        Default::default()
    }
    fn is_code_page_available(&self, _code_page: i32) -> bool {
        Default::default()
    }
    fn is_char_encoding_available(&self, _encoding: i32) -> bool {
        Default::default()
    }
    fn is_char_available(&self, _text: &[u8], _len: u32) -> bool {
        Default::default()
    }
    fn preload_chars(&self, _text: &[u8], _len: u32) -> bool {
        Default::default()
    }
    fn get_scaling(&self) -> (f32, f32) {
        Default::default()
    }
    fn set_scaling(&self, _x: f32, _y: f32) {}
    fn get_advance_scaling(&self) -> (f32, f32) {
        Default::default()
    }
    fn set_advance_scaling(&self, _x: f32, _y: f32) {}
    fn get_spacing_adjustment(&self) -> (i32, i32) {
        Default::default()
    }
    fn set_spacing_adjustment(&self, _x: i32, _y: i32) {}
    fn get_line_height(&self) -> i32 {
        Default::default()
    }
    fn char_width(&self, _text: &[u8], _len: u32) -> i32 {
        Default::default()
    }
    fn char_height(&self, _text: &[u8], _len: u32) -> i32 {
        Default::default()
    }
    fn get_size_above_baseline(&self) -> i32 {
        Default::default()
    }
    fn get_size_below_baseline(&self) -> i32 {
        Default::default()
    }
    fn get_advance_width(&self, _text: &[u8], _len: u32) -> i32 {
        Default::default()
    }
    fn calculate_words_to_fit_in_width(
        &self,
        _text: &[u8],
        _len: u32,
        _width: u32,
        _out_width: Option<&mut u32>,
        _mode: u32,
    ) -> u32 {
        Default::default()
    }
    fn calculate_chars_to_fit_in_width(
        &self,
        _text: &[u8],
        _len: u32,
        _width: u32,
        _out_width: Option<&mut u32>,
    ) -> u32 {
        Default::default()
    }
    fn calculate_number_of_lines(&self, _text: &[u8], _len: u32, _width: u32) -> u32 {
        Default::default()
    }
    fn calculate_width_of_lines(&self, _text: &[u8], _len: u32, _height: u32) -> u32 {
        Default::default()
    }
    fn calculate_text_area(
        &self,
        _text: &[u8],
        _len: u32,
        _rect: &mut Rect,
        _multi_line: bool,
        _fit_width: bool,
    ) -> u32 {
        Default::default()
    }
    fn calculate_text_area_bounded(
        &self,
        _text: &[u8],
        _len: u32,
        _rect: &mut Rect,
        _min_width: i32,
        _max_width: i32,
        _max_height: i32,
    ) -> bool {
        Default::default()
    }
    fn text_area(&self, _text: &[u8], _len: u32, _rect: &mut Rect) -> u32 {
        Default::default()
    }
    fn get_string_width(&self, _text: &[u8], _len: u32) -> u32 {
        0
    }
    fn get_string_visible_width(&self, _text: &[u8], _len: u32) -> (u32, u32) {
        (0, 0)
    }
    fn format_for_ellipsis(&self, _text: &mut Vec<u8>, _ellipsis: &[u8], _rect: &Rect, _skip: bool) -> u32 {
        Default::default()
    }
    fn draw_text_line(
        &self,
        _surface: Option<FontSurface<'_>>,
        _x: i32,
        _y: i32,
        _text: &[u8],
        _len: u32,
        _color: u32,
        _background: u32,
        _clip: Option<&Rect>,
        _pos: Option<&mut (i32, i32)>,
    ) -> bool {
        Default::default()
    }
    fn draw_text_paragraph(
        &self,
        _surface: Option<FontSurface<'_>>,
        _rect: &Rect,
        _text: &[u8],
        _len: u32,
        _align: i32,
        _color: u32,
        _background: u32,
        _clip: Option<&Rect>,
        _pos: Option<&mut (i32, i32)>,
    ) -> bool {
        Default::default()
    }
    fn get_renderer(&self) -> Option<Rc<dyn FontRenderer>> {
        Option::default()
    }
    fn set_renderer(&self, _renderer: Option<Rc<dyn FontRenderer>>) {}
    fn lock_surface_for_font_use(&self, _surface: FontSurface<'_>) -> bool {
        Default::default()
    }
    fn unlock_surface_for_font_use(&self, _surface: FontSurface<'_>) -> bool {
        Default::default()
    }
}

thread_local! { static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
fn log(s: impl Into<String>) {
    LOG.with(|l| l.borrow_mut().push(s.into()));
}
fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// An env that records the calls and makes `ok` textures of size (16, 8).
struct Env {
    ok: Cell<bool>,
    font: Option<Rc<dyn FontInterface>>,
}
impl GlyphTextureManagerEnv for Env {
    fn texture_memory_kb(&self) -> i32 {
        log("memory");
        7
    }
    fn framework_register(&self) {
        log("register");
    }
    fn ms2_notification(&self, add: bool, msg: u32) {
        log(format!("ms2 {add} {msg:x}"));
    }
    fn texture_binding_factory_present(&self) -> bool {
        false
    }
    fn font(&self, id: u32) -> Option<Rc<dyn FontInterface>> {
        log(format!("font {id:x}"));
        self.font.clone()
    }
    fn create_texture_from_text(
        &self,
        text: &str,
        binding: &mut Option<Rc<TextureBindingRef>>,
        _: Option<&Rc<dyn FontInterface>>,
        size: &mut (i32, i32),
        rect: &mut Rect2D,
        _: bool,
    ) -> bool {
        log(format!("ctt {text}"));
        if !self.ok.get() {
            return false;
        }
        *binding = Some(Rc::new(av_scene3d::texture_binding::TextureBindingRef::standalone(vec![5])));
        *size = (16, 8);
        *rect = Rect2D { right: 9.0, bottom: 7.0, left: 1.0, top: 2.0 };
        true
    }
    fn ceil_pow2(&self, v: i32) -> i32 {
        av_scene3d::texture_utilities::ceil_pow2(v.cast_unsigned()).cast_signed()
    }
    fn char_length(&self, _: &[u8], _: u32) -> u32 {
        1
    }
    fn new_glyph_texture_info(&self) -> Rc<dyn GlyphTextureInfoInterface> {
        AppGlyphTextureEnv { mgr: Weak::new() }.new_glyph_texture_info()
    }
    fn with_glyph_binding(
        &self,
        info: &Rc<dyn GlyphTextureInfoInterface>,
        f: &mut dyn FnMut(&RefCell<Option<Rc<TextureBindingRef>>>),
    ) {
        AppGlyphTextureEnv { mgr: Weak::new() }.with_glyph_binding(info, f);
    }
    fn set_glyph_texture_info(
        &self,
        info: &Rc<dyn GlyphTextureInfoInterface>,
        g: &EngineString,
        t: (i32, i32),
        s: (i32, i32),
        c: GridRect<f32>,
    ) {
        AppGlyphTextureEnv { mgr: Weak::new() }.set_glyph_texture_info(info, g, t, s, c);
    }
    fn new_cached_string_texture(
        &self,
        m: Option<&Rc<dyn GlyphTextureManagerInterface>>,
        text: &EngineString,
        font: Option<Rc<dyn FontInterface>>,
        size: (i32, i32),
    ) -> Rc<dyn CachedStringTextureInterface> {
        AppGlyphTextureEnv { mgr: Weak::new() }.new_cached_string_texture(m, text, font, size)
    }
}

fn install(ok: bool, font: bool) -> Rc<Env> {
    let font = font.then(|| Rc::new(StubFont) as Rc<dyn FontInterface>);
    let env = Rc::new(Env { ok: Cell::new(ok), font });
    av_iface::types::install_glyph_texture_manager_env(env.clone());
    take_log();
    env
}

/// Init takes the budget from the app (KiB shifted left by 10, so converted to bytes), registers the framework hooks and the MS2 notification, and does nothing on a second call. Shutdown removes it once.
#[test]
fn init_and_shutdown_run_once() {
    install(true, true);
    let m = GlyphTextureManager::new();
    assert_eq!(m.state.borrow().memory_budget, 0x10_0000);
    assert!(m.init());
    assert!(m.init());
    assert_eq!(m.state.borrow().memory_budget, 7 << 10);
    assert_eq!(take_log(), ["memory", "register", "ms2 true 8acaa95f"]);
    assert!(m.shutdown());
    assert!(m.shutdown());
    assert_eq!(take_log(), ["ms2 false 8acaa95f"]);
}

/// interface answers only the interface ID `0x0b54c519`, which exposes the state `concrete_manager` reads. The service interface keeps the values `0xabeb5e37` and `-2000000`.
#[test]
fn faces_of_the_manager() {
    use av_base::Service;
    let m = GlyphTextureManager::new();
    assert!(Object::by_id(m.clone(), 1).is_none());
    let face: Rc<dyn GlyphTextureManagerInterface> = m.role::<dyn GlyphTextureManagerInterface>().unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&face), Rc::as_ptr(&m)));
    // the state is reachable through the face and not held
    let mut reached = false;
    face.with_state(&mut |_| reached = true);
    assert!(reached);
    assert_eq!(m.service_id(), 0xabeb_5e37);
    assert_eq!((m.service_priority(), m.service_tick_priority()), (-2_000_000, -2_000_000));
    // Readable while the state is held (Init registers it from inside), and a tick then is
    // skipped instead of panicking.
    let _b = m.state.borrow_mut();
    assert!(!m.is_busy());
    assert_eq!(m.service_id(), 0xabeb_5e37);
    assert!(m.on_tick(1000));
}

// create_and_init_registers_with_the_framework builds the real Application: it runs in avenue
// (src/carved_tests/render_glyph_texture_manager.rs) since the split (step 3a).

/// `GetGlyphTexture` through the COM face with the production info objects: a miss builds a
/// GlyphTextureInfo (count 1 in the map, manager = this), the second call is the cache
/// hit; a failed texture leaves the map alone; Shutdown empties the map and clears the
/// manager of every glyph.
#[test]
fn get_glyph_texture_with_real_infos() {
    let env = install(true, true);
    let m = GlyphTextureManager::new();
    let key = GlyphAndFontInfo { glyph: EngineString::from_str("A"), font_id: 0x2c1f_d612 };
    let mut out = None;
    assert!(GlyphTextureManagerInterface::get_glyph_texture(&*m, &key, &mut out));
    let info = out.clone().unwrap();
    assert_eq!(info.get_texture_size(), (16, 8));
    assert_eq!(info.get_glyph_size(), (8, 5));
    let mut g = EngineString::new();
    info.get_glyph(&mut g);
    assert_eq!(g.as_str(), "A");
    let c = ::av_lib::glyph_texture_manager::concrete_glyph_info(&info).unwrap();
    assert_eq!(c.ref_count.get(), 1);
    assert!(c.manager.borrow().as_ref().is_some_and(|mm| std::ptr::addr_eq(Rc::as_ptr(mm), Rc::as_ptr(&m))));
    assert_eq!(take_log(), ["font 2c1fd612", "ctt A"]);
    let mut again = None;
    assert!(GlyphTextureManagerInterface::get_glyph_texture(&*m, &key, &mut again));
    assert!(Rc::ptr_eq(again.as_ref().unwrap(), &info));
    assert_eq!(take_log(), [] as [std::string::String; 0]);
    env.ok.set(false);
    let key_b = GlyphAndFontInfo { glyph: EngineString::from_str("B"), font_id: 0x2c1f_d612 };
    assert!(!GlyphTextureManagerInterface::get_glyph_texture(&*m, &key_b, &mut None));
    assert_eq!(m.state.borrow().glyphs.len(), 1);
    install(true, true);
    m.init();
    m.shutdown();
    assert!(m.state.borrow().glyphs.is_empty());
    assert!(c.manager.borrow().is_none());
}

/// `StringToGlyphTextureArray` and `GetCachedStringTexture` on the COM face: one glyph per
/// character; the cached string texture carries the manager, text, font, size and count 1.
#[test]
fn string_array_and_cached_texture() {
    install(true, true);
    let m = GlyphTextureManager::new();
    let mut key = GlyphAndFontInfo { glyph: EngineString::new(), font_id: 3 };
    let mut text = EngineString::from_str("ab");
    let mut v = vec![None];
    m.string_to_glyph_texture_array(&mut key, &mut text, &mut v);
    assert_eq!(v.len(), 2);
    assert_eq!(m.state.borrow().glyphs.len(), 2);
    let mut out = None;
    assert!(m.get_cached_string_texture(3, &mut text, &mut out));
    let t = out.unwrap();
    let c = t.role::<::av_lib::glyph_texture_manager::CachedStringTexture>().unwrap();
    assert_eq!(c.ref_count.get(), 1);
    assert_eq!(c.text.borrow().as_str(), "ab");
    assert!(c.font.borrow().is_some());
    assert!(c.manager.borrow().is_some());
    assert_eq!(t.get_texture_size(), c.get_texture_size());
}

/// `DoMessage` through the message-target interface: the reload message empties the queue. `OnTick` through the service interface returns true.
#[test]
fn message_and_tick_faces() {
    use av_base::Service;
    install(true, true);
    let m = GlyphTextureManager::new();
    m.state.borrow_mut().queued_bytes = 10;
    m.state.borrow_mut().texture_count = 2;
    let msg = framework::message2::StandardMessage::with_type(0x1234);
    let msg: MessageRef = msg;
    assert!(MessageTarget2Interface::do_message(&*m, &msg));
    assert_eq!(m.state.borrow().queued_bytes, 10);
    let msg = framework::message2::StandardMessage::with_type(GlyphTextureManagerImpl::MSG_RELOAD_TEXTURES);
    let msg: MessageRef = msg;
    assert!(MessageTarget2Interface::do_message(&*m, &msg));
    assert_eq!((m.state.borrow().queued_bytes, m.state.borrow().texture_count), (0, 0));
    assert!(m.on_tick(100));
    assert!(m.on_idle(100));
}

/// The production env pieces that need no services: `CeilPow2`, `GetCharLength` in code page 8
/// (UTF-8), the app's render property 23 index, and no font without a WCM.
#[test]
fn app_env_helpers() {
    let env = AppGlyphTextureEnv { mgr: Weak::new() };
    assert_eq!(env.ceil_pow2(17), 32);
    assert_eq!(env.ceil_pow2(1), 1);
    assert_eq!(env.char_length("é".as_bytes(), 2), 2);
    assert_eq!(env.char_length(b"a", 1), 1);
    assert_eq!(STRING_TEXTURE_CACHE_SIZE_PROPERTY * 0x48 + 0x38, 0x6b0);
    let rp = crate::render_properties::RenderProperties::new();
    assert_eq!(rp.int_value(STRING_TEXTURE_CACHE_SIZE_PROPERTY), 1024);
    assert!(env.font(0x2c1f_d612).is_none() || av_win::services::wcm().is_some());
    // No manager: the framework and MS2 calls are skipped.
    env.framework_register();
    env.ms2_notification(true, 1);
}
