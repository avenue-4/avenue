//! The advisor's animated head in the advisor panels: two model instances, `a` (the idle loop) and `b`, the one currently on screen, an orthographic camera, and the window it draws into.
//! Fields are released in the same order as in teardown and shutdown, so taking them in that order keeps the release sequence.
//! The renderer is held as a shared `Rc<dyn Render3DInterface>`.
//! Painting uses the draw context the renderer returns directly; its state is Cell/RefCell, so a shared `Rc` is enough.
//! The camera is shared as `Rc<RefCell<Camera>>`.
//! Null pointers (the city and the advisor system) end the call early instead of being dereferenced.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};

use av_iface::AdvisorUIImageWinProcInterface;
use av_iface::{
    Matrix3, ModelInstanceAnimatedInterface, PersistResourceKey, Render3DInterface, ResModelInterface, Transform,
    Vector3,
};
use av_scene3d::camera::Camera;
use av_win::draw::{BufferInterface, lock_flags};
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface};
use framework::cast::*;
use framework::math::Rect;
use framework::message2::{MessageRef, MessageTarget2Interface};
use framework::random::Random;

/// Interface ID for `Object`; this object answers it directly.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Interface ID for `MessageTarget2Interface`, answered by the embedded message-target subobject.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
/// Interface ID for `WinProcInterface`; this object answers it directly.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;

/// Message ID of the animation tick. Its float delta is carried as the bit pattern of the message's `GetData3` value.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// The three message types handled by the window-proc handler; this constant is the window-init message.
pub const MSG_WIN_INIT: u32 = 0xa2bf_8ad5;
pub const MSG_WIN_PAINT: u32 = 0xa2bf_8ace;
pub const MSG_WIN_SHUTDOWN: u32 = 0xa2bf_8ad6;
/// Tick priority used when adding or removing the tickable object on enable.
pub const ENABLE_TICK_PRIORITY: u32 = 0xc0;
/// Type ID shared by the head models (the low 32 bits of the value).
pub const HEAD_MODEL_TYPE: u32 = 0x5ad0_e817;
/// Group of the head models (same immediate, high half).
pub const HEAD_MODEL_GROUP: u32 = 0xbadb_57f1;
/// Instance offset of the llama heads (`v24 + 256`, `LoadModels`).
pub const LLAMA_INSTANCE_OFFSET: i32 = 256;

/// Maps each mood index to a model-A index.
pub const MOOD_INDEX_TO_MODEL_INDEX_A: [i32; 4] = [0, 1, 2, 3];
/// Maps each mood index to a model-B index.
pub const MOOD_INDEX_TO_MODEL_INDEX_B: [i32; 4] = [4, 5, 6, 7];
/// Lookup table used by `force_mood`. Moods above 5 (unsigned comparison) map to 0.
pub const FORCE_MOOD_TABLE: [i32; 6] = [3, 2, 0, 0, 0, 1];
/// `sin(pi)` as an f32, used by `init`; its negation is stored alongside it.
const SIN_PI: f32 = f32::from_bits(0x33bb_bd2e);
const NEG_SIN_PI: f32 = f32::from_bits(0xb3bb_bd2e);

/// Whether the llama cheat is active (a process-wide flag).
pub static LLAMA_CHEAT_ACTIVE: AtomicBool = AtomicBool::new(false);

/// `SL::spRenderer` as Render3DInterface.
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Fetches the model resource for the given key from the resource manager. Returns `None` when the
/// lookup fails.
fn get_res_model(key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
    let rm = ctx().try_rm()?;
    av_api::sl::rm_get::<dyn ResModelInterface>(&*rm, key)
}

fn head_key(instance: i32) -> PersistResourceKey {
    PersistResourceKey { type_id: HEAD_MODEL_TYPE, group_id: HEAD_MODEL_GROUP, instance_id: instance.cast_unsigned() }
}

type Instance = Rc<dyn ModelInstanceAnimatedInterface>;

/// Everything that changes what a painted head looks like.
#[derive(Clone, Copy, PartialEq, Eq)]
struct HeadLook {
    model: *const (),
    frame: i32,
    area: Rect,
    offset: i32,
    screen_h: u16,
}

/// The screen pixels (x, y, value) the last render of the head wrote, and the look they show.
struct RetainedHead {
    look: HeadLook,
    pixels: Vec<(u32, u32, u32)>,
}

/// Reads the part of `area` that lies on `screen`, as (x, y, value).
fn read_pixels(screen: &dyn BufferInterface, area: Rect) -> Vec<(u32, u32, u32)> {
    let right = area.right.min(screen.width().cast_signed()).max(0).cast_unsigned();
    let bottom = area.bottom.min(screen.height().cast_signed()).max(0).cast_unsigned();
    let left = area.left.max(0).cast_unsigned();
    let top = area.top.max(0).cast_unsigned();
    if !screen.lock(lock_flags::READ) {
        return Vec::new();
    }
    let pixels = (top..bottom).flat_map(|y| (left..right).map(move |x| (x, y, screen.get_pixel(x, y)))).collect();
    screen.unlock(lock_flags::READ);
    pixels
}

pub struct AdvisorUIImageWinProc {
    pub me: Weak<Self>,
    ref_count: Cell<u32>,
    /// Set once Init has run; Shutdown clears it.
    initialized: Cell<bool>,
    /// The enable flag, set by Enable. `ForceMood` passes it to `LoadModels`.
    enabled: Cell<bool>,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<AdvisorUiImageWinProcState>,
    /// Instance A, an animated model instance owned by this proc.
    instance_a: RefCell<Option<Instance>>,
    /// Instance B.
    instance_b: RefCell<Option<Instance>>,
    /// The instance currently on screen.
    current: RefCell<Option<Instance>>,
    /// The window, with an added reference.
    win: RefCell<Option<Rc<dyn WinInterface>>>,
    /// The window's absolute area (left, top, right, bottom), as returned by `GetAreaAbsolute`.
    area: Cell<Rect>,
    /// The camera.
    camera: RefCell<Option<Rc<RefCell<Camera>>>>,
    /// The advisor this head belongs to (an index into the advisor system), set at construction.
    advisor: i32,
    /// A copy of the camera's projection matrix, taken during Init. Nothing in the class reads it.
    projection: Cell<[f32; 16]>,
    /// The number of loops of model A played so far.
    loop_count: Cell<i32>,
    /// The random number generator, seeded with -1.
    random: RefCell<Random>,
    /// Set through `SetOffset`.
    offset: Cell<i32>,
    /// Avenue only: the last rendered head, put back while its look is unchanged (live play).
    retained: RefCell<Option<RetainedHead>>,
}

/// Plain-data members of [`AdvisorUIImageWinProc`].
#[derive(Clone, Debug)]
pub(crate) struct AdvisorUiImageWinProcState {
    /// The mood index used by `ForceMood`.
    pub(crate) mood: i32,
    /// The head animation id of model A.
    pub(crate) model_a: i32,
    /// The head animation id of model B.
    pub(crate) model_b: i32,
    /// The width of the main window, as a u16.
    pub(crate) main_w: u16,
    /// The height of the main window, as a u16.
    pub(crate) main_h: u16,
    /// The current instance's frame at the last tick.
    pub(crate) last_frame: i32,
    /// The number of loops of model A to play before switching to model B, a random value from 1 to
    /// 3.
    pub(crate) loop_target: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AdvisorUiImageWinProcState>();
};

plain_state_accessors!(AdvisorUIImageWinProc, st, {
    /// The mood index used by `ForceMood`.
    mood / put_mood: i32,
    /// The head animation id of model A.
    model_a / put_model_a: i32,
    /// The head animation id of model B.
    model_b / put_model_b: i32,
    /// The width of the main window, as a u16.
    main_w / put_main_w: u16,
    /// The height of the main window, as a u16.
    main_h / put_main_h: u16,
    /// The current instance's frame at the last tick.
    last_frame / put_last_frame: i32,
    /// The number of loops of model A to play before switching to model B, a random value from 1 to
    /// 3.
    loop_target / put_loop_target: i32,
});

impl AdvisorUIImageWinProc {
    /// Creates a head for `advisor` with all state zeroed, stores the advisor index, and constructs the random generator with seed -1.
    pub fn new(advisor: i32) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            initialized: Cell::new(false),
            enabled: Cell::new(false),
            st: RefCell::new(AdvisorUiImageWinProcState {
                mood: 0,
                model_a: 0,
                model_b: 0,
                main_w: 0,
                main_h: 0,
                last_frame: 0,
                loop_target: 0,
            }),
            instance_a: RefCell::new(None),
            instance_b: RefCell::new(None),
            current: RefCell::new(None),
            win: RefCell::new(None),
            area: Cell::new(Rect { left: 0, top: 0, right: 0, bottom: 0 }),
            camera: RefCell::new(None),
            advisor,
            projection: Cell::new([0.0; 16]),
            loop_count: Cell::new(0),
            random: RefCell::new(Random::new((-1i32).cast_unsigned())),
            offset: Cell::new(0),
            retained: RefCell::new(None),
        })
    }

    /// Answers `Object` and `WinProcInterface` with this object, and `MessageTarget2Interface` with its embedded subobject. Adds a reference on success.
    pub fn query_interface(&self, iid: u32) -> bool {
        let ok = iid == IID_IGZUNKNOWN || iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC;
        if ok {
            self.add_ref();
        }
        ok
    }

    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count and returns the new value. Below 2 the object is freed and 0 is returned; here the owning `Rc` does the freeing.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n < 2 {
            return 0;
        }
        self.ref_count.set(n - 1);
        n - 1
    }

    /// Sets the offset value.
    pub fn set_offset(&self, offset: i32) {
        self.offset.set(offset);
    }

    /// Points the current-instance slot at `from`, dropping the previous reference.
    fn set_current(&self, from: &RefCell<Option<Instance>>) {
        let v = from.borrow().clone();
        *self.current.borrow_mut() = v;
    }

    fn current(&self) -> Option<Instance> {
        self.current.borrow().clone()
    }

    /// Initialises the head for the given window.
    pub fn init(&self, win: Option<&Rc<dyn WinInterface>>) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        {
            let mut w = self.win.borrow_mut();
            let same = match (w.as_ref(), win) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                *w = win.cloned();
            }
        }
        // The window's absolute area is read here with no null check on the argument.
        let win = win.expect("cSC4AdvisorUIImageWinProc::Init: null cIGZWin");
        let r = win.get_area_absolute();
        self.area.set(r);
        let main = av_win::services::wm()
            .and_then(|wm| wm.get_main_window())
            .expect("cSC4AdvisorUIImageWinProc::Init: RZ::WM()->GetMainWindow()");
        self.put_main_w(main.get_w().trunc::<u16>());
        self.put_main_h(main.get_h().trunc::<u16>());
        self.init_camera(r);
        true
    }

    /// Creates the camera and initialises it, sets an orthographic projection over the window's area, copies the projection matrix into the head, and turns the camera's local transform half a turn about the vertical axis.
    fn init_camera(&self, r: Rect) {
        let cam = Rc::new(RefCell::new(Camera::new()));
        *self.camera.borrow_mut() = Some(cam.clone());
        let mut c = cam.borrow_mut();
        c.init();
        c.set_ortho(
            0.0,
            r.right.wrapping_sub(r.left).to_f32_lossy(),
            0.0,
            r.bottom.wrapping_sub(r.top).to_f32_lossy(),
            -400.0,
            400.0,
        );
        // The projection matrix is copied transposed: element (i, j) is written to position i*4 + j and read from j*4 + i.
        let m = *c.projection_matrix();
        let mut t = [0.0f32; 16];
        for i in 0..4 {
            for j in 0..4 {
                t[i * 4 + j] = m[j * 4 + i];
            }
        }
        self.projection.set(t);
        // Half a turn about the vertical axis, computed from the x and z columns. The products are order-independent, but the differences keep their order.
        let x = c.local_xform();
        let (r0, r2, r3, r5, r6, r8) = (x.rot[0], x.rot[2], x.rot[3], x.rot[5], x.rot[6], x.rot[8]);
        x.rot[0] = r2 * SIN_PI - r0;
        x.rot[3] = r5 * SIN_PI - r3;
        x.rot[6] = SIN_PI * r8 - r6;
        x.rot[2] = r0 * NEG_SIN_PI - r2;
        x.rot[5] = r3 * NEG_SIN_PI - r5;
        x.rot[8] = r6 * NEG_SIN_PI - r8;
        x.flags |= 4;
        x.counter = x.counter.wrapping_add(1);
    }

    /// Disables the head by calling `Enable(false)`, then releases the camera, window, current instance, B and A, in that order.
    pub fn shutdown(&self, win: Option<&Rc<dyn WinInterface>>) -> bool {
        self.shutdown_with(win, &|on| self.enable(on))
    }

    /// Like `shutdown`, but disables through `enable`, so a derived type's own enable behaviour (such as a situation head's override) is used.
    pub fn shutdown_with(&self, _win: Option<&Rc<dyn WinInterface>>, enable: &dyn Fn(bool)) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        enable(false);
        self.retained.take();
        drop(self.win.borrow_mut().take());
        drop(self.camera.borrow_mut().take());
        drop(self.instance_a.borrow_mut().take());
        drop(self.instance_b.borrow_mut().take());
        drop(self.current.borrow_mut().take());
        true
    }

    /// If the flag is unchanged, does nothing. Otherwise stores the flag and, when the tickable service is available, adds or removes the message target at tick priority 0xc0. Then loads the models for the new state.
    pub fn enable(&self, on: bool) {
        if self.enabled.get() == on {
            return;
        }
        self.enabled.set(on);
        if let Some(atm) = ::av_lib::sl_accessor::atm_typed() {
            {
                let target: Option<framework::message2::TargetRef> =
                    self.me.upgrade().map(|me| me as framework::message2::TargetRef);
                if on {
                    atm.add_tickable_object(target.as_ref(), ENABLE_TICK_PRIORITY);
                } else {
                    atm.remove_tickable_object(target.as_ref(), ENABLE_TICK_PRIORITY);
                }
            }
        }
        self.load_models(on);
    }

    /// Loads or unloads the head models according to `enabled`.
    pub fn load_models(&self, enabled: bool) {
        if !enabled {
            self.retained.take();
            self.put_model_a(0);
            drop(self.instance_a.borrow_mut().take());
            self.put_model_b(0);
            drop(self.instance_b.borrow_mut().take());
            return;
        }
        let Some(system) = ctx().try_city().and_then(|c| c.get_advisor_system()) else { return };
        let Some(advisor) = system.get_advisor(self.advisor) else { return };
        let mood = self.mood().wrap::<usize>();
        let a = advisor.get_head_anim_id(MOOD_INDEX_TO_MODEL_INDEX_A[mood]);
        let b = advisor.get_head_anim_id(MOOD_INDEX_TO_MODEL_INDEX_B[mood]);
        if self.model_a() == a {
            return;
        }
        self.retained.take();
        self.put_model_a(a);
        drop(self.instance_a.borrow_mut().take());
        self.put_model_b(b);
        drop(self.instance_b.borrow_mut().take());
        let llama = LLAMA_CHEAT_ACTIVE.load(Ordering::Relaxed);
        // l56: the ResModelInterface out parameter, released before each GetResource (AsPPVoid).
        let load = |res: &Option<Rc<dyn ResModelInterface>>, slot: &RefCell<Option<Instance>>| {
            let Some(m) = res else { return };
            let mut out = None;
            let ok = m.get_model_instance_animated(0, &mut out);
            *slot.borrow_mut() = out;
            if ok && let Some(i) = slot.borrow().as_ref() {
                i.set_self_illuminated(true);
            }
        };
        let mut res: Option<Rc<dyn ResModelInterface>> = None;
        let mut plain_a = !llama;
        if llama {
            res = get_res_model(&head_key(a.wrapping_add(LLAMA_INSTANCE_OFFSET)));
            if res.is_some() {
                load(&res, &self.instance_a);
            } else {
                plain_a = true;
            }
        }
        if plain_a {
            drop(res.take());
            res = get_res_model(&head_key(a));
            load(&res, &self.instance_a);
        }
        let mut plain_b = !llama;
        if llama {
            drop(res.take());
            res = get_res_model(&head_key(b.wrapping_add(LLAMA_INSTANCE_OFFSET)));
            if res.is_some() {
                load(&res, &self.instance_b);
            } else {
                plain_b = true;
            }
        }
        if plain_b {
            drop(res.take());
            res = get_res_model(&head_key(b));
            load(&res, &self.instance_b);
        }
        self.set_current(&self.instance_a);
        if let Some(c) = self.current() {
            c.set_frame(0);
        }
        drop(res);
    }

    /// When the current model wraps to frame 0, plays model A a random 1 to 3 times, then model B once.
    pub fn do_animation_tick(&self, dt: f32) {
        let Some(cur) = self.current() else { return };
        cur.do_auto_frame_update(dt);
        let wrapped = self.current().is_some_and(|c| c.get_frame() == 0);
        if wrapped && self.last_frame() != 0 {
            let old = self.loop_count.get();
            let n = old.wrapping_add(1);
            self.loop_count.set(n);
            if old == 0 {
                self.set_current(&self.instance_a);
                if let Some(c) = self.current() {
                    c.set_frame(0);
                }
                let r = self.random.borrow_mut().random_sint32_range_uniform(1, 3);
                self.put_loop_target(r);
            } else if n == self.loop_target() {
                self.loop_count.set(0);
                self.set_current(&self.instance_b);
                let Some(c) = self.current() else { return };
                c.set_frame(0);
            }
        }
        let Some(c) = self.current() else { return };
        self.put_last_frame(c.get_frame());
    }

    /// Positions the head at (x, y, z) and sets its scale. A scale flag is set when the scale is not 1.
    pub fn place_head(&self, x: f32, y: f32, z: f32, scale: f32) {
        let Some(cur) = self.current() else { return };
        cur.set_position(&Vector3 { x, y, z });
        let mut t = Transform {
            generation: 0,
            flags: 0,
            rot: Matrix3 {
                rows: [
                    Vector3 { x: 1.0, y: 0.0, z: 0.0 },
                    Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                    Vector3 { x: 0.0, y: 0.0, z: 1.0 },
                ],
            },
            trans_scale: [0.0, 0.0, 0.0, 1.0],
        };
        cur.get_transform(&mut t);
        t.trans_scale[3] = scale;
        t.flags = if scale == 1.0 { t.flags & 0xfd } else { t.flags | 2 };
        t.generation = t.generation.wrapping_add(1);
        if let Some(c) = self.current() {
            c.set_transform(&t);
        }
    }

    /// Sets the mood by forwarding to `force_mood`.
    pub fn set_mood(&self, mood: i32) {
        self.force_mood(mood);
    }

    /// Maps the mood through the lookup table. If the mood changed, reloads the models for the current enabled state.
    pub fn force_mood(&self, mood: i32) {
        let v = if (mood.cast_unsigned()) <= 5 { FORCE_MOOD_TABLE[mood.wrap::<usize>()] } else { 0 };
        if self.mood() == v {
            return;
        }
        self.put_mood(v);
        self.loop_count.set(0);
        self.load_models(self.enabled.get());
    }

    /// Paints the head into the window.
    pub fn do_paint(&self) {
        // Port: the head over the GUI the window painted (av_win::draw_support::compose_window_3d;
        // the original shares one back buffer between the GUI and the driver).
        self.paint_retained(|| self.paint(true, av_win::draw_support::compose_window_3d));
    }

    /// Draws the head into `area` (screen coordinates, logical pixels, on a screen `screen_h` high) the way its
    /// window paints it, for a host that shows the head in a surface of its own: no window is needed and nothing
    /// is composed over the GUI. The camera is made again whenever the area's size changes.
    ///
    /// The depth buffer in the area is the host's to prepare: the head lands only where it is nearer than what
    /// the buffer holds, so the host clears it far where the head may show and near where it must not.
    pub fn draw_in(&self, area: Rect, screen_h: i32) {
        let old = self.area.replace(area);
        let size = |r: Rect| (r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
        if self.camera.borrow().is_none() || size(old) != size(area) {
            self.init_camera(area);
        }
        self.put_main_h(screen_h.clamp(0, i32::from(u16::MAX)).trunc::<u16>());
        self.paint(false, |_| {});
    }

    /// Avenue only: runs `render`, which draws the head onto the screen, only when the head looks
    /// different from the last time; otherwise puts the pixels that render wrote back.
    ///
    /// The window must keep painting on every UI frame, because the dialog under it repaints its
    /// background over the head each time. What is skipped is the 3D draw and the read back of the
    /// driver's pixels. The deterministic kernel always renders.
    fn paint_retained(&self, render: impl FnOnce()) {
        let screen = av_win::services::gs().and_then(|g| g.active_draw_buffer());
        let (false, Some(screen), Some(model)) = (framework::clock::deterministic(), screen, self.current()) else {
            render();
            return;
        };
        let look = HeadLook {
            model: Rc::as_ptr(&model).cast::<()>(),
            frame: model.get_frame(),
            area: self.area.get(),
            offset: self.offset.get(),
            screen_h: self.main_h(),
        };
        if let Some(head) = self.retained.borrow().as_ref().filter(|h| h.look == look)
            && screen.lock(graphic::buffer::LOCK_WRITE)
        {
            head.pixels.iter().for_each(|&(x, y, value)| screen.set_pixel(x, y, value));
            screen.unlock(graphic::buffer::LOCK_WRITE);
            return;
        }
        let before = read_pixels(&*screen, look.area);
        render();
        let mut pixels = read_pixels(&*screen, look.area);
        let mut old = before.iter();
        pixels.retain(|now| old.next() != Some(now));
        // Nothing written (no renderer yet): render again next time.
        *self.retained.borrow_mut() = (!pixels.is_empty()).then_some(RetainedHead { look, pixels });
    }

    /// Places the head in the stored area and draws it there through the renderer (over a cleared depth buffer
    /// when `clear_depth`), then hands `drawn` the rectangle drawn (screen coordinates) while the head's viewport
    /// and camera are still set.
    fn paint(&self, clear_depth: bool, drawn: impl FnOnce(Rect)) {
        let r = self.area.get();
        let offset = self.offset.get();
        let x = (r.left.wrapping_sub(r.right) / 2).to_f32_lossy();
        let y = (0i32.wrapping_sub(offset)).to_f32_lossy();
        let scale = (f64::from(r.bottom.wrapping_sub(r.top)) * 0.85).to_f32_lossy();
        self.place_head(x, y, 0.0, scale);
        let Some(cam) = self.camera.borrow().clone() else { return };
        let Some(renderer) = sl_renderer() else { return };
        let Some(cur) = self.current() else { return };
        let gd = ctx().g_driver();
        let dc = renderer.get_draw_context().expect("cSC4AdvisorUIImageWinProc::DoPaint: GetDrawContext");
        // Saves the draw context's current camera so it can be restored after painting.
        let old_camera = dc.camera.borrow().clone();
        renderer.borrow_render_system();
        let w = r.right.wrapping_sub(r.left).wrapping_sub(offset);
        let h = r.bottom.wrapping_sub(r.top);
        gd.set_viewport(
            r.left.cast_unsigned(),
            i32::from(self.main_h()).wrapping_sub(r.bottom).cast_unsigned(),
            w.cast_unsigned(),
            h.cast_unsigned(),
        );
        cam.borrow_mut().set_viewport(w.to_f32_lossy(), h.to_f32_lossy());
        if clear_depth {
            gd.depth_mask(true);
            gd.clear_depth(1.0);
            gd.clear(0x1000);
        }
        dc.set_default_render_state_unilaterally();
        dc.set_camera(Some(cam.clone()));
        dc.set_depth_offset(0);
        cur.draw(&dc, false);
        drawn(Rect { left: r.left, top: r.top, right: r.left.wrapping_add(w), bottom: r.bottom });
        dc.set_camera(old_camera);
        gd.set_viewport_full();
        renderer.return_render_system();
    }

    /// Handles the animation tick by passing the delta, which arrives as the bit pattern of the message's `GetData3` value, to `do_animation_tick`.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        framework::match_msg!(msg {
            msg::AnimationTick(_) => {}
            _ => return true,
        });
        let dt = f32::from_bits(msg.get_data(3).trunc::<u32>());
        self.do_animation_tick(dt);
        true
    }
}

impl Drop for AdvisorUIImageWinProc {
    /// Releases the camera, window, current instance, B and A, in that order.
    fn drop(&mut self) {
        drop(self.camera.get_mut().take());
        drop(self.win.get_mut().take());
        drop(self.current.get_mut().take());
        drop(self.instance_b.get_mut().take());
        drop(self.instance_a.get_mut().take());
    }
}

impl AdvisorUIImageWinProc {
    /// The body of the window-proc handler, with the paint and enable steps taken as parameters so a derived head can supply its own.
    pub fn do_win_proc_message_with(
        &self,
        win: &dyn WinInterface,
        msg: &Message,
        do_paint: &dyn Fn(),
        enable: &dyn Fn(bool),
    ) -> bool {
        match msg.msg_type {
            MSG_WIN_INIT => {
                let w = av_win::win::from_handle(win.win().handle());
                self.init(w.as_ref());
                true
            }
            MSG_WIN_PAINT => {
                let own = self.win.borrow().clone().expect("cSC4AdvisorUIImageWinProc +0x40");
                self.area.set(own.get_area_absolute());
                do_paint();
                win.invalidate_self_and_parents();
                true
            }
            MSG_WIN_SHUTDOWN => {
                self.shutdown_with(None, enable);
                true
            }
            _ => false,
        }
    }
}

impl WinProcInterface for AdvisorUIImageWinProc {
    /// Interface query without adding a reference.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZUNKNOWN || iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC
    }
    /// Handles window-proc messages. On window init, initialises the head with the window. On the message that copies the window's area, stores the window's absolute area in the head, paints, and invalidates the window and its parents. On shutdown, shuts the head down. Handled messages return true, others false. The window is used without a null check.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        self.do_win_proc_message_with(win, msg, &|| self.do_paint(), &|on| self.enable(on))
    }
}

impl MessageTarget2Interface for AdvisorUIImageWinProc {
    /// Non-virtual entry point that delegates to `do_message`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorUIImageWinProc::do_message(self, msg)
    }
}

impl AdvisorUIImageWinProcInterface for AdvisorUIImageWinProc {
    fn init(&self, win: Option<&Rc<dyn WinInterface>>) -> bool {
        AdvisorUIImageWinProc::init(self, win)
    }
    fn do_paint(&self) {
        AdvisorUIImageWinProc::do_paint(self);
    }
    fn enabled(&self) -> bool {
        self.enabled.get()
    }
    fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
    }
    fn load_models(&self, on: bool) {
        AdvisorUIImageWinProc::load_models(self, on);
    }
    fn do_animation_tick(&self, dt: f32) {
        AdvisorUIImageWinProc::do_animation_tick(self, dt);
    }
    fn force_mood(&self, mood: i32) {
        AdvisorUIImageWinProc::force_mood(self, mood);
    }
    fn has_current_instance(&self) -> bool {
        self.current.borrow().is_some()
    }
    fn do_win_proc_message_with(
        &self,
        win: &dyn WinInterface,
        msg: &Message,
        do_paint: &dyn Fn(),
        enable: &dyn Fn(bool),
    ) -> bool {
        AdvisorUIImageWinProc::do_win_proc_message_with(self, win, msg, do_paint, enable)
    }
}

/// AdvisorUIImageWinProc's constructor for the lower crates (`ctx().advisor_ui_image_win_proc_statics()`,
/// stored by the avenue at boot).
pub struct AdvisorUIImageWinProcStatics;

impl av_iface::advisors_api::AdvisorUIImageWinProcStaticsInterface for AdvisorUIImageWinProcStatics {
    /// Constructs the advisor UI image window procedure for the given advisor index.
    fn new(&self, advisor: i32) -> Rc<dyn AdvisorUIImageWinProcInterface> {
        AdvisorUIImageWinProc::new(advisor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_iface::*;
    use av_win::draw::BufferInterface;

    const BACKGROUND: u32 = 0x0020_3040;

    /// A head model that only knows its current frame.
    #[derive(Default)]
    struct Model {
        frame: Cell<i32>,
        /// What the next animation updates move the frame to.
        next: Cell<i32>,
    }
    impl Object for Model {}
    impl FakeModelInstanceInterface for Model {}
    impl FakeModelInstanceAnimatedInterface for Model {
        fn get_frame(&self) -> i32 {
            self.frame.get()
        }
        fn do_auto_frame_update(&self, _dt: f32) -> i32 {
            self.frame.set(self.next.get());
            self.frame.get()
        }
    }

    struct Scene {
        head: Rc<AdvisorUIImageWinProc>,
        model: Rc<Model>,
        screen: Rc<dyn BufferInterface>,
        renders: Cell<u32>,
    }

    impl Scene {
        fn new() -> Self {
            let (_wm, gs) = av_win::testing::setup(40, 30);
            let head = AdvisorUIImageWinProc::new(0);
            head.area.set(Rect { left: 10, top: 5, right: 20, bottom: 15 });
            let model = Rc::new(Model::default());
            *head.current.borrow_mut() = Some(model.clone() as Instance);
            Scene { head, model, screen: gs.screen.clone(), renders: Cell::new(0) }
        }

        /// One UI frame as the dialog plots it: its background is painted over the whole screen,
        /// then the head. The render writes a colour that depends on the model's frame to one pixel.
        fn plot(&self) {
            for y in 0..30 {
                for x in 0..40 {
                    self.screen.set_pixel(x, y, BACKGROUND);
                }
            }
            self.head.paint_retained(|| {
                self.renders.set(self.renders.get() + 1);
                self.screen.set_pixel(12, 7, 0x0000_ff00 + self.model.frame.get().cast_unsigned());
            });
        }

        fn head_pixel(&self) -> u32 {
            self.screen.get_pixel(12, 7)
        }
    }

    /// In live play, animation ticks that stay on the same frame render nothing, yet the head is
    /// still on screen after the dialog has painted over it; a new frame renders at once.
    #[test]
    fn unchanged_animation_ticks_reuse_the_head_and_a_new_frame_renders() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let scene = Scene::new();
        scene.plot();
        for _ in 0..10 {
            scene.head.do_animation_tick(1.0);
            scene.plot();
            assert_eq!(scene.head_pixel(), 0x0000_ff00);
            assert_eq!(scene.screen.get_pixel(13, 7), BACKGROUND, "only the head's pixels are put back");
        }
        assert_eq!(scene.renders.get(), 1);

        scene.model.next.set(1);
        scene.head.do_animation_tick(1.0);
        scene.plot();
        assert_eq!(scene.renders.get(), 2);
        assert_eq!(scene.head_pixel(), 0x0000_ff01);
    }

    /// Another model (even on the same frame), a moved window, a new offset and a reload of the
    /// models each render again.
    #[test]
    fn a_changed_head_renders_again() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let scene = Scene::new();
        scene.plot();
        *scene.head.current.borrow_mut() = Some(Rc::new(Model::default()) as Instance);
        scene.plot();
        assert_eq!(scene.renders.get(), 2, "other model");
        scene.head.area.set(Rect { left: 11, top: 5, right: 21, bottom: 15 });
        scene.plot();
        assert_eq!(scene.renders.get(), 3, "moved");
        scene.head.set_offset(2);
        scene.plot();
        assert_eq!(scene.renders.get(), 4, "offset");
        scene.head.load_models(false);
        scene.plot();
        assert_eq!(scene.renders.get(), 5, "models reloaded");
    }

    /// The deterministic kernel renders the head on every paint.
    #[test]
    fn deterministic_paint_always_renders() {
        let _mode = framework::clock::deterministic_on_this_thread(true);
        let scene = Scene::new();
        scene.plot();
        scene.plot();
        assert_eq!(scene.renders.get(), 2);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the advisor image proc can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<AdvisorUiImageWinProcState>();
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let (_wm, _gs) = av_win::testing::setup(40, 30);
        let p = AdvisorUIImageWinProc::new(0);
        assert_eq!((p.mood(), p.model_a(), p.model_b()), (0, 0, 0));
        p.put_mood(2);
        p.put_mood(p.mood() + 1);
        assert_eq!(p.mood(), 3);
    }
}
