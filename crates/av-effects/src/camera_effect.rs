//! Camera description and effect. The description carries flags (1 zoom, 2 rotation, 4 move to the
//! effect's position, 8 follow), a zoom, a rotation and a follow radius. The effect drives the city's
//! camera control.
//! Unlike the original game, memory is owned by `Rc`. The reference counter is kept and mirrors the
//! add-ref and release calls (as in `sound_effect.rs`). The effect holds its description by `Rc` and
//! also bumps the description's counter.
//! Unlike the original game, the renderer's camera control is reached through its av_api face, and the
//! zoom is its `get_zoom`.
//! Unlike the original game, the render property at index 37 (`BoolValue(37)`) is read through the
//! property slot rather than inlined.
//! Unlike the original game, the message-target part is the `Rc<Self>` itself.

use av_api::msg::{self, MessageId};
use av_api::prelude::ctx;
use av_iface::*;
use framework::cast::*;
use framework::match_msg;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use std::cell::Cell;
use std::rc::{Rc, Weak};

/// The message the follow mode listens to. `DoMessage` matches it by its id.
pub const MSG_CAMERA_FOLLOW: u32 = <msg::PostViewRotate as MessageId>::ID;
/// This IID returns the effect's message-target handle, which is the effect itself.
pub const IID_CAMERA_EFFECT: u32 = 0x4522_94aa;
/// Object is also served by the effect's message-target handle.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// The render property `BoolValue(37)` that enables zoom and rotation.
pub const RENDER_PROP_CAMERA_EFFECTS: u32 = 37;

/// Fetches the camera control from the renderer. Neither pointer is tested for null.
fn renderer_camera_control() -> Rc<CameraControlImpl> {
    let r = ctx().try_renderer().expect("SL::spRenderer is null (the original crashes)");
    r.get_camera_control().expect("GetCameraControl returned null (the original crashes)")
}

/// `SL::spMS2` as stored in the av_iface (`dyn Any`), as in `visual_effect.rs`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderProperties && BoolValue(37)`.
fn camera_effects_enabled() -> bool {
    ctx().try_render_properties().is_some_and(|rp| rp.bool_value(RENDER_PROP_CAMERA_EFFECTS))
}

/// `AddRef`: increments the count.
pub(crate) fn ref_add(c: &Cell<u32>) -> u32 {
    let n = c.get().wrapping_add(1);
    c.set(n);
    n
}

/// `Release`: a count of at least 2 is decremented. At 1 or below the object would delete itself and return 0, which `Rc` handles here.
pub(crate) fn ref_release(c: &Cell<u32>) -> u32 {
    let n = c.get();
    if n >= 2 {
        c.set(n - 1);
        return n - 1;
    }
    0
}

pub struct CameraDescription {
    /// Self handle: Instantiate (`&self`) hands the description to the new effect.
    me: Weak<CameraDescription>,
    /// The reference counter.
    pub ref_count: Cell<u32>,
    /// The field is 8 bytes wide; reading stores a zero-extended u32. Flags: 1 zoom, 2 rotation, 4
    /// move, 8 follow.
    pub flags: Cell<u64>,
    /// One byte, read as the camera's magnification.
    pub zoom: Cell<u8>,
    /// One byte, read as the camera's turn.
    pub rotation: Cell<u8>,
    /// A float: the radius used when following.
    pub follow_radius: Cell<f32>,
}

impl CameraDescription {
    /// Count starts at 0. Flags start at 0 (8 bytes), zoom and rotation at 0 (a word), and the follow radius at 0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| CameraDescription {
            me: me.clone(),
            ref_count: Cell::new(0),
            flags: Cell::new(0),
            zoom: Cell::new(0),
            rotation: Cell::new(0),
            follow_radius: Cell::new(0.0),
        })
    }
}

/// Drop only tears down the reference counter. No other resources are released.
impl Drop for CameraDescription {
    fn drop(&mut self) {}
}

impl ComponentDescription for CameraDescription {
    /// The type id is 8.
    fn type_(&self) -> i32 {
        0x8
    }

    /// Creates a new effect (56 bytes) that holds this description.
    fn instantiate(&self) -> Option<Rc<dyn ComponentEffect>> {
        let me = self.me.upgrade()?;
        Some(CameraEffect::new(Some(&me)))
    }

    /// Skips a leading u16, then reads a u32 into flags (zero-extended), a u8 zoom, a u8 rotation and an f32 radius. Returns whatever the last read produced, which is the float radius read.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        istream.get_uint16(&mut version);
        let mut flags: u32 = 0;
        istream.get_uint32(&mut flags);
        self.flags.set(u64::from(flags));
        let mut z = self.zoom.get();
        istream.get_uint8(&mut z);
        self.zoom.set(z);
        let mut r = self.rotation.get();
        istream.get_uint8(&mut r);
        self.rotation.set(r);
        let mut f = self.follow_radius.get();
        let ok = istream.get_float32(&mut f);
        self.follow_radius.set(f);
        ok
    }

    /// Writes 0 as a u16, then flags as a u32, zoom as a u8, rotation as a u8, and finally the radius as an f32, returning that write's result.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(0);
        ostream.set_uint32(self.flags.get().trunc::<u32>());
        ostream.set_uint8(self.zoom.get());
        ostream.set_uint8(self.rotation.get());
        ostream.set_float32(self.follow_radius.get())
    }

    /// `AddRef`: increments the description's counter.
    fn add_ref(&self) -> u32 {
        ref_add(&self.ref_count)
    }

    /// `Release`: decrements the description's counter.
    fn release(&self) -> u32 {
        ref_release(&self.ref_count)
    }
}

pub struct CameraEffect {
    /// Self handle: the effect is its own MessageTarget2Interface (`&self` `as_target`).
    me: Weak<CameraEffect>,
    /// The reference counter.
    pub ref_count: Cell<u32>,
    /// The description. It gains a reference when the effect is created and gives it back when the
    /// effect is dropped.
    pub desc: Option<Rc<CameraDescription>>,
    /// A 3D vector: the position from `SetTransforms`.
    pub pos: Cell<Vector3>,
    pub started: Cell<bool>,
    /// Set while this effect moves the camera itself. `DoMessage` ignores the message then.
    pub self_moving: Cell<bool>,
    /// True while the camera is following. `ApplyEffect` moves the camera.
    pub following: Cell<bool>,
    /// Set when the effect is registered for [`MSG_CAMERA_FOLLOW`].
    pub follow_registered: Cell<bool>,
}

impl CameraEffect {
    /// Count starts at 0. Holds the description (`AddRef`'d when present). The remaining 16 bytes are zeroed.
    pub fn new(desc: Option<&Rc<CameraDescription>>) -> Rc<Self> {
        if let Some(d) = desc {
            d.add_ref();
        }
        Rc::new_cyclic(|me| CameraEffect {
            me: me.clone(),
            ref_count: Cell::new(0),
            desc: desc.cloned(),
            pos: Cell::new(Vector3 { x: 0.0, y: 0.0, z: 0.0 }),
            started: Cell::new(false),
            self_moving: Cell::new(false),
            following: Cell::new(false),
            follow_registered: Cell::new(false),
        })
    }

    fn desc(&self) -> &CameraDescription {
        self.desc.as_deref().expect("cSC4CameraEffect: null description (null dereference in the original)")
    }

    /// This effect viewed as a message target.
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4CameraEffect outside its Rc") as TargetRef
    }
}

/// Drop releases the description when present, then tears down the counter.
impl Drop for CameraEffect {
    fn drop(&mut self) {
        if let Some(d) = &self.desc {
            d.release();
        }
    }
}

impl MessageTarget2Interface for CameraEffect {
    /// Handles only the follow message. Any other message returns false. Unless the effect is moving the camera itself, following stops. Returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::PostViewRotate(_) => {}
            _ => return false,
        });
        if self.self_moving.get() {
            return true;
        }
        self.following.set(false);
        true
    }
}

impl ComponentEffect for CameraEffect {
    /// Does nothing if already started. Otherwise fetches the camera control and applies the description:
    /// - Flag 1 with the render property set: sets zoom to the description's zoom when its zoom minus 1 exceeds the current zoom (compared as floats).
    /// - Flag 2 with the render property set: sets rotation to the description's rotation.
    /// - Flag 4: sets the view target to the effect's position, with the moving-camera flag set for the duration.
    ///   Flag 8 or a radius above 0 registers the follow notification on the message service (no null check), marks it registered, and records the follow flag. Otherwise both are cleared. Marks the effect started.
    fn start(&self, _transition: VisualEffectTransitionType) {
        if self.started.get() {
            return;
        }
        let cc = renderer_camera_control();
        let d = self.desc();
        let mut flags = d.flags.get();
        if flags & 1 != 0 && camera_effects_enabled() {
            // Current zoom, converted to f32 for comparison.
            let cur = cc.get_zoom().to_f32_lossy();
            let want = (i32::from(d.zoom.get()) - 1).to_f32_lossy();
            if want > cur {
                cc.set_zoom(i32::from(d.zoom.get()).to_f32_lossy());
                flags = d.flags.get();
            }
        }
        if flags & 2 != 0 && camera_effects_enabled() {
            cc.set_rotation(i32::from(d.rotation.get()));
            flags = d.flags.get();
        }
        if flags & 4 != 0 {
            self.self_moving.set(true);
            cc.set_view_target_position(&self.pos.get());
            self.self_moving.set(false);
            flags = d.flags.get();
        }
        if flags & 8 != 0 || d.follow_radius.get() > 0.0 {
            let ms2 = sl_ms2().expect("cSC4CameraEffect::Start: SL::spMS2 is null (null dereference in the original)");
            ms2.subscribe::<msg::PostViewRotate>(&self.target());
            self.follow_registered.set(true);
            self.following.set((d.flags.get().trunc::<u8>() >> 3) & 1 != 0);
        } else {
            self.following.set(false);
            self.follow_registered.set(false);
        }
        self.started.set(true);
    }

    /// `Stop`: when started, clears the started flag. When registered for follow, removes the follow notification and clears the registered flag.
    fn stop(&self, _transition: VisualEffectTransitionType) {
        if !self.started.get() {
            return;
        }
        self.started.set(false);
        if !self.follow_registered.get() {
            return;
        }
        let ms2 = sl_ms2().expect("cSC4CameraEffect::Stop: SL::spMS2 is null (null dereference in the original)");
        ms2.unsubscribe::<msg::PostViewRotate>(&self.target());
        self.follow_registered.set(false);
    }

    /// Whether the effect is started.
    fn is_started(&self) -> bool {
        self.started.get()
    }

    /// Copies the second transform with its field 0 zeroed, multiplies in the first, and keeps this effect's translation.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        let mut l80 =
            Transform { generation: 0, flags: effect.flags, rot: effect.rot, trans_scale: effect.trans_scale };
        l80.mul_assign(source);
        self.pos.set(Vector3 { x: l80.trans_scale[0], y: l80.trans_scale[1], z: l80.trans_scale[2] });
    }

    /// When following, sets the moving-camera flag, sets the camera's view target to the effect's position, then clears the flag.
    fn apply_effect(&self, _seconds: f32) {
        if !self.following.get() {
            return;
        }
        self.self_moving.set(true);
        let cc = renderer_camera_control();
        cc.set_view_target_position(&self.pos.get());
        self.self_moving.set(false);
    }

    /// Only parameter type 14 is handled. Otherwise returns false. When the radius is above 0: takes point p from values[0..3] and direction dir from values[3..6], computes d = p - pos and t = d·dir, then the perpendicular distance from pos to the line (the square root of the squared residual of d - t·dir). If that distance is below the radius, sets the follow flag. Returns true.
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        if param_type.0 != 14 {
            return false;
        }
        let radius = self.desc().follow_radius.get();
        if radius > 0.0 {
            let pos = self.pos.get();
            let dy = values[1] - pos.y;
            let dz = values[2] - pos.z;
            let dx = values[0] - pos.x;
            let dot = (dy * values[4] + dx * values[3]) + dz * values[5];
            let proj_y = values[4] * dot;
            let n = -dot;
            let perp_x = n * values[3] + dx;
            let perp_z = n * values[5] + dz;
            let perp_y = dy - proj_y;
            let sum = (perp_x * perp_x + perp_y * perp_y) + perp_z * perp_z;
            if radius > sum.sqrt() {
                self.following.set(true);
            }
        }
        true
    }

    /// Void parameters are not supported. Always returns false.
    fn set_void_params(&self, _param: VisualEffectParamType, _values: &[*mut std::ffi::c_void]) -> bool {
        false
    }

    /// `AddRef`: increments the effect's own counter.
    fn add_ref(&self) -> u32 {
        ref_add(&self.ref_count)
    }

    /// `Release`: decrements the effect's own counter.
    fn release(&self) -> u32 {
        ref_release(&self.ref_count)
    }
}
