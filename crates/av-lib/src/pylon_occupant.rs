//! Dispatch pylon: the `MySim` marker that carries a call number, placed by the dispatch manager.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{
    AnimationTickManagerInterface, BoundingBox, BufferInterface, DispatchManagerDispatchState,
    DispatchManagerDispatchType, EngineString, IStream, ModelInstanceInterface, OStream, Object, OccupantInterface,
    PersistResourceKey, PylonOccupantUIState, Render3DInterface, Transform, Vector3,
};
use av_scene3d::model::ModelInstanceBasic;
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::message2::{Message2, MessageServer2Interface, TargetRef};

use av_iface::gz::GimexFactoryInterface;

pub use crate::signpost_occupant::VertexV3FT2F;

/// Returns the class id `0x49b6d69b`.
pub const CLSID_PYLON_OCCUPANT: u32 = 0x49b6d69b;

thread_local! {
    /// One counter shared by all pylons, used for the flash phase. Only touched from the game thread, like the other globals.
    static FLASH_TIMER: Cell<u32> = const { Cell::new(0) };
}

/// Sets `DoAnimationTick`'s flashTimer (tests).
pub fn set_flash_timer(v: u32) {
    FLASH_TIMER.with(|t| t.set(v));
}

/// `DoAnimationTick`'s flashTimer.
pub fn flash_timer() -> u32 {
    FLASH_TIMER.with(std::cell::Cell::get)
}

/// The calls PylonOccupant makes through its own vtables and the subobjects it hands out;
/// the most-derived object answers them (the Occupant base is another sheet's). The base keeps
/// no pointer to it: the methods that make these calls take it as `this`.
pub trait PylonOccupantVirtuals {
    /// Primary vtable slot: `GetDispatchState`.
    fn get_dispatch_state(&self) -> DispatchManagerDispatchState;
    /// The object as its occupant base, `occ`.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    /// Takes the pylon's model instance out of the renderer. Called when the pylon moves into the occupant manager. The renderer has no trait in this port yet.
    fn remove_from_renderer(&self);
    /// The object as its ModelInstanceInterface (the virtual base, `this + vtbl[-3]`).
    fn as_model_instance(&self) -> Rc<dyn ModelInstanceInterface>;
    /// The object as its message target.
    fn as_message_target(&self) -> TargetRef;
}

/// PylonOccupant (sizeof 0x390): the fields this sheet's methods use.
pub struct PylonOccupant {
    /// The occupant base, `occ`. Its flags byte (bit 0: in the occupant manager, bit 1: in the
    /// renderer) is read and written directly by this class.
    pub occ: crate::occupant::Occupant,
    /// The model needs a rebuild.
    pub dirty: Cell<u8>,
    /// The UI state, 4 bytes.
    pub ui_state: Cell<u32>,
    /// The dispatch state.
    pub dispatch_state: Cell<u32>,
    /// The dispatch type.
    pub dispatch_type: Cell<u32>,
    /// The source occupant, held as a reference.
    pub source_occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The model base, `model`, whose properties are set to 3 after construction.
    pub model: ModelInstanceBasic,
    /// The transform.
    pub transform: RefCell<Transform>,
    /// The bounding box in model space.
    pub bounds: RefCell<BoundingBox>,
    /// The bounding box in world space.
    pub world_bounds: RefCell<BoundingBox>,
    /// The pylon quad: four vertices.
    pub verts: RefCell<[VertexV3FT2F; 4]>,
    /// The opaque pass render state, set by Init.
    pub render_state: Cell<PackedRenderStateBits>,
    /// The transparent pass render state, set by Init.
    pub render_state_dim: Cell<PackedRenderStateBits>,
    /// The texture binding, held as a reference and released by dropping it.
    pub texture_binding: RefCell<Option<Rc<av_iface::TextureBindingRef>>>,
    /// The driver texture id, which is also the sort value.
    pub texture_id: Cell<u32>,
    /// The call number.
    pub call_number: Cell<u16>,
    /// The driver texture of the call number, built by `BuildCallNumberTexture`.
    pub call_texture_id: Cell<u32>,
    /// The call number quad: four vertices.
    pub call_verts: RefCell<[VertexV3FT2F; 4]>,
    /// The flash phase, toggled by `DoAnimationTick`.
    pub flash: Cell<u8>,
    /// The drag state.
    pub drag_state: Cell<bool>,
    /// The bitmap instance. The `MySim` texture is built from the name in `bitmap_name`.
    pub bitmap_id: Cell<i32>,
    /// The bitmap name.
    pub bitmap_name: RefCell<EngineString>,
    /// The owner object, held as a reference.
    pub pylon_owner: RefCell<Option<Rc<dyn Object>>>,
}

fn addr<T: ?Sized>(p: Option<&Rc<T>>) -> *const () {
    p.map_or(std::ptr::null(), |r| Rc::as_ptr(r).cast::<()>())
}

impl PylonOccupant {
    /// The messages a pylon listens to, in subscription order.
    const SUBSCRIPTIONS: msg::Subscriptions =
        msg::subscriptions![msg::ViewChanged, msg::ViewFilterChanged, msg::CityPostInit];

    /// All fields zero: the memory the constructor (another sheet) starts from.
    pub fn zeroed() -> Self {
        Self {
            occ: {
                let o = crate::occupant::Occupant::new();
                o.set_all_flags(0);
                o
            },
            dirty: Cell::new(0),
            ui_state: Cell::new(0),
            dispatch_state: Cell::new(0),
            dispatch_type: Cell::new(0),
            source_occupant: RefCell::new(None),
            model: ModelInstanceBasic::new(),
            transform: RefCell::new(Transform::default()),
            bounds: RefCell::new(BoundingBox::default()),
            world_bounds: RefCell::new(BoundingBox::default()),
            verts: RefCell::new([VertexV3FT2F::default(); 4]),
            render_state: Cell::new(PackedRenderStateBits::default()),
            render_state_dim: Cell::new(PackedRenderStateBits::default()),
            texture_binding: RefCell::new(None),
            texture_id: Cell::new(0),
            call_number: Cell::new(0),
            call_texture_id: Cell::new(0),
            call_verts: RefCell::new([VertexV3FT2F::default(); 4]),
            flash: Cell::new(0),
            drag_state: Cell::new(false),
            bitmap_id: Cell::new(0),
            bitmap_name: RefCell::new(EngineString::from_str("")),
            pylon_owner: RefCell::new(None),
        }
    }

    /// Increments the reference count by forwarding to the embedded occupant.
    pub fn add_ref(&self) -> u32 {
        self.occ.add_ref()
    }

    /// Decrements the reference count by forwarding to the embedded occupant.
    pub fn release(&self) -> u32 {
        self.occ.release()
    }

    /// Inserts the embedded occupant into the city's occupant manager when `insert` is true, or removes it otherwise. If the model is in the renderer, it is taken out first.
    /// Returns true when already in the requested state. Returns false when there is no occupant manager or the insert fails. The city pointer is not checked.
    pub fn place_in_occupant_manager(&self, this: &dyn PylonOccupantVirtuals, insert: bool) -> bool {
        let city = ctx().city();
        let om = city.get_occupant_manager();
        let f = self.occ.get_flags().trunc::<u8>();
        if (f & 1 != 0) == insert {
            return true;
        }
        let Some(om) = om else { return false };
        let occ = this.as_occupant();
        if f & 1 == 0 {
            if !om.insert_occupant(occ.as_ref(), 0) {
                return false;
            }
            self.occ.set_all_flags(u32::from((self.occ.get_flags().trunc::<u8>()) | 1));
        } else {
            let mut f = f;
            if f & 2 != 0 {
                if ctx().try_renderer().is_some() {
                    this.remove_from_renderer();
                    f = self.occ.get_flags().trunc::<u8>();
                }
                self.occ.set_all_flags(u32::from(f & 0xfd));
            }
            om.remove_occupant(occ.as_ref(), false, 0);
            self.occ.set_all_flags(u32::from((self.occ.get_flags().trunc::<u8>()) & 0xfe));
        }
        true
    }

    /// Sets visibility on the embedded occupant. When the pylon is in the occupant manager, also places the model in the renderer according to `visible`.
    pub fn set_visibility(&self, this: &dyn PylonOccupantVirtuals, visible: bool, post: bool) {
        let occ = this.as_occupant().expect("cSC4PylonOccupant::AsOccupant (this+0x10)");
        self.occ.set_visibility(&*occ, visible, post);
        if self.occ.get_flags() & 1 == 0 {
            return;
        }
        self.place_in_renderer(this, visible);
    }

    /// Places the model in the renderer when `show` is true, or removes it otherwise. Returns true if already in the requested state, false without a renderer.
    /// Removing clears the renderer flag. Showing first ensures the pylon is in the occupant manager (false if it still is not), then requires occupant flag 4 and a successful model insert before setting the renderer flag. The city's occupant manager is looked up but unused.
    pub fn place_in_renderer(&self, this: &dyn PylonOccupantVirtuals, show: bool) -> bool {
        let city = ctx().city();
        let _ = city.get_occupant_manager();
        let f = self.occ.get_flags().trunc::<u8>();
        if (f & 2 != 0) == show {
            return true;
        }
        // v3 = show ^ bit1; equal to 1 means a change is asked.
        let Some(r) = sl_renderer() else { return false };
        if f & 2 != 0 {
            r.remove_model(Some(&this.as_model_instance()));
            self.occ.set_all_flags(u32::from((self.occ.get_flags().trunc::<u8>()) & 0xfd));
            return true;
        }
        if self.occ.get_flags() & 1 == 0 {
            self.place_in_occupant_manager(this, true);
        }
        if self.occ.get_flags() & 1 == 0 {
            return false;
        }
        let occ = this.as_occupant().expect("cSC4PylonOccupant::AsOccupant (this+0x10)");
        if !occ.is_flag_set(4) {
            return false;
        }
        if !r.insert_model(Some(&this.as_model_instance())) {
            return false;
        }
        self.occ.set_all_flags(u32::from((self.occ.get_flags().trunc::<u8>()) | 2));
        true
    }

    /// Releases the texture binding if there is one. Otherwise returns the texture id to the graphics driver. Always returns true.
    pub fn release_current_texture(&self) -> bool {
        if self.texture_binding.borrow_mut().take().is_some() {
            return true;
        }
        let id = self.texture_id.get();
        let Some(drv) = ctx().try_g_driver() else { return true };
        if id == 0 {
            return true;
        }
        crate::texture_util::release_texture(Some(&drv), id);
        true
    }

    /// In dispatch states 1 and 4, adds `ms` to the shared flash timer. When it reaches 500 it restarts, the model is marked dirty, and the flash phase toggles.
    pub fn do_animation_tick(&self, this: &dyn PylonOccupantVirtuals, ms: u32) {
        let s = this.get_dispatch_state().0;
        if s != 4 && s != 1 {
            return;
        }
        let t = flash_timer().wrapping_add(ms);
        set_flash_timer(t);
        if t < 500 {
            return;
        }
        set_flash_timer(0);
        self.dirty.set(1);
        self.flash.set(self.flash.get() ^ 1);
    }

    /// Changing the UI state marks the model dirty and resets the flash.
    pub fn set_ui_state(&self, s: PylonOccupantUIState) {
        if self.ui_state.get() != s.0 {
            self.dirty.set(1);
            self.flash.set(0);
        }
        self.ui_state.set(s.0);
    }

    /// Returns the stored UI state.
    pub fn get_ui_state(&self) -> PylonOccupantUIState {
        PylonOccupantUIState(self.ui_state.get())
    }

    pub fn set_dispatch_state(&self, s: DispatchManagerDispatchState) {
        if self.dispatch_state.get() != s.0 {
            self.dirty.set(1);
            self.flash.set(0);
        }
        self.dispatch_state.set(s.0);
    }

    /// Returns the stored dispatch state.
    pub fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
        DispatchManagerDispatchState(self.dispatch_state.get())
    }

    pub fn set_dispatch_type(&self, t: DispatchManagerDispatchType) {
        if self.dispatch_type.get() != t.0 {
            self.dirty.set(1);
            self.flash.set(0);
        }
        self.dispatch_type.set(t.0);
    }

    /// Returns the stored dispatch type.
    pub fn get_dispatch_type(&self) -> DispatchManagerDispatchType {
        DispatchManagerDispatchType(self.dispatch_type.get())
    }

    /// Stores the new source occupant. Reference counting, handled by `Rc`, takes a reference to the new one and releases the old one.
    pub fn set_source_occupant(&self, o: Option<&Rc<dyn OccupantInterface>>) {
        if addr(self.source_occupant.borrow().as_ref()) == addr(o) {
            return;
        }
        let old = self.source_occupant.replace(o.cloned());
        drop(old);
    }

    /// Returns the stored source occupant.
    pub fn get_source_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.source_occupant.borrow().clone()
    }

    /// Copies out the pylon's bounding box.
    pub fn get_bounds(&self, out: &mut BoundingBox) {
        *out = *self.bounds.borrow();
    }

    /// Copies out the world-space bounding box.
    pub fn get_world_bounds(&self, out: &mut BoundingBox) {
        *out = *self.world_bounds.borrow();
    }

    /// Copies the transform into `out` via the transform's assignment.
    pub fn get_transform(&self, out: &mut Transform) {
        out.assign(&self.transform.borrow());
    }

    /// Replaces the transform with `src`.
    pub fn set_transform(&self, src: &Transform) {
        self.transform.borrow_mut().assign(src);
    }

    /// Writes the texture id into `out`.
    pub fn get_sort_value(&self, out: &mut u32) {
        *out = self.texture_id.get();
    }

    /// Writes the translation into `out`. Does nothing when `out` is null.
    pub fn get_position(&self, out: Option<&mut [f32; 3]>) {
        let Some(out) = out else { return };
        let t = self.transform.borrow();
        out[0] = t.trans_scale[0];
        out[1] = t.trans_scale[1];
        out[2] = t.trans_scale[2];
    }

    /// Returns the world bounds as low and high corners.
    pub fn get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let b = self.world_bounds.borrow();
        *lo = [b.min.x, b.min.y, b.min.z];
        *hi = [b.max.x, b.max.y, b.max.z];
    }

    /// Stores the new owner, taking a reference to it and releasing the previous one.
    pub fn set_pylon_owner(&self, o: Option<&Rc<dyn Object>>) {
        if addr(self.pylon_owner.borrow().as_ref()) == addr(o) {
            return;
        }
        let old = self.pylon_owner.replace(o.cloned());
        drop(old);
    }

    /// Returns the stored pylon owner.
    pub fn get_pylon_owner(&self) -> Option<Rc<dyn Object>> {
        self.pylon_owner.borrow().clone()
    }

    /// Sets the bitmap id and name. Marks the model dirty.
    pub fn set_bitmap_info(&self, id: i32, name: &EngineString) {
        self.bitmap_id.set(id);
        *self.bitmap_name.borrow_mut() = EngineString::from_str(name.as_str());
        self.dirty.set(1);
    }

    /// Builds the pylon's texture image. First loads the PNG for the current dispatch state (resource chosen by state, flags 9). Returns false if that fails.
    /// If the bitmap id is 0, loads the picture from the named file through the image factory (flag 8). Otherwise loads the PNG resource for the bitmap id (flags 9) and loads it again. Returns false if the factory is unavailable or loading fails.
    /// With a picture, it is copied three times into the pylon image. A destination pixel whose alpha is below 0x40 takes the source pixel, unless the source RGB is 0xff00ff. The column is `(x + i * 52) * bytes per pixel`, with `x` also growing by 52 per pass (i = 1..3). This stride quirk is kept as is.
    /// Finally uploads the image as the pylon's texture through the texture utility, using the graphics driver, and returns its result.
    pub fn build_my_sim_texture(&self) -> bool {
        use crate::sl_buffer::{SLBuffer, TYPE_PNG};
        let state = self.dispatch_state.get() as usize;
        let pylon = SLBuffer::from_ids(TYPE_PNG, MY_SIM_PYLON_GROUP, K_MY_SIM_DISPATCH_PYLON_RES_IDS[state], 9, true);
        let Some(dst) = pylon.buffer.clone() else {
            return false;
        };
        let mut pic: Option<Rc<dyn BufferInterface>> = None;
        let id = self.bitmap_id.get();
        if id == 0 {
            let Some(gf) = gzcom_gimex_factory() else {
                return false;
            };
            gf.load_from_file_2(&self.bitmap_name.borrow(), &mut pic, 8);
        } else {
            let mut b = SLBuffer::from_ids(TYPE_PNG, MY_SIM_PICTURE_GROUP, id.cast_unsigned(), 9, false);
            b.load();
            pic = b.buffer.clone();
        }
        // Fetches the buffer area; the result is not used.
        dst.get_buffer_area();
        if let Some(src_buf) = &pic {
            let area = src_buf.get_buffer_area();
            let d = MY_SIM_CELL.wrapping_sub(src_buf.width());
            let mut x = (d >> 1).wrapping_add(area.left.cast_unsigned());
            let y = (d >> 2).wrapping_add(area.top.cast_unsigned());
            let mut i: u32 = 1;
            loop {
                dst.lock(MY_SIM_LOCK);
                src_buf.lock(MY_SIM_LOCK);
                let dst_stride = dst.get_color_surface_stride();
                let dst_bits = dst.get_color_surface_bits();
                let src_stride = src_buf.get_color_surface_stride();
                let mut src = src_buf.get_color_surface_bits();
                let rows = src_buf.height().cast_signed();
                let cols = src_buf.width().cast_signed();
                let bpp = dst.get_bytes_per_pixel();
                src_buf.get_bytes_per_pixel();
                if rows > 0 {
                    let col = i.wrapping_mul(MY_SIM_CELL).wrapping_add(x).wrapping_mul(bpp);
                    let off = (dst_stride.cast_unsigned()).wrapping_mul(y).wrapping_add(col).cast_signed() as isize;
                    let mut p = dst_bits.wrapping_offset(off);
                    for _ in 0..rows {
                        for k in 0..cols.max(0).wrap::<usize>() {
                            // The pointer is only used through `read_unaligned` / `write_unaligned`.
                            #[allow(clippy::cast_ptr_alignment)]
                            // SAFETY: the original writes the same pixels of the locked surfaces, so column `k` of both rows
                            // is inside them.
                            let dp = unsafe { p.add(k * 4) }.cast::<u32>();
                            // The pointer is only used through `read_unaligned`.
                            #[allow(clippy::cast_ptr_alignment)]
                            // SAFETY: as above for the source surface.
                            let sp = unsafe { src.add(k * 4) } as *const u32;
                            // SAFETY: `dp` is one pixel of the locked destination (unaligned read).
                            if unsafe { dp.read_unaligned() } <= 0x3fff_ffff {
                                // SAFETY: `sp` is one pixel of the locked source (unaligned read).
                                let v = unsafe { sp.read_unaligned() };
                                if v & 0x00ff_ffff != 0x00ff_00ff {
                                    // SAFETY: `dp` is one pixel of the locked destination (unaligned write).
                                    unsafe { dp.write_unaligned(v) };
                                }
                            }
                        }
                        p = p.wrapping_offset(dst_stride as isize);
                        src = src.wrapping_offset(src_stride as isize);
                    }
                }
                dst.unlock(MY_SIM_LOCK);
                src_buf.unlock(MY_SIM_LOCK);
                x = x.wrapping_add(MY_SIM_CELL);
                let more = i < 3;
                i += 1;
                if !more {
                    break;
                }
            }
        }
        let driver = ctx().g_driver();
        let mut tex = self.texture_id.get();
        let r = crate::texture_util::setup_texture(&dst, &*driver, &mut tex, true, None, None, None);
        self.texture_id.set(tex);
        r
    }

    /// Returns the embedded occupant as a shared occupant handle.
    pub fn as_occupant(&self, this: &dyn PylonOccupantVirtuals) -> Option<Rc<dyn OccupantInterface>> {
        this.as_occupant()
    }

    /// Sets the call number. Marks the model dirty.
    pub fn set_call_number(&self, n: u16) {
        self.call_number.set(n);
        self.dirty.set(1);
    }

    /// Returns the call number.
    pub fn get_call_number(&self) -> u32 {
        u32::from(self.call_number.get())
    }

    /// Sets the drag state flag.
    pub fn set_drag_state(&self, b: bool) {
        self.drag_state.set(b);
    }

    /// Returns the drag state flag.
    pub fn get_drag_state(&self) -> bool {
        self.drag_state.get()
    }

    /// Returns the class id.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PYLON_OCCUPANT
    }

    /// Returns the embedded occupant as the owner.
    pub fn get_owner(&self, this: &dyn PylonOccupantVirtuals) -> Option<Rc<dyn OccupantInterface>> {
        this.as_occupant()
    }

    /// Setting the owner is a no-op.
    pub fn set_owner(&self, _o: Option<&Rc<dyn Object>>) {}
}

/// Interface id of the pylon occupant interface, checked by the interface lookup.
pub const IID_PYLON_OCCUPANT: u32 = 0xc9b6_d7d6;
/// The occupant type the constructor stores in the occupant base.
pub const PYLON_OCCUPANT_TYPE: u32 = 0xa9b6_d7de;
/// Model dirty (Init/Shutdown, `DoMessage` `-1497917950`).
pub const MSG_PYLON_DIRTY: u32 = <msg::ViewChanged as MessageId>::ID;
/// Sign/label visibility (`DoMessage` `114144859`).
pub const MSG_PYLON_VISIBILITY: u32 = <msg::ViewFilterChanged as MessageId>::ID;
/// Rebuild the model (`DoMessage` `651370177`).
pub const MSG_PYLON_REBUILD: u32 = <msg::CityPostInit as MessageId>::ID;
/// Animation tick (`DoMessage` `-2035478290`).
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// Police pylon resource ids by dispatch state, then a zero pad, then the fire pylon resource ids.
pub const K_DISPATCH_PYLON_RES_IDS: [u32; 16] = [
    0xea3ee100, 0xea3ee110, 0xea3ee120, 0xea3ee130, 0xea3ee140, 0xea3ee150, 0xea3ee120, 0, 0x14315e00, 0x14315e10,
    0x14315e20, 0x14315e30, 0x14315e40, 0x14315e50, 0x14315e20, 0,
];
/// `MySim` dispatch pylon resource ids by dispatch state: 7 entries, then the zero pad.
pub const K_MY_SIM_DISPATCH_PYLON_RES_IDS: [u32; 7] =
    [0x2bb075b4, 0x2bb06f3f, 0x2bb075b4, 0x2bb075b4, 0x2bb075b4, 0x2bb075b4, 0x2bb075b4];
/// Group id of the `MySim` pylon images.
pub const MY_SIM_PYLON_GROUP: u32 = 0xab7e_5421;
/// Group id of the `MySim` pictures, keyed by bitmap id.
pub const MY_SIM_PICTURE_GROUP: u32 = 0x46a0_06b0;
/// Lock flags of `BuildMySimTexture`'s copy (0x8040).
const MY_SIM_LOCK: u32 = 0x8040;
/// Width of one `MySim` cell of the pylon image (0x34).
const MY_SIM_CELL: u32 = 52;

/// The factory used by `BuildMySimTexture` to create the image factory. av_lib does not reach
/// av_base's COM layer, so whoever owns that layer installs the factory with
/// [`set_gzcom_gimex_factory`].
/// Unlike the original game, the call fails without it, as a lookup fails for a class no director
/// registered. The port has no COM image factory yet.
pub type GzcomGimexFactory = Rc<dyn Fn(u32, u32) -> Option<Rc<dyn GimexFactoryInterface>>>;

thread_local! {
    static GZCOM_GIMEX_FACTORY: RefCell<Option<GzcomGimexFactory>> = const { RefCell::new(None) };
}

/// Installs the [`GzcomGimexFactory`] hook.
pub fn set_gzcom_gimex_factory(f: Option<GzcomGimexFactory>) {
    GZCOM_GIMEX_FACTORY.with(|c| *c.borrow_mut() = f);
}

/// Looks up the image texture factory class object. A null result makes `BuildMySimTexture` return false.
fn gzcom_gimex_factory() -> Option<Rc<dyn GimexFactoryInterface>> {
    let f = GZCOM_GIMEX_FACTORY.with(|c| c.borrow().clone())?;
    f(av_iface::gz::CLSID_GZ_GIMEX_FACTORY, av_iface::gz::IID_IGZ_GIMEX_FACTORY)
}

/// Texture type and group of the pylon textures (`1927110170886082116` = `0x1abe787d_7ab50e44`).
pub const PYLON_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const PYLON_TEXTURE_GROUP: u32 = 0x1abe_787d;
/// The two u-coordinate values used when rebuilding the model, chosen by whether the dispatch type is 4.
pub const K_PYLON_U0: [f32; 2] = [0.5859375, f32::from_bits(0x3f3145d1)];
pub const K_PYLON_U1: [f32; 2] = [0.171875, 0.203125];

/// The `DrawContext` calls of Draw (`DrawContext` is not ported yet).
pub trait PylonDrawContext {
    /// The pass: 0 for transparent, 1 for opaque.
    fn pass(&self) -> i32;
    /// The pylons are hidden.
    fn pylons_hidden(&self) -> bool;
    fn set_model_transform(&self, t: &Transform);
    fn clear_tex_transform(&self, stage: i32);
    fn set_transparency(&self, a: f32);
    fn reset_transparency(&self);
    fn set_render_state(&self, s: &PackedRenderStateBits);
    fn set_texture(&self, id: u32, stage: i32);
    /// DrawPrims(eGDPrimType, eGDVertexFormat, count, verts).
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: &[VertexV3FT2F; 4]);
}

pub use av_iface::PylonCallNumberGraphics;
use framework::cast::*;

thread_local! {
    /// Tracks whether the one-time static initialisation has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Shared view utilities the pylon uses for viewport-to-world conversion, camera pitch and view direction. Not checked for absence.
pub(crate) fn view_utilities() -> Rc<dyn av_iface::ViewUtilitiesInterface> {
    ctx().view_utilities()
}

/// `SL::spMS2` of the av_iface (kept as `dyn Any`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as Render3DInterface (the dyn Any slot of the av_iface).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Returns the animation tick manager service.
fn sl_atm() -> Rc<dyn AnimationTickManagerInterface> {
    crate::sl_accessor::atm_typed().expect("SL::ATM null (called through)")
}

/// The filter carried by the visibility message is the sender's view filter information, and its occupant filter decides inclusion. In this port the view filter information holds that filter as an `Rc<dyn OccupantFilterInterface>` inside a `dyn Any`, because the view filter struct has no port of its own. A null pointer or missing filter is a fatal error here, as it is elsewhere.
fn message_filter_includes(msg: &dyn Message2, occ: &Rc<dyn OccupantInterface>) -> bool {
    let p = msg.get_data(2) as *const Option<Rc<av_iface::ViewFilterInformation>>;
    assert!(!p.is_null(), "GetVoid2 null, the original dereferences it");
    // SAFETY: the sender keeps the Option alive during the MessageSend (view3_d_win.rs).
    let info = unsafe { (*p).clone() }.expect("null cSC4ViewFilterInformation filter");
    let filter = info.clone();
    filter.is_occupant_included(Some(occ))
}

/// operator<<(OStream&, bool): `SetUint8`.
fn write_bool(s: &dyn OStream, b: bool) {
    s.set_uint8(u8::from(b));
}

/// operator>>(IStream&, bool&): `GetUint8`, stored as `!= 0` when it succeeds.
fn read_bool(s: &dyn IStream, b: &mut bool) {
    let mut v = 0u8;
    if s.get_uint8(&mut v) {
        *b = v != 0;
    }
}

#[inline]
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

#[inline]
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

fn vtx(x: f32, y: f32, z: f32, u: f32, v: f32) -> VertexV3FT2F {
    VertexV3FT2F { x, y, z, u, v }
}

impl Default for PylonOccupant {
    fn default() -> Self {
        Self::new()
    }
}

impl PylonOccupant {
    /// Creates a pylon occupant: dirty, UI state 1, identity transform with scale 1, both bounding boxes min (1,1,1) max (0,0,0), occupant type 0xa9b6d7de and model properties 3. Everything else is zero.
    pub fn new() -> Self {
        let s = Self::zeroed();
        s.occ.set_type(PYLON_OCCUPANT_TYPE);
        s.model.set_properties(3);
        s.dirty.set(1);
        s.ui_state.set(1);
        {
            let mut t = s.transform.borrow_mut();
            t.generation = 0;
            t.flags = 0;
            t.rot.rows = [
                Vector3 { x: 1.0, y: 0.0, z: 0.0 },
                Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                Vector3 { x: 0.0, y: 0.0, z: 1.0 },
            ];
            t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        }
        let b = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        *s.bounds.borrow_mut() = b;
        *s.world_bounds.borrow_mut() = b;
        s
    }

    /// Initialises the pylon. Returns true if already initialised. Otherwise initialises the base occupant, runs the static setup, registers the three message notifications and the animation tick (mask 128). With a renderer present, also fetches its draw context and sets the two render states. Marks the pylon as initialised.
    pub fn init(&self, this: &dyn PylonOccupantVirtuals) -> bool {
        let occ = this.as_occupant().expect("cSC4PylonOccupant::AsOccupant (this+0x10)");
        if occ.is_initialized() {
            return true;
        }
        self.occ.init(&*occ);
        STATIC_INITIALIZED.with(|c| c.set(true));
        let target = this.as_message_target();
        let ms2 = sl_ms2().expect("SL::spMS2 null (called through)");
        Self::SUBSCRIPTIONS.add(&*ms2, &target);
        sl_atm().add_tickable_object(Some(&target), 128);
        let Some(r) = sl_renderer() else { return true };
        let _ = r.get_draw_context();
        let mut a = self.render_state.get();
        a.pack_render_state(true, true, true, true, true, 1, true, 3, 4, 5, 4, 0.0, 1, -1);
        self.render_state.set(a);
        let mut b = self.render_state_dim.get();
        b.pack_render_state(true, false, false, true, true, 1, true, -1, 4, 5, 4, 0.0, 1, -1);
        self.render_state_dim.set(b);
        true
    }

    /// Shuts the pylon down. Returns true if not initialised. Otherwise shuts down the base occupant, removes it from the occupant manager, turns off notifications and the tick, returns the call number texture to the graphics driver, releases the current texture, and releases the source and owner.
    pub fn shutdown(&self, this: &dyn PylonOccupantVirtuals) -> bool {
        let occ = this.as_occupant().expect("cSC4PylonOccupant::AsOccupant (this+0x10)");
        if !occ.is_initialized() {
            return true;
        }
        self.occ.shutdown(&*occ);
        if self.occ.get_flags() & 1 != 0 {
            self.place_in_occupant_manager(this, false);
        }
        let target = this.as_message_target();
        let ms2 = sl_ms2().expect("SL::spMS2 null (called through)");
        Self::SUBSCRIPTIONS.remove(&*ms2, &target);
        sl_atm().remove_tickable_object(Some(&target), 128);
        if self.call_texture_id.get() != 0 {
            crate::texture_util::release_texture(ctx().try_g_driver().as_ref(), self.call_texture_id.get());
            self.call_texture_id.set(0);
        }
        self.release_current_texture();
        drop(self.source_occupant.borrow_mut().take());
        drop(self.pylon_owner.borrow_mut().take());
        true
    }

    /// Writes the pylon to a stream as version 5: the occupant, then flags, states, call number, source, transform, drag state, bitmap and owner. Returns true when the stream has no error.
    pub fn write(&self, this: &dyn PylonOccupantVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(5);
        let occ = this.as_occupant().expect("cSC4PylonOccupant::AsOccupant (this+0x10)");
        if self.occ.write(&*occ, s) {
            write_bool(s, self.dirty.get() != 0);
            s.set_sint8(self.ui_state.get().trunc::<i8>());
            s.set_sint8(self.dispatch_state.get().trunc::<i8>());
            s.set_sint8(self.dispatch_type.get().trunc::<i8>());
            write_bool(s, self.flash.get() != 0);
            s.set_uint16(self.call_number.get());
            let su = s;
            let src = self.source_occupant.borrow().clone();
            crate::load_save::write_serializable_rc(su, src.as_ref());
            crate::load_save_help::write_s3d_transform(s, &self.transform.borrow());
            write_bool(s, self.drag_state.get());
            s.set_sint32(self.bitmap_id.get());
            s.set_gz_str(&self.bitmap_name.borrow());
            let owner = self.pylon_owner.borrow().clone();
            crate::load_save::write_serializable_rc(su, owner.as_ref());
        }
        !s.get_error()
    }

    /// Reads the pylon from a stream. Returns false for versions below 3. Reads the occupant, then the same fields as write. The transform uses legacy loading up to version 3. The bitmap and owner are read from version 5. Returns true when the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver < 3 {
            return false;
        }
        if self.occ.read(s) {
            let mut b = self.dirty.get() != 0;
            read_bool(s, &mut b);
            self.dirty.set(u8::from(b));
            let (mut a, mut c, mut d) = (0i8, 0i8, 0i8);
            s.get_sint8(&mut a);
            self.ui_state.set(i32::from(a).cast_unsigned());
            s.get_sint8(&mut c);
            self.dispatch_state.set(i32::from(c).cast_unsigned());
            s.get_sint8(&mut d);
            self.dispatch_type.set(i32::from(d).cast_unsigned());
            let mut b = self.flash.get() != 0;
            read_bool(s, &mut b);
            self.flash.set(u8::from(b));
            let mut n = self.call_number.get();
            s.get_uint16(&mut n);
            self.call_number.set(n);
            drop(self.source_occupant.borrow_mut().take());
            let su = s;
            let src: Option<Rc<dyn OccupantInterface>> =
                crate::load_save::read_serializable_as(su, 0x26bb_767e, false).ok().flatten();
            *self.source_occupant.borrow_mut() = src;
            if ver <= 3 {
                crate::load_save_help::transform_legacy_load(s, &mut self.transform.borrow_mut());
            } else {
                crate::load_save_help::read_s3d_transform(s, &mut self.transform.borrow_mut());
            }
            let mut b = self.drag_state.get();
            read_bool(s, &mut b);
            self.drag_state.set(b);
            if ver >= 5 {
                let mut id = self.bitmap_id.get();
                s.get_sint32(&mut id);
                self.bitmap_id.set(id);
                s.get_gz_str(&mut self.bitmap_name.borrow_mut());
                drop(self.pylon_owner.borrow_mut().take());
                let owner: Option<Rc<dyn Object>> = crate::load_save::read_serializable_as(su, 1, false).ok().flatten();
                *self.pylon_owner.borrow_mut() = owner;
            }
        }
        !s.get_error()
    }

    /// Rebuilds the current texture: releases the existing one, then binds the police (types 0, 6) or fire (1, 5) pylon of the dispatch state. `MySim` (4) builds its own texture, and any other type uses instance 0.
    /// The texture id from the binding is stored. Returns true when there is a texture id.
    /// The factory comes from the shared service `SL::spTextureBindingFactory`.
    pub fn rebuild_current_texture(&self) -> bool {
        self.release_current_texture();
        let factory = ctx().try_texture_binding_factory();
        let ty = self.dispatch_type.get();
        let inst = match ty {
            0 | 6 => K_DISPATCH_PYLON_RES_IDS[self.dispatch_state.get() as usize],
            1 | 5 => K_DISPATCH_PYLON_RES_IDS[8 + self.dispatch_state.get() as usize],
            4 => {
                self.build_my_sim_texture();
                return self.texture_id.get() != 0;
            }
            _ => 0,
        };
        let key = PersistResourceKey { type_id: PYLON_TEXTURE_TYPE, group_id: PYLON_TEXTURE_GROUP, instance_id: inst };
        let slot = factory.as_ref().expect("cIS3DTextureBindingFactory null (called through)").get_binding_by_key(&key);
        if let Some(b) = slot.as_ref() {
            let id = b.texture(0);
            self.texture_id.set(id);
        }
        *self.texture_binding.borrow_mut() = slot;
        self.texture_id.get() != 0
    }

    /// Builds the call number texture: the call number as text ("%d") in font style 3, rendered into a power-of-two texture of at least 32 pixels.
    /// Places the quad above the pylon top `top`; the first argument is unused. Margin is 14 and 9 viewport units over cos(pitch).
    pub fn build_call_number_texture(&self, _unused: f32, top: f32) {
        let g = ctx().pylon_call_number_graphics();
        let vu = view_utilities();
        let old = g.begin();
        let text = format!("{}", i32::from(self.call_number.get()));
        let w = g.text_width(&text);
        let h = g.text_height(&text);
        let size = if w > 32 || h >= 33 {
            crate::texture_util::get_nearest_power_of_two(if w > h { w } else { h })
        } else {
            32
        };
        if self.call_texture_id.get() != 0 {
            crate::texture_util::release_texture(ctx().try_g_driver().as_ref(), self.call_texture_id.get());
            self.call_texture_id.set(0);
        }
        let mut tex = self.call_texture_id.get();
        g.render(size, &text, &mut tex);
        self.call_texture_id.set(tex);
        let (top_y, quad_h, half_w, inv_size, u0, bottom_y, text_v, u1) = call_number_quad(&*vu, top, w, h, size);
        let neg_half_w = -half_w;
        *self.call_verts.borrow_mut() = [
            vtx(neg_half_w, top_y, 0.01, u0, u0),
            vtx(neg_half_w, bottom_y, 0.01, u0, text_v),
            vtx(half_w, bottom_y, 0.01, u1, text_v),
            vtx(half_w, top_y, 0.01, u1, u0),
        ];
        let _ = (quad_h, inv_size);
        g.end(old);
    }

    /// Rebuilds the model: the texture, then the quad (44 x 150 viewport units; height over cos(pitch); u by dispatch type; width by UI state, 3 while flashing).
    /// Then sets scale 1, turns the rotation to face the camera, builds the boxes (world box from the two corners), the call number texture, and moves the model in the occupant manager and renderer. Clears the dirty flag.
    pub fn rebuild_model(&self, this: &dyn PylonOccupantVirtuals) {
        let vu = view_utilities();
        let w = vu.viewport_units_to_world_units(44.0);
        let hraw = vu.viewport_units_to_world_units(150.0);
        let cp = framework::x86_libm::cosf(vu.pitch());
        self.rebuild_current_texture();
        let ui = self.ui_state.get().cast_signed();
        let k = usize::from(self.dispatch_type.get() == 4);
        let one = 1.0f32;
        let mut uf = if ui == 0 { one } else { ui.to_f32_lossy() };
        let hw = w * 0.5f32;
        let height = hraw / cp;
        let u0 = K_PYLON_U0[k];
        let mut u1 = K_PYLON_U1[k];
        if self.flash.get() != 0 {
            uf = 3.0;
        }
        let ua = uf * u1;
        u1 += ua;
        let nhw = -hw;
        *self.verts.borrow_mut() = [
            vtx(nhw, height, 0.0, ua, 0.0),
            vtx(nhw, 0.0, 0.0, ua, u0),
            vtx(hw, 0.0, 0.0, u1, u0),
            vtx(hw, height, 0.0, u1, 0.0),
        ];
        let mut t = self.transform.borrow_mut();
        let scale = t.trans_scale[3];
        if scale != one {
            t.trans_scale[3] = 1.0;
            t.flags &= 0xfd;
            t.generation = t.generation.wrapping_add(1);
        }
        if t.flags & 4 != 0 {
            t.rot.rows = [
                Vector3 { x: 1.0, y: 0.0, z: 0.0 },
                Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                Vector3 { x: 0.0, y: 0.0, z: 1.0 },
            ];
            t.flags &= 0xfb;
            t.generation = t.generation.wrapping_add(1);
        }
        let [r0, r1, r2] = t.rot.rows;
        // Uses the x86_64 libm implementations of atan2f and sincosf from `framework::x86_libm`; tests check 529 directions bit for bit.
        let ang = framework::x86_libm::atan2f(-vu.view_dir()[0], -vu.view_dir()[2]);
        let (s, c) = framework::x86_libm::sincosf(ang);
        let n0 = c * r0.x - s * r0.z;
        let n3 = c * r1.x - s * r1.z;
        let n6 = c * r2.x - s * r2.z;
        let n2 = r0.z * c + r0.x * s;
        let n5 = r1.z * c + r1.x * s;
        let n8 = r2.z * c + r2.x * s;
        t.rot.rows[0].x = n0;
        t.rot.rows[1].x = n3;
        t.rot.rows[2].x = n6;
        t.rot.rows[0].z = n2;
        t.rot.rows[1].z = n5;
        t.rot.rows[2].z = n8;
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
        *self.bounds.borrow_mut() =
            BoundingBox { min: Vector3 { x: nhw, y: 0.0, z: 0.0 }, max: Vector3 { x: hw, y: height, z: 0.0 } };
        // The two corners (-hw, 0, 0) and (hw, height, 0) through the rotation, lane by lane.
        let (z2, z5, z8) = (n2 * 0.0f32, n5 * 0.0f32, n8 * 0.0f32);
        let xs = [nhw, hw];
        let ys = [0.0f32, height];
        let mut px = [0.0f32; 2];
        let mut py = [0.0f32; 2];
        let mut pz = [0.0f32; 2];
        for i in 0..2 {
            px[i] = t.trans_scale[0] + (z2 + (r0.y * ys[i] + n0 * xs[i]));
            py[i] = t.trans_scale[1] + (z5 + (r1.y * ys[i] + n3 * xs[i]));
            pz[i] = t.trans_scale[2] + (z8 + (r2.y * ys[i] + n6 * xs[i]));
        }
        drop(t);
        let wb = BoundingBox {
            min: Vector3 { x: minss(px[0], px[1]), y: minss(py[0], py[1]), z: minss(pz[0], pz[1]) },
            max: Vector3 { x: maxss(px[0], px[1]), y: maxss(py[0], py[1]), z: maxss(pz[0], pz[1]) },
        };
        let top_y = wb.max.y;
        *self.world_bounds.borrow_mut() = wb;
        if self.call_number.get() != 0 {
            self.build_call_number_texture(top_y, height);
        }
        let r = sl_renderer();
        let city = ctx().city();
        let om = city.get_occupant_manager();
        let occ = || this.as_occupant();
        let f = self.occ.get_flags().trunc::<u8>();
        if f & 2 == 0 {
            if f & 1 == 0 {
                self.place_in_occupant_manager(this, true);
            } else {
                om.as_ref().expect("occupant manager null (called through)").move_occupant(occ().as_ref(), false);
            }
            if self.occ.get_flags() & 1 != 0 {
                self.place_in_renderer(this, true);
            }
        } else {
            let r = r.expect("SL::spRenderer null (called through)");
            let mi = this.as_model_instance();
            r.move_model(Some(&mi));
            r.change_model(Some(&mi), 3);
            if self.occ.get_flags() & 1 != 0 {
                om.as_ref().expect("occupant manager null (called through)").move_occupant(occ().as_ref(), false);
            }
        }
        self.dirty.set(0);
    }

    /// Handles messages: 0xa6b79602 dirties the model, 0x26d31ec1 rebuilds it, and the tick runs `DoAnimationTick(data / 1000)`.
    /// 0x6cdb65b shows (`SetFlag` 2 + `InsertModel`) or hides (`ClearFlag` 2 + `RemoveModel`) the model, depending on the message's filter. Returns true.
    pub fn do_message(&self, this: &dyn PylonOccupantVirtuals, msg: &dyn Message2) -> bool {
        msg::match_msg!(msg {
            msg::ViewChanged(_) => self.dirty.set(1),
            msg::CityPostInit(_) => self.rebuild_model(this),
            msg::AnimationTick(_) => self.do_animation_tick(this, (msg.get_data(2) / 1000).trunc::<u32>()),
            msg::ViewFilterChanged(_) => {
                let occ = this.as_occupant().expect("cSC4PylonOccupant::AsOccupant (this+0x10)");
                let included = message_filter_includes(msg, &occ);
                self.apply_visibility(this, &*occ, included);
            }
            _ => {}
        });
        true
    }

    /// Show/hide branch of the message handler, taken once the filter has decided.
    pub fn apply_visibility(&self, this: &dyn PylonOccupantVirtuals, occ: &dyn OccupantInterface, included: bool) {
        let set = occ.is_flag_set(2);
        if !included {
            if !set {
                return;
            }
            occ.clear_flag(2);
            sl_renderer().expect("SL::spRenderer null (called through)").remove_model(Some(&this.as_model_instance()));
            return;
        }
        if set {
            return;
        }
        occ.set_flag(2);
        sl_renderer().expect("SL::spRenderer null (called through)").insert_model(Some(&this.as_model_instance()));
    }

    /// Draws the pylon. Returns 1 without drawing when forced or when the pylons are hidden.
    /// Pass 0: rebuilds when dirty, then draws the pylon at 0.4 transparency with the dim state.
    /// Pass 1: draws the pylon with the opaque state, plus the call number quad when there is one, provided the state is not 1/4 and the type is not `MySim`.
    pub fn draw(&self, this: &dyn PylonOccupantVirtuals, ctx: &dyn PylonDrawContext, force: bool) -> i32 {
        if force || ctx.pylons_hidden() {
            return 1;
        }
        let ds = this.get_dispatch_state().0;
        let number =
            ds != 1 && this.get_dispatch_state().0 != 4 && self.call_number.get() != 0 && self.dispatch_type.get() != 4;
        match ctx.pass() {
            0 => {
                if self.dirty.get() != 0 {
                    self.rebuild_model(this);
                }
                ctx.set_model_transform(&self.transform.borrow());
                ctx.clear_tex_transform(0);
                ctx.set_transparency(0.4);
                ctx.set_render_state(&self.render_state_dim.get());
                ctx.set_texture(self.texture_id.get(), 0);
                ctx.draw_prims(6, 2, 4, &self.verts.borrow());
                ctx.reset_transparency();
                2
            }
            1 => {
                ctx.set_model_transform(&self.transform.borrow());
                ctx.clear_tex_transform(0);
                ctx.reset_transparency();
                ctx.set_render_state(&self.render_state.get());
                ctx.set_texture(self.texture_id.get(), 0);
                ctx.draw_prims(6, 2, 4, &self.verts.borrow());
                if !number {
                    return 1;
                }
                ctx.set_texture(self.call_texture_id.get(), 0);
                ctx.draw_prims(6, 2, 4, &self.call_verts.borrow());
                1
            }
            _ => 1,
        }
    }

    /// Moves the occupant: removes it from the manager and renderer, applies the translation, rebuilds the model, then adds it back.
    pub fn set_position(&self, this: &dyn PylonOccupantVirtuals, p: Option<&[f32; 3]>) {
        let Some(p) = p else { return };
        self.place_in_occupant_manager(this, false);
        self.place_in_renderer(this, false);
        {
            let mut t = self.transform.borrow_mut();
            t.trans_scale[0] = p[0];
            t.trans_scale[1] = p[1];
            t.trans_scale[2] = p[2];
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        self.rebuild_model(this);
        self.place_in_occupant_manager(this, true);
        self.place_in_renderer(this, true);
    }

    /// Pick test: a hidden occupant (UI state 0) never hits.
    /// Otherwise tests the world box, with its bottom raised to 50 viewport units (over cos(pitch)) below the top. A hit nearer than the context's current best replaces it.
    pub fn pick(
        &self,
        origin: &[f32; 3],
        dir: &[f32; 3],
        vu: &dyn av_iface::ViewUtilitiesInterface,
        best: &mut f32,
    ) -> bool {
        if self.ui_state.get() == 0 {
            return false;
        }
        let wb = *self.world_bounds.borrow();
        let raise_vu = vu.viewport_units_to_world_units(50.0);
        let cos_pitch = framework::x86_libm::cosf(vu.pitch());
        let raise_world = raise_vu / cos_pitch;
        let bmin = [wb.min.x, wb.max.y - raise_world, wb.min.z];
        let bmax = [wb.max.x, wb.max.y, wb.max.z];
        let mut hit = [0.0f32; 3];
        use crate::geometry_utilities::GeometryUtilities as G;
        if !G::ray_intersects_bounding_box(origin, dir, &bmin, &bmax, Some(&mut hit)) {
            return false;
        }
        let d = G::length_of_line(origin, &hit);
        if !(*best >= d) {
            return false;
        }
        *best = d;
        true
    }
}

/// Float layout used while building the call number texture: top of the quad, its height, half width, 1/size, u/v 0, bottom, v of the text height, u of the text width.
#[allow(clippy::type_complexity)]
fn call_number_quad(
    vu: &dyn av_iface::ViewUtilitiesInterface,
    top: f32,
    w: i32,
    h: i32,
    size: i32,
) -> (f32, f32, f32, f32, f32, f32, f32, f32) {
    let margin_top = vu.viewport_units_to_world_units(14.0);
    let margin_bottom = vu.viewport_units_to_world_units(9.0);
    let cos_pitch = framework::x86_libm::cosf(vu.pitch());
    let w_f = w.to_f32_lossy();
    let width = vu.viewport_units_to_world_units(w_f);
    let top_margin = margin_top / cos_pitch;
    let bottom_margin = margin_bottom / cos_pitch;
    let half_w = width * 0.5f32;
    let top_y = top - top_margin - bottom_margin;
    let inv_size = 1.0f32 / size.to_f32_lossy();
    let u0 = 0.0f32 * inv_size;
    let bottom_y = top_y - top_margin;
    let text_v = h.to_f32_lossy() * inv_size;
    let u1 = inv_size * w_f;
    (top_y, top_margin, half_w, inv_size, u0, bottom_y, text_v, u1)
}

/// Releases the owner, the bitmap name and the source occupant, then the model instance and base occupant fields are dropped.
impl Drop for PylonOccupant {
    fn drop(&mut self) {
        drop(self.pylon_owner.get_mut().take());
        drop(self.source_occupant.get_mut().take());
    }
}

/// Moves the translation and the world box in x and z. The model-space box and the quad are relative to the
/// translation and stay. The base occupant resets its cached cell box.
impl av_iface::world_translate::WorldTranslate for PylonOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        {
            let mut t = self.transform.borrow_mut();
            t.trans_scale[0] += dx;
            t.trans_scale[2] += dz;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        {
            let mut b = self.world_bounds.borrow_mut();
            b.min.x += dx;
            b.max.x += dx;
            b.min.z += dz;
            b.max.z += dz;
        }
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn translation_and_world_box_move() {
        let p = PylonOccupant::new();
        p.transform.borrow_mut().trans_scale = [160.0, 7.0, 320.0, 1.0];
        *p.world_bounds.borrow_mut() =
            BoundingBox { min: Vector3 { x: 150.0, y: 7.0, z: 319.0 }, max: Vector3 { x: 170.0, y: 30.0, z: 321.0 } };
        *p.bounds.borrow_mut() =
            BoundingBox { min: Vector3 { x: -10.0, y: 0.0, z: 0.0 }, max: Vector3 { x: 10.0, y: 23.0, z: 0.0 } };
        let gen_before = p.transform.borrow().generation;
        p.translate_world(64, 128);
        let mut pos = [0.0; 3];
        p.get_position(Some(&mut pos));
        assert_eq!(pos, [160.0 + 1024.0, 7.0, 320.0 + 2048.0]);
        let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
        p.get_bounding_box(&mut lo, &mut hi);
        assert_eq!(lo, [150.0 + 1024.0, 7.0, 319.0 + 2048.0]);
        assert_eq!(hi, [170.0 + 1024.0, 30.0, 321.0 + 2048.0]);
        // The model-space box is untouched.
        assert_eq!(p.bounds.borrow().min.x, -10.0);
        assert_eq!(p.bounds.borrow().max.z, 0.0);
        assert_eq!(p.transform.borrow().generation, gen_before.wrapping_add(1));
        assert_eq!(p.transform.borrow().flags & 1, 1);
    }

    #[test]
    fn negative_shift_moves_back() {
        let p = PylonOccupant::new();
        p.transform.borrow_mut().trans_scale = [1024.0, 0.0, 2048.0, 1.0];
        p.translate_world(-64, -128);
        let mut pos = [1.0; 3];
        p.get_position(Some(&mut pos));
        assert_eq!(pos, [0.0, 0.0, 0.0]);
    }
}
