//! The service that creates draw context engines and tracks the hardware caches of buffers.
//! Holds the list of engine factories (reference counted), the list of registered buffer caches (plain pointers), and the cache clock. No critical section is kept because the service is single-threaded.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::Object;

use crate::buffer::{BufferHardwareCache, BufferInterface, PixelBuffer};
use crate::color_type::BufferColorType;
use crate::draw::as_buffer::DrawContextAsBuffer;
use crate::draw::context::DrawContext;
use crate::draw::ids;
use crate::draw::interfaces::{DrawContextEngine, DrawContextEngineFactory, DrawContextInterface, DrawSystemInterface};
use crate::draw::render_to_buffer::DrawContextRenderToBufferFactory;

/// Bits per pixel for color types 2 through 9, the high half of the buffer color types used when creating private buffers.
const PRIVATE_BUFFER_BITS: [u32; 8] = [8, 16, 16, 16, 16, 16, 32, 32];

/// Callback that adds (`true`) or removes (`false`) the service from the framework tick.
type TickCallback = Rc<dyn Fn(bool)>;

/// DrawSystemImpl.
pub struct DrawSystemImpl {
    /// 0x30: `std::list`<AutoRefCount<DrawContextEngineFactory>>.
    factories: RefCell<Vec<Rc<dyn DrawContextEngineFactory>>>,
    /// 0x48: `std::list`<BufferHardwareCache*>, front first.
    caches: RefCell<Vec<Weak<dyn BufferHardwareCache>>>,
    /// 0x60
    buffer_cache_clock: Cell<u32>,
    running: Cell<bool>,
    /// Registers or unregisters this service with the framework's tick loop, depending on the flag
    /// passed to [`DrawSystemImpl::set_framework_tick`].
    /// Registration adds the service to the tick loop; unregistration removes it.
    framework_tick: RefCell<Option<TickCallback>>,
}

impl DrawSystemImpl {
    /// `COM_CreateDrawSystem`.
    pub fn new() -> Rc<DrawSystemImpl> {
        Rc::new(DrawSystemImpl {
            factories: RefCell::new(Vec::new()),
            caches: RefCell::new(Vec::new()),
            buffer_cache_clock: Cell::new(0),
            running: Cell::new(false),
            framework_tick: RefCell::new(None),
        })
    }

    /// Service ID and priority reported to the framework.
    pub fn service_id(&self) -> u32 {
        ids::SERVICE_GZDRAWSYSTEM
    }

    pub fn service_priority(&self) -> i32 {
        ids::PRIORITY_GZDRAWSYSTEM
    }

    /// The framework's `AddToTick` / `RemoveFromTick` for this service
    /// (structural divergence: the graphic crate does not reach the
    /// framework; whoever hosts the draw system as a framework service hands
    /// in a closure that adds it to, `true`, or removes it from, `false`, the
    /// framework's tick list, so the framework calls
    /// [`DrawSystemImpl::on_tick`]). Without one nothing is registered.
    pub fn set_framework_tick(&self, f: Option<Rc<dyn Fn(bool)>>) {
        *self.framework_tick.borrow_mut() = f;
    }

    fn framework_tick(&self, add: bool) {
        let f = self.framework_tick.borrow().clone();
        if let Some(f) = f {
            f(add);
        }
    }

    /// Appends the render-to-buffer factory so that factories added later with `AddEngine` are asked first, then registers this service for framework ticks.
    pub fn init(&self) -> bool {
        let f: Rc<dyn DrawContextEngineFactory> = DrawContextRenderToBufferFactory::new();
        self.factories.borrow_mut().push(f);
        self.running.set(true);
        self.framework_tick(true);
        true
    }

    /// The service's running flag (set by Init, cleared by Shutdown): lets a host that already ran
    /// Init skip the framework's own Init call.
    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    /// Unregisters this service from framework ticks. The factory and cache lists are kept.
    pub fn shutdown(&self) -> bool {
        self.framework_tick(false);
        self.running.set(false);
        true
    }

    /// On every fifth tick, flushes buffer caches that have been unused for 5 ticks.
    pub fn on_tick(&self, _ms: u32) -> bool {
        let clock = self.buffer_cache_clock.get();
        if clock.is_multiple_of(5) {
            self.flush_old_buffer_caches(5);
        }
        self.buffer_cache_clock.set(self.buffer_cache_clock.get().wrapping_add(1));
        true
    }

    /// The live caches, in list order (most recently registered first).
    fn live_caches(&self) -> Vec<Rc<dyn BufferHardwareCache>> {
        self.caches.borrow().iter().filter_map(std::rc::Weak::upgrade).collect()
    }

    /// HD UI (not in the original; the owner's one sanctioned extension,
    /// the UI at the display's resolution): `CreatePrivateBuffer` for a
    /// buffer of `width × height` logical pixels drawn at `scale` physical
    /// pixels per logical pixel. The PixelBuffer is `scale` times larger in
    /// both axes, its context draws at that scale and the
    /// DrawContextAsBuffer reports the logical size (see
    /// [`DrawContextAsBuffer::init_scaled`]). Scale 1 (or 0) is
    /// `CreatePrivateBuffer`.
    pub fn create_private_buffer_scaled(
        &self,
        width: i32,
        height: i32,
        color_type: u32,
        scale: u32,
    ) -> Option<Rc<dyn BufferInterface>> {
        self.create_private_draw_buffer(width, height, color_type, scale).map(|b| b.as_buffer())
    }

    /// [`create_private_buffer_scaled`](Self::create_private_buffer_scaled) returning the concrete
    /// draw-context buffer, for callers that need its context or wrapped buffer directly.
    pub fn create_private_draw_buffer(
        &self,
        width: i32,
        height: i32,
        color_type: u32,
        scale: u32,
    ) -> Option<Rc<DrawContextAsBuffer>> {
        let scale = scale.max(1);
        let buffer = PixelBuffer::new();
        let i = color_type.wrapping_sub(2);
        let bits = if i <= 7 { PRIVATE_BUFFER_BITS[i as usize] } else { 0 };
        let (w, h) = ((width.cast_unsigned()).wrapping_mul(scale), (height.cast_unsigned()).wrapping_mul(scale));
        if !buffer.init(w, h, BufferColorType::new(color_type, bits)) {
            return None;
        }
        let buffer: Rc<dyn BufferInterface> = buffer;
        let as_buffer = DrawContextAsBuffer::new();
        let context = DrawContext::new();
        if scale > 1 {
            context.set_scale(scale);
        }
        context.set_target(Some(buffer.clone()));
        let context: Rc<dyn DrawContextInterface> = context;
        if scale > 1 {
            as_buffer.init_scaled(context, buffer, scale);
        } else {
            as_buffer.init(context, buffer);
        }
        Some(as_buffer)
    }
}

/// The SystemService base of DrawSystemImpl (the face its interface lookup
/// gives for SystemServiceInterface).
impl framework::system_service::SystemServiceInterface for DrawSystemImpl {
    fn service_id(&self) -> u32 {
        DrawSystemImpl::service_id(self)
    }
    fn set_service_id(&mut self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        DrawSystemImpl::service_priority(self)
    }
    /// Tick priority is 0, as for all system services.
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        self.running.get()
    }
    fn set_service_running(&mut self, running: bool) {
        self.running.set(running);
    }
    fn init(&mut self) -> bool {
        DrawSystemImpl::init(self)
    }
    fn shutdown(&mut self) -> bool {
        DrawSystemImpl::shutdown(self)
    }
    fn on_tick(&mut self, elapsed: u32) -> bool {
        DrawSystemImpl::on_tick(self, elapsed)
    }
}

impl Object for DrawSystemImpl {
    // Interfaces returned by query: the draw system interface, then the system service and unknown interfaces inherited from the base service.
    framework::interfaces! { DrawSystemImpl {
        dyn DrawSystemInterface,
        dyn framework::system_service::SystemServiceInterface,
        dyn Object,
    } }
}

impl DrawSystemInterface for DrawSystemImpl {
    /// `AddEngine`: `push_front`.
    fn add_engine(&self, factory: Rc<dyn DrawContextEngineFactory>) {
        self.factories.borrow_mut().insert(0, factory);
    }

    /// `CreateEngine`: the first factory that accepts the target wins.
    fn create_engine(&self, target: &Rc<dyn BufferInterface>) -> Option<Rc<dyn DrawContextEngine>> {
        let factories: Vec<_> = self.factories.borrow().clone();
        factories.iter().find_map(|f| f.create_engine(target))
    }

    /// Allocates a new buffer of the given size and type, wrapped together with a new draw context that targets it.
    fn create_private_buffer(&self, width: i32, height: i32, color_type: u32) -> Option<Rc<dyn BufferInterface>> {
        self.create_private_draw_buffer(width, height, color_type, 1).map(|b| b.as_buffer())
    }

    /// `RegisterBufferCache`: `push_front`.
    fn register_buffer_cache(&self, cache: Weak<dyn BufferHardwareCache>) {
        self.caches.borrow_mut().insert(0, cache);
    }

    /// `UnregisterBufferCache`: removes the first entry for this cache.
    fn unregister_buffer_cache(&self, cache: &Weak<dyn BufferHardwareCache>) {
        let mut caches = self.caches.borrow_mut();
        if let Some(i) = caches.iter().position(|w| Weak::ptr_eq(w, cache)) {
            caches.remove(i);
        }
    }

    /// `FlushOldBufferCaches`: the argument is not used; caches whose last
    /// access is 5 or more ticks old (unsigned difference) are shut down.
    fn flush_old_buffer_caches(&self, _age: u32) {
        for cache in self.live_caches() {
            if cache.is_allocated() && self.buffer_cache_clock.get().wrapping_sub(cache.get_last_access()) >= 5 {
                cache.shutdown_cache();
            }
        }
    }

    fn flush_buffer_caches(&self) {
        for cache in self.live_caches() {
            cache.shutdown_cache();
        }
    }

    fn get_buffer_cache_clock(&self) -> u32 {
        self.buffer_cache_clock.get()
    }
}

/// GetSystemService(-349264949, 1261347763) / SysServPtr<DrawSystemInterface>.
pub fn draw_system() -> Option<Rc<dyn DrawSystemInterface>> {
    crate::services::get::<Rc<dyn DrawSystemInterface>>(ids::SERVICE_GZDRAWSYSTEM)
}

/// Registers `system` with the framework as the draw system service.
pub fn register_draw_system(system: &Rc<DrawSystemImpl>) {
    let s: Rc<dyn DrawSystemInterface> = system.clone();
    crate::services::register(ids::SERVICE_GZDRAWSYSTEM, s);
}

#[cfg(test)]
mod tests;
