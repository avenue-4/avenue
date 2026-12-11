//! The manager as created at app init: a COM face (`GlyphTextureManagerInterface`), a system service face (`on_tick`) and a message target face (`do_message`). The manager's logic lives in [`av_iface::types::GlyphTextureManagerImpl`]. Calls it makes above av_iface go through [`AppGlyphTextureEnv`].
//! Every face borrows the one `RefCell` for the length of its call. None of the manager's calls reaches the manager again (the env only talks to WCM, GS, the texture binding factory, MS2 and the framework), so the borrow never collides. The service face reads its ID, priorities and running flag outside the state, so the framework can register the service from inside `init` (`AddSystemService` and `AddToTick` run while `init` holds the state) without seeing it busy.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::types::{GlyphTextureManagerEnv, GlyphTextureManagerImpl};
use av_iface::{
    CachedStringTextureInterface, GlyphAndFontInfo, GlyphTextureInfoInterface, GlyphTextureManagerInterface, GridRect,
    Rect2D, TextureBindingRef,
};
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};
use framework::{EngineString, Object};
use graphic::font::FontInterface;

/// Index of kStringTextureCacheSize in the int render properties: Init reads the value of record 23
/// from the int vector of the render properties.
pub const STRING_TEXTURE_CACHE_SIZE_PROPERTY: u32 = 23;

/// GlyphTextureManagerImpl (0x80 bytes): the manager state behind its three faces.
pub struct GlyphTextureManager {
    /// Self handle: the interface methods (called through `&dyn`) hand `this` to the glyph and
    /// cached-string textures they create, and no `Rc` reaches them.
    me: Weak<GlyphTextureManager>,
    /// The system service this manager registers as: its ID (0xabeb5e37) and whether it is running.
    service_id: Cell<u32>,
    service_running: Cell<bool>,
    /// The manager's members.
    pub state: RefCell<GlyphTextureManagerImpl>,
}

impl GlyphTextureManager {
    /// Constructed as a system service with ID `0xabeb5e37` and priority `-2000000`. The reference count and flag start at 0, the map and list start empty, and the budget is 1 MiB.
    /// App init then installs [`AppGlyphTextureEnv`] on it. The manager's calls above av_iface go through the env.
    pub fn new() -> Rc<GlyphTextureManager> {
        Rc::new_cyclic(|me| GlyphTextureManager {
            me: me.clone(),
            service_id: Cell::new(GlyphTextureManagerImpl::SERVICE_ID),
            service_running: Cell::new(false),
            state: RefCell::new(GlyphTextureManagerImpl::new()),
        })
    }

    /// `this` as GlyphTextureManagerInterface (what GetGlyphTexture/GetCachedStringTexture store).
    fn this(&self) -> Option<Rc<dyn GlyphTextureManagerInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn GlyphTextureManagerInterface>)
    }

    /// Initialisation entry point (see `GlyphTextureManagerImpl::init`).
    pub fn init(&self) -> bool {
        self.state.borrow_mut().init()
    }

    pub fn shutdown(&self) -> bool {
        // The glyphs dropped here release the manager they hold (a `Rc` of `self`, never the
        // last one: the app and the framework keep theirs), so no drop runs inside the borrow.
        self.state.borrow_mut().shutdown()
    }
}

impl Object for GlyphTextureManager {
    // Interface query answers only interface ID `0x0b54c519` (`GlyphTextureManagerInterface`).
    // The manager state is reached through [`GlyphTextureManagerInterface::with_state`].
    framework::interfaces! { GlyphTextureManager {
        dyn GlyphTextureManagerInterface,
    } }
    // `add_ref` and `release` do no extra work on last release; the `Rc` handles the count.
}

impl GlyphTextureManagerInterface for GlyphTextureManager {
    /// Exposes the manager's members behind the interface. Cached string textures use this to reach the manager when getting their texture ID.
    fn with_state(&self, f: &mut dyn FnMut(&mut GlyphTextureManagerImpl)) {
        f(&mut self.state.borrow_mut());
    }
    /// Gets the glyph texture for a glyph and font.
    fn get_glyph_texture(
        &self,
        glyph_and_font_info: &GlyphAndFontInfo,
        out_glyph_texture_info: &mut Option<Rc<dyn GlyphTextureInfoInterface>>,
    ) -> bool {
        let this = self.this();
        self.state.borrow_mut().get_glyph_texture(this.as_ref(), glyph_and_font_info, out_glyph_texture_info)
    }
    /// Converts a string into an array of glyph textures.
    fn string_to_glyph_texture_array(
        &self,
        out_glyph_and_font_info: &mut GlyphAndFontInfo,
        out_string: &mut EngineString,
        out_options: &mut Vec<Option<Rc<dyn GlyphTextureInfoInterface>>>,
    ) {
        let this = self.this();
        self.state.borrow_mut().string_to_glyph_texture_array(
            this.as_ref(),
            out_glyph_and_font_info,
            out_string,
            out_options,
        );
    }
    /// Gets the cached texture for a string.
    fn get_cached_string_texture(
        &self,
        id: u32,
        out_string: &mut EngineString,
        out_cached_string_texture: &mut Option<Rc<dyn CachedStringTextureInterface>>,
    ) -> bool {
        let this = self.this();
        self.state.borrow().get_cached_string_texture(this.as_ref(), id, out_string, out_cached_string_texture)
    }
}

impl av_base::Service for GlyphTextureManager {
    fn service_id(&self) -> u32 {
        self.service_id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    /// Priority of this system service, which is also its tick priority: `-2000000`.
    fn service_priority(&self) -> i32 {
        GlyphTextureManagerImpl::SERVICE_PRIORITY
    }
    fn service_tick_priority(&self) -> i32 {
        GlyphTextureManagerImpl::SERVICE_PRIORITY
    }
    fn is_service_running(&self) -> bool {
        self.service_running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.service_running.set(running);
    }
    /// Forwards to `GlyphTextureManagerImpl::init`.
    fn init(&self) -> bool {
        GlyphTextureManager::init(self)
    }
    /// Forwards to `GlyphTextureManagerImpl::shutdown`.
    fn shutdown(&self) -> bool {
        GlyphTextureManager::shutdown(self)
    }
    /// Forwards the framework tick. A tick that arrives while one of the manager's own calls holds the state is skipped and returns `true` rather than panicking on the borrow. This cannot happen in practice, since none of those calls runs the framework.
    fn on_tick(&self, n: u32) -> bool {
        match self.state.try_borrow_mut() {
            Ok(mut st) => st.on_tick(n),
            Err(_) => true,
        }
    }
    /// Idle callback: does nothing and returns `true`.
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

impl MessageTarget2Interface for GlyphTextureManager {
    /// Forwards the message, dispatched by its message type, to `GlyphTextureManagerImpl::do_message`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        self.state.borrow_mut().do_message(ty)
    }
}

// ---------------------------------------------------------------------------------------------
// The env
// ---------------------------------------------------------------------------------------------

/// The game-side calls the manager makes, for the single manager that app init creates.
pub struct AppGlyphTextureEnv {
    pub mgr: Weak<GlyphTextureManager>,
}

/// `system_font(id)` on the window-manager service: the service hands out the av_win face; the
/// system fonts are `graphic_bind::GFont` over the graphic font the manager draws with. Another
/// font (none is registered by the game) gives null, as a missing font does.
fn system_font(id: u32) -> Option<Rc<dyn FontInterface>> {
    let f = av_win::services::wcm()?.system_font(id.cast_signed())?;
    Some(f.graphic_font()? as Rc<dyn FontInterface>)
}

/// The TextureBindingFactory behind a TextureBindingFactoryInterface face.
fn concrete_factory(
    f: &Rc<dyn av_iface::TextureBindingFactoryInterface>,
) -> Option<Rc<av_scene3d::com::TextureBindingFactoryCom>> {
    av_scene3d::com::TextureBindingFactoryCom::concrete(f)
}

/// `CreateTextureFromText`'s own lookups (av_scene3d `TextureUtilityServices`).
struct TextServices {
    rz_factory: Option<Rc<av_scene3d::com::TextureBindingFactoryCom>>,
    sl_factory: Option<Rc<av_scene3d::com::TextureBindingFactoryCom>>,
}

impl av_scene3d::texture_utilities::TextureUtilityServices for TextServices {
    fn texture_binding_factory(&self) -> Option<&dyn av_scene3d::texture_utilities::TextureBindingSource> {
        self.rz_factory.as_ref().map(|f| &f.factory as &dyn av_scene3d::texture_utilities::TextureBindingSource)
    }
    /// `SL::spTextureBindingFactory`, dereferenced unchecked by `CreateCompressedTextureFromTextBuffer`.
    fn sl_texture_binding_factory(&self) -> &dyn av_scene3d::texture_utilities::TextureBindingSource {
        self.sl_factory
            .as_ref()
            .map(|f| &f.factory)
            .expect("SL::spTextureBindingFactory is null (the original crashes)")
    }
    fn system_font(&self, id: i32) -> Option<Rc<dyn FontInterface>> {
        system_font(id.cast_unsigned())
    }
    /// Creates a buffer through the graphic system service.
    fn create_buffer(&self) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
        let gs = graphic::services::get::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(
            graphic::ids::SERVICE_GZGRAPHICSYSTEM,
        )?;
        Some(gs.create_buffer() as Rc<dyn graphic::buffer::BufferInterface>)
    }
}

impl GlyphTextureManagerEnv for AppGlyphTextureEnv {
    /// Reads the string texture cache size from the render properties (int property 23, `kStringTextureCacheSize`). The result is not checked.
    fn texture_memory_kb(&self) -> i32 {
        let app = ctx().sc4();
        let rp = app.get_render_properties().expect("GetRenderProperties is null (the original crashes)");
        let kb = rp.int_value(STRING_TEXTURE_CACHE_SIZE_PROPERTY);
        // Intentional divergence (live play only): raise the 2003 1 MiB text/label cache to 64 MiB
        // so street and city labels don't thrash glyph textures on every pan/zoom.
        if framework::clock::deterministic() { kb } else { kb.max(64 * 1024) }
    }
    /// Init: adds this manager as a system service on the framework, and adds it to the tick.
    fn framework_register(&self) {
        let (Some(fw), Some(me)) = (ctx().try_fw(), self.mgr.upgrade()) else { return };
        fw.add_system_service(me.clone() as av_base::ServiceRef);
        fw.add_to_tick(me as av_base::ServiceRef);
    }
    /// Init and Shutdown call `ms2_notification` to add or remove a message notification on the
    /// message server. Unlike the original game, when there is no message server (the game never
    /// has one), the call is skipped rather than made through a null pointer.
    fn ms2_notification(&self, add: bool, msg: u32) {
        let Some(ms2) = av_iface::prelude::ctx().try_ms2_service() else {
            return;
        };
        let Some(me) = self.mgr.upgrade() else { return };
        let target: TargetRef = me;
        if add {
            ms2.add_notification(&target, msg);
        } else {
            ms2.remove_notification(&target, msg);
        }
    }
    /// `DoMessage`: `SL::spTextureBindingFactory != NULL`.
    fn texture_binding_factory_present(&self) -> bool {
        ctx().try_texture_binding_factory().is_some()
    }
    fn font(&self, id: u32) -> Option<Rc<dyn FontInterface>> {
        system_font(id)
    }
    /// Creates a texture from text, returning it through the texture binding out-parameter. The three callers pass an empty binding.
    fn create_texture_from_text(
        &self,
        text: &str,
        binding: &mut Option<Rc<TextureBindingRef>>,
        font: Option<&Rc<dyn FontInterface>>,
        size: &mut (i32, i32),
        rect: &mut Rect2D,
        compressed: bool,
    ) -> bool {
        let services = TextServices {
            rz_factory: av_iface::prelude::ctx()
                .try_texture_binding_factory_service()
                .as_ref()
                .and_then(concrete_factory),
            sl_factory: ctx().try_texture_binding_factory().as_ref().and_then(concrete_factory),
        };
        let mut out = None;
        let mut pt = av_iface::IntPoint { x: size.0, y: size.1 };
        let ok = av_scene3d::texture_utilities::create_texture_from_text(
            text.as_bytes(),
            &mut out,
            font,
            Some(&mut pt),
            Some(rect),
            compressed,
            &services,
        );
        *size = (pt.x, pt.y);
        *binding = out.map(|b| Rc::new(b) as Rc<TextureBindingRef>);
        ok
    }
    fn ceil_pow2(&self, v: i32) -> i32 {
        av_scene3d::texture_utilities::ceil_pow2(v.cast_unsigned()).cast_signed()
    }
    /// `GetCharLength(p, len, GetCurrentFrameworkCodePage())` (8 on the Mac).
    fn char_length(&self, bytes: &[u8], len: u32) -> u32 {
        framework::xglobal::get_char_length(
            bytes,
            len,
            av_win::controls::value_support::get_current_framework_code_page(),
        )
    }
    fn new_glyph_texture_info(&self) -> Rc<dyn GlyphTextureInfoInterface> {
        ::av_lib::glyph_texture_manager::GlyphTextureInfo::new_counted()
    }
    fn with_glyph_binding(
        &self,
        info: &Rc<dyn GlyphTextureInfoInterface>,
        f: &mut dyn FnMut(&RefCell<Option<Rc<TextureBindingRef>>>),
    ) {
        let info = ::av_lib::glyph_texture_manager::concrete_glyph_info(info)
            .expect("cISC4GlyphTextureInfo is not a cSC4GlyphTextureInfo");
        f(&info.texture_binding);
    }
    fn set_glyph_texture_info(
        &self,
        info: &Rc<dyn GlyphTextureInfoInterface>,
        glyph: &EngineString,
        texture_size: (i32, i32),
        glyph_size: (i32, i32),
        coords: GridRect<f32>,
    ) {
        let i = ::av_lib::glyph_texture_manager::concrete_glyph_info(info)
            .expect("cISC4GlyphTextureInfo is not a cSC4GlyphTextureInfo");
        i.glyph.borrow_mut().copy_from(glyph);
        i.texture_size.set((texture_size.0.trunc::<u16>(), texture_size.1.trunc::<u16>()));
        i.glyph_size.set((glyph_size.0.trunc::<u16>(), glyph_size.1.trunc::<u16>()));
        i.coords.set(coords);
    }
    fn new_cached_string_texture(
        &self,
        manager: Option<&Rc<dyn GlyphTextureManagerInterface>>,
        text: &EngineString,
        font: Option<Rc<dyn FontInterface>>,
        size: (i32, i32),
    ) -> Rc<dyn CachedStringTextureInterface> {
        ::av_lib::glyph_texture_manager::CachedStringTexture::new_counted(manager, text, font, size)
    }
}

/// App init creates the manager, takes a reference, installs the env, then runs `init`.
pub fn create_and_init() -> Rc<GlyphTextureManager> {
    let m = GlyphTextureManager::new();
    av_iface::types::install_glyph_texture_manager_env(Rc::new(AppGlyphTextureEnv { mgr: Rc::downgrade(&m) }));
    m.init();
    m
}

#[cfg(test)]
mod tests;
