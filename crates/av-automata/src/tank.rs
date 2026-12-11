//! The tank is the vehicle plus a turret and a barrel. It has two auxiliary models, one for each, each with its own ghost model and model processor, a muzzle effect with its own registered-effects holder, and player-drive controls for turret angle, barrel angle and barrel velocity.
//! Functions take `this: &dyn TankClass`, so every virtual call on `this` is a trait call.
//! The float routines (`DoAnimationTick`, `DoPlayerDriveTick`, the turret step of `TranslatePlayerDriveCommands`) are pure functions over `X` using x86 SSE float semantics, and match recorded reference outputs bit for bit.
//! Not yet ported: the barrel ghost model (slots 202..204), the destructor and `GetCLSID`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::rc::Rc;

use ::av_scene3d::model_processor::ModelProcessor;
use av_iface::*;
use framework::string::EngineString;

use crate::vehicle::{Vehicle, VehicleClass};

/// The class id the tank class is registered under.
pub const CLSID_TANK: u32 = 0xebe0_dcad;
/// Size of the tank object in bytes, used when allocating it.
pub const SIZEOF_TANK: usize = 0x598;
/// 6.2831855f (0x40c90fdb): the turret angle wraps into [0, 2pi].
pub const TWO_PI: f32 = f32::from_bits(0x40c9_0fdb);
/// 3.1415927f (0x40490fdb).
pub const PI: f32 = f32::from_bits(0x4049_0fdb);
/// Value of the INACTIVE drive command: -1.0.
pub const KDRIVE_COMMAND_INACTIVE: f32 = -1.0;
/// Maximum turret rotation speed in radians per millisecond, initialised lazily on first use.
pub const MAX_TURRET_ROTATION_PER_MS: f32 = 0.002_094_395;
/// The AEMS sound of the tank turning (`DoPlayerDriveTick`: StartSound/EndSound(19)).
pub const AEMS_TANK_TURN: u32 = 19;
/// The AEMS sound of the turret (`TranslatePlayerDriveCommands`: 12) and of the barrel (15).
pub const AEMS_TURRET: u32 = 12;
pub const AEMS_BARREL: u32 = 15;
/// The muzzle effect's init registers the short name strings it builds (28 and 16 bytes long).
pub const SHOT_REG_EFFECT_NAME: &str = "fx_00_tankshot";
pub const SHOT_REG_EFFECT: &str = "tankshot";
/// The occupant types `UpdateTurretGhostModel` compares `GetType` with (twice).
pub const GHOST_SKIP_TYPE_A: u32 = 0x496e_5783;
pub const GHOST_SKIP_TYPE_B: u32 = 0x897f_7ec2;
/// The occupant group `InitTurretGhostModel` tests (`IsOccupantGroup`, 16385).
pub const GHOST_SKIP_GROUP: u32 = 0x4001;
/// The AutomataManagerInterface IID `UpdateTurretGhostModel` QIs `SL::spVehicleManager` with (160406516).
pub const IID_AUTOMATA_MANAGER_QI: u32 = 0x098f_9bf4;
/// The barrel ghost model is lowered by 1.25 times the barrel model's height. The turret's ghost uses 1.15.
pub const BARREL_GHOST_LIFT: f32 = 1.25;

// ---- x86 SSE float -----------------------------------------------------------------------------

/// One `ss` value with the x86 SSE NaN rule: an op that makes a NaN from non-NaN operands gives the
/// default NaN 0xffc00000 (`AArch64` gives 0x7fc00000); a NaN operand propagates.
#[derive(Clone, Copy, Debug)]
pub struct X(pub f32);

fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}
impl Add for X {
    type Output = X;
    fn add(self, o: X) -> X {
        X(x86_nan(self.0 + o.0, self.0, o.0))
    }
}
impl Sub for X {
    type Output = X;
    fn sub(self, o: X) -> X {
        X(x86_nan(self.0 - o.0, self.0, o.0))
    }
}
impl Mul for X {
    type Output = X;
    fn mul(self, o: X) -> X {
        X(x86_nan(self.0 * o.0, self.0, o.0))
    }
}
impl Div for X {
    type Output = X;
    fn div(self, o: X) -> X {
        X(x86_nan(self.0 / o.0, self.0, o.0))
    }
}
impl Neg for X {
    type Output = X;
    /// `xorps` with the sign mask.
    fn neg(self) -> X {
        X(-self.0)
    }
}
const fn k(v: f32) -> X {
    X(v)
}
fn sqrtss(a: X) -> X {
    X(x86_nan(a.0.sqrt(), a.0, 0.0))
}
/// `sincosf` returns (sin, cos), computed in double precision and rounded to float. This matches the `x86_64` libm on finite arguments.
fn sincosf(a: X) -> (X, X) {
    let d = f64::from(a.0);
    (X(d.sin().to_f32_lossy()), X(d.cos().to_f32_lossy()))
}
/// `rsqrtss` as the libm acosf runs it (copy of watercraft.rs's, validated there).
fn rsqrtss(d: f32) -> f32 {
    (1.0 / f64::from(d).sqrt()).to_f32_lossy()
}
/// Transcription of the `x86_64` libm `acosf`, which is not correctly rounded.
/// A copy of the private version in the watercraft module, validated against reference outputs.
fn acosf(v: f32) -> f32 {
    let k = f64::from_bits;
    let (c740, c748, c750, c758) =
        (k(0x3FF9_21FB_5444_2D18), k(0x4009_21FB_5444_2D18), k(0xBFB1_F1B8_1164_C324), k(0x3F58_2BAA_BF9A_AC5E));
    let (c768, c770, pi_f) = (k(0x4013_FFFF_ED40_0007), k(0xC00A_AAAA_BC2A_AAAF), k(0x4009_21FB_3FA6_DEFC));
    let (a780, a788, a790, a798) =
        (k(0x3FF9_249F_14B9_7277), k(0xBFF8_99ED_2105_5CD3), k(0x3FF4_08A2_1C01_FB5A), k(0x3FFE_6388_36E9_888E));
    let (a7a0, a7a8, a7b0, a7b8) =
        (k(0x402D_75F3_135B_1D17), k(0x403B_17BE_5D0D_ECD9), k(0x4005_BF7E_F31D_03E9), k(0xC021_36F5_A328_AFC8));
    let t = k(0x3FE3_D70A_4000_0000);
    let x = f64::from(v);
    let tail = |d: f64, lo: f64, hi: f64, c: f64| {
        let r = f64::from(rsqrtss(d.to_f32_lossy()));
        let d2 = d * r;
        let r2 = r * d2;
        (lo * d2) * (hi * c) * ((c770 + r2) * r2 + c768)
    };
    if x > t {
        if x >= 1.0 {
            return if x == 1.0 { 0.0 } else { f32::from_bits(0xffc0_0000) };
        }
        return tail(1.0 - x, (a7b0 + x) * x + a7a0, (a7b8 + x) * x + a7a8, c758).to_f32_lossy();
    }
    if !(x >= -t) {
        if x > -1.0 {
            return (tail(1.0 + x, (a7b0 - x) * x - a7a0, (a7b8 - x) * x - a7a8, -c758) + c748).to_f32_lossy();
        }
        if x.is_nan() {
            return f32::from_bits(v.to_bits() | 0x0040_0000);
        }
        return if x == -1.0 { pi_f.to_f32_lossy() } else { f32::from_bits(0xffc0_0000) };
    }
    let x2 = x * x;
    let lo = ((a780 + x2) * x2 + a790) * (c750 * x);
    let hi = ((a788 + x2) * x2 + a798) * x2;
    (lo * hi - (x - c740)).to_f32_lossy()
}
/// The original's clamp `v < lo ? lo : hi < v ? hi : v`.
fn clamp_lo_hi(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

// ---- the float bodies ------------------------------------------------------------------------

/// The axis that the animation and drive ticks turn around, computed as (o × (0,1,0)) × o.
pub fn up_axis(o: [f32; 3]) -> [f32; 3] {
    let (ox, oy, oz) = (X(o[0]), X(o[1]), X(o[2]));
    let a = oz * k(0.0) - oy * ox;
    let b = ox * ox + oz * oz;
    let c = oy * -oz - ox * k(0.0);
    [a.0, b.0, c.0]
}

/// Rotation matrix of the axis-angle quaternion, used three times in the ticks.
/// The axis is normalized by `1/sqrtf`, then (s, c) = sincosf(half), then the rows are built. The `* 0.0f +` terms of the identity product are kept so the rounding matches.
fn axis_angle_matrix(axis: [X; 3], half: X) -> [[X; 3]; 3] {
    let inv = k(1.0) / sqrtss(axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]);
    let (nx, ny, nz) = (axis[0] * inv, axis[1] * inv, inv * axis[2]);
    let (s, w) = sincosf(half);
    let (x, y, z) = (nx * s, ny * s, nz * s);
    let yy = y * y;
    let yy2 = yy + yy;
    let xx = x * x;
    let xx2 = xx + xx;
    let zz = z * z;
    let zz2 = zz + zz;
    let a = k(1.0) - xx2;
    let m00 = a - yy2;
    let m11 = a - zz2;
    let m22 = k(1.0) - yy2 - zz2;
    let xz = x * z;
    let xz2 = xz + xz;
    let wx = w * x;
    let xy = x * y;
    let xy2 = xy + xy;
    let wx2 = wx + wx;
    let wy = w * y;
    let yz = y * z;
    let yz2 = yz + yz;
    let wy2 = wy + wy;
    let zw = z * w;
    let zw2 = zw + zw;
    let sum_xy_zw = xy2 + zw2;
    let diff_xz_wy = xz2 - wy2;
    let diff_xy_zw = xy2 - zw2;
    let sum_yz_wx = yz2 + wx2;
    let sum_wy_xz = wy2 + xz2;
    let diff_yz_wx = yz2 - wx2;
    let zero_a = diff_xy_zw * k(0.0);
    let row0_a = zero_a + m22;
    let zero_b = m22 * k(0.0);
    let row1_a = diff_xy_zw + zero_b;
    let row2_a = zero_b + zero_a + sum_wy_xz;
    let zero_c = sum_wy_xz * k(0.0);
    let m_r0c0 = row0_a + zero_c;
    let zero_d = m11 * k(0.0);
    let row0_b = sum_xy_zw + zero_d;
    let zero_e = diff_yz_wx * k(0.0);
    let m_r0c1 = row0_b + zero_e;
    let m_r1c0 = row1_a + zero_c;
    let zero_f = sum_yz_wx * k(0.0);
    let zero_g = sum_xy_zw * k(0.0);
    let m_r1c1 = m11 + zero_g + zero_e;
    let row1_b = diff_xz_wy + zero_f;
    let zero_h = diff_xz_wy * k(0.0);
    let row2_b = sum_yz_wx + zero_h;
    let m_r2c2 = zero_h + zero_f + m00;
    let zero_i = m00 * k(0.0);
    let m_r0c2 = row1_b + zero_i;
    let m_r1c2 = row2_b + zero_i;
    let m_r2c1 = zero_g + zero_d + diff_yz_wx;
    [[m_r0c0, m_r0c1, m_r0c2], [m_r1c0, m_r1c1, m_r1c2], [row2_a, m_r2c1, m_r2c2]]
}

/// Pitch matrix built from the quaternion of the unit axis `p`, laid out so that [`mul3`] gives the combined yaw and pitch product.
fn pitch_matrix(p: [X; 3], half: X) -> [[X; 3]; 3] {
    let (s, w) = sincosf(half);
    let x = s * p[0];
    let y = s * p[1];
    let xx = x * x;
    let a = k(1.0) - (xx + xx);
    let yy = y * y;
    let yy2 = yy + yy;
    let m22 = a - yy2;
    let yy_term = k(1.0) - yy2;
    let z = s * p[2];
    let zz = z * z;
    let zz2 = zz + zz;
    let m11 = a - zz2;
    let m00 = yy_term - zz2;
    let xz = x * z;
    let wx = w * x;
    let xy = x * y;
    let wy = w * y;
    let yz = y * z;
    let zw = z * w;
    let xy2 = xy + xy;
    let zw2 = zw + zw;
    let m01 = xy2 + zw2;
    let m10 = xy2 - zw2;
    let xz2 = xz + xz;
    let wy2 = wy + wy;
    let m02 = xz2 - wy2;
    let m20 = wy2 + xz2;
    let wx2 = wx + wx;
    let yz2 = yz + yz;
    let m12 = yz2 + wx2;
    let m21 = yz2 - wx2;
    [[m00, m01, m02], [m10, m11, m12], [m20, m21, m22]]
}

/// Product of the yaw and pitch matrices. Each entry is computed as `(a*b + c*d) + e*f` to match rounding.
fn mul3(m: &[[X; 3]; 3], p: &[[X; 3]; 3]) -> [[X; 3]; 3] {
    let mut r = [[k(0.0); 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = m[i][0] * p[0][j] + m[i][1] * p[1][j] + m[i][2] * p[2][j];
        }
    }
    r
}

/// The three vectors handed to the turret and barrel models as their orientation: the turret direction, the up vector both get, and the barrel direction.
/// `o` is the orientation, `turret` the turret angle and `barrel` the barrel angle. The turret pitches by half the barrel angle.
pub fn tank_frames(o: [f32; 3], turret: f32, barrel: f32) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let (ox, oy, oz) = (X(o[0]), X(o[1]), X(o[2]));
    let up = up_axis(o);
    let upx = [X(up[0]), X(up[1]), X(up[2])];
    let yaw = axis_angle_matrix(upx, X(turret) * k(-0.5));
    let xx = ox * ox;
    let zz = oz * oz;
    let inv = k(1.0) / sqrtss(zz + k(0.0) + xx);
    let pa = [-oz * inv, inv * k(0.0), inv * ox];
    let m = mul3(&yaw, &pitch_matrix(pa, X(barrel) * k(0.5) * k(-0.5)));
    let d0 = m[0][0] * ox + m[0][1] * oy + m[0][2] * oz;
    let d1 = m[1][2] * oz + (m[1][0] * ox + m[1][1] * oy);
    let d2 = m[2][2] * oz + (m[2][1] * oy + m[2][0] * ox);
    let yaw2 = axis_angle_matrix(upx, X(turret) * k(-0.5));
    let m2 = mul3(&yaw2, &pitch_matrix(pa, k(-0.5) * X(barrel)));
    let e0 = m2[0][2] * oz + (m2[0][1] * oy + m2[0][0] * ox);
    let e1 = m2[1][2] * oz + (m2[1][0] * ox + m2[1][1] * oy);
    let e2 = m2[2][1] * oy + m2[2][0] * ox + m2[2][2] * oz;
    ([d0.0, d1.0, d2.0], up, [e0.0, e1.0, e2.0])
}

/// What the drive tick computes when the tank turns in place: the orientation turned around [`up_axis`], the front point (the position plus half the radius along the heading) and the back point (kept in the drive state).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TankTurn {
    pub orient: [f32; 3],
    pub front: [f32; 3],
    pub back: [f32; 3],
}

/// The turn of `DoPlayerDriveTick`: `turn` is `rate * first` or `-(rate * second)`; `r1`/`r2` the
/// two `GetRadius` answers (front, then back).
pub fn tank_turn(o: [f32; 3], p: [f32; 3], turn: f32, r1: f32, r2: f32) -> TankTurn {
    let (ox, oy, oz) = (X(o[0]), X(o[1]), X(o[2]));
    let up = up_axis(o);
    let m = axis_angle_matrix([X(up[0]), X(up[1]), X(up[2])], X(turn) * k(-0.5));
    let nx = m[0][1] * oy + m[0][0] * ox + m[0][2] * oz;
    let ny = m[1][0] * ox + m[1][1] * oy + m[1][2] * oz;
    let nz = m[2][2] * oz + (m[2][0] * ox + m[2][1] * oy);
    let (px, py, pz) = (X(p[0]), X(p[1]), X(p[2]));
    let r1 = X(r1);
    let front = [(nx * r1) * k(0.5) + px, (ny * r1) * k(0.5) + py, (r1 * nz) * k(0.5) + pz];
    let r2 = X(r2);
    let back = [px - (nx * r2) * k(0.5), py - (ny * r2) * k(0.5), pz - (r2 * nz) * k(0.5)];
    TankTurn {
        orient: [nx.0, ny.0, nz.0],
        front: [front[0].0, front[1].0, front[2].0],
        back: [back[0].0, back[1].0, back[2].0],
    }
}

/// The turret step of `translate_controls`: the picked point `q` (x, z), the position `p` and the heading `o` (x, z) give the target angle.
/// The turret moves toward that angle by at most `max_rate * dt`, taking the short way round.
pub fn turret_step(q: [f32; 2], p: [f32; 2], o: [f32; 2], turret: f32, max_rate: f32, dt: f32) -> f32 {
    let dx = X(q[0]) - X(p[0]);
    let dz = X(q[1]) - X(p[1]);
    let dist_q = sqrtss(dx * dx + k(0.0) + dz * dz);
    let (ox, oz) = (X(o[0]), X(o[1]));
    let dist_o = sqrtss(ox * ox + k(0.0) + oz * oz);
    let inv_q = k(1.0) / dist_q;
    let inv_o = k(1.0) / dist_o;
    let nz_q = dz * inv_q;
    let nx_o = ox * inv_o;
    let zero_a = k(0.0) * inv_o;
    let zero_b = k(0.0) * inv_q;
    let nz_o = inv_o * oz;
    let nx_q = inv_q * dx;
    let prod_xx = nx_q * nx_o;
    let dot = zero_b * zero_a + prod_xx;
    let angle = X(acosf((nz_q * nz_o + dot).0));
    let target = if 0.0 < (nz_q * nx_o - nx_q * nz_o).0 { k(TWO_PI) - angle } else { angle };
    let cur = X(turret);
    let diff_fwd = cur - target;
    let diff_back = target - cur;
    let limit = X(max_rate) * X(dt);
    let neg_limit = -limit;
    let clamped = if diff_back.0 < neg_limit.0 {
        neg_limit
    } else if limit.0 < diff_back.0 {
        limit
    } else {
        diff_back
    };
    let side = if 0.0 < clamped.0 { diff_back } else { diff_fwd };
    let step = if PI < side.0 { -clamped } else { clamped };
    (step + cur).0
}

// ---- TranslatePlayerDriveCommands --------------------------------------------------------------

use framework::cast::*;
use framework::x86::cvttss2si;

/// The tank fields `TranslatePlayerDriveCommands` reads and writes: `drive_commands_translated`
/// (whether the call ran), `mouse_x`/`mouse_y` the mouse, `turret_angle` turret, `barrel_angle`
/// barrel, `barrel_velocity` velocity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TankControls {
    pub translated: bool,
    pub mouse: [f32; 2],
    pub turret: f32,
    pub barrel: f32,
    pub velocity: f32,
}

impl TankControls {
    pub fn load(t: &Tank) -> Self {
        TankControls {
            translated: t.drive_commands_translated(),
            mouse: [t.mouse_x(), t.mouse_y()],
            turret: t.turret_angle(),
            barrel: t.barrel_angle(),
            velocity: t.barrel_velocity(),
        }
    }
    pub fn store(&self, t: &Tank) {
        t.put_drive_commands_translated(self.translated);
        t.put_mouse_x(self.mouse[0]);
        t.put_mouse_y(self.mouse[1]);
        t.put_turret_angle(self.turret);
        t.put_barrel_angle(self.barrel);
        t.put_barrel_velocity(self.velocity);
    }
}

/// What `TranslatePlayerDriveCommands` reaches beyond the controls and the state, in the order it
/// calls them.
pub trait TankTranslateEnv {
    /// Reports whether the vehicle is disabled, via `GetDisabled`.
    fn disabled(&self) -> bool;
    /// Picks the terrain under the mouse with `PickTerrain` on the 3D view, into `out`, false.
    fn pick_terrain(&mut self, x: i32, y: i32, out: &mut [f32; 3]) -> bool;
    /// The position and the orientation, x and z.
    fn position_heading(&self) -> ([f32; 2], [f32; 2]);
    /// Whether the barrel model exists.
    fn has_barrel(&self) -> bool;
    /// The shot with `power` = velocity * 0.01f ([`Tank::fire`]).
    fn fire(&mut self, power: f32);
    /// `SL::AEMS` `StartSound` (`start`) or `EndSound` of `id`.
    fn sound(&mut self, id: u32, start: bool);
}

struct TankEnv<'a>(&'a dyn TankClass);

impl TankTranslateEnv for TankEnv<'_> {
    fn disabled(&self) -> bool {
        self.0.get_disabled()
    }
    fn pick_terrain(&mut self, x: i32, y: i32, out: &mut [f32; 3]) -> bool {
        view3d_pick_terrain(x, y, out)
    }
    fn position_heading(&self) -> ([f32; 2], [f32; 2]) {
        let (p, o) = (self.0.automaton().position.get(), self.0.automaton().orientation.get());
        ([p.x, p.z], [o.x, o.z])
    }
    fn has_barrel(&self) -> bool {
        self.0.tank().barrel_model.borrow().is_some()
    }
    fn fire(&mut self, power: f32) {
        let bm = self.0.tank().barrel_model.borrow().clone().expect("+0x560");
        Tank::fire(self.0, &*bm, power);
    }
    fn sound(&mut self, id: u32, start: bool) {
        let a = ::av_lib::sl_accessor::aems().expect("SL::AEMS");
        if start {
            a.start_sound(AEMSEvents_AEMSEventType(id));
        } else {
            a.end_sound(AEMSEvents_AEMSEventType(id));
        }
    }
}

/// Body of the controls translation, run before the base call. It sets the active flag and reads the mouse position as floats.
/// Unless disabled: the turret is wrapped into [0, 2pi] ([`wrap_turret`]). Holding the velocity key for 250 ms raises velocity by 5, and above 100 it drops back to 30.
/// When aiming, the terrain under the mouse is picked and the turret steps toward it ([`turret_step`]). Fire clears the pending flags, counts the shot and shoots.
/// The barrel and velocity keys are handled by [`barrel_and_velocity`] and the sound timers by [`turret_sounds`].
/// The mouse position is stored, and the controls are written back to the state. The state receives 2pi minus the turret angle.
pub fn translate_controls(c: &mut TankControls, s: &mut dyn TankDriveState, dt: f32, env: &mut dyn TankTranslateEnv) {
    c.translated = true;
    let mx = s.u32_at(0x240).cast_signed().to_f32_lossy();
    let my = s.u32_at(0x244).cast_signed().to_f32_lossy();
    if env.disabled() {
        return;
    }
    c.turret = wrap_turret(c.turret);
    let turret0 = c.turret;
    let barrel0 = c.barrel;
    if s.f32_at(0xcc) >= 250.0 {
        s.set_f32_at(0xcc, 0.0);
        let vel_up = X(c.velocity) + k(5.0);
        let vel_capped = if 100.0 < vel_up.0 { 30.0 } else { vel_up.0 };
        c.velocity = if 30.0 > vel_capped { 30.0 } else { vel_capped };
    }
    if s.f32_at(0xc8) >= 0.0 {
        let mut q = [0.0f32; 3];
        if env.pick_terrain(cvttss2si(mx), cvttss2si(my), &mut q) {
            let (p, o) = env.position_heading();
            c.turret = turret_step([q[0], q[2]], p, o, c.turret, MAX_TURRET_ROTATION_PER_MS, dt);
        }
    }
    if s.f32_at(0xc4) >= 0.0 && env.has_barrel() && s.u8_at(0x22b) != 0 {
        s.set_u32_at(0x20c, 0);
        s.set_u8_at(0x22b, 0);
        s.set_u32_at(0x1a4, s.u32_at(0x1a4).wrapping_add(1));
        env.fire((X(c.velocity) * k(0.01)).0);
    }
    barrel_and_velocity(c, s);
    turret_sounds(c, turret0, barrel0, dt, env);
    c.mouse = [mx, my];
    s.set_f32_at(0x27c, c.barrel);
    s.set_f32_at(0x288, (X(TWO_PI) - X(c.turret)).0);
    s.set_f32_at(0x294, c.velocity);
}

/// Wraps the turret angle into [0, 2pi]: subtract 2pi while above, add 2pi while below zero.
pub fn wrap_turret(turret: f32) -> f32 {
    let mut out = turret;
    let mut cur = X(turret);
    if cur.0 > TWO_PI {
        let wrapped_hi = loop {
            let wrapped_hi = cur + k(-TWO_PI);
            if !(wrapped_hi.0 > TWO_PI) {
                break wrapped_hi;
            }
            cur = cur + k(-TWO_PI);
        };
        out = wrapped_hi.0;
    }
    let mut cur_lo = X(out);
    if cur_lo.0 < 0.0 {
        let mut tmp_lo = cur_lo;
        loop {
            cur_lo = tmp_lo + k(TWO_PI);
            tmp_lo = tmp_lo + k(TWO_PI);
            if !(cur_lo.0 < 0.0) {
                break;
            }
        }
        out = cur_lo.0;
    }
    out
}

/// Speed of the shot: the tween (from, to, duration, elapsed) evaluated at its clamped fraction, or `to` when there is no duration.
/// The result is scaled by the orientation, as `o.x * v`, `o.y * v` and `v * o.z`.
pub fn shot_velocity(o: [f32; 3], tw: [f32; 4]) -> [f32; 3] {
    let speed = if tw[2] > 0.0 {
        let u = X(tw[3]) / X(tw[2]);
        let c = if u.0 < 0.0 {
            0.0
        } else if 1.0 < u.0 {
            1.0
        } else {
            u.0
        };
        ((X(tw[1]) - X(tw[0])) * X(c) + X(tw[0])).0
    } else {
        tw[1]
    };
    [(X(o[0]) * X(speed)).0, (X(o[1]) * X(speed)).0, (X(speed) * X(o[2])).0]
}

/// Barrel and velocity keys. Each held key (time >= 0) moves by the time since its previous time, when that is positive.
/// The barrel moves by 0.0005 * 0.5 per ms and is clamped to [0, 0.4]. The velocity moves by 0.02 per ms and is clamped to [30, 100].
pub fn barrel_and_velocity(c: &mut TankControls, s: &mut dyn TankDriveState) {
    let keys: [(usize, usize, f32); 2] = [(0xbc, 0xf0, 0.0005), (0xc0, 0xf4, -0.0005)];
    for (cur, prev, rate) in keys {
        let v = s.f32_at(cur);
        if v >= 0.0 {
            let d = X(v) - X(s.f32_at(prev));
            if d.0 > 0.0 {
                let n = d * X(rate) * k(0.5) + X(c.barrel);
                c.barrel = clamp_lo_hi(n.0, 0.0, 0.4);
            }
        }
    }
    let keys: [(usize, usize, f32); 2] = [(0xd4, 0x108, 0.02), (0xd8, 0x10c, -0.02)];
    for (cur, prev, rate) in keys {
        let v = s.f32_at(cur);
        if v >= 0.0 {
            let d = X(v) - X(s.f32_at(prev));
            if d.0 > 0.0 {
                let n = d * X(rate) + X(c.velocity);
                c.velocity = clamp_lo_hi(n.0, 30.0, 100.0);
            }
        }
    }
}

/// Two sound timers. Above 50, the timer restarts, and the sound starts when the angle has moved more than 0.0017453292 (turret) or 0.004 (barrel) since the start of the call. Otherwise it ends.
/// If the timer is not above 50, it counts `dt`.
fn turret_sounds(c: &TankControls, turret0: f32, barrel0: f32, dt: f32, env: &mut dyn TankTranslateEnv) {
    let tt = TURRET_SOUND.with(std::cell::Cell::get);
    if tt > 50.0 {
        TURRET_SOUND.with(|x| x.set(0.0));
        let d = (X(c.turret) - X(turret0)).0.abs();
        env.sound(AEMS_TURRET, d > 0.001_745_329_2);
    } else {
        TURRET_SOUND.with(|x| x.set((X(tt) + X(dt)).0));
    }
    let tb = BARREL_SOUND.with(std::cell::Cell::get);
    if tb > 50.0 {
        BARREL_SOUND.with(|x| x.set(0.0));
        let d = (X(c.barrel) - X(barrel0)).0.abs();
        env.sound(AEMS_BARREL, d > 0.004);
    } else {
        BARREL_SOUND.with(|x| x.set((X(tb) + X(dt)).0));
    }
}

// ---- tAutomataStatePlayerDrive access ---------------------------------------------------------

/// The drive state members the tank reads and writes: the command times, the previous times,
/// command 7's sound, limit, count, delay, timer and active flags, the mouse, the off-road flag,
/// the heading and back point, and the turret controls.
pub trait TankDriveState {
    fn f32_at(&self, off: usize) -> f32;
    fn set_f32_at(&mut self, off: usize, v: f32);
    fn u32_at(&self, off: usize) -> u32;
    fn set_u32_at(&mut self, off: usize, v: u32);
    fn u8_at(&self, off: usize) -> u8;
    fn set_u8_at(&mut self, off: usize, v: u8);
    /// The player-drive command block, the tail of the vehicle's command block.
    fn commands(&mut self) -> &mut crate::automata::PlayerDriveCommands;
}

/// The port's drive state by offset: every 4-byte member as its bits (the original memory is
/// untyped; floats go through `to_bits`), the bytes as bytes. The command times are the state's
/// `fa8` (the copy in `cmds.fa8` is refreshed by [`TankDriveState::commands`]); the rest of the
/// command block is `cmds`. An offset with no member in the port panics.
impl TankDriveState for crate::automata::AutomataStatePlayerDrive {
    fn f32_at(&self, off: usize) -> f32 {
        f32::from_bits(self.u32_at(off))
    }
    fn set_f32_at(&mut self, off: usize, v: f32) {
        self.set_u32_at(off, v.to_bits());
    }
    fn u32_at(&self, off: usize) -> u32 {
        assert!(off % 4 == 0, "tAutomataStatePlayerDrive +{off:#x}: unaligned 4-byte member");
        let i = |base: usize| (off - base) / 4;
        match off {
            0x38 => self.speed_38.to_bits(),
            0x3c => self.speed.to_bits(),
            0x40 => self.value_40.to_bits(),
            0x44 => self.value_44.to_bits(),
            0x48..=0x50 => self.orientation_48[i(0x48)].to_bits(),
            0x54..=0x5c => self.position_54[i(0x54)].to_bits(),
            0x60..=0x68 => self.orientation_60[i(0x60)].to_bits(),
            0x6c => self.value_6c,
            0x70 => self.damage,
            0xa8..=0xd8 => self.command_press_times[i(0xa8)].to_bits(),
            0xdc..=0x10c => self.cmds.previous_press_times[i(0xdc)].to_bits(),
            0x120..=0x150 => self.ints_120[i(0x120)].cast_unsigned(),
            0x154..=0x184 => self.cmds.repeat_limit[i(0x154)].cast_unsigned(),
            0x188..=0x1b8 => self.cmds.repeat_count[i(0x188)].cast_unsigned(),
            0x1bc..=0x1ec => self.cmds.repeat_delay[i(0x1bc)].to_bits(),
            0x1f0..=0x220 => self.cmds.repeat_timer[i(0x1f0)].to_bits(),
            0x240 => self.mouse_x.cast_unsigned(),
            0x244 => self.mouse_y.cast_unsigned(),
            0x264..=0x294 => self.gauges[i(0x264)].to_bits(),
            0x298 => self.cell_x.cast_unsigned(),
            0x29c => self.cell_z.cast_unsigned(),
            _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no 4-byte member there in the port"),
        }
    }
    fn set_u32_at(&mut self, off: usize, v: u32) {
        assert!(off % 4 == 0, "tAutomataStatePlayerDrive +{off:#x}: unaligned 4-byte member");
        let i = |base: usize| (off - base) / 4;
        let f = f32::from_bits(v);
        match off {
            0x38 => self.speed_38 = f,
            0x3c => self.speed = f,
            0x40 => self.value_40 = f,
            0x44 => self.value_44 = f,
            0x48..=0x50 => self.orientation_48[i(0x48)] = f,
            0x54..=0x5c => self.position_54[i(0x54)] = f,
            0x60..=0x68 => self.orientation_60[i(0x60)] = f,
            0x6c => self.value_6c = v,
            0x70 => self.damage = v,
            0xa8..=0xd8 => self.command_press_times[i(0xa8)] = f,
            0xdc..=0x10c => self.cmds.previous_press_times[i(0xdc)] = f,
            0x120..=0x150 => self.ints_120[i(0x120)] = v.cast_signed(),
            0x154..=0x184 => self.cmds.repeat_limit[i(0x154)] = v.cast_signed(),
            0x188..=0x1b8 => self.cmds.repeat_count[i(0x188)] = v.cast_signed(),
            0x1bc..=0x1ec => self.cmds.repeat_delay[i(0x1bc)] = f,
            0x1f0..=0x220 => self.cmds.repeat_timer[i(0x1f0)] = f,
            0x240 => self.mouse_x = v.cast_signed(),
            0x244 => self.mouse_y = v.cast_signed(),
            0x264..=0x294 => self.gauges[i(0x264)] = f,
            0x298 => self.cell_x = v.cast_signed(),
            0x29c => self.cell_z = v.cast_signed(),
            _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no 4-byte member there in the port"),
        }
    }
    fn u8_at(&self, off: usize) -> u8 {
        match off {
            0x110..=0x11c => self.cmds.short_press[off - 0x110],
            0x224..=0x230 => self.cmds.active[off - 0x224],
            0x231..=0x23d => self.command_flags[off - 0x231],
            0x254 => self.speed_flag,
            0x255 => self.toggle_255,
            _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no byte member there in the port"),
        }
    }
    fn set_u8_at(&mut self, off: usize, v: u8) {
        match off {
            0x110..=0x11c => self.cmds.short_press[off - 0x110] = v,
            0x224..=0x230 => self.cmds.active[off - 0x224] = v,
            0x231..=0x23d => self.command_flags[off - 0x231] = v,
            0x254 => self.speed_flag = v,
            0x255 => self.toggle_255 = v,
            _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no byte member there in the port"),
        }
    }
    /// The block lives in the same memory as the state. Its time fields are refreshed from the state's stored times before it is handed out, since the base translation only reads them.
    fn commands(&mut self) -> &mut crate::automata::PlayerDriveCommands {
        self.cmds.press_times = self.command_press_times;
        &mut self.cmds
    }
}

fn with_drive_state<R>(st: &RefCell<tAutomataState>, f: impl FnOnce(&mut dyn TankDriveState) -> R) -> R {
    let mut b = st.borrow_mut();
    f(b.as_state_mut::<crate::automata::AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive"))
}

fn state_id(s: &RefCell<tAutomataState>) -> u32 {
    s.borrow().base().qword_8.trunc::<u32>()
}

// ---- seams: base functions and globals no card has ported yet ------------------------------

/// Calls the vehicle base's player-drive tick directly.
fn vehicle_do_player_drive_tick(this: &dyn TankClass, dt: f32) -> bool {
    Vehicle::do_player_drive_tick(this.as_vehicle_class(), dt)
}
/// Calls the vehicle base's translation of player-drive commands, given the tank's view of the state.
fn vehicle_translate_player_drive_commands(this: &dyn TankClass, s: &mut dyn TankDriveState, dt: f32) -> bool {
    crate::vehicle::Vehicle::translate_player_drive_commands(this.as_vehicle_class(), &mut TankStateByOffset(s), dt)
}
/// A [`TankDriveState`] as the offset view Vehicle's `TranslatePlayerDriveCommands` takes.
struct TankStateByOffset<'a>(&'a mut dyn TankDriveState);
impl crate::helicopter::HeliPlayerDrive for TankStateByOffset<'_> {
    fn f32_at(&self, off: usize) -> f32 {
        self.0.f32_at(off)
    }
    fn set_f32_at(&mut self, off: usize, v: f32) {
        self.0.set_f32_at(off, v);
    }
    fn u32_at(&self, off: usize) -> u32 {
        self.0.u32_at(off)
    }
    fn set_u32_at(&mut self, off: usize, v: u32) {
        self.0.set_u32_at(off, v);
    }
    fn u8_at(&self, off: usize) -> u8 {
        self.0.u8_at(off)
    }
    fn set_u8_at(&mut self, off: usize, v: u8) {
        self.0.set_u8_at(off, v);
    }
    fn commands(&mut self) -> &mut crate::automata::PlayerDriveCommands {
        self.0.commands()
    }
}
/// Calls the vehicle base's enter-state handler directly.
fn vehicle_handle_enter_state(this: &dyn TankClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
    Vehicle::handle_enter_state(this.as_vehicle_class(), s)
}
/// Initialises the automaton's ghost model, via the base implementation.
fn automaton_init_ghost_model(this: &dyn TankClass) {
    crate::automata::Automaton::init_ghost_model(this.as_class());
}
/// Shuts down the automaton's ghost model, via the base implementation.
fn automaton_shutdown_ghost_model(this: &dyn TankClass) {
    crate::automata::Automaton::shutdown_ghost_model(this.as_class());
}
/// Updates the automaton's ghost model, via the base implementation.
fn automaton_update_ghost_model(this: &dyn TankClass) {
    crate::automata::Automaton::update_ghost_model(this.as_class());
}
/// Global flag saying whether ghost models are enabled.
fn sb_ghost_models_enabled() -> bool {
    crate::automata::sb_ghost_models_enabled()
}
/// Looks up an animated model by its resource key. Returns `None` when the lookup fails.
fn animated_model_from_key(key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
    crate::automata::animated_model_from_key(key)
}
/// The group's player-drive turn rate. It takes the automaton's group, then the first player-drive params found up the parent chain, and reads the float at index 20 of those params.
/// Returns `None` when the automaton has no group, or when no group in the chain has the params.
fn group_turn_rate(this: &dyn TankClass) -> Option<f32> {
    let mut g = this.get_automata_group_template()?;
    loop {
        if let Some(p) = crate::automata_scripts::group_player_drive_params(&g) {
            return Some(p.f[(0x58 - 8) / 4]);
        }
        let parent = g.parent.borrow().clone()?;
        g = parent;
    }
}

/// Calls the 3D view's terrain pick for the mouse cell, writing into `out` and passing false as the last argument.
/// The view is used without a null check.
fn view3d_pick_terrain(x: i32, y: i32, out: &mut [f32; 3]) -> bool {
    let v = ctx().view3d();
    v.pick_terrain(x, y, out, false)
}
/// The view direction, read straight from its member in the original:
/// `ViewUtilitiesInj::view_direction`.
fn view_utilities_camera_dir() -> [f32; 3] {
    ctx().view_utility_statics().view_direction()
}
/// The driven automaton's cell (its occupant manager coordinates), set by the automaton's drive tick. It is read here without a type test.
fn state_cell(s: &RefCell<tAutomataState>) -> (i32, i32) {
    let b = s.borrow();
    let d = b.as_state::<crate::automata::AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive");
    (d.cell_x, d.cell_z)
}

/// The shared lighting manager, passed to the model processor's light-model call without a null check.
fn lighting_manager() -> Rc<dyn LightingManagerInterface> {
    ctx().lighting_manager()
}

/// `SL::spRenderer` as the Render3DInterface.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

thread_local! {
    /// Time since the last turret sound event. Starts at 0.
    static TURRET_SOUND: Cell<f32> = const { Cell::new(0.0) };
    /// Time since the last barrel sound event. Starts at 0.
    static BARREL_SOUND: Cell<f32> = const { Cell::new(0.0) };
}

/// The two sound timers of `TranslatePlayerDriveCommands` (turret, barrel).
pub fn sound_timers() -> (f32, f32) {
    (TURRET_SOUND.with(std::cell::Cell::get), BARREL_SOUND.with(std::cell::Cell::get))
}
pub fn set_sound_timers(t: f32, b: f32) {
    TURRET_SOUND.with(|c| c.set(t));
    BARREL_SOUND.with(|c| c.set(b));
}

// ---- the class --------------------------------------------------------------------------------

/// Plain-data members of [`Tank`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TankState {
    /// Set by `TranslatePlayerDriveCommands`: `DoAnimationTick` then poses turret and barrel.
    pub drive_commands_translated: bool,
    /// The mouse position, as floats from the state's mouse fields.
    pub mouse_x: f32,
    pub mouse_y: f32,
    /// The turret angle, the barrel angle, and the barrel velocity.
    pub turret_angle: f32,
    pub barrel_angle: f32,
    pub barrel_velocity: f32,
    /// The indices into the model list of the turret and barrel models (set by Read; `None` = none).
    pub turret_model_index: Option<i8>,
    pub barrel_model_index: Option<i8>,
}

impl Default for TankState {
    fn default() -> Self {
        TankState {
            drive_commands_translated: false,
            mouse_x: 0.0,
            mouse_y: 0.0,
            turret_angle: 0.0,
            barrel_angle: 0.0,
            barrel_velocity: 0.0,
            turret_model_index: None,
            barrel_model_index: None,
        }
    }
}

plain_state_accessors!(Tank, st, {
    drive_commands_translated / put_drive_commands_translated: bool,
    mouse_x / put_mouse_x: f32,
    mouse_y / put_mouse_y: f32,
    turret_angle / put_turret_angle: f32,
    barrel_angle / put_barrel_angle: f32,
    barrel_velocity / put_barrel_velocity: f32,
    turret_model_index / put_turret_model_index: Option<i8>,
    barrel_model_index / put_barrel_model_index: Option<i8>,
});

/// The tank: the vehicle base and the turret members.
pub struct Tank {
    /// The vehicle portion of the tank.
    pub base: Vehicle,
    /// The ghost model for the turret.
    pub turret_ghost_model: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The turret ghost's model processor (the av_scene3d port).
    pub turret_ghost_processor: RefCell<ModelProcessor>,
    /// The ghost model for the barrel (R-O3-04b).
    pub barrel_ghost_model: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The barrel ghost's model processor (R-O3-04b: the av_scene3d port).
    pub barrel_ghost_processor: RefCell<ModelProcessor>,
    /// The plain-data members (mouse, angles, model indices, translated flag).
    pub st: RefCell<TankState>,
    /// The turret model and the barrel model.
    pub turret_model: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    pub barrel_model: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The muzzle effect (`AddRegEffect` of `model_reg_effects`).
    pub muzzle_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The tank's own model registered effects (bound to the barrel).
    pub model_reg_effects: RefCell<::av_lib::model_reg_effects::ModelRegEffects>,
}

/// Tank-specific virtual methods, beyond those of the vehicle class.
pub trait TankClass: VehicleClass {
    /// The embedded class.
    fn tank(&self) -> &Tank;
    /// The object as this trait (for the default bodies).
    fn as_tank_class(&self) -> &dyn TankClass;
    /// Initialises the turret ghost model.
    fn init_turret_ghost_model(&self) {
        Tank::init_turret_ghost_model(self.as_tank_class());
    }
    /// Shuts down the turret ghost model.
    fn shutdown_turret_ghost_model(&self) {
        Tank::shutdown_turret_ghost_model(self.as_tank_class());
    }
    /// Turret ghost model update.
    fn update_turret_ghost_model(&self) {
        Tank::update_turret_ghost_model(self.as_tank_class());
    }
    /// Barrel ghost model init.
    fn init_barrel_ghost_model(&self) {
        Tank::init_barrel_ghost_model(self.as_tank_class());
    }
    /// Barrel ghost model shutdown.
    fn shutdown_barrel_ghost_model(&self) {
        Tank::shutdown_barrel_ghost_model(self.as_tank_class());
    }
    /// Barrel ghost model update.
    fn update_barrel_ghost_model(&self) {
        Tank::update_barrel_ghost_model(self.as_tank_class());
    }
}

fn as_instance(m: &Rc<dyn ModelInstanceAnimatedInterface>) -> Option<Rc<dyn ModelInstanceInterface>> {
    m.as_model_instance()
}

/// The transform built on the stack: flags 0, identity rotation, zero position,
/// and one further float set to 1.0.
fn identity_transform() -> Transform {
    let mut t = Transform::default();
    t.rot.rows[0].x = 1.0;
    t.rot.rows[1].y = 1.0;
    t.rot.rows[2].z = 1.0;
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

impl Tank {
    /// Builds the vehicle base first (no manager, key 0), then clears the turret ghost pointer, both model processors and the barrel ghost pointer. Both model indices start at -1 (0xffff), the other model slots are zeroed and the muzzle effect container is built. The float fields stay unset until `init` sets them.
    pub fn new(base: Vehicle) -> Self {
        Tank {
            base,
            turret_ghost_model: RefCell::new(None),
            turret_ghost_processor: RefCell::new(ModelProcessor::new()),
            barrel_ghost_model: RefCell::new(None),
            barrel_ghost_processor: RefCell::new(ModelProcessor::new()),
            st: RefCell::new(TankState::default()),
            turret_model: RefCell::new(None),
            barrel_model: RefCell::new(None),
            muzzle_effect: RefCell::new(None),
            model_reg_effects: RefCell::new(::av_lib::model_reg_effects::ModelRegEffects::new()),
        }
    }

    /// Returns true at once if the occupant is already initialised. Otherwise runs the vehicle base init, then sets up the turret and barrel models. If the flag is set and both saved indices are positive, different and in range, they come from the vehicle's model list; otherwise auxiliary models are loaded for turret and barrel after releasing any previous ones. Turret starts at 0, barrel at 0.2, velocity at 60.0, and the translated-commands flag is cleared. The muzzle effect container binds the barrel and adds the "`fx_00_tankshot`" effect under the name "tankshot" (keeping an existing one), updates, then initialises the turret and barrel ghost models. Returns true.
    pub fn init(this: &dyn TankClass) -> bool {
        if this.automaton().occ.is_initialized() {
            return true;
        }
        Vehicle::init(this.as_vehicle_class());
        let t = this.tank();
        let (a, b) = (t.turret_model_index(), t.barrel_model_index());
        if let (true, Some(a), Some(b)) = (this.automaton().rd(|s| s.read_flag) != 0, a, b) {
            if b > 0 && a > 0 && a != b {
                let models = this.automaton().models.borrow();
                let n = models.len();
                if n > a.wrap::<usize>() && n > b.wrap::<usize>() {
                    *t.turret_model.borrow_mut() = Some(models[a.wrap::<usize>()].clone());
                    *t.barrel_model.borrow_mut() = Some(models[b.wrap::<usize>()].clone());
                }
            }
        } else {
            let old = t.turret_model.borrow_mut().take();
            drop(old);
            this.load_auxiliary_model(1, &t.turret_model);
            let old = t.barrel_model.borrow_mut().take();
            drop(old);
            this.load_auxiliary_model(2, &t.barrel_model);
        }
        t.put_turret_angle(0.0);
        t.put_barrel_angle(f32::from_bits(0x3e4c_cccd));
        t.put_barrel_velocity(f32::from_bits(0x4270_0000));
        t.put_drive_commands_translated(false);
        let barrel = t.barrel_model.borrow().as_ref().and_then(as_instance);
        t.model_reg_effects.borrow_mut().set_model(barrel.as_ref());
        let e = t
            .model_reg_effects
            .borrow_mut()
            .add_reg_effect(&EngineString::from(SHOT_REG_EFFECT_NAME), &EngineString::from(SHOT_REG_EFFECT));
        let same = match (&e, &*t.muzzle_effect.borrow()) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = t.muzzle_effect.replace(e);
            drop(old);
        }
        t.model_reg_effects.borrow_mut().update();
        this.init_turret_ghost_model();
        this.init_barrel_ghost_model();
        true
    }

    /// If initialised, releases the turret and barrel models and stops the muzzle effect with argument 1 before releasing it. Then runs the vehicle base shutdown.
    pub fn shutdown(this: &dyn TankClass) -> bool {
        if this.automaton().occ.is_initialized() {
            let t = this.tank();
            let m = t.turret_model.borrow_mut().take();
            drop(m);
            let m = t.barrel_model.borrow_mut().take();
            drop(m);
            let e = t.muzzle_effect.borrow().clone();
            if let Some(e) = e {
                e.stop(VisualEffectTransitionType(1));
                let old = t.muzzle_effect.borrow_mut().take();
                drop(old);
            }
        }
        Vehicle::shutdown(this.as_vehicle_class())
    }

    /// Writes version 2, then the vehicle base data, then the turret and barrel indices as signed bytes into the model list (the last match, or -1 if none).
    pub fn write(this: &dyn TankClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        if !Vehicle::write(this.as_vehicle_class(), os) {
            return false;
        }
        let t = this.tank();
        let models = this.automaton().models.borrow();
        let turret = t.turret_model.borrow().clone();
        let barrel = t.barrel_model.borrow().clone();
        let same =
            |a: &Option<Rc<dyn ModelInstanceAnimatedInterface>>, b: &Rc<dyn ModelInstanceAnimatedInterface>| match a {
                Some(a) => Rc::ptr_eq(a, b),
                None => false,
            };
        let (mut turret_idx, mut barrel_idx) = (0xffu8, 0xffu8);
        for (i, m) in models.iter().enumerate() {
            if same(&turret, m) {
                turret_idx = i.trunc::<u8>();
            }
            if same(&barrel, m) {
                barrel_idx = i.trunc::<u8>();
            }
        }
        os.set_sint8(turret_idx.cast_signed());
        os.set_sint8(barrel_idx.cast_signed());
        true
    }

    /// Rejects a version above 2. Reads the vehicle base and, for version 2 with a successful base read, the two model indices. Returns whether the stream has no error.
    pub fn read_checked(this: &dyn TankClass, is: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version > 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(version) });
        }
        let ok = Vehicle::read(this.as_vehicle_class(), is);
        if ok && version >= 2 {
            let t = this.tank();
            let mut a = 0i8;
            is.get_sint8(&mut a);
            t.put_turret_model_index((a != -1).then_some(a));
            let mut b = 0i8;
            is.get_sint8(&mut b);
            t.put_barrel_model_index((b != -1).then_some(b));
        }
        if is.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Boolean form of [`Self::read_checked`] for the stream contract.
    pub fn read(this: &dyn TankClass, is: &dyn IStream) -> bool {
        Self::read_checked(this, is).is_ok()
    }

    /// Returns a fixed debug string formatted with the muzzle effect's started state (not null-checked), the mouse, orientation, turret, barrel and velocity scaled by 0.01.
    pub fn get_debug_extra_text(this: &dyn TankClass) -> EngineString {
        let t = this.tank();
        let firing = i32::from(t.muzzle_effect.borrow().as_ref().expect("+0x568 (no null test)").is_started());
        let o = this.automaton().orientation.get();
        let s = format!(
            "Firing: {}, Mouse({:3.0},{:3.0}), Orientation<{:3.2},{:3.2},{:3.2}>, TurretAngle {:3.2}, BarrelAngle {:3.2}, BarrelVelocity {:3.2}",
            firing,
            f64::from(t.mouse_x()),
            f64::from(t.mouse_y()),
            f64::from(o.x),
            f64::from(o.y),
            f64::from(o.z),
            f64::from(t.turret_angle()),
            f64::from(t.barrel_angle()),
            f64::from((X(t.barrel_velocity()) * k(0.01)).0)
        );
        EngineString::from(s.as_str())
    }

    /// Empty: tanks have no headlights.
    pub fn show_headlights(_on: bool, _fade: bool) {}

    /// Delegates to the automaton's ghost model initialisation.
    pub fn init_ghost_model(this: &dyn TankClass) {
        automaton_init_ghost_model(this);
    }

    /// Runs the automaton's ghost shutdown, then shuts down the turret and barrel ghost models.
    pub fn shutdown_ghost_model(this: &dyn TankClass) {
        automaton_shutdown_ghost_model(this);
        this.shutdown_turret_ghost_model();
        this.shutdown_barrel_ghost_model();
    }

    /// Delegates to the automaton's ghost model update.
    pub fn update_ghost_model(this: &dyn TankClass) {
        automaton_update_ghost_model(this);
    }

    /// Returns the base's answer. Entering the player drive state (16) with a current state also sets the turret controls ([`Tank::enter_drive_state`]).
    pub fn handle_enter_state(this: &dyn TankClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let r = vehicle_handle_enter_state(this, s);
        let Some(st) = s else { return r };
        if state_id(st) != 16 {
            return r;
        }
        let Some(cur) = this.get_state() else { return r };
        let t = this.tank();
        with_drive_state(&cur, |d| {
            Self::enter_drive_state(d, t.turret_angle(), t.barrel_angle(), t.barrel_velocity());
        });
        r
    }

    /// Entering player drive stores the drive fields: 0, 0.4, the barrel, the turret range 0 to 2π and 2π minus the turret, 30.0, 100.0 and the velocity. Command 7 (fire) gets a limit of 12, a count of 0, sound 0xac0ece77 and a delay of 2000.0.
    pub fn enter_drive_state(d: &mut dyn TankDriveState, turret: f32, barrel: f32, velocity: f32) {
        d.set_u32_at(0x274, 0);
        d.set_u32_at(0x278, 0x3ecc_cccd);
        d.set_f32_at(0x27c, barrel);
        d.set_u32_at(0x280, 0);
        d.set_u32_at(0x284, 0x40c9_0fdb);
        d.set_f32_at(0x288, (X(TWO_PI) - X(turret)).0);
        d.set_u32_at(0x28c, 0x41f0_0000);
        d.set_u32_at(0x290, 0x42c8_0000);
        d.set_f32_at(0x294, velocity);
        d.set_u32_at(0x170, 12);
        d.set_u32_at(0x1a4, 0);
        d.set_u32_at(0x140, 0xac0e_ce77);
        d.set_u32_at(0x1d8, 0x44fa_0000);
    }

    /// Runs the base tick. With no steering input and no network (or the flag set), the tank turns in place by the group's turn rate times the turn amount, which is then cleared ([`Tank::take_turn`]). That plays sound 19, runs [`tank_turn`], sets the front point, updates the heading and back point, moves to the new position and finishes the move. Otherwise it stops sound 19. Returns false when there is no group.
    pub fn do_player_drive_tick(this: &dyn TankClass, dt: f32) -> bool {
        let r = vehicle_do_player_drive_tick(this, dt);
        let Some(st) = this.get_state() else { return r };
        let aems = || ::av_lib::sl_accessor::aems().expect("SL::AEMS");
        let (c0, c1) = with_drive_state(&st, |d| (d.f32_at(0xa8), d.f32_at(0xac)));
        if !(c0 == KDRIVE_COMMAND_INACTIVE && c1 == KDRIVE_COMMAND_INACTIVE) {
            aems().end_sound(AEMSEvents_AEMSEventType(AEMS_TANK_TURN));
            return r;
        }
        let on_net = this.traffic().network_occupant.borrow().is_some();
        if on_net && with_drive_state(&st, |d| d.u8_at(0x254)) == 0 {
            return r;
        }
        let Some(rate) = group_turn_rate(this) else { return false };
        let turn = with_drive_state(&st, |d| Self::take_turn(d, rate));
        let Some(turn) = turn else {
            aems().end_sound(AEMSEvents_AEMSEventType(AEMS_TANK_TURN));
            return r;
        };
        aems().start_sound(AEMSEvents_AEMSEventType(AEMS_TANK_TURN));
        let a = this.automaton();
        let o = a.orientation.get();
        let p = a.position.get();
        // GetRadius is asked after the orientation is stored and again for the back point; the
        // radius does not depend on the orientation, so both answers come first here.
        let r1 = this.get_radius();
        let r2 = this.get_radius();
        let tt = tank_turn([o.x, o.y, o.z], [p.x, p.y, p.z], turn, r1, r2);
        a.orientation.set(Vector3 { x: tt.orient[0], y: tt.orient[1], z: tt.orient[2] });
        this.vehicle().put_path_pos(Vector3 { x: tt.front[0], y: tt.front[1], z: tt.front[2] });
        with_drive_state(&st, |d| {
            for i in 0..3 {
                d.set_f32_at(0x54 + 4 * i, tt.back[i]);
            }
            for i in 0..3 {
                d.set_f32_at(0x48 + 4 * i, tt.orient[i]);
            }
            for i in 0..3 {
                d.set_f32_at(0x60 + 4 * i, tt.orient[i]);
            }
        });
        let pos = [p.x, p.y, p.z];
        this.move_to(Some(&pos), Some(&tt.orient));
        this.finish_move(false, true);
        r
    }

    /// The command read of `DoPlayerDriveTick`: `rate * first` (then the first command is cleared
    /// to 0) when the first command is active, else `-(rate * second)` (then the second is cleared
    /// to 0) when the second is active, else None.
    pub fn take_turn(d: &mut dyn TankDriveState, rate: f32) -> Option<f32> {
        let left = d.f32_at(0xb0);
        if left == KDRIVE_COMMAND_INACTIVE {
            let right = d.f32_at(0xb4);
            if right == KDRIVE_COMMAND_INACTIVE {
                return None;
            }
            d.set_f32_at(0xb4, 0.0);
            return Some((-(X(rate) * X(right))).0);
        }
        d.set_f32_at(0xb0, 0.0);
        Some((X(rate) * X(left)).0)
    }

    /// Translates the controls with [`translate_controls`], using this tank as the environment, then runs the vehicle base translation.
    pub fn translate_player_drive_commands(this: &dyn TankClass, s: &mut dyn TankDriveState, dt: f32) -> bool {
        let t = this.tank();
        let mut c = TankControls::load(t);
        translate_controls(&mut c, s, dt, &mut TankEnv(this));
        c.store(t);
        vehicle_translate_player_drive_commands(this, s, dt)
    }

    /// After the caller has reset command 7's timer and active flag and counted the shot: updates the muzzle effect container at the barrel's position with the tank's orientation. Then passes [`shot_velocity`] to the effect as param 15, the power as param 0, and starts it. The effect is used without a null check.
    fn fire(this: &dyn TankClass, barrel: &dyn ModelInstanceAnimatedInterface, power: f32) {
        let t = this.tank();
        let mut tr = identity_transform();
        barrel.get_transform(&mut tr);
        let at = Vector3 { x: tr.trans_scale[0], y: tr.trans_scale[1], z: tr.trans_scale[2] };
        let o = this.automaton().orientation.get();
        t.model_reg_effects.borrow_mut().update_with(&at, &o, 0.0);
        let v = shot_velocity([o.x, o.y, o.z], this.automaton().rd(|s| s.speed_tween));
        let v = Vector3 { x: v[0], y: v[1], z: v[2] };
        let e = t.muzzle_effect.borrow().clone().expect("+0x568 (no null test)");
        e.set_vector_params(VisualEffectParamType(15), &[v]);
        e.set_float_params(VisualEffectParamType(0), &[power]);
        e.start(VisualEffectTransitionType(0));
    }

    /// Runs the base tick. Once translation has run and both models exist, sets the turret and barrel orientations from [`tank_frames`] with the up vector. Then updates the muzzle effects and both ghost models. Returns true.
    pub fn do_animation_tick(this: &dyn TankClass, ticks: u32, dt: f32) -> bool {
        Vehicle::do_animation_tick(this.as_vehicle_class(), ticks, dt);
        let t = this.tank();
        if t.drive_commands_translated() {
            let turret = t.turret_model.borrow().clone();
            let barrel = t.barrel_model.borrow().clone();
            if let (Some(tm), Some(bm)) = (turret, barrel) {
                let o = this.automaton().orientation.get();
                let (d, up, e) = tank_frames([o.x, o.y, o.z], t.turret_angle(), t.barrel_angle());
                let v = |a: [f32; 3]| Vector3 { x: a[0], y: a[1], z: a[2] };
                tm.set_orientation_with_up(&v(d), &v(up));
                bm.set_orientation_with_up(&v(e), &v(up));
            }
        }
        t.model_reg_effects.borrow_mut().update();
        this.update_turret_ghost_model();
        this.update_barrel_ghost_model();
        true
    }

    /// Does nothing for occupant group 0x4001, or unless there are two model keys. Otherwise releases the turret ghost and reloads it from the second key, sets draw attributes with bit 0x20 and tint (0.6, 1.0, 0.6, 0.5), uses the second model's transform, adds it to the renderer and creates a fresh model processor for it.
    pub fn init_turret_ghost_model(this: &dyn TankClass) {
        let occ = this.as_occupant();
        let skip = occ.as_ref().is_some_and(|o| o.is_occupant_group(GHOST_SKIP_GROUP));
        let keys = this.automaton().model_keys.borrow().clone();
        if skip || keys.len() < 2 {
            return;
        }
        let t = this.tank();
        let old = t.turret_ghost_model.borrow_mut().take();
        drop(old);
        let Some(g) = animated_model_from_key(&keys[1]) else { return };
        *t.turret_ghost_model.borrow_mut() = Some(g.clone());
        let mut da = g.get_draw_attributes();
        da[0] |= 0x20;
        da[1] = 0.6f32.to_bits();
        da[2] = 1.0f32.to_bits();
        da[3] = 0.6f32.to_bits();
        da[4] = 0.5f32.to_bits();
        g.set_draw_attributes(&mut da);
        let second = this.automaton().models.borrow().get(1).cloned().expect("+0x1b0[1]");
        let mut tr = identity_transform();
        second.get_transform(&mut tr);
        g.set_transform(&tr);
        let inst = as_instance(&g);
        if let Some(r) = renderer() {
            r.insert_model(inst.as_ref());
        }
        // Assigns a fresh model processor to the turret slot, then sets its model to the ghost's model instance.
        let fresh = ModelProcessor::new();
        t.turret_ghost_processor.borrow_mut().assign(&fresh);
        drop(fresh);
        t.turret_ghost_processor.borrow_mut().set_model(inst.as_ref());
    }

    /// Removes the turret ghost from the renderer if it is registered, then releases it.
    pub fn shutdown_turret_ghost_model(this: &dyn TankClass) {
        let t = this.tank();
        let Some(g) = t.turret_ghost_model.borrow().clone() else { return };
        let r = renderer().expect("SL::spRenderer");
        if r.is_model_inserted(as_instance(&g).as_ref()) {
            r.remove_model(as_instance(&g).as_ref());
        }
        let old = t.turret_ghost_model.borrow_mut().take();
        drop(old);
    }

    /// With ghost models enabled and the vehicle manager in driving mode, creates the ghost when the driven automaton stands in the tank's occupant manager cell, and makes it follow the second model. Its transform is lowered along the camera direction by 1.15 times the model height, the flag bits are adjusted, the renderer is notified and it is lit by the processor's model. Otherwise it is shut down.
    pub fn update_turret_ghost_model(this: &dyn TankClass) {
        let occ = this.as_occupant().expect("+0x8");
        if occ.get_type() == GHOST_SKIP_TYPE_A && occ.get_type() == GHOST_SKIP_TYPE_B {
            return;
        }
        let t = this.tank();
        if sb_ghost_models_enabled() {
            let vm = ctx().vehicle_manager();
            let driving = vm.is_driving_mode();
            let had = t.turret_ghost_model.borrow().is_some();
            if driving {
                if !had && !this.automaton().models.borrow().is_empty() {
                    // The interface lookup (0x98f9bf4) asks spVehicleManager for AutomataManagerInterface:
                    // the same object.
                    let vm_ref = vm.clone();
                    if let Some(pdv) = crate::automata::player_drive_view()
                        && vm_ref.is_driving_mode()
                        && let Some(st) = pdv.driven_automaton().and_then(|a| a.get_state())
                    {
                        let p = this.automaton().position.get();
                        let (mut cx, mut cz) = (0i32, 0i32);
                        ctx().occupant_manager().position_to_occupant_manager_cell(p.x, p.z, &mut cx, &mut cz);
                        let (sx, sz) = state_cell(&st);
                        if sx == cx && sz == cz && t.turret_ghost_model.borrow().is_none() {
                            this.init_turret_ghost_model();
                            return;
                        }
                    }
                }
                if t.turret_ghost_model.borrow().is_none() {
                    return;
                }
                Self::follow_second_model(this);
                return;
            }
            if !had {
                return;
            }
        }
        this.shutdown_turret_ghost_model();
    }

    fn follow_second_model(this: &dyn TankClass) {
        let second = match this.automaton().models.borrow().get(1) {
            Some(m) => m.clone(),
            None => return,
        };
        let t = this.tank();
        let mut tr = identity_transform();
        second.get_transform(&mut tr);
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        if let Some(m) = as_instance(&second) {
            m.get_bounds(&mut bb);
        }
        let h = (X(bb.max.y) - X(bb.min.y)) * k(1.15);
        let cam = view_utilities_camera_dir();
        let d = [X(cam[0]) * h, X(cam[1]) * h, h * X(cam[2])];
        tr.trans_scale[0] = (X(tr.trans_scale[0]) - d[0]).0;
        tr.trans_scale[1] = (X(tr.trans_scale[1]) - d[1]).0;
        tr.trans_scale[2] = (X(tr.trans_scale[2]) - d[2]).0;
        tr.flags |= 1;
        tr.generation = tr.generation.wrapping_add(1);
        let g = t.turret_ghost_model.borrow().clone().expect("+0x428");
        g.set_transform(&tr);
        let r = renderer().expect("SL::spRenderer");
        r.move_model(as_instance(&g).as_ref());
        // If the processor has a model, lights it through the lighting manager with the flag off.
        if t.turret_ghost_processor.borrow().model.is_some() {
            let lm = lighting_manager();
            t.turret_ghost_processor.borrow_mut().light_model(&*lm, false);
        }
    }
}

// ---- R-O3-04b: the barrel ghost model, GetCLSID and the destructor ---------------------------

/// Lowers the barrel ghost's position by the camera's view direction times 1.25 times the model height (bounds max.y minus min.y), so the ghost sits below the camera-facing side. Then sets bit 0 of the flags and increments the counter byte, which wraps around.
pub fn lower_barrel_ghost(tr: &mut Transform, bb: &BoundingBox, dir: [f32; 3]) {
    let h = (X(bb.max.y) - X(bb.min.y)) * k(BARREL_GHOST_LIFT);
    let d = [X(dir[0]) * h, X(dir[1]) * h, h * X(dir[2])];
    tr.trans_scale[0] = (X(tr.trans_scale[0]) - d[0]).0;
    tr.trans_scale[1] = (X(tr.trans_scale[1]) - d[1]).0;
    tr.trans_scale[2] = (X(tr.trans_scale[2]) - d[2]).0;
    tr.flags |= 1;
    tr.generation = tr.generation.wrapping_add(1);
}

impl Tank {
    /// Returns the class ID 0xebe0dcad.
    pub fn get_gzclsid() -> u32 {
        CLSID_TANK
    }

    /// Does nothing for occupant group 0x4001, or unless there are at least two model keys. Otherwise releases the barrel ghost and loads it from the third key. It sets draw attributes with bit 0x20 and tint (0.6, 1.0, 0.6, 0.5), uses the third model's transform (read without a count test), adds it to the renderer and creates a fresh model processor on it. With exactly two keys the third index is past the end of the list, so this returns after releasing the ghost, as when no model is found.
    pub fn init_barrel_ghost_model(this: &dyn TankClass) {
        let occ = this.as_occupant();
        let skip = occ.as_ref().is_some_and(|o| o.is_occupant_group(GHOST_SKIP_GROUP));
        let keys = this.automaton().model_keys.borrow().clone();
        if skip || keys.len() < 2 {
            return;
        }
        let t = this.tank();
        let old = t.barrel_ghost_model.borrow_mut().take();
        drop(old);
        let Some(key) = keys.get(2) else { return };
        let Some(g) = animated_model_from_key(key) else { return };
        *t.barrel_ghost_model.borrow_mut() = Some(g.clone());
        let mut da = g.get_draw_attributes();
        da[0] |= 0x20;
        da[1] = 0.6f32.to_bits();
        da[2] = 1.0f32.to_bits();
        da[3] = 0.6f32.to_bits();
        da[4] = 0.5f32.to_bits();
        g.set_draw_attributes(&mut da);
        let third = this.automaton().models.borrow().get(2).cloned().expect("+0x1b0[2] (no count test)");
        let mut tr = identity_transform();
        third.get_transform(&mut tr);
        g.set_transform(&tr);
        if let Some(r) = renderer() {
            r.insert_model(as_instance(&g).as_ref());
        }
        let fresh = ModelProcessor::new();
        t.barrel_ghost_processor.borrow_mut().assign(&fresh);
        drop(fresh);
        let inst = as_instance(&g);
        t.barrel_ghost_processor.borrow_mut().set_model(inst.as_ref());
    }

    /// Removes the barrel ghost from the renderer if it is registered, then releases it. The barrel model processor is left as it is.
    pub fn shutdown_barrel_ghost_model(this: &dyn TankClass) {
        let t = this.tank();
        let Some(g) = t.barrel_ghost_model.borrow().clone() else { return };
        let r = renderer().expect("SL::spRenderer");
        if r.is_model_inserted(as_instance(&g).as_ref()) {
            r.remove_model(as_instance(&g).as_ref());
        }
        let old = t.barrel_ghost_model.borrow_mut().take();
        drop(old);
    }

    /// Returns early if the object's type is 0x496e5783 or 0x897f7ec2. Shuts the barrel ghost down when ghost models are off or when not driving with a ghost. When driving without a ghost, initialises it once the driven automaton stands in the tank's occupant manager cell. With a ghost, it follows the third model ([`Tank::follow_barrel_model`]).
    pub fn update_barrel_ghost_model(this: &dyn TankClass) {
        let occ = this.as_occupant().expect("+0x8");
        if occ.get_type() == GHOST_SKIP_TYPE_A && occ.get_type() == GHOST_SKIP_TYPE_B {
            return;
        }
        let t = this.tank();
        if sb_ghost_models_enabled() {
            let vm = ctx().vehicle_manager();
            let driving = vm.is_driving_mode();
            let had = t.barrel_ghost_model.borrow().is_some();
            if driving {
                if !had && !this.automaton().models.borrow().is_empty() {
                    // The interface lookup (0x98f9bf4) asks spVehicleManager for AutomataManagerInterface:
                    // the same object.
                    let vm_ref = vm.clone();
                    if let Some(pdv) = crate::automata::player_drive_view()
                        && vm_ref.is_driving_mode()
                        && let Some(st) = pdv.driven_automaton().and_then(|a| a.get_state())
                    {
                        let p = this.automaton().position.get();
                        let (mut cx, mut cz) = (0i32, 0i32);
                        ctx().occupant_manager().position_to_occupant_manager_cell(p.x, p.z, &mut cx, &mut cz);
                        let (sx, sz) = state_cell(&st);
                        if sx == cx && sz == cz && t.barrel_ghost_model.borrow().is_none() {
                            this.init_barrel_ghost_model();
                            return;
                        }
                    }
                }
                if t.barrel_ghost_model.borrow().is_none() {
                    return;
                }
                Self::follow_barrel_model(this);
                return;
            }
            if !had {
                return;
            }
        }
        this.shutdown_barrel_ghost_model();
    }

    /// With two or more models, takes the third model's transform, lowers it with [`lower_barrel_ghost`] using the model's bounds, and sets it on the ghost. The renderer moves the ghost and the processor's model is lit when present. With exactly two models the third index is out of range, so this returns early.
    fn follow_barrel_model(this: &dyn TankClass) {
        let third = {
            let models = this.automaton().models.borrow();
            if models.len() < 2 {
                return;
            }
            match models.get(2) {
                Some(m) => m.clone(),
                None => return,
            }
        };
        let t = this.tank();
        let mut tr = identity_transform();
        third.get_transform(&mut tr);
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        if let Some(m) = as_instance(&third) {
            m.get_bounds(&mut bb);
        }
        lower_barrel_ghost(&mut tr, &bb, view_utilities_camera_dir());
        let g = t.barrel_ghost_model.borrow().clone().expect("+0x4b0");
        g.set_transform(&tr);
        let r = renderer().expect("SL::spRenderer");
        r.move_model(as_instance(&g).as_ref());
        if t.barrel_ghost_processor.borrow().model.is_some() {
            let lm = lighting_manager();
            t.barrel_ghost_processor.borrow_mut().light_model(&*lm, false);
        }
    }
}

impl Drop for Tank {
    /// Tears down in order: the muzzle effect container (its map, then its model), the muzzle effect, the turret and barrel models, the barrel ghost processor and ghost, then the turret ghost processor and ghost. The vehicle base is dropped last.
    fn drop(&mut self) {
        let re = self.model_reg_effects.get_mut();
        drop(std::mem::take(&mut re.effects));
        drop(re.model.take());
        drop(self.muzzle_effect.get_mut().take());
        drop(self.barrel_model.get_mut().take());
        drop(self.turret_model.get_mut().take());
        drop(std::mem::replace(self.barrel_ghost_processor.get_mut(), ModelProcessor::new()));
        drop(self.barrel_ghost_model.get_mut().take());
        drop(std::mem::replace(self.turret_ghost_processor.get_mut(), ModelProcessor::new()));
        drop(self.turret_ghost_model.get_mut().take());
    }
}

#[cfg(test)]
mod tests_drive;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<TankState>();
    };

    #[test]
    fn default_state_has_no_model_indices() {
        let s = TankState::default();
        assert_eq!((s.turret_model_index, s.barrel_model_index), (None, None));
        assert!(!s.drive_commands_translated);
        assert_eq!((s.turret_angle, s.barrel_angle, s.barrel_velocity), (0.0, 0.0, 0.0));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let tank = Tank::new(crate::automata_leaves::new_vehicle_base());
        tank.put_turret_angle(tank.turret_angle() + 1.5);
        tank.put_barrel_model_index(Some(3));
        tank.put_drive_commands_translated(true);
        assert_eq!(
            (tank.turret_angle(), tank.barrel_model_index(), tank.drive_commands_translated()),
            (1.5, Some(3), true)
        );
        assert_eq!(TankControls::load(&tank).turret, 1.5);
    }
}
