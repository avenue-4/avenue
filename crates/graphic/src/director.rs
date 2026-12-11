//! The COM directors of the Graphic module: DrawCOMDirector,
//! cFontCOMDirector, GraphicCOMDirector and its platform child
//! GraphicWin32COMDirector.
//!
//! Each registers its class factories under the original class IDs and,
//! in `OnStart`, creates its system service and hands it to the framework
//! (here: `crate::services`, standing in for `GetFramework()`->
//! `AddSystemService`).

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ClsId;
use framework::concrete_slot::Role;
use framework::object::InterfaceId;

use crate::draw::{DrawContext, DrawContextAsBuffer, DrawFontRenderer, DrawSystemImpl};
use crate::font::{BufferFontRenderer, Font, FontSysImpl};
use crate::ids;
use crate::services;
use crate::simgl::graphic_system::GraphicSystemImpl;

/// A shared object as the COM layer hands it out. Factories of the
/// framework return `Box<dyn Object>`; graphic objects live in `Rc`
/// (their methods rely on it), so the box holds the `Rc` and the interface lookup
/// answers with the inner object's faces, plus the concrete face `T`
/// (keyed by the class ID, see [`com_object`]).
pub struct ComObject<T: InterfaceId + Object + 'static>(pub Rc<T>);

impl<T: InterfaceId + Object + 'static> Object for ComObject<T> {
    // The box is the boundary of the framework's `Box<dyn Object>` factories: its
    // The interface lookup asks the inner object through its `Rc`.
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        if iid == T::IID {
            return Some(framework::answer!(T, self.0.clone()));
        }
        Rc::clone(&self.0).by_id(iid)
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.0),
            framework::refcount::Op::Release => framework::refcount::release(&*self.0),
            framework::refcount::Op::Get => framework::refcount::get(&*self.0),
        }
    }
}

impl<T: InterfaceId + Object + Role + 'static> ComObject<T> {
    /// Wraps `inner` as a class object and records the concrete object under the wrapper, so
    /// [`com_object`] finds it again from the handle the factory hands out.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "factories hand over the only owning reference; the wrapper keeps a clone of it"
    )]
    pub fn wrap(inner: Rc<T>) -> Rc<dyn Object> {
        let obj: Rc<dyn Object> = Rc::new(ComObject(inner.clone()));
        framework::concrete_slot::publish_role_as(&obj, &inner);
        obj
    }
}

/// Gets the `Rc<T>` back out of a factory result ([`ComObject::wrap`]), with the reference the
/// caller of a class factory owns on the object it asked for.
pub fn com_object<T: InterfaceId + Object + Role + 'static>(obj: &Rc<impl Object + ?Sized>) -> Option<Rc<T>> {
    let t = framework::concrete_slot::role_of::<T, _>(obj)?;
    framework::refcount::add_ref(&*t);
    Some(t)
}

/// The class-ID face of a struct the directors create (see [`com_object`]);
/// `GraphicSystemImpl` and `FontSysImpl` are faces of their own already (their
/// GraphicSystemInterface / FontSysInterface).
macro_rules! concrete_face {
    ($($t:ty = $clsid:expr;)+) => {
        $(impl InterfaceId for $t {
            const IID: u32 = $clsid;
        }
        framework::role_slot!($t);)+
    };
}

framework::role_slot!(GraphicSystemImpl; FontSysImpl; crate::blt::alpha_blt::AlphaBlt);

concrete_face! {
    crate::buffer::PixelBuffer = ids::CLSID_GZBUFFER;
    DrawContext = ids::CLSID_GZDRAWCONTEXT;
    DrawSystemImpl = ids::CLSID_GZDRAWSYSTEM;
    DrawContextAsBuffer = ids::CLSID_GZDRAWCONTEXTASBUFFER;
    DrawFontRenderer = ids::CLSID_GZDRAWFONTRENDERER;
    Font = ids::CLSID_GZFONT;
    BufferFontRenderer = ids::CLSID_GZBUFFERFONTRENDERER;
    crate::simgl::canvas::WindowCanvas = ids::CLSID_GZCANVAS_PLATFORM;
}

/// One class of a director: its ID and factory.
pub struct ClassEntry {
    pub clsid: ClsId,
    pub create: fn() -> Rc<dyn Object>,
}

/// A director: ID, classes, optional children (children are looked up first).
pub struct COMDirector {
    pub director_id: u32,
    pub classes: Vec<ClassEntry>,
    pub children: Vec<COMDirector>,
}

impl COMDirector {
    /// GetClassObject(clsid, iid).
    pub fn get_class_object(&self, clsid: ClsId, iid: u32) -> Option<Rc<dyn Object>> {
        for c in &self.children {
            if let Some(o) = c.get_class_object(clsid, iid) {
                return Some(o);
            }
        }
        let entry = self.classes.iter().find(|e| e.clsid == clsid)?;
        let obj: Rc<dyn Object> = (entry.create)();
        // the AddRef of the original's interface lookup(iid) on the new object
        Rc::clone(&obj).by_id(iid)?;
        framework::refcount::add_ref(&*obj); // Adds a reference to the class object.
        Some(obj)
    }

    /// Every class ID this director (and its children) can create.
    pub fn class_ids(&self) -> Vec<ClsId> {
        let mut v: Vec<ClsId> = self.children.iter().flat_map(COMDirector::class_ids).collect();
        v.extend(self.classes.iter().map(|e| e.clsid));
        v
    }
}

fn create_buffer() -> Rc<dyn Object> {
    ComObject::wrap(crate::buffer::PixelBuffer::new())
}

fn create_draw_context() -> Rc<dyn Object> {
    ComObject::wrap(DrawContext::new())
}

fn create_draw_system() -> Rc<dyn Object> {
    ComObject::wrap(DrawSystemImpl::new())
}

fn create_draw_context_as_buffer() -> Rc<dyn Object> {
    ComObject::wrap(DrawContextAsBuffer::new())
}

fn create_draw_font_renderer() -> Rc<dyn Object> {
    ComObject::wrap(DrawFontRenderer::new())
}

fn create_graphic_system() -> Rc<dyn Object> {
    ComObject::wrap(GraphicSystemImpl::new())
}

/// Creates a canvas with no window yet; the application attaches the window it creates.
fn create_canvas() -> Rc<dyn Object> {
    ComObject::wrap(crate::simgl::canvas::WindowCanvas::new())
}

fn create_font_sys() -> Rc<dyn Object> {
    ComObject::wrap(FontSysImpl::new())
}

fn create_font() -> Rc<dyn Object> {
    ComObject::wrap(Font::new())
}

fn create_buffer_font_renderer() -> Rc<dyn Object> {
    ComObject::wrap(BufferFontRenderer::new())
}

/// What every `OnStart` does with its service class:
/// COM()->GetClassObject(clsid, 679458455), `AddSystemService`, Release.
/// `add` is the `AddSystemService`; the reference it keeps is the one taken
/// by the second the interface lookup, so the counts end as in the original.
fn start_service<T: InterfaceId + Object + Role + 'static>(d: &COMDirector, clsid: ClsId, add: impl FnOnce(Rc<T>)) {
    let Some(obj) = d.get_class_object(clsid, ids::IID_IGZSYSTEMSERVICE) else { return };
    if let Some(service) = com_object::<T>(&obj) {
        add(service);
    }
    framework::refcount::release(&*obj); // Releases the class object reference, the counterpart of the AddRef done in the interface lookup.
}

/// Draw director (ID 187607353). Classes, in construction order: `DrawContext`, `DrawSystem`, `DrawContextAsBuffer`, `DrawFontRenderer` (the class that serves as the default font renderer), Buffer.
pub fn gzdraw_director() -> COMDirector {
    COMDirector {
        director_id: ids::DIRECTOR_GZDRAW,
        classes: vec![
            ClassEntry { clsid: ids::CLSID_GZDRAWCONTEXT, create: create_draw_context },
            ClassEntry { clsid: ids::CLSID_GZDRAWSYSTEM, create: create_draw_system },
            ClassEntry { clsid: ids::CLSID_GZDRAWCONTEXTASBUFFER, create: create_draw_context_as_buffer },
            ClassEntry { clsid: ids::CLSID_GZDRAWFONTRENDERER, create: create_draw_font_renderer },
            ClassEntry { clsid: ids::CLSID_GZBUFFER, create: create_buffer },
        ],
        children: Vec::new(),
    }
}

/// On start, the draw system (-1423006806) becomes a system service. It is also registered as `Rc<DrawSystemImpl>`, the handle the application uses to init and tick it.
pub fn gzdraw_director_on_start(d: &COMDirector) -> bool {
    start_service::<DrawSystemImpl>(d, ids::CLSID_GZDRAWSYSTEM, |s| {
        crate::draw::system::register_draw_system(&s);
        services::register(ids::SERVICE_GZDRAWSYSTEM, s);
    });
    true
}

/// Platform graphic director (ID 1147900559): the platform graphic system and canvas, in construction order.
pub fn gzgraphic_platform_director() -> COMDirector {
    COMDirector {
        director_id: ids::DIRECTOR_GZGRAPHIC_PLATFORM,
        classes: vec![
            ClassEntry { clsid: ids::CLSID_GZGRAPHICSYSTEM_PLATFORM, create: create_graphic_system },
            ClassEntry { clsid: ids::CLSID_GZCANVAS_PLATFORM, create: create_canvas },
        ],
        children: Vec::new(),
    }
}

/// GraphicCOMDirector (ID 611029370): adds the platform director as a
/// child and registers AlphaBlt.
pub fn gzgraphic_director() -> COMDirector {
    COMDirector {
        director_id: ids::DIRECTOR_GZGRAPHIC,
        classes: vec![ClassEntry { clsid: ids::CLSID_GZALPHABLT, create: crate::blt::AlphaBlt::create_object }],
        children: vec![gzgraphic_platform_director()],
    }
}

/// On start, the platform graphic system (-1533439188) becomes a system service, registered as a graphic system service interface and as `Rc<GraphicSystemImpl>` for the application.
/// The canvas (1147120571) is instead hosted by the application: `AddSystemServices` takes it from COM and hosts its service, wrapping the window the application creates.
pub fn gzgraphic_director_on_start(d: &COMDirector) -> bool {
    start_service::<GraphicSystemImpl>(d, ids::CLSID_GZGRAPHICSYSTEM_PLATFORM, |gs| {
        services::register_graphic_system(&gs);
    });
    true
}

/// cFontCOMDirector (ID 1520700371). Classes in the order of its
/// constructor: `FontSys`, Font, `BufferFontRenderer`.
pub fn font_director() -> COMDirector {
    COMDirector {
        director_id: ids::DIRECTOR_FONT,
        classes: vec![
            ClassEntry { clsid: ids::CLSID_GZFONTSYS, create: create_font_sys },
            ClassEntry { clsid: ids::CLSID_GZFONT, create: create_font },
            ClassEntry { clsid: ids::CLSID_GZBUFFERFONTRENDERER, create: create_buffer_font_renderer },
        ],
        children: Vec::new(),
    }
}

/// `cFontCOMDirector::OnStart`: the font system (543635808) becomes a system
/// service, under its service ID.
pub fn font_director_on_start(d: &COMDirector) -> bool {
    start_service::<FontSysImpl>(d, ids::CLSID_GZFONTSYS, |f| services::register(f.get_service_id(), f));
    true
}

#[cfg(test)]
mod tests;
