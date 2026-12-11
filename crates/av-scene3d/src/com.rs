//! The COM faces of the `Lib` classes that the COM director table creates:
//! `Camera`, the FSH texture factory, the resource model factory, the texture binding factory and
//! the material manager. The classes themselves are in their modules; here is only what COM and
//! the `av_iface` traits see of them (the interface lookup of each, `tools/sc4skel.py`).
//! Unlike the original game, the reference counts are the `Rc`'s (a clone takes a reference, a
//! drop releases one); `add_ref`/`release` only report the strong count.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::{MaterialManager, PersistResourceKey, TextureFactoryDebugDisplay};
use framework::EngineString;
use framework::Object;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::system_service::{SystemService, SystemServiceInterface};
use graphic::simgl::driver::GDriverInterface;

use crate::camera::{Camera, IID_S3D_CAMERA};
use crate::fsh_texture::FSHTextureFactory;
use crate::material::{ResMaterial, ResMaterialLayer, create_material};
use crate::res_model::ResModelFactory;
use crate::texture_binding::{
    GDriverTextures, SERVICE_ID_TEXTURE_BINDING_FACTORY, SERVICE_PRIORITY, TextureBindingFactory,
    TextureBindingFactoryInterface as _,
};
use framework::cast::*;

/// Interface ID for `PersistResourceFactory`. As a signed 32-bit value it is `-1519677673`.
pub const IID_IGZ_PERSIST_RESOURCE_FACTORY: u32 = 0xa56b_8f17;

// ---------------------------------------------------------------------------------------------
// Camera
// ---------------------------------------------------------------------------------------------

/// `COM_CreateCamera` (`new Camera`): the camera behind a `RefCell` (its methods take
/// `&mut`).
pub struct CameraCom {
    pub camera: RefCell<Camera>,
}

impl CameraCom {
    /// Constructs a new camera; see [`Camera::new`].
    pub fn new() -> Rc<Self> {
        Rc::new(CameraCom { camera: RefCell::new(Camera::new()) })
    }
}

/// The concrete face of [`CameraCom`] (IID 0xe9c6262a): the original's camera is not an
/// interface; it answers for its own class as itself. Unlike the original game, a trait keyed by
/// that IID (concrete cast, option 3 of ARCHITECTURE "Type-safe seams") gives the typed `role::<dyn
/// CameraFace>()` its `Rc` and the camera behind it.
pub trait CameraFace: Object {
    /// The camera (`Camera` state) of this object.
    fn camera(&self) -> &RefCell<Camera>;
}
framework::interface_id!(dyn CameraFace = IID_S3D_CAMERA);

impl CameraFace for CameraCom {
    fn camera(&self) -> &RefCell<Camera> {
        &self.camera
    }
}

impl Object for CameraCom {
    // Interface IDs `0xe9c6262a` (this object, the concrete face above) and `1` are both answered with this object.
    framework::interfaces! { CameraCom {
        dyn CameraFace,
        dyn Object,
    } }
}

// ---------------------------------------------------------------------------------------------
// FSHTextureFactory, ResModelFactory (PersistResourceFactory)
// ---------------------------------------------------------------------------------------------

macro_rules! persist_factory_unknown {
    ($t:ty) => {
        // The FSH texture factory and resource model factory have no interface faces of their own. The persist resource factory interface is answered elsewhere, by the persist factory over these types.
        // Reference counting is handled by `Rc`, so no count is kept here and the Object defaults apply.
        impl Object for $t {}
    };
}

persist_factory_unknown!(FSHTextureFactory);
persist_factory_unknown!(ResModelFactory);

/// `COM_CreateFSHTextureFactory` (`new FSHTextureFactory`).
pub fn new_fsh_texture_factory() -> Rc<FSHTextureFactory> {
    Rc::new(FSHTextureFactory)
}

/// `COM_CreateResModelFactory` (`new ResModelFactory`).
pub fn new_res_model_factory() -> Rc<ResModelFactory> {
    Rc::new(ResModelFactory)
}

// ---------------------------------------------------------------------------------------------
// TextureBindingFactory
// ---------------------------------------------------------------------------------------------

/// `COM_CreateTextureBindingFactory` (`new TextureBindingFactory`): the pool of
/// [`TextureBindingFactory`] as `av_iface::TextureBindingFactoryInterface`. A binding goes out as
/// an `Rc` of the [`av_iface::TextureBindingRef`] handle.
pub struct TextureBindingFactoryCom {
    pub factory: TextureBindingFactory,
    /// The graphics driver handed in by the driver setter, kept for its "same driver" test: the
    /// pool keeps it behind a [`GDriverTextures`] wrapper.
    gdriver: RefCell<Option<Rc<dyn GDriverInterface>>>,
    /// The system service base, built from 448848154 and 1249000, the system-service face.
    sys: SystemService,
    /// The message server and the target that Init added for 0x8acaa95f.
    notification: RefCell<Option<(Rc<dyn MessageServer2Interface>, TargetRef)>>,
}

framework::concrete_slot!(TextureBindingFactoryCom);

/// The message target embedded in the texture binding factory (at offset 0x38) handles `DoMessage` on the factory's behalf.
pub struct TextureBindingFactoryTarget(Weak<TextureBindingFactoryCom>);

impl MessageTarget2Interface for TextureBindingFactoryTarget {
    fn do_message(&self, msg: &MessageRef) -> bool {
        match self.0.upgrade() {
            Some(f) => f.factory.do_message(msg.get_type()),
            None => true,
        }
    }
}

/// IID of [`TextureBindingFactoryCom`] that exists only in Avenue, not in the original binary.
/// Unlike the original game, the port reads the concrete pool through this face, where the original
/// casts to the texture binding factory interface.
pub const IID_PORT_S3D_TEXTURE_BINDING_FACTORY_COM: u32 = 0xffff_0d90;
impl framework::object::InterfaceId for TextureBindingFactoryCom {
    const IID: u32 = IID_PORT_S3D_TEXTURE_BINDING_FACTORY_COM;
}
framework::role_slot!(TextureBindingFactoryCom);

impl TextureBindingFactoryCom {
    /// Constructs the texture binding factory.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new(TextureBindingFactoryCom {
                factory: TextureBindingFactory::new(),
                gdriver: RefCell::new(None),
                sys: SystemService::new(SERVICE_ID_TEXTURE_BINDING_FACTORY, SERVICE_PRIORITY),
                notification: RefCell::new(None),
            });
            TextureBindingFactoryCom::publish_concrete(&rc);
            rc
        }
    }

    /// Once `init` has found its services, the message server is looked up and stored, and this object is registered for notifications.
    /// Registration is repeated only after a shutdown, since `init` returns early while the server is still held. Call this after a successful [`init`](Self::init).
    pub fn subscribe_reload(self: &Rc<Self>, server: Rc<dyn MessageServer2Interface>) {
        if self.notification.borrow().is_some() {
            return;
        }
        let target: TargetRef = Rc::new(TextureBindingFactoryTarget(Rc::downgrade(self)));
        server.add_notification(&target, crate::texture_binding::MSG_RELOAD_TEXTURES);
        *self.notification.borrow_mut() = Some((server, target));
    }

    /// Initialises the factory with the resource manager and the graphics driver the caller looked up. Passing `None` for the driver makes this return `0`.
    pub fn init(
        &self,
        driver: Option<Rc<dyn GDriverInterface>>,
        source: Option<Rc<dyn crate::texture_binding::TextureSource>>,
    ) -> bool {
        self.factory.shutdown();
        let (Some(driver), Some(source)) = (driver, source) else { return false };
        *self.gdriver.borrow_mut() = Some(driver.clone());
        let ok = self.factory.init(Rc::new(GDriverTextures(driver)), source);
        // Exists only in Avenue (B0444): keep released textures warm across zoom changes; the
        // deterministic mode keeps the original's empty free pool.
        if !framework::clock::deterministic() {
            self.factory.set_port_free_pool_max(crate::texture_binding::PORT_FREE_POOL_MAX_BYTES);
        }
        ok
    }

    /// Shuts the factory down.
    pub fn shutdown(&self) -> bool {
        *self.gdriver.borrow_mut() = None;
        self.factory.shutdown();
        // Removes the notification for 0x8acaa95f from the target, then the server is released
        // (:173..196).
        if let Some((server, target)) = self.notification.borrow_mut().take() {
            server.remove_notification(&target, crate::texture_binding::MSG_RELOAD_TEXTURES);
        }
        true
    }
}

impl Object for TextureBindingFactoryCom {
    // Interface IDs `0xfac0e219` and `1` return this object. `0x088ceb67` returns the sub-object, and
    // `0x287fb697` returns the system-service base, `sys`.
    framework::interfaces! { TextureBindingFactoryCom {
        dyn av_iface::TextureBindingFactoryInterface,
        dyn Object,
        dyn TextureFactoryDebugDisplay,
        dyn SystemServiceInterface,
        struct TextureBindingFactoryCom,
    } }
}

impl TextureFactoryDebugDisplay for TextureBindingFactoryCom {
    /// Texture density debugging hook. Does nothing.
    fn texture_density_debug(&self, enabled: bool) {
        self.factory.texture_density_debug(enabled);
    }
}

/// The system service base (`sys`): the members of [`SystemService`].
impl SystemServiceInterface for TextureBindingFactoryCom {
    fn service_id(&self) -> u32 {
        self.sys.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.sys.set_service_id(id);
    }
    framework::delegate! { to self.sys;
        fn service_priority(&self) -> i32;
        fn service_tick_priority(&self) -> i32;
        fn is_service_running(&self) -> bool;
    }
    fn set_service_running(&mut self, running: bool) {
        self.sys.set_service_running(running);
    }
}

impl av_iface::TextureBindingFactoryInterface for TextureBindingFactoryCom {
    /// Sets the graphics driver. Returns false if it is already the current driver. Otherwise it flushes all cached bindings and swaps in the new driver.
    fn set_g_driver(&self, g_driver: Option<&Rc<dyn GDriverInterface>>) -> bool {
        let same = match (&*self.gdriver.borrow(), g_driver) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        *self.gdriver.borrow_mut() = g_driver.cloned();
        let d = g_driver.map(|d| Rc::new(GDriverTextures(d.clone())) as Rc<dyn crate::texture_binding::TextureDriver>);
        self.factory.set_gdriver(d);
        true
    }
    /// Looks up the binding for a resource key.
    fn get_binding_by_key(&self, key: &PersistResourceKey) -> Option<Rc<av_iface::TextureBindingRef>> {
        self.factory.get_binding_key(key).map(Rc::new)
    }
    /// Looks up a binding by numeric id. The id is combined with the fixed values `0x7ab50e44` and `0x1abe787d` to form the full key.
    fn get_binding_by_id(&self, id: u32) -> Option<Rc<av_iface::TextureBindingRef>> {
        self.factory.get_binding_id(id).map(Rc::new)
    }
    /// Returns a binding not tied to a key, for the caller's texel data; see [`TextureBindingFactory::get_binding_info`].
    fn get_binding_by_buffer_info(
        &self,
        texture_buffer_info: &av_iface::TextureBufferInfo<'_>,
        out_texture_binding: &mut Option<Rc<av_iface::TextureBindingRef>>,
    ) -> bool {
        *out_texture_binding = self.factory.get_binding_info(texture_buffer_info).map(Rc::new);
        out_texture_binding.is_some()
    }
    /// Does nothing if the factory does not recognise the binding.
    fn set_binding_image_data(
        &self,
        texture_binding: &av_iface::TextureBindingRef,
        texture_buffer_info: &av_iface::TextureBufferInfo<'_>,
    ) {
        self.factory.set_binding_image_data(texture_binding, texture_buffer_info);
    }
    fn get_binding_info(
        &self,
        texture_binding: &av_iface::TextureBindingRef,
        out_texture_binding_info: &mut av_iface::TextureBindingInfo,
    ) {
        let Some(info) = self.factory.binding_info(texture_binding) else { return };
        out_texture_binding_info.group = info.group;
        out_texture_binding_info.instance = info.instance;
        out_texture_binding_info.levels = info.levels;
        out_texture_binding_info.width = info.width;
        out_texture_binding_info.height = info.height;
        if let Some(bits) = info.bits {
            out_texture_binding_info.bits = bits;
        }
        out_texture_binding_info.texel_bits = info.texel_bits;
    }
    framework::delegate! { to self.factory;
        fn set_lod_offset(&self, lod_offset: u32);
        fn set_internal_texture_bit_depth(&self, internal_texture_bit_depth: u32);
    }
    fn get_res_group(&self) -> u32 {
        self.factory.res_group()
    }
    fn set_res_group(&self, res_group: u32) {
        self.factory.set_res_group(res_group);
    }
    fn get_free_pool_max(&self) -> u32 {
        self.factory.free_pool_max()
    }
    framework::delegate! { to self.factory;
        /// Does nothing.
        fn set_free_pool_max(&self, free_pool_max: u32);
        fn flush_free_pool(&self) -> u32;
        fn flush_all(&self);
    }
    fn get_stats_string(&self, out_string: &mut EngineString) {
        *out_string = EngineString::from_str(&self.factory.stats_string());
    }
    /// Freeing is handled by dropping the last [`TextureBindingRef`] handle, which returns the binding to the pool. Nothing is left to do here.
    fn free_binding(&self, texture_binding: &av_iface::TextureBindingRef) {
        let _ = texture_binding;
    }
}

// ---------------------------------------------------------------------------------------------
// MaterialManager
// ---------------------------------------------------------------------------------------------

/// `COM_CreateMaterialManager` (`new MaterialManager`) as `av_iface::MaterialManager`.
pub struct MaterialManagerSvc {
    /// The system service base, the system-service face.
    sys: SystemService,
}

impl MaterialManagerSvc {
    /// Constructs the material manager as a system service registered under `0x1ac0e11b`, with no state of its own.
    pub fn new() -> Rc<Self> {
        Rc::new(MaterialManagerSvc { sys: SystemService::new(0x1ac0e11b, 1_249_000) })
    }
}

impl Object for MaterialManagerSvc {
    // Interface ID `0xfac0e21a` returns this object. All other IDs are delegated to the system-service base:
    // `0x287fb697` goes to the system-service base, and `1` goes via the unknown base.
    framework::interfaces! { MaterialManagerSvc {
        dyn MaterialManager,
        dyn SystemServiceInterface,
        dyn Object,
    } }
}

/// The system service base: the members of [`SystemService`].
impl SystemServiceInterface for MaterialManagerSvc {
    fn service_id(&self) -> u32 {
        self.sys.service_id()
    }
    fn set_service_id(&mut self, id: u32) {
        self.sys.set_service_id(id);
    }
    framework::delegate! { to self.sys;
        fn service_priority(&self) -> i32;
        fn service_tick_priority(&self) -> i32;
        fn is_service_running(&self) -> bool;
    }
    fn set_service_running(&mut self, running: bool) {
        self.sys.set_service_running(running);
    }
}

/// The raw MATS record of `av_iface` as the av_scene3d record: each 56-byte layer is 14 words, the
/// texture ID in word 0, the two words in word 12, the four bytes in word 13.
fn res_material(r: &av_iface::ResMaterial) -> ResMaterial {
    let layer = |w: &[u32; 14]| ResMaterialLayer {
        texture_id: w[0],
        w30: w[12].trunc::<u16>(),
        w32: (w[12] >> 16) as u16,
        bytes: w[13].to_le_bytes(),
    };
    ResMaterial {
        flags: r.flags,
        b4: r.b4,
        b5: r.b5,
        b6: r.b6,
        b7: r.b7,
        w8: r.w8,
        dw_c: r.dw_c,
        layer_count: r.layer_count,
        layers: [layer(&r.layers[0]), layer(&r.layers[1])],
    }
}

impl MaterialManager for MaterialManagerSvc {
    /// Creates a material; see [`create_material`]. Always returns true.
    fn create_material(
        &self,
        res_material_ref: &av_iface::ResMaterial,
        out_material: &mut Option<Box<av_iface::Material>>,
    ) -> bool {
        *out_material = Some(Box::new(create_material(&res_material(res_material_ref))));
        true
    }
    /// Returns 0 and leaves the output untouched.
    fn create_material_variant(
        &self,
        material: Option<&av_iface::Material>,
        variant: u32,
        out_material: &mut Option<Box<av_iface::Material>>,
    ) -> bool {
        let _ = (material, variant, out_material);
        false
    }
    /// Writes "Nothing to report" as the stats string.
    fn get_stats_string(&self, out_string: &mut EngineString) {
        *out_string = EngineString::from_str("Nothing to report");
    }
}
