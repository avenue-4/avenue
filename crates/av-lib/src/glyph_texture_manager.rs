use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::types::{GlyphTextureManager_TextureQueueEntry, GlyphTextureManagerImpl, glyph_texture_manager_env};
use av_iface::{GlyphTextureManagerInterface, GridRect, Rect2D, TextureBindingRef};
use framework::cast::*;
use framework::{EngineString, Object};
use graphic::font::FontInterface;

/// Manager held with a counted reference (`manager` in `CachedStringTexture`, `manager` in
/// `GlyphTextureInfo`).
pub type ManagerRef = Option<Rc<dyn GlyphTextureManagerInterface>>;

/// Setting the same manager again does nothing. Otherwise the new manager is retained and stored, and the old one is released (the `Rc` handles both).
fn set_manager_cell(cell: &RefCell<ManagerRef>, m: Option<&Rc<dyn GlyphTextureManagerInterface>>) {
    let same = match (cell.borrow().as_ref(), m) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    let old = cell.replace(m.cloned());
    drop(old);
}

/// CachedStringTexture (sizeof 0x48): only the members this card uses.
#[derive(Default)]
pub struct CachedStringTexture {
    /// Width and height of the texture (u16)
    pub texture_size: Cell<(u16, u16)>,
    /// Number of references.
    pub ref_count: Cell<i32>,
    /// The owning glyph texture manager (non-null while it is in the cache).
    pub manager: RefCell<ManagerRef>,
    /// Holds the string, i.e. the text.
    pub text: RefCell<String>,
    /// The font, a counted reference released when this object is dropped; `GetBoundIdForTexture`
    /// passes it to the texture creation call.
    pub font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The `Rc` itself (the creator uses `Rc::new_cyclic`): the manager's queue holds a reference to
    /// this object (`TextureQueueEntry`), taken from `this` in `GetTextureId`.
    pub me: Weak<CachedStringTexture>,
}

framework::concrete_slot!(CachedStringTexture);
framework::concrete_slot!(GlyphTextureInfo);

impl Drop for CachedStringTexture {
    /// Dropping releases the font reference, then the string, then the manager, in that order.
    fn drop(&mut self) {
        self.font.get_mut().take();
        std::mem::take(self.text.get_mut());
        self.manager.get_mut().take();
    }
}

impl CachedStringTexture {
    /// Answers no interface ID: returns false for every IID.
    pub fn query_interface(&self, _iid: u32) -> bool {
        false
    }

    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> i32 {
        let v = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(v);
        v
    }

    /// Decrements the count. Going from 2 to 1 with no manager set also requests erasure, since the manager holds the last reference. Returns `(count, erase)`; the owner performs the deletion.
    pub fn release(&self) -> (i32, bool) {
        let old_count = self.ref_count.get();
        let new_count = old_count.wrapping_sub(1);
        self.ref_count.set(new_count);
        if old_count == 2 {
            if self.manager.borrow().is_some() {
                return (0, false);
            }
        } else if old_count != 1 {
            return (new_count, false);
        }
        (0, true)
    }

    pub fn set_manager(&self, m: Option<&Rc<dyn GlyphTextureManagerInterface>>) {
        set_manager_cell(&self.manager, m);
    }

    /// Returns the texture width and height, stored as 16-bit values.
    pub fn get_texture_size(&self) -> (i32, i32) {
        let (w, h) = self.texture_size.get();
        (i32::from(w), i32::from(h))
    }

    /// Asks the manager for the bound texture id of this texture. The manager is expected to be present while the texture is cached, so a missing manager panics via `expect`.
    pub fn get_texture_id(&self) -> i32 {
        let m = self.manager.borrow().clone().expect("GetTextureId without a manager: the original crashes");
        let mut id = 0;
        m.with_state(&mut |state| id = get_bound_id_for_texture(state, self));
        id
    }
}

thread_local! {
    /// Counts cache misses in `get_bound_id_for_texture`. The counter is thread-local, since the manager only runs on the game thread and this keeps tests isolated.
    static CACHE_MISSES: Cell<i32> = const { Cell::new(0) };
}

/// Returns the cache-miss count for this thread.
pub fn cache_misses() -> i32 {
    CACHE_MISSES.with(std::cell::Cell::get)
}

/// The reference the manager's queue holds on a cached string texture
/// (`TextureQueueEntry`): a counted reference is taken on entry (`GetBoundIdForTexture`) and released
/// when the entry leaves (OnTick/DoMessage drop the entry).
struct QueuedStringTexture(Rc<CachedStringTexture>);

/// Concrete-type id by which a queue entry's owner answers with the texture itself, so the manager can match entries to textures. The texture's own `query_interface` answers no IID; this id is specific to this port.
pub const IID_CACHED_STRING_TEXTURE_CLASS: u32 = 0x4353_5354;

impl framework::object::InterfaceId for CachedStringTexture {
    const IID: u32 = IID_CACHED_STRING_TEXTURE_CLASS;
}
framework::role_slot!(CachedStringTexture);

impl Object for QueuedStringTexture {
    // The queue's reference answers for the texture it holds (see
    // [`IID_SC4_CACHED_STRING_TEXTURE_CLASS`]).
    framework::interfaces! { QueuedStringTexture {
        struct CachedStringTexture => |o| o.0.clone(),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                unreachable!("the queue reference is taken once, in GetBoundIdForTexture")
            }
            framework::refcount::Op::Release => {
                unreachable!("the queue reference is released by dropping the entry")
            }
            framework::refcount::Op::Get => self.0.ref_count.get().cast_unsigned(),
        }
    }
}

impl Drop for QueuedStringTexture {
    /// The entry's Release (slot 2); the `delete` it asks for is the drop of the `Rc`.
    fn drop(&mut self) {
        let _ = self.0.release();
    }
}

/// Returns whether the queue entry's owner is this texture.
fn is_entry_of(e: &GlyphTextureManager_TextureQueueEntry, tex: &CachedStringTexture) -> bool {
    e.owner.as_ref().is_some_and(|o| CachedStringTexture::concrete(o).is_some_and(|q| std::ptr::eq(&raw const *q, tex)))
}

/// Returns the binding's first texture id.
fn bound_id(binding: Option<&Rc<TextureBindingRef>>) -> i32 {
    let b = binding.expect("GetBoundIdForTexture: NULL cS3DTextureBinding (the original crashes)");
    b.texture(0).cast_signed()
}

/// Returns the bound texture id for `tex`. If the texture is already in the queue, it is moved to the back, marked used, and its id is returned.
/// Otherwise this counts a cache miss and creates the texture from its text and font. If creation fails, returns 0.
/// On success, the size in bytes (width x height x 4, computed in 32 bits) is added to the total, the texture is retained, a queue entry is pushed, a counter is incremented, and the id is returned.
/// The creation call here does not accept null size and rectangle outputs, so they are passed as locals that are never read.
pub fn get_bound_id_for_texture(m: &mut GlyphTextureManagerImpl, tex: &CachedStringTexture) -> i32 {
    if let Some(i) = m.queue.iter().position(|e| is_entry_of(e, tex)) {
        let e = m.queue.remove(i);
        m.queue.push(e);
        let e = m.queue.last_mut().expect("just pushed");
        e.used = true;
        return bound_id(e.binding.as_ref());
    }
    CACHE_MISSES.with(|c| c.set(c.get().wrapping_add(1)));
    let (w, h) = tex.texture_size.get();
    let text = tex.text.borrow().clone();
    let font = tex.font.borrow().clone();
    let mut binding = None;
    let mut size = (0, 0);
    let mut rect = Rect2D { right: 0.0, bottom: 0.0, left: 0.0, top: 0.0 };
    let env = glyph_texture_manager_env();
    if !env.create_texture_from_text(&text, &mut binding, font.as_ref(), &mut size, &mut rect, false) {
        return 0;
    }
    let bytes = i32::from(w).wrapping_mul(i32::from(h)) << 2;
    let me = tex.me.upgrade().expect("cSC4CachedStringTexture without its Rc (build it with Rc::new_cyclic)");
    tex.add_ref();
    m.queued_bytes = m.queued_bytes.wrapping_add(bytes);
    let id = bound_id(binding.as_ref());
    let owner = Rc::new(QueuedStringTexture(me.clone()));
    CachedStringTexture::publish_concrete_as(&owner, &me);
    m.queue.push(GlyphTextureManager_TextureQueueEntry { binding, owner: Some(owner), size: bytes, used: true });
    m.texture_count = m.texture_count.wrapping_add(1);
    id
}

/// GlyphTextureInfo (sizeof 0x60): only the members this card uses.
pub struct GlyphTextureInfo {
    /// The glyph as a string (`GetGlyph` copies it; dropping it releases the text).
    pub glyph: RefCell<EngineString>,
    /// Width and height of the texture (u16).
    pub texture_size: Cell<(u16, u16)>,
    /// Width and height of the glyph (u16).
    pub glyph_size: Cell<(u16, u16)>,
    /// Coordinates of the glyph in the texture.
    pub coords: Cell<GridRect<f32>>,
    /// The binding to the texture, released when this object is dropped.
    pub texture_binding: RefCell<Option<Rc<TextureBindingRef>>>,
    /// Number of references.
    pub ref_count: Cell<i32>,
    /// The owning glyph texture manager (non-null while it is in its map).
    pub manager: RefCell<ManagerRef>,
    /// The info's own `Rc` ([`GlyphTextureInfo::new_counted`] builds it with `Rc::new_cyclic`):
    /// what the interface lookup hands out.
    pub me: Weak<GlyphTextureInfo>,
}

impl Default for GlyphTextureInfo {
    fn default() -> Self {
        Self {
            glyph: RefCell::new(EngineString::new()),
            texture_size: Cell::new((0, 0)),
            glyph_size: Cell::new((0, 0)),
            coords: Cell::new(GridRect { x1: 0.0, y1: 0.0, x2: 0.0, y2: 0.0 }),
            texture_binding: RefCell::new(None),
            ref_count: Cell::new(0),
            manager: RefCell::new(None),
            me: Weak::new(),
        }
    }
}

impl Drop for GlyphTextureInfo {
    /// Dropping releases the manager, then the binding, then the string, in that order.
    fn drop(&mut self) {
        self.manager.get_mut().take();
        self.texture_binding.get_mut().take();
        *self.glyph.get_mut() = EngineString::new();
    }
}

/// Follow-up action a release requests from the object's owner, besides the new count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphTextureInfoRelease {
    /// Nothing: there are still references.
    Keep,
    /// Tells the manager that this glyph texture info is now unused.
    SignalUnused,
    /// `delete this` (destrutor D0, slot 6).
    Delete,
}

impl GlyphTextureInfo {
    pub fn set_manager(&self, m: Option<&Rc<dyn GlyphTextureManagerInterface>>) {
        set_manager_cell(&self.manager, m);
    }

    /// Copies the glyph string into `out`.
    pub fn get_glyph(&self, out: &mut EngineString) {
        out.copy_from(&self.glyph.borrow());
    }

    /// Returns the texture width and height, stored as 16-bit values.
    pub fn get_texture_size(&self) -> (i32, i32) {
        let (w, h) = self.texture_size.get();
        (i32::from(w), i32::from(h))
    }

    /// Returns the glyph width and height, stored as 16-bit values.
    pub fn get_glyph_size(&self) -> (i32, i32) {
        let (w, h) = self.glyph_size.get();
        (i32::from(w), i32::from(h))
    }

    /// Copies the 16-byte rectangle of texture coordinates into `out`.
    pub fn get_glyph_texture_coordinates(&self, out: &mut GridRect<f32>) {
        *out = self.coords.get();
    }

    /// Returns a counted reference to the texture binding, if any.
    pub fn get_texture_binding(&self) -> Option<Rc<TextureBindingRef>> {
        self.texture_binding.borrow().clone()
    }

    /// Answers no interface ID: returns false for every IID.
    pub fn query_interface(&self, _iid: u32) -> bool {
        false
    }

    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> i32 {
        let v = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(v);
        v
    }

    /// Decrements the count. Going from 2 to 1 with a manager set asks for the unused signal and returns 0, since the manager holds the last reference.
    /// Going from 2 with no manager, or from 1, asks for deletion and returns 0. Otherwise returns the new count.
    /// The owner carries out the signal or deletion.
    pub fn release(&self) -> (i32, GlyphTextureInfoRelease) {
        let old_count = self.ref_count.get();
        let new_count = old_count.wrapping_sub(1);
        self.ref_count.set(new_count);
        if old_count == 2 {
            if self.manager.borrow().is_some() {
                return (0, GlyphTextureInfoRelease::SignalUnused);
            }
        } else if old_count != 1 {
            return (new_count, GlyphTextureInfoRelease::Keep);
        }
        (0, GlyphTextureInfoRelease::Delete)
    }
}

// ---------------------------------------------------------------------------------------------
// The COM faces the manager hands out (GlyphTextureInfoInterface, CachedStringTextureInterface)
// ---------------------------------------------------------------------------------------------

impl GlyphTextureInfo {
    /// Creates a new glyph texture info with empty fields and a reference count of 1, which the manager's map holds.
    pub fn new_counted() -> Rc<GlyphTextureInfo> {
        let rc = Rc::new_cyclic(|me| {
            let mut info = GlyphTextureInfo::default();
            info.me = me.clone();
            info.ref_count.set(1);
            info
        });
        GlyphTextureInfo::publish_concrete(&rc);
        rc
    }
}

/// Concrete-type id used to recover the glyph texture info from its interface pointer ([`concrete_glyph_info`]). Its own `query_interface` answers no IID; this id is specific to this port.
pub const IID_GLYPH_TEXTURE_INFO_CLASS: u32 = 0x4353_4754;

impl framework::object::InterfaceId for GlyphTextureInfo {
    const IID: u32 = IID_GLYPH_TEXTURE_INFO_CLASS;
}
framework::role_slot!(GlyphTextureInfo);

impl Object for GlyphTextureInfo {
    // Answers no interface ID except the port's own concrete-type id.
    framework::interfaces! { GlyphTextureInfo {
        struct GlyphTextureInfo,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => GlyphTextureInfo::add_ref(self).cast_unsigned(),
            // Only the count is updated here. The unused signal and deletion that a release can request are carried out by the `Rc` holders instead: the manager's map drops its reference at shutdown, so nothing is freed by this call.
            framework::refcount::Op::Release => GlyphTextureInfo::release(self).0.cast_unsigned(),
            framework::refcount::Op::Get => self.ref_count.get().cast_unsigned(),
        }
    }
}

impl av_iface::GlyphTextureInfoInterface for GlyphTextureInfo {
    fn get_glyph(&self, out_glyph: &mut EngineString) {
        GlyphTextureInfo::get_glyph(self, out_glyph);
    }
    fn get_texture_size(&self) -> (i32, i32) {
        GlyphTextureInfo::get_texture_size(self)
    }
    fn get_glyph_size(&self) -> (i32, i32) {
        GlyphTextureInfo::get_glyph_size(self)
    }
    fn get_glyph_texture_coordinates(&self, out_rect: &mut GridRect<f32>) {
        GlyphTextureInfo::get_glyph_texture_coordinates(self, out_rect);
    }
    fn get_texture_binding(&self) -> Option<Rc<TextureBindingRef>> {
        GlyphTextureInfo::get_texture_binding(self)
    }
    fn set_manager(&self, glyph_texture_manager: Option<&Rc<dyn GlyphTextureManagerInterface>>) {
        GlyphTextureInfo::set_manager(self, glyph_texture_manager);
    }
}

impl CachedStringTexture {
    /// Creates a new cached string texture with reference count 1. It retains the manager, keeps the text and font, and stores the texture width and height as 16-bit values.
    pub fn new_counted(
        manager: Option<&Rc<dyn GlyphTextureManagerInterface>>,
        text: &EngineString,
        font: Option<Rc<dyn FontInterface>>,
        size: (i32, i32),
    ) -> Rc<CachedStringTexture> {
        {
            let rc = Rc::new_cyclic(|me| CachedStringTexture {
                texture_size: Cell::new((size.0.trunc::<u16>(), size.1.trunc::<u16>())),
                ref_count: Cell::new(1),
                manager: RefCell::new(manager.cloned()),
                text: RefCell::new(text.as_str().to_string()),
                font: RefCell::new(font),
                me: me.clone(),
            });
            CachedStringTexture::publish_concrete(&rc);
            rc
        }
    }
}

impl Object for CachedStringTexture {
    // Answers no interface ID except the port's own concrete-type id.
    framework::interfaces! { CachedStringTexture {
        struct CachedStringTexture,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference to the texture and returns the updated count.
            framework::refcount::Op::AddRef => CachedStringTexture::add_ref(self).cast_unsigned(),
            // Drops a reference and returns the updated count. The texture itself is freed when the last `Rc` is dropped (see [`GlyphTextureInfo`]'s release).
            framework::refcount::Op::Release => CachedStringTexture::release(self).0.cast_unsigned(),
            framework::refcount::Op::Get => self.ref_count.get().cast_unsigned(),
        }
    }
}

impl av_iface::CachedStringTextureInterface for CachedStringTexture {
    /// Returns the texture's size.
    fn get_texture_size(&self) -> (i32, i32) {
        CachedStringTexture::get_texture_size(self)
    }
    /// Returns the texture's id.
    fn get_texture_id(&self) -> i32 {
        CachedStringTexture::get_texture_id(self)
    }
    /// Sets the glyph texture manager this texture is associated with, or clears it when given `None`.
    fn set_manager(&self, glyph_texture_manager: Option<&Rc<dyn GlyphTextureManagerInterface>>) {
        CachedStringTexture::set_manager(self, glyph_texture_manager);
    }
}

/// The GlyphTextureInfo behind a `GlyphTextureInfoInterface` the manager made
/// ([`GlyphTextureInfo::new_counted`]): the `static_cast` of GetGlyphTexture/DoMessage.
pub fn concrete_glyph_info(info: &Rc<dyn av_iface::GlyphTextureInfoInterface>) -> Option<Rc<GlyphTextureInfo>> {
    GlyphTextureInfo::concrete(info)
}
