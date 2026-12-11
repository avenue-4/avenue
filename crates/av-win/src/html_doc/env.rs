//! The `HtmlEnv` the HTML document uses for graphics, fonts, the window and URL handling, built on the services av_win already provides (`crate::services` for the GS and font system, `controls::graph::rzdraw` for drawing routines).
//! Unlike the original game, images are loaded by an installable loader ([`set_image_loader`]) and handed back when the document is set, not through a WWW system job message. Network schemes are not loaded.
//! Unlike the original game, URL handling is not a full URL class. Relative URL resolution is an installable resolver ([`set_url_resolver`]) with a plain default.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use super::elements::{BufferHandle, FontHandle, GameFont, HtmlEnv};
use crate::draw::BufferInterface;
use crate::services;

/// Loads the bitmap of an image URL (a file or a resource of a .dat). None: not found.
pub type ImageLoader = fn(url: &[u8]) -> Option<Rc<dyn BufferInterface>>;
/// Resolves a relative `href` against `base` to produce the full URL.
pub type UrlResolver = fn(href: &[u8], base: &[u8]) -> Vec<u8>;

thread_local! {
    static IMAGE_LOADER: RefCell<Option<ImageLoader>> = const { RefCell::new(None) };
    static URL_RESOLVER: RefCell<Option<UrlResolver>> = const { RefCell::new(None) };
}

/// Installs the loader of local images (the app: files and the `sc4://` resources).
pub fn set_image_loader(f: Option<ImageLoader>) {
    IMAGE_LOADER.with(|l| *l.borrow_mut() = f);
}
/// Installs URL's resolution (when the net crate ports URL).
pub fn set_url_resolver(f: Option<UrlResolver>) {
    URL_RESOLVER.with(|l| *l.borrow_mut() = f);
}

/// The image loader for `url`, None for the network schemes (http, https, ftp): the
/// WWWSystem HTTP/FTP jobs are not ported (divergence: the servers no longer exist).
pub fn load_image(url: &[u8]) -> Option<Rc<dyn BufferInterface>> {
    let lower = url.to_ascii_lowercase();
    if [&b"http:"[..], b"https:", b"ftp:"].iter().any(|p| lower.starts_with(p)) {
        return None;
    }
    IMAGE_LOADER.with(|l| *l.borrow()).and_then(|f| f(url))
}

/// Default of [`set_url_resolver`]: an absolute href (with a scheme) or no base stays as it
/// is; otherwise the href replaces what follows the base's last '/'.
fn resolve_url(href: &[u8], base: &[u8]) -> Vec<u8> {
    if let Some(f) = URL_RESOLVER.with(|l| *l.borrow()) {
        return f(href, base);
    }
    let has_scheme =
        href.iter().position(|&c| c == b':').is_some_and(|i| i > 1 && href[..i].iter().all(u8::is_ascii_alphanumeric));
    if has_scheme || base.is_empty() {
        return href.to_vec();
    }
    if let Some(frag) = href.strip_prefix(b"#") {
        let cut = base.iter().position(|&c| c == b'#').unwrap_or(base.len());
        let mut v = base[..cut].to_vec();
        v.push(b'#');
        v.extend_from_slice(frag);
        return v;
    }
    let cut = base.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
    let mut v = base[..cut].to_vec();
    v.extend_from_slice(href);
    v
}

/// The game's `HtmlEnv` for one window.
pub struct GameHtmlEnv {
    /// Base URL shared between the HTML window and the documents it owns.
    pub window_base: Rc<RefCell<Vec<u8>>>,
    /// The `RequestImage` calls of the parse: (element id, full URL), in order.
    pub requests: RefCell<Vec<(u32, Vec<u8>)>>,
}

impl GameHtmlEnv {
    pub fn new(window_base: Rc<RefCell<Vec<u8>>>) -> Self {
        GameHtmlEnv { window_base, requests: RefCell::new(Vec::new()) }
    }
}

impl HtmlEnv for GameHtmlEnv {
    /// Converts an RGB colour to the graphics system's native pixel value, using
    /// `convert_rgb_value_to_native` on the GS service.
    fn rgb_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
    }
    /// Acquires a font from the font system for the given names, type, size, style and share flag,
    /// via `font_acquire`.
    fn font_acquire(&self, names: &[u8], font_type: u32, size: u32, style: u32, share: bool) -> Option<FontHandle> {
        let fs = services::font_sys()?;
        // av_win's trait names the slot's parameters (size, style, codePage); the values go
        // in the original's order (type, size, style), as GFontSys::font_acquire takes them.
        let f = fs.font_acquire(
            &String::from_utf8_lossy(names),
            font_type.cast_signed(),
            size,
            style.cast_signed(),
            share,
        )?;
        Some(Rc::new(GameFont(f)))
    }
    fn full_url(&self, href: &[u8], base: &[u8]) -> Vec<u8> {
        resolve_url(href, base)
    }
    /// Sets the base URL that relative links are resolved against.
    fn window_base_url(&self, url: &[u8]) {
        *self.window_base.borrow_mut() = url.to_vec();
    }
    /// Records an image request. The window loads the image once the document is set (see [`crate::html::WinHTML::internal_set_document`]).
    fn request_image(&self, id: u32, url: &[u8]) {
        self.requests.borrow_mut().push((id, url.to_vec()));
    }
    /// Builds the buffer for a bullet marker. It is created through the GS and initialised to `size + 4` by `size + 2` with `{3, 16}`.
    /// Fills the whole buffer under lock flag `0x8001` with the body background colour, or 192,192,192 when there is none.
    /// For style 0, draws a circle inscribed in the box from (0,0) to (`size - 1`, `size - 1`) in the bullet colour, under lock flag `0x8100`.
    fn create_bullet_buffer(
        &self,
        style: i32,
        size: u32,
        color: u32,
        bg: Option<(u8, u8, u8)>,
    ) -> Option<BufferHandle> {
        let gs = services::gs()?;
        let b = gs.create_buffer()?;
        b.init(size + 4, size + 2, 3);
        let (r, g, bl) = bg.unwrap_or((192, 192, 192));
        let fill = b.convert_rgb_value_to_native(r, g, bl);
        if b.lock(0x8001) {
            b.fill_all(fill, None);
            b.unlock(0x8001);
        }
        if style == 0 && b.lock(0x8100) {
            let s = size.cast_signed() - 1;
            crate::controls::graph::rzdraw::draw_draw_circle(&b, 0, 0, s, s, color, 1);
            b.unlock(0x8100);
        }
        Some(b)
    }
    /// `DrawBltStretch` (Graphic's port when both buffers are Graphic's).
    fn blt_stretch(
        &self,
        dst: &Rc<dyn BufferInterface>,
        src: &Rc<dyn BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool {
        #[cfg(feature = "graphic")]
        {
            if let (Some(d), Some(s)) = (dst.graphic_buffer(), src.graphic_buffer()) {
                return graphic::blt::draw_extra::draw_blt_stretch(&*d, &*s, src_rect, dst_rect, clip);
            }
        }
        dst.blt(&**src, src_rect, dst_rect, clip)
    }
}
