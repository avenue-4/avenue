//! These constants mirror the header constants (zero, one, the colour and ARGB8 colour values, and the percentages) and are built as `const`s by the same constructors.
//! Float values are the exact bit patterns of the reference data.

use av_iface::types::{ColorARGB8, Percentage, Vector3};
use av_scene3d::utilities::{SCENE_K_ONE, SCENE_K_ZERO};

/// `mulss` behaves as x86 does: a NaN operand comes back quieted (the first one wins), and an
/// invalid product (inf * 0) is the x86 default NaN 0xffc00000. Unlike arm64, which gives
/// 0x7fc00000 there, this matches x86 for the case `inf * -0` in
/// `tests::mul_vector3_gives_the_x86_bits`.
pub const fn mulss(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        f32::from_bits(a.to_bits() | 0x0040_0000)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | 0x0040_0000)
    } else {
        let r = a * b;
        if r.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
    }
}

/// Scales each component of a vector by a float: `Vector3(v.x * f, v.y * f, v.z * f)`, computed in f32.
pub const fn mul_vector3(v: &Vector3, f: f32) -> Vector3 {
    Vector3::new(mulss(v.x, f), mulss(v.y, f), mulss(v.z, f))
}

/// Zero, built from the block tag `+0.0`.
pub const K_ZERO: f32 = SCENE_K_ZERO;
/// One, built from the block tag with the float value 1.0.
pub const K_ONE: f32 = SCENE_K_ONE;
/// Colour-to-luminance weights: (0.299, 0.587, 0.114).
pub const K_COLOR_TO_LUMINANCE: Vector3 =
    Vector3::new(f32::from_bits(0x3e99_1687), f32::from_bits(0x3f16_45a2), f32::from_bits(0x3de9_78d5));
/// Black, (0, 0, 0).
pub const K_COLOR_BLACK: Vector3 = Vector3::new(0.0, 0.0, 0.0);
/// White, (1, 1, 1).
pub const K_COLOR_WHITE: Vector3 = Vector3::new(1.0, 1.0, 1.0);
/// Gray: white scaled by 0.5.
pub const K_COLOR_GRAY: Vector3 = mul_vector3(&K_COLOR_WHITE, 0.5);
/// Gray at 5%: white scaled by 0.05.
pub const K_COLOR_GRAY05: Vector3 = mul_vector3(&K_COLOR_WHITE, f32::from_bits(0x3d4c_cccd));
/// Gray at 10%: white scaled by 0.1.
pub const K_COLOR_GRAY10: Vector3 = mul_vector3(&K_COLOR_WHITE, f32::from_bits(0x3dcc_cccd));
/// Gray at 25%: white scaled by 0.25.
pub const K_COLOR_GRAY25: Vector3 = mul_vector3(&K_COLOR_WHITE, 0.25);
/// Gray at 50%: white scaled by 0.5.
pub const K_COLOR_GRAY50: Vector3 = mul_vector3(&K_COLOR_WHITE, 0.5);
/// Gray at 75%: white scaled by 0.75.
pub const K_COLOR_GRAY75: Vector3 = mul_vector3(&K_COLOR_WHITE, 0.75);
/// Gray at 90%: white scaled by 0.9.
pub const K_COLOR_GRAY90: Vector3 = mul_vector3(&K_COLOR_WHITE, f32::from_bits(0x3f66_6666));
/// Gray at 95%: white scaled by 0.95.
pub const K_COLOR_GRAY95: Vector3 = mul_vector3(&K_COLOR_WHITE, f32::from_bits(0x3f73_3333));
/// Red, (1, 0, 0).
pub const K_COLOR_RED: Vector3 = Vector3::new(1.0, 0.0, 0.0);
/// Orange, (1, 0.5, 0).
pub const K_COLOR_ORANGE: Vector3 = Vector3::new(1.0, 0.5, 0.0);
/// Yellow, (1, 1, 0).
pub const K_COLOR_YELLOW: Vector3 = Vector3::new(1.0, 1.0, 0.0);
/// Green, (0, 1, 0).
pub const K_COLOR_GREEN: Vector3 = Vector3::new(0.0, 1.0, 0.0);
/// Cyan, (0, 1, 1).
pub const K_COLOR_CYAN: Vector3 = Vector3::new(0.0, 1.0, 1.0);
/// Blue, (0, 0, 1).
pub const K_COLOR_BLUE: Vector3 = Vector3::new(0.0, 0.0, 1.0);
/// Purple, (1, 0, 1).
pub const K_COLOR_PURPLE: Vector3 = Vector3::new(1.0, 0.0, 1.0);
/// Opaque black in ARGB8, (0, 0, 0, 0xff).
pub const K_COLOR_ARGB8_BLACK: ColorARGB8 = ColorARGB8::new(0, 0, 0, 0xff);
/// Opaque white in ARGB8, (0xff, 0xff, 0xff, 0xff).
pub const K_COLOR_ARGB8_WHITE: ColorARGB8 = ColorARGB8::new(0xff, 0xff, 0xff, 0xff);
/// Opaque gray in ARGB8, (0x7f, 0x7f, 0x7f, 0xff).
pub const K_COLOR_ARGB8_GRAY: ColorARGB8 = ColorARGB8::new(0x7f, 0x7f, 0x7f, 0xff);
/// Opaque red in ARGB8, (0xff, 0, 0, 0xff).
pub const K_COLOR_ARGB8_RED: ColorARGB8 = ColorARGB8::new(0xff, 0, 0, 0xff);
/// Opaque orange in ARGB8, (0xff, 0x7f, 0, 0xff).
pub const K_COLOR_ARGB8_ORANGE: ColorARGB8 = ColorARGB8::new(0xff, 0x7f, 0, 0xff);
/// Opaque yellow in ARGB8, (0xff, 0xff, 0, 0xff).
pub const K_COLOR_ARGB8_YELLOW: ColorARGB8 = ColorARGB8::new(0xff, 0xff, 0, 0xff);
/// Opaque green in ARGB8, (0, 0xff, 0, 0xff).
pub const K_COLOR_ARGB8_GREEN: ColorARGB8 = ColorARGB8::new(0, 0xff, 0, 0xff);
/// Opaque cyan in ARGB8, (0, 0xff, 0xff, 0xff).
pub const K_COLOR_ARGB8_CYAN: ColorARGB8 = ColorARGB8::new(0, 0xff, 0xff, 0xff);
/// Opaque blue in ARGB8, (0, 0, 0xff, 0xff).
pub const K_COLOR_ARGB8_BLUE: ColorARGB8 = ColorARGB8::new(0, 0, 0xff, 0xff);
/// Opaque purple in ARGB8, (0xff, 0, 0xff, 0xff).
pub const K_COLOR_ARGB8_PURPLE: ColorARGB8 = ColorARGB8::new(0xff, 0, 0xff, 0xff);
/// Zero percent.
pub const K_PERCENTAGE_ZERO: Percentage = Percentage(0.0);
/// One hundred percent.
pub const K_PERCENTAGE_ONE_HUNDRED: Percentage = Percentage(1.0);

/// The constants this module initializes, listed in memory order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenerTuConstants {
    pub k_zero: f32,
    pub k_one: f32,
    /// Colour-to-luminance weights, black, white, the gray shades (05 to 95), and the named colours red through purple; each is three f32 (12 bytes).
    pub colors: [Vector3; 18],
    /// kColorARGB8 Black, White, Gray, Red, Orange, Yellow, Green, Cyan, Blue, Purple.
    pub argb8: [ColorARGB8; 10],
    pub percentage_zero: Percentage,
    pub percentage_one_hundred: Percentage,
}

/// Gathers the module's 32 constants in memory order; every value is a `const`, so this only returns them.
pub fn global_init() -> ListenerTuConstants {
    ListenerTuConstants {
        k_zero: K_ZERO,
        k_one: K_ONE,
        colors: [
            K_COLOR_TO_LUMINANCE,
            K_COLOR_BLACK,
            K_COLOR_WHITE,
            K_COLOR_GRAY,
            K_COLOR_GRAY05,
            K_COLOR_GRAY10,
            K_COLOR_GRAY25,
            K_COLOR_GRAY50,
            K_COLOR_GRAY75,
            K_COLOR_GRAY90,
            K_COLOR_GRAY95,
            K_COLOR_RED,
            K_COLOR_ORANGE,
            K_COLOR_YELLOW,
            K_COLOR_GREEN,
            K_COLOR_CYAN,
            K_COLOR_BLUE,
            K_COLOR_PURPLE,
        ],
        argb8: [
            K_COLOR_ARGB8_BLACK,
            K_COLOR_ARGB8_WHITE,
            K_COLOR_ARGB8_GRAY,
            K_COLOR_ARGB8_RED,
            K_COLOR_ARGB8_ORANGE,
            K_COLOR_ARGB8_YELLOW,
            K_COLOR_ARGB8_GREEN,
            K_COLOR_ARGB8_CYAN,
            K_COLOR_ARGB8_BLUE,
            K_COLOR_ARGB8_PURPLE,
        ],
        percentage_zero: K_PERCENTAGE_ZERO,
        percentage_one_hundred: K_PERCENTAGE_ONE_HUNDRED,
    }
}

// Audio listener; the message server is obtained from the framework's system-service lookup through `ctx().try_ms2()`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_api::msg::{self, MessageId, MessageServer2Ext, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use av_iface::sl::SndEventStd;
use av_iface::{Object, PropertyHolderInterface};
use av_lib::geometry_utilities::GeometryUtilities;
use av_scene3d::utilities::Vector3Ops;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use sound::gzsound::sys::SndSys;
use sound::interfaces::{Snd3DListenerEx, Snd3DListenerInterface};
use sound::mac::snd::v3::cross;

/// Class ID of the audio listener, as returned by the interface lookup.
pub const CLSID_AUDIO_LISTENER: u32 = 0xca4a66b9;
/// Messages subscribed on init and removed on shutdown, in order: city post-init, city pre-shutdown, and exemplar change.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::CityPostInit, msg::CityPreShutdown, msg::ExemplarChanged];
/// The two notifications the listener subscribes to on city init and drops on city shutdown: the view changes that move the listener.
pub const VIEW_SUBSCRIPTIONS: Subscriptions = subscriptions![msg::ViewChanged, msg::ViewRotated];
pub const MSG_LISTENER_A: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_LISTENER_B: u32 = <msg::CityPreShutdown as MessageId>::ID;
pub const MSG_LISTENER_C: u32 = <msg::ExemplarChanged as MessageId>::ID;

/// Componentwise subtraction of two 3D vectors.
pub fn sub_vector3(a: &Vector3, b: &Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// Negates each component by flipping its sign bit, so NaN is negated too.
pub fn neg_vector3(a: &Vector3) -> Vector3 {
    let f = |v: f32| f32::from_bits(v.to_bits() ^ 0x8000_0000);
    Vector3::new(f(a.x), f(a.y), f(a.z))
}

/// AudioListener (sizeof 0xb8).
pub struct AudioListener {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<Self>,
    /// Whether initialization has run.
    pub initialized: Cell<bool>,
    /// Default-constructed vectors for `pos`, `eye` and `at`, and (0, 0, 0).
    pub position: Cell<Vector3>,
    pub eye_position: Cell<Vector3>,
    pub attention_point: Cell<Vector3>,
    pub last_eye: Cell<Vector3>,
    /// Lists of floats.
    pub base_zoom_distances: RefCell<Vec<f32>>,
    pub zoom_multipliers: RefCell<Vec<f32>>,
    pub camera_pulls: RefCell<Vec<f32>>,
    pub zoom_distances: RefCell<Vec<f32>>,
    /// Zoom scale (1.0) and a second value (4.0).
    pub zoom_scale: Cell<f32>,
    pub rolloff_factor: Cell<f32>,
    /// A reference-counted handle to the sound system interface.
    pub snd_sys: RefCell<Option<Rc<dyn ListenerSndSys>>>,
    /// A reference-counted handle to the message server interface.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
}

impl AudioListener {
    /// Starts uninitialised with count 0, four zeroed vectors, four empty vectors, zoom scale 1.0, rolloff factor 4.0 and no services.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            initialized: Cell::new(false),
            position: Cell::new(Vector3::default()),
            eye_position: Cell::new(Vector3::default()),
            attention_point: Cell::new(Vector3::default()),
            last_eye: Cell::new(Vector3::new(0.0, 0.0, 0.0)),
            base_zoom_distances: RefCell::new(Vec::new()),
            zoom_multipliers: RefCell::new(Vec::new()),
            camera_pulls: RefCell::new(Vec::new()),
            zoom_distances: RefCell::new(Vec::new()),
            zoom_scale: Cell::new(1.0),
            rolloff_factor: Cell::new(4.0),
            snd_sys: RefCell::new(None),
            ms2: RefCell::new(None),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("listener alive") as TargetRef
    }

    /// Runs once. Takes the message server and subscribes to the three messages; a missing service panics.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        *self.ms2.borrow_mut() = ctx().try_ms2();
        let ms2 = self.ms2.borrow().clone().expect("cIGZMessageServer2 service missing");
        SUBSCRIPTIONS.add(&*ms2, &self.target());
        self.initialized.set(true);
        true
    }

    /// Once initialised, removes the three notifications and drops the message server and the sound system.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        let ms2 = self.ms2.borrow().clone().expect("cIGZMessageServer2 is null");
        SUBSCRIPTIONS.remove(&*ms2, &self.target());
        *self.ms2.borrow_mut() = None;
        *self.snd_sys.borrow_mut() = None;
        self.initialized.set(false);
        true
    }

    /// Checks only that a message is present and answers the standard message interface. Every message in this port does, so any message returns true.
    pub fn handle_cheat_code_message(&self, msg: Option<&MessageRef>) -> bool {
        msg.is_some()
    }

    /// For zoom levels 4 down to 0, sets each zoom distance to the product of the two per-level vectors at that index and the zoom scale. A vector shorter than five panics.
    pub fn calculate_zoom_values(&self) {
        let a = self.base_zoom_distances.borrow();
        let b = self.zoom_multipliers.borrow();
        let s = self.zoom_scale.get();
        THREAD_STATE.with(|tls| {
            let z = &tls.af_zoom_distances;
            let mut v = z.get();
            for i in (0..5).rev() {
                v[i] = a[i] * b[i] * s;
            }
            z.set(v);
        });
    }

    /// Creates a new listener and returns it in a shared handle.
    pub fn create() -> Rc<Self> {
        Self::new()
    }

    /// Loads the listener tuning exemplar (`TUNING_EXEMPLAR_KEY`) through the resource manager's `GetResource`, which goes through `crate::audio_sound_manager::sp_rm_exemplar_holder`. The body is `read_tuning_values_with`.
    pub fn read_tuning_values(&self) {
        let _ = IID_ISC_RES_EXEMPLAR;
        let (type_id, group_id, instance_id) = TUNING_EXEMPLAR_KEY;
        let key = av_iface::PersistResourceKey { type_id, group_id, instance_id };
        match crate::audio_sound_manager::sp_rm_exemplar_holder(&key) {
            Some(h) => self.read_tuning_values_with(h.as_deref()),
            None => self.read_tuning_values_with(None),
        }
    }

    /// `holder` is the exemplar's property holder, or `None` when loading failed, in which case nothing changes. Reads, in order:
    /// - the float property 0x2a36e3cb into the rolloff factor. With a sound system, its 3D listener extension (when found) gets `SetRolloffFactor` with that value;
    /// - the vector property 0xca359f17 into the zoom distances, falling back to `KF_ZOOM_DISTANCES`;
    /// - 0x6a359f22 into a second vector, falling back to five 1.0;
    /// - the float property 0x2a35a25f into a scalar;
    /// - 0xea4a7c55 into the camera pulls, falling back to resizing to five and using `KF_CAMERA_PULLS`;
    /// - 0x2aa40ccc into the squared-values vector, falling back to resizing to five and using 26, 13, 6.5, 3.25, 1.625, each halved.
    ///   Then each squared-values entry becomes `f * f * 16.0 * 16.0`.
    ///   Writes to these vectors resize to five first, so a short or empty property never causes out-of-bounds writes; indexing after a shorter property resizes too.
    pub fn read_tuning_values_with(&self, holder: Option<&dyn PropertyHolderInterface>) {
        let Some(h) = holder else { return };
        self.read_tuning_values_from(|id, o| prop_f32(h, id, o), |id, o| prop_vec_f32(h, id, o));
    }

    /// Reads each property in a fixed order through the float and float-vector `GetPropertyValue` overloads.
    pub fn read_tuning_values_from(
        &self,
        mut prop_f32: impl FnMut(u32, &mut f32) -> bool,
        mut prop_vec_f32: impl FnMut(u32, &mut Vec<f32>) -> bool,
    ) {
        let mut fa4 = self.rolloff_factor.get();
        prop_f32(0x2a36_e3cb, &mut fa4);
        self.rolloff_factor.set(fa4);
        if let Some(ss) = self.snd_sys.borrow().clone() {
            let ex = snd_listener_ex(&*ss);
            ex.set_rolloff_factor(self.rolloff_factor.get());
        }
        {
            let mut v = self.base_zoom_distances.borrow_mut();
            if !prop_vec_f32(0xca35_9f17, &mut v) {
                grow_to_5(&mut v);
                v[..5].copy_from_slice(&KF_ZOOM_DISTANCES);
            }
        }
        {
            let mut v = self.zoom_multipliers.borrow_mut();
            if !prop_vec_f32(0x6a35_9f22, &mut v) {
                grow_to_5(&mut v);
                for x in v.iter_mut().take(5) {
                    *x = 1.0;
                }
            }
        }
        let mut fa0 = self.zoom_scale.get();
        prop_f32(0x2a35_a25f, &mut fa0);
        self.zoom_scale.set(fa0);
        {
            let mut v = self.camera_pulls.borrow_mut();
            if !prop_vec_f32(0xea4a_7c55, &mut v) {
                v.resize(5, 0.0);
                v[..5].copy_from_slice(&KF_CAMERA_PULLS);
            }
        }
        let mut v = self.zoom_distances.borrow_mut();
        if !prop_vec_f32(0x2aa4_0ccc, &mut v) {
            v.resize(5, 0.0);
            let mut f = 26.0f32;
            for x in v.iter_mut().take(5) {
                *x = f;
                f /= 2.0;
            }
        }
        grow_to_5(&mut v);
        for x in v.iter_mut().take(5) {
            *x = *x * *x * 16.0 * 16.0;
        }
    }

    /// Takes the view from the view-utilities service, which has no accessor yet (`sl_accessor::view_utilities` is still `todo!`).
    pub fn update_listener(&self) -> bool {
        self.update_listener_with(|| ::av_lib::sl_accessor::view_utilities().map(|v| listener_view_of(&*v)))
    }

    /// Updates the listener from the view supplied by `view`, which is called after the occupant manager is fetched.
    /// - No occupant manager: returns false. No view: returns true.
    /// - Otherwise, using the view's camera eye, look-at and up vectors:
    /// - When zoomed out (zoom < 2), the look-at x and z move to the city's far corner, halved.
    /// - `dir = normalize(at - eye)`, `right = cross(dir, up)`.
    /// - If sea level is above `at.y`, `at` moves to where the ray from the eye along `dir` meets the sea plane.
    /// - `d` is the zoom distance for the current level. The position is `at` raised by `d` in y; the look-at point is `at - dir * d`.
    /// - `dir = normalize(at - position)`, `up = -normalize(cross(right, dir))`, and the stored look-at becomes `at`.
    /// - The listener gets the orientation (`dir`, `up`) and the position.
    /// - When the squared distance from the stored eye to the camera eye exceeds the threshold for this zoom level, the stored eye becomes the camera eye and a `ListenerMoved` message (type 0x8a4a69c7) is posted with this listener as source and the position field's address as data.
    ///   Here a zoom outside the distance or threshold arrays panics.
    pub fn update_listener_with(&self, view: impl FnOnce() -> Option<ListenerView>) -> bool {
        let Some(om) = ::av_lib::sl_accessor::occupant_manager() else { return false };
        let Some(v) = view() else { return true };
        let zoom = v.zoom;
        let eye = v.eye;
        let up = v.up;
        let mut at = v.look_at;
        if zoom < 2 {
            let city = ::av_lib::sl_accessor::city().expect("SL::spCity");
            let cx = city.cell_count_x();
            let city = ::av_lib::sl_accessor::city().expect("SL::spCity");
            let cz = city.cell_count_z();
            let (mut x, mut z) = (0.0f32, 0.0f32);
            om.standard_city_cell_to_position(cx, cz, &mut x, &mut z);
            at.x = x / 2.0;
            at.z = z / 2.0;
        }
        let sea = ::av_lib::sl_accessor::terrain().expect("SL::spTerrain").get_sea_level();
        let d = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.af_zoom_distances))[zoom.wrap::<usize>()];
        let fr = listener_frame(eye, at, up, sea, d);
        self.position.set(fr.pos);
        self.eye_position.set(fr.eye);
        self.attention_point.set(fr.at);
        let (dir, up, pos) = (fr.dir, fr.up, fr.pos);
        let ss = self.snd_sys.borrow().clone().expect("cIGZSndSys (+0xa8) is null");
        snd_listener(&*ss).set_orientation(dir.x, dir.y, dir.z, up.x, up.y, up.z);
        snd_listener(&*ss).set_position(pos.x, pos.y, pos.z);
        let d2 = GeometryUtilities::length_of_line_squared(&a3(&self.last_eye.get()), &a3(&eye));
        if d2 > self.zoom_distances.borrow()[zoom.wrap::<usize>()] {
            self.last_eye.set(eye);
            // Type, Data1 = a pointer to the listener position, Object = this listener (typed
            // ListenerMoved).
            let moved = msg::ListenerMoved {
                listener: self.me.upgrade().map(|m| m as Rc<dyn Object>),
                position_ptr: self.position.as_ptr() as u64,
            };
            let ms2 = self.ms2.borrow().clone().expect("cIGZMessageServer2 (+0xb0) is null");
            ms2.post(&moved, false);
        }
        true
    }

    /// No message: false. Otherwise, by message type:
    /// - city init: takes the sound system (none: false), subscribes to the two view notifications, then reads the tuning, computes zoom values and updates the listener; returns true.
    /// - city shutdown: removes the two notifications and drops the sound system; returns true.
    /// - any other type: returns true.
    ///   The standard message interface check always succeeds here.
    pub fn handle_city_init_shutdown_messages(&self, msg: Option<&MessageRef>) -> bool {
        let Some(m) = msg else { return false };
        match_msg!(m {
            msg::CityPostInit(_) => {
                // Fetches the sound system through `sl_accessor::ss()`; this is the `SndSys`
                // behind its listener interfaces.
                *self.snd_sys.borrow_mut() = ::av_lib::sl_accessor::ss().map(|s| {
                    Rc::new(SndSysEvents(
                        s.as_snd3d_listener_object().expect("SL::spSS without the cGZSndSys listener faces"),
                    )) as Rc<dyn ListenerSndSys>
                });
                if self.snd_sys.borrow().is_none() {
                    return false;
                }
                let ms2 = self.ms2.borrow().clone().expect("cIGZMessageServer2 (+0xb0) is null");
                VIEW_SUBSCRIPTIONS.add(&*ms2, &self.target());
                self.read_tuning_values();
                self.calculate_zoom_values();
                self.update_listener();
                true
            }
            msg::CityPreShutdown(_) => {
                let ms2 = self.ms2.borrow().clone().expect("cIGZMessageServer2 (+0xb0) is null");
                VIEW_SUBSCRIPTIONS.remove(&*ms2, &self.target());
                *self.snd_sys.borrow_mut() = None;
                true
            }
            _ => true,
        })
    }
}

/// The vector steps `update_listener` works out, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListenerFrame {
    /// The listener position.
    pub pos: Vector3,
    /// Computed as `at - dir * d`.
    pub eye: Vector3,
    /// The look-at point after the sea-level clamp.
    pub at: Vector3,
    /// The orientation passed to `SetOrientation`: front, then top.
    pub dir: Vector3,
    pub up: Vector3,
}

/// The vector math behind `update_listener`, given the camera, the look-at (already moved to the city centre when zoomed out), the up vector, the sea level and the zoom distance. Steps: subtraction, normalisation, cross product, ray-plane intersection (return value ignored), scalar multiplication and negation. The sea level is read before the zoom distance.
pub fn listener_frame(eye: Vector3, mut at: Vector3, up: Vector3, sea: f32, d: f32) -> ListenerFrame {
    let mut dir = sub_vector3(&at, &eye);
    dir.normalize();
    let right = v3(cross(a3(&dir), a3(&up)));
    if sea > at.y {
        let plane = [0.0, 1.0, 0.0, f32::from_bits(sea.to_bits() ^ 0x8000_0000)];
        let mut out = a3(&at);
        GeometryUtilities::ray_intersects_plane(&a3(&eye), &a3(&dir), &plane, Some(&mut out));
        at = v3(out);
    }
    let mut pos = at;
    pos.y = at.y + d;
    let f1c = sub_vector3(&at, &mul_vector3(&dir, d));
    dir = sub_vector3(&at, &pos);
    dir.normalize();
    let mut up = v3(cross(a3(&right), a3(&dir)));
    up.normalize();
    up = neg_vector3(&up);
    ListenerFrame { pos, eye: f1c, at, dir, up }
}

/// Key of the listener tuning exemplar: type, group and instance.
pub const TUNING_EXEMPLAR_KEY: (u32, u32, u32) = (0x6534_284a, 0xca25_875d, 0x6a35_9c5c);
/// The IID _`ReadTuningValues` asks `GetResource` for (cISCResExemplar).
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;
/// Type of the message `update_listener` posts when the camera has moved far enough.
pub const MSG_LISTENER_MOVED: u32 = <msg::ListenerMoved as MessageId>::ID;
/// The first of the two notifications city init subscribes to.
pub const MSG_VIEW_A: u32 = <msg::ViewChanged as MessageId>::ID;
pub const MSG_VIEW_B: u32 = <msg::ViewRotated as MessageId>::ID;
/// Fallback zoom distances for `read_tuning_values` when the exemplar lacks the property: 1336, 667, 333, 145, 73.
pub const KF_ZOOM_DISTANCES: [f32; 5] = [1336.0, 667.0, 333.0, 145.0, 73.0];
/// Fallback camera pull values, used the same way: 1, 0.75, 0.5, 0.25, 0.
pub const KF_CAMERA_PULLS: [f32; 5] = [1.0, 0.75, 0.5, 0.25, 0.0];

/// What `UpdateListener` reads from the view utilities (avenue): zoom, rotation (copied to a
/// local that is never read), camera position, look-at, and up vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ListenerView {
    pub zoom: i32,
    pub rotation: i32,
    pub eye: Vector3,
    pub look_at: Vector3,
    pub up: Vector3,
}

/// The [`ListenerView`] read from the `ViewUtilities` behind `SL::spViewUtilities`.
pub(crate) fn listener_view_of(v: &dyn av_iface::ViewUtilitiesInterface) -> ListenerView {
    let to_vector = |a: [f32; 3]| Vector3::new(a[0], a[1], a[2]);
    ListenerView {
        zoom: v.zoom(),
        rotation: v.rotation(),
        eye: to_vector(v.eye()),
        look_at: to_vector(v.look_at()),
        up: to_vector(v.up()),
    }
}

/// The sound system interface slots the listener uses: the 3D listener and its extension. The sound-system member is an `Rc<dyn ListenerSndSys>`: `SndSysEvents` over the port's `SndSys`, or a test double.
pub trait ListenerSndSys {
    fn as_listener(&self) -> Rc<dyn Snd3DListenerInterface>;
    fn as_listener_ex(&self) -> Rc<dyn Snd3DListenerEx>;
    /// Creates an event (`event_create`): the event asked for `iid`; `None` is the null output.
    fn event_create(&self, id: u32, iid: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn SndEventStd>>;
    /// Posts an event (`post_event`).
    fn post_event(&self, evt: Option<&Rc<dyn SndEventStd>>) -> bool;
}

/// `SndSys` seen as [`ListenerSndSys`] for EventCreate/PostEvent.
struct SndSysEvents(Rc<SndSys>);

impl ListenerSndSys for SndSysEvents {
    fn as_listener(&self) -> Rc<dyn Snd3DListenerInterface> {
        self.0.clone()
    }
    fn as_listener_ex(&self) -> Rc<dyn Snd3DListenerEx> {
        self.0.clone()
    }
    /// Creates a standard sound event with the given ID and four data values, requesting the given interface.
    fn event_create(&self, id: u32, iid: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn SndEventStd>> {
        let e = SndSys::event_create(&self.0, id, d1, d2, d3, d4);
        if !sound::gzsound::event::SndEvent::answers(iid) {
            return None;
        }
        Some(e as Rc<dyn SndEventStd>)
    }
    /// Posts an event; the underlying call dereferences the event without a null check.
    fn post_event(&self, evt: Option<&Rc<dyn SndEventStd>>) -> bool {
        let e = evt.expect("PostEvent(nullptr): the original dereferences the event").clone();
        let e = e.snd_event().unwrap_or_else(|| panic!("PostEvent: not a cGZSndEventStd"));
        SndSys::post_event(&self.0, e)
    }
}

fn snd_listener(ss: &dyn ListenerSndSys) -> Rc<dyn Snd3DListenerInterface> {
    ss.as_listener()
}

fn snd_listener_ex(ss: &dyn ListenerSndSys) -> Rc<dyn Snd3DListenerEx> {
    ss.as_listener_ex()
}

fn a3(v: &Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3::new(a[0], a[1], a[2])
}

fn grow_to_5(v: &mut Vec<f32>) {
    if v.len() < 5 {
        v.resize(5, 0.0);
    }
}

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_f32;
use framework::cast::*;

/// Reads a float-vector property into `out`, taking as many floats as the property's count.
fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    out.clear();
    out.extend(v.float32_values());
    true
}

// Dropping releases the message server and sound system and frees the four vectors. Field drop order is unobservable since no callbacks run.

impl Object for AudioListener {
    // Answers the class ID, the base unknown interface and the message-target interface, all as this object, adding a reference each time. The class ID is not an interface type; it stands for the class's concrete face.
    framework::interfaces! { AudioListener {
        struct AudioListener,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

/// The listener's own interface ID, answered as the class's concrete face.
impl framework::object::InterfaceId for AudioListener {
    const IID: u32 = CLSID_AUDIO_LISTENER;
}
framework::role_slot!(AudioListener);

/// The calls the message dispatcher makes, so a test can replace those that reach services. The listener itself calls its own methods directly.
pub trait ListenerMessageCalls {
    /// Updates the listener from the current view.
    fn update_listener(&self) -> bool;
    /// Handles a cheat-code message.
    fn handle_cheat_code_message(&self, msg: Option<&MessageRef>) -> bool;
    /// Handles city init and shutdown messages.
    fn handle_city_init_shutdown_messages(&self, msg: Option<&MessageRef>) -> bool;
    /// Reads the listener tuning values.
    fn read_tuning_values(&self);
    /// Recomputes the zoom distances.
    fn calculate_zoom_values(&self);
}

impl ListenerMessageCalls for AudioListener {
    fn update_listener(&self) -> bool {
        AudioListener::update_listener(self)
    }
    fn handle_cheat_code_message(&self, msg: Option<&MessageRef>) -> bool {
        AudioListener::handle_cheat_code_message(self, msg)
    }
    fn handle_city_init_shutdown_messages(&self, msg: Option<&MessageRef>) -> bool {
        AudioListener::handle_city_init_shutdown_messages(self, msg)
    }
    fn read_tuning_values(&self) {
        AudioListener::read_tuning_values(self);
    }
    fn calculate_zoom_values(&self) {
        AudioListener::calculate_zoom_values(self);
    }
}

/// Event ID created, with four zero data values, after the tuning is reloaded.
pub const EV_TUNING_RELOADED: u32 = 0xaa36_d9b6;
/// Interface ID requested when creating the tuning-reloaded event.
pub const IID_IGZ_SND_EVENT_STD: u32 = 0x5b52_3ba4;
/// Message that asks the listener to reread its tuning exemplar.
pub const MSG_TUNING_RELOAD: u32 = MSG_LISTENER_C;
/// Cheat-code message type.
pub const MSG_CHEAT_CODE: u32 = <msg::Cheat as MessageId>::ID;

impl AudioListener {
    /// Handles a message by its type ID. With no message, returns false. The view-change messages 0xa6b79602 and 0xa6b79612 refresh the listener. Message 0xc53d10aa rereads the tuning values and recalculates the zoom values. If a sound system is present, it also creates event 0xaa36d9b6 and posts it, even when the created event is null. An auto-release guard frees the event before the final listener refresh. Message 0x230e27ac goes to the cheat-code handler. Messages 0x26d31ec1 and 0x26d31ec2 go to the city init/shutdown handler. Any other type is ignored. Every message returns true, and the results of the handlers it calls are discarded.
    pub fn do_message_with(&self, msg: Option<&MessageRef>, calls: &dyn ListenerMessageCalls) -> bool {
        let Some(m) = msg else { return false };
        match_msg!(m {
            msg::ViewChanged(_) | msg::ViewRotated(_) => {
                calls.update_listener();
            }
            msg::ExemplarChanged(_) => {
                calls.read_tuning_values();
                calls.calculate_zoom_values();
                let ss = self.snd_sys.borrow().clone();
                if let Some(ev) = ss {
                    let evt = ev.event_create(EV_TUNING_RELOADED, IID_IGZ_SND_EVENT_STD, 0, 0, 0, 0);
                    ev.post_event(evt.as_ref());
                    drop(evt);
                }
                calls.update_listener();
            }
            msg::Cheat(_) => {
                calls.handle_cheat_code_message(msg);
            }
            msg::CityPostInit(_) | msg::CityPreShutdown(_) => {
                calls.handle_city_init_shutdown_messages(msg);
            }
            _ => {}
        });
        true
    }
}

impl MessageTarget2Interface for AudioListener {
    /// Forwards to [`AudioListener::do_message_with`], using the listener's own methods. The message reference is never null, so no null case is handled here.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_with(Some(msg), self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scales a 3D vector by a float using three f32 multiplies. The expected bit patterns for these edge cases are pinned: a negative factor, overflow to infinity, a subnormal result, inf * -0 (producing the x86 default NaN 0xffc00000), and a NaN operand (quieted, and kept first). Why: the listener scales positions with this, and arm64 NaN bit patterns would differ.
    #[test]
    fn mul_vector3_gives_the_x86_bits() {
        let cases: [([f32; 3], f32, [u32; 3]); 4] = [
            ([1.5, -2.25, 3.0e30], 0.1, [1_041_865_114, 3_194_381_927, 1_886_541_451]),
            ([1.0e-30, 7.0, -0.0], 1.0e-15, [1, 670_839_707, 0x8000_0000]),
            ([f32::INFINITY, 2.0, 1.0], -0.0, [0xffc0_0000, 0x8000_0000, 0x8000_0000]),
            ([f32::from_bits(0x7fc0_0001), 0.3, 1.0e38], 10.0, [0x7fc0_0001, 0x4040_0000, 0x7f80_0000]),
        ];
        for (v, f, want) in cases {
            let r = mul_vector3(&Vector3::new(v[0], v[1], v[2]), f);
            assert_eq!([r.x.to_bits(), r.y.to_bits(), r.z.to_bits()], want, "{v:?} * {f}");
        }
    }
}
