//! Exists only in Avenue (visual quality; no original counterpart): the built-in depth relief post stage.
//!
//! Two passes, run after the mod post chain on what leaves the renderer for the window:
//!
//! 1. **Half-resolution contact AO** ([`DEPTH_AO_HALF_WGSL`], `R8Unorm`, `ceil(w/2) x ceil(h/2)`): for each
//!    half-resolution texel the full-resolution depth at its top-left pixel is taken back to view space through
//!    the camera's inverse projection, a normal is rebuilt from the closer neighbour on each axis, and 8 depth taps
//!    on a spiral (rotated per texel by a 2x2 pattern, so one 2x2 block covers 32 directions) measure how much of
//!    the hemisphere rises above the surface. Only taps within the AO radius in metres count, so a foreground
//!    silhouette far in front of distant ground never darkens it (no halos). The result is weighted towards
//!    upward-facing receivers (ground, streets, roofs): the pre-rendered building pictures already carry their
//!    own shading, so facades only get a small share.
//! 2. **One fused full-resolution pass** ([`DEPTH_RELIEF_COMPOSITE_WGSL`]): optional contrast adaptive
//!    sharpening on the cross of four neighbours, the AO upsampled with a 2x2 bilateral filter that rejects taps
//!    from another depth, an optional aerial haze in perspective views, and an optional soft-shoulder filmic
//!    curve, then written once.
//!
//! [`DepthReliefParams::default`] (all zero) is completely off: no pass, no texture, no pipeline. The renderer
//! never runs the stage in deterministic runs or inside a readback scope (region thumbnails, snapshots and the
//! game's own reads see the base pixels), and the colour target the game reads is never written.

use std::borrow::Cow;

use super::shaders::FrameBlock;

/// The AO radius used when [`DepthReliefParams::ao_radius_m`] is 0 (unset), in metres.
pub const DEFAULT_AO_RADIUS_M: f32 = 4.0;
/// The smallest AO radius a set radius is held to, in metres.
pub const MIN_AO_RADIUS_M: f32 = 0.5;
/// The largest AO radius a set radius is held to, in metres.
pub const MAX_AO_RADIUS_M: f32 = 32.0;

/// Occlusion below this cosine of the elevation of a tap above the surface is ignored (flat ground rebuilt
/// from depth is never perfectly flat).
const AO_BIAS: f32 = 0.12;
/// The share of the occlusion a vertical receiver (a facade) keeps; upward-facing receivers keep all of it.
const AO_FACADE_WEIGHT: f32 = 0.2;
/// How dark the deepest contact shadow gets at full strength (linear light: 1 - this).
const AO_MAX_DARKENING: f32 = 0.6;
/// Scales the mean tap occlusion to 0..1: a wall beside a street can only fill half the hemisphere.
const AO_GAIN: f32 = 2.0;

/// Slope of the filmic curve at black (below 1: shadows deepen slightly, never crushed).
pub const FILMIC_TOE_SLOPE: f32 = 0.9;
/// Slope of the filmic curve at its pivot (above 1: a little mid-tone contrast).
pub const FILMIC_MID_SLOPE: f32 = 1.1;
/// Slope of the filmic curve at white (below 1: the soft shoulder).
pub const FILMIC_SHOULDER_SLOPE: f32 = 0.7;
/// The display value the filmic curve leaves unchanged (about perceptual mid grey).
pub const FILMIC_PIVOT: f32 = 0.42;

/// Haze colour: a pale sky blue-grey.
const HAZE_COLOR: [f32; 3] = [0.70, 0.77, 0.86];
/// Distance from the eye where the haze starts, metres.
const HAZE_START_M: f32 = 120.0;
/// Distance over which the haze reaches 63% of its maximum, metres.
const HAZE_SCALE_M: f32 = 1800.0;
/// The most haze a pixel takes at full strength.
const HAZE_MAX: f32 = 0.45;

/// The relief stage's settings. Every strength is 0..1; [`Default`] (all zero) turns the stage off entirely.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DepthReliefParams {
    /// How strong the ground contact AO is (0: no AO pass and no half-resolution target).
    pub ao_strength: f32,
    /// The AO radius in metres; 0 means [`DEFAULT_AO_RADIUS_M`], anything else is held to
    /// [`MIN_AO_RADIUS_M`]..[`MAX_AO_RADIUS_M`].
    pub ao_radius_m: f32,
    /// How much of the soft-shoulder filmic curve is mixed in.
    pub filmic_strength: f32,
    /// Contrast adaptive sharpening strength.
    pub cas_strength: f32,
    /// Aerial haze towards a pale sky colour with the distance from the eye (perspective views only).
    pub aerial_strength: f32,
}

/// `v` as a strength: NaN and negatives are 0, anything above 1 is 1.
fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

impl DepthReliefParams {
    /// The same settings with every value in range: strengths in 0..1 (NaN is 0), a radius that is not a
    /// positive finite number is 0 (the default radius), any other held to the radius limits.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let r = self.ao_radius_m;
        let ao_radius_m = if r.is_finite() && r > 0.0 { r.clamp(MIN_AO_RADIUS_M, MAX_AO_RADIUS_M) } else { 0.0 };
        Self {
            ao_strength: unit(self.ao_strength),
            ao_radius_m,
            filmic_strength: unit(self.filmic_strength),
            cas_strength: unit(self.cas_strength),
            aerial_strength: unit(self.aerial_strength),
        }
    }

    /// Whether any part of the stage runs (a radius alone turns nothing on).
    pub fn is_active(&self) -> bool {
        let s = self.sanitized();
        s.ao_strength > 0.0 || s.filmic_strength > 0.0 || s.cas_strength > 0.0 || s.aerial_strength > 0.0
    }

    /// Whether the AO pass runs (and its half-resolution target exists).
    pub fn ao_active(&self) -> bool {
        self.sanitized().ao_strength > 0.0
    }

    /// The radius the AO pass uses, in metres.
    pub fn effective_ao_radius(&self) -> f32 {
        match self.sanitized().ao_radius_m {
            0.0 => DEFAULT_AO_RADIUS_M,
            r => r,
        }
    }
}

/// The half-resolution AO target's size for a `width` x `height` target (rounded up, at least 1).
pub fn half_size(width: u32, height: u32) -> (u32, u32) {
    (width.div_ceil(2).max(1), height.div_ceil(2).max(1))
}

/// The filmic curve both shaders apply, per channel on display values in 0..1: two cubic Hermite segments
/// through (0, 0), ([`FILMIC_PIVOT`], [`FILMIC_PIVOT`]) and (1, 1) with the toe, mid and shoulder slopes. Black,
/// white and the pivot stay where they are; the CPU twin of `relief_filmic` for tests and tools.
pub fn filmic_curve(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let p = FILMIC_PIVOT;
    let (a, b, ya, yb, ma, mb) = if x < p {
        (0.0, p, 0.0, p, FILMIC_TOE_SLOPE, FILMIC_MID_SLOPE)
    } else {
        (p, 1.0, p, 1.0, FILMIC_MID_SLOPE, FILMIC_SHOULDER_SLOPE)
    };
    let d = b - a;
    let t = (x - a) / d;
    let (t2, t3) = (t * t, t * t * t);
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    h00 * ya + h10 * d * ma + h01 * yb + h11 * d * mb
}

/// What both modules share: the uniform block, its two bindings (block and depth), the full-screen
/// triangle and the view-space reconstruction.
macro_rules! relief_common {
    () => {
        "// Built-in depth relief (wgpu_driver/depth_ao.rs).
struct Relief {
    // GL projection (clip depth -w..w) and its inverse, column-major.
    proj: mat4x4<f32>,
    inv_proj: mat4x4<f32>,
    // (full width, full height, half width, half height)
    size: vec4<f32>,
    // (AO strength, AO radius m, largest AO radius in full pixels, perspective 1 / orthographic 0)
    ao: vec4<f32>,
    // (tap bias, facade weight, deepest darkening, gain)
    ao_shape: vec4<f32>,
    // (world up in view space, AO on 1 / off 0)
    up: vec4<f32>,
    // (filmic strength, sharpening strength, aerial haze strength, 0)
    look: vec4<f32>,
    // filmic curve: (toe slope, mid slope, shoulder slope, pivot)
    curve: vec4<f32>,
    // (haze rgb, haze start m)
    haze: vec4<f32>,
    // (haze scale m, most haze, 0, 0)
    haze_shape: vec4<f32>,
};

@group(0) @binding(0) var<uniform> relief: Relief;
@group(0) @binding(1) var relief_depth: texture_depth_2d;

struct ReliefOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_relief(@builtin(vertex_index) i: u32) -> ReliefOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: ReliefOut;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

fn relief_clamp_px(px: vec2<i32>) -> vec2<i32> {
    let dims = vec2<i32>(textureDimensions(relief_depth));
    return clamp(px, vec2<i32>(0), dims - 1);
}

// The depth buffer at full-resolution pixel `px` (held to the target).
fn relief_load_depth(px: vec2<i32>) -> f32 {
    return textureLoad(relief_depth, relief_clamp_px(px), 0);
}

// The view-space (GL eye space, metres) position of full-resolution pixel `px` whose depth is `d`.
fn relief_view_pos(px: vec2<i32>, d: f32) -> vec3<f32> {
    let uv = (vec2<f32>(px) + 0.5) / relief.size.xy;
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d * 2.0 - 1.0, 1.0);
    let v = relief.inv_proj * ndc;
    return v.xyz / v.w;
}

// The view-space position at pixel `px` (held to the target).
fn relief_pos_at(px: vec2<i32>) -> vec3<f32> {
    let q = relief_clamp_px(px);
    return relief_view_pos(q, textureLoad(relief_depth, q, 0));
}
"
    };
}

/// The half-resolution contact AO pass (entry points `vs_relief` and `fs_ao`; binding 0 the [`ReliefUniform`],
/// binding 1 the `Depth32Float` target). Writes the occlusion (0 open .. 1 fully occluded) to an `R8Unorm` target.
pub const DEPTH_AO_HALF_WGSL: &str = concat!(
    relief_common!(),
    "
const RELIEF_TAPS: u32 = 8u;
// 5/8 of a turn per tap: the 8 taps of a texel point 45 degrees apart.
const RELIEF_SPIRAL_STEP: f32 = 3.9269908;
// A 2x2 block of texels turns its spirals 11.25 degrees apart: 32 directions in all.
const RELIEF_ROTATE_STEP: f32 = 0.19634954;

// The surface normal at pixel `c` (position `p`), from the neighbour closer in depth on each axis, facing
// the eye.
fn relief_normal(c: vec2<i32>, p: vec3<f32>) -> vec3<f32> {
    let pr = relief_pos_at(c + vec2<i32>(1, 0));
    let pl = relief_pos_at(c - vec2<i32>(1, 0));
    let pd = relief_pos_at(c + vec2<i32>(0, 1));
    let pu = relief_pos_at(c - vec2<i32>(0, 1));
    let dx = select(p - pl, pr - p, abs(pr.z - p.z) < abs(p.z - pl.z));
    let dy = select(p - pu, pd - p, abs(pd.z - p.z) < abs(p.z - pu.z));
    let to_eye = select(vec3<f32>(0.0, 0.0, 1.0), normalize(-p), relief.ao.w > 0.5);
    let cr = cross(dx, dy);
    let len = length(cr);
    var n = select(to_eye, cr / max(len, 1e-20), len > 1e-12);
    if (dot(n, to_eye) < 0.0) {
        n = -n;
    }
    return n;
}

@fragment
fn fs_ao(in: ReliefOut) -> @location(0) vec4<f32> {
    let hp = vec2<i32>(floor(in.pos.xy));
    let c = relief_clamp_px(hp * 2);
    let d = textureLoad(relief_depth, c, 0);
    if (d >= 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let p = relief_view_pos(c, d);
    let n = relief_normal(c, p);
    // Full-resolution pixels per metre at this depth (w = 1 in an orthographic view).
    let w = relief.proj[0][3] * p.x + relief.proj[1][3] * p.y + relief.proj[2][3] * p.z + relief.proj[3][3];
    let px_per_m = abs(relief.proj[0][0] / max(abs(w), 1e-6)) * 0.5 * relief.size.x;
    let radius = relief.ao.y;
    let r_px = min(radius * px_per_m, relief.ao.z);
    // Fades out where the radius covers only a pixel or two.
    let fade = clamp((r_px - 2.0) * 0.25, 0.0, 1.0);
    if (fade <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let b = vec2<u32>(hp) & vec2<u32>(1u);
    let k = f32((b.x * 2u + b.y * 3u) & 3u);
    let dims = vec2<i32>(textureDimensions(relief_depth));
    let r2 = radius * radius;
    var occ = 0.0;
    for (var i = 0u; i < RELIEF_TAPS; i++) {
        let along = (f32(i) + (k + 0.5) * 0.25) / f32(RELIEF_TAPS);
        let angle = f32(i) * RELIEF_SPIRAL_STEP + k * RELIEF_ROTATE_STEP;
        let sp = c + vec2<i32>(round(vec2<f32>(cos(angle), sin(angle)) * (along * r_px)));
        if (any(sp < vec2<i32>(0)) || any(sp >= dims)) {
            continue;
        }
        let sd = textureLoad(relief_depth, sp, 0);
        if (sd >= 1.0) {
            continue;
        }
        let v = relief_view_pos(sp, sd) - p;
        let vv = dot(v, v);
        // Farther than the radius in 3D (a silhouette far in front, a wall far behind): no contact.
        if (vv >= r2) {
            continue;
        }
        let cos_v = dot(v, n) * inverseSqrt(vv + 1e-4);
        occ += max(cos_v - relief.ao_shape.x, 0.0) * (1.0 - vv / r2);
    }
    let ground = mix(relief.ao_shape.y, 1.0, smoothstep(0.45, 0.85, dot(n, relief.up.xyz)));
    let o = clamp(occ / f32(RELIEF_TAPS) / (1.0 - relief.ao_shape.x) * relief.ao_shape.w, 0.0, 1.0);
    return vec4<f32>(o * ground * fade, 0.0, 0.0, 1.0);
}
"
);

/// The fused full-resolution pass (entry points `vs_relief` and `fs_composite`; bindings 0 the
/// [`ReliefUniform`], 1 the `Depth32Float` target, 2 the colour to grade, 3 the half-resolution AO).
pub const DEPTH_RELIEF_COMPOSITE_WGSL: &str = concat!(
    relief_common!(),
    "
@group(0) @binding(2) var relief_color: texture_2d<f32>;
@group(0) @binding(3) var relief_ao: texture_2d<f32>;

fn relief_color_at(px: vec2<i32>) -> vec3<f32> {
    let dims = vec2<i32>(textureDimensions(relief_color));
    return textureLoad(relief_color, clamp(px, vec2<i32>(0), dims - 1), 0).rgb;
}

// Contrast adaptive sharpening on the cross of four neighbours (the built-in CAS preset's rule): the weight
// shrinks where the local range already reaches 0 or 1, so edges gain contrast without clipping or ringing.
fn relief_cas(px: vec2<i32>, c: vec3<f32>, strength: f32) -> vec3<f32> {
    let n = relief_color_at(px + vec2<i32>(0, -1));
    let w = relief_color_at(px + vec2<i32>(-1, 0));
    let e = relief_color_at(px + vec2<i32>(1, 0));
    let s = relief_color_at(px + vec2<i32>(0, 1));
    let lo = min(c, min(min(n, w), min(e, s)));
    let hi = max(c, max(max(n, w), max(e, s)));
    let amp = sqrt(clamp(min(lo, vec3<f32>(1.0) - hi) / max(hi, vec3<f32>(1.0e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
    let k = -amp / mix(8.0, 5.0, strength);
    return clamp((c + (n + w + e + s) * k) / (vec3<f32>(1.0) + 4.0 * k), vec3<f32>(0.0), vec3<f32>(1.0));
}

// One cubic Hermite segment from (a, ya) with slope ma to (b, yb) with slope mb, at x.
fn relief_hermite(x: vec3<f32>, a: f32, b: f32, ya: f32, yb: f32, ma: f32, mb: f32) -> vec3<f32> {
    let d = b - a;
    let t = (x - vec3<f32>(a)) / d;
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    return h00 * ya + h10 * (d * ma) + h01 * yb + h11 * (d * mb);
}

// The soft-shoulder filmic curve per channel: black, white and the pivot stay; a gentle toe, a little
// mid-tone contrast and a soft roll-off into the highlights.
fn relief_filmic(x: vec3<f32>) -> vec3<f32> {
    let c = relief.curve;
    let v = clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
    let lower = relief_hermite(v, 0.0, c.w, 0.0, c.w, c.x, c.y);
    let upper = relief_hermite(v, c.w, 1.0, c.w, 1.0, c.y, c.z);
    return select(upper, lower, v < vec3<f32>(c.w));
}

// The half-resolution occlusion at full-resolution pixel `px` (view depth `z`): the 2x2 bilinear taps,
// each weighted down by how far its own depth lies from `z`; the closest tap when all are rejected.
fn relief_upsampled_ao(px: vec2<i32>, z: f32) -> f32 {
    let hdims = vec2<i32>(textureDimensions(relief_ao));
    let hp = (vec2<f32>(px) + 0.5) * 0.5 - 0.5;
    let base = vec2<i32>(floor(hp));
    let f = hp - floor(hp);
    let tol = 0.5 * relief.ao.y + select(0.0, 0.03 * abs(z), relief.ao.w > 0.5);
    var sum = 0.0;
    var wsum = 0.0;
    var best = 0.0;
    var best_dz = 3.0e38;
    for (var i = 0; i < 4; i++) {
        let o = vec2<i32>(i & 1, i >> 1u);
        let t = clamp(base + o, vec2<i32>(0), hdims - 1);
        let a = textureLoad(relief_ao, t, 0).r;
        let q = relief_clamp_px(t * 2);
        let td = textureLoad(relief_depth, q, 0);
        let dz = select(3.0e38, abs(relief_view_pos(q, td).z - z), td < 1.0);
        let wb = mix(1.0 - f.x, f.x, f32(o.x)) * mix(1.0 - f.y, f.y, f32(o.y));
        let wd = clamp(1.0 - dz / tol, 0.0, 1.0);
        sum += a * wb * wd;
        wsum += wb * wd;
        if (dz < best_dz) {
            best_dz = dz;
            best = a;
        }
    }
    return select(best, sum / max(wsum, 1e-6), wsum > 1e-4);
}

@fragment
fn fs_composite(in: ReliefOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(floor(in.pos.xy));
    let dims = vec2<i32>(textureDimensions(relief_color));
    let src = textureLoad(relief_color, clamp(px, vec2<i32>(0), dims - 1), 0);
    var rgb = src.rgb;
    if (relief.look.y > 0.0) {
        rgb = relief_cas(px, rgb, relief.look.y);
    }
    let ao_on = relief.up.w > 0.5;
    let haze_on = relief.look.z > 0.0;
    if (ao_on || haze_on) {
        let d = relief_load_depth(px);
        if (d < 1.0) {
            let p = relief_view_pos(relief_clamp_px(px), d);
            if (ao_on) {
                let o = relief_upsampled_ao(px, p.z);
                let vis = 1.0 - relief.ao.x * relief.ao_shape.z * o;
                // The occlusion darkens linear light; on display values that is its square root.
                rgb = rgb * sqrt(max(vis, 0.0));
            }
            if (haze_on) {
                let dist = length(p);
                let h = relief.look.z * relief.haze_shape.y
                    * (1.0 - exp(-max(dist - relief.haze.w, 0.0) / relief.haze_shape.x));
                rgb = mix(rgb, relief.haze.rgb, h);
            }
        }
    }
    if (relief.look.x > 0.0) {
        rgb = mix(rgb, relief_filmic(rgb), relief.look.x);
    }
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), src.a);
}
"
);

/// Parses and validates a relief module with naga (the same checks the mod shaders get: every validation
/// flag, no extra capabilities); the error as text.
pub fn validate_relief_wgsl(source: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
}

/// The relief stage's uniform block (`Relief` in WGSL; every member 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ReliefUniform {
    pub proj: [[f32; 4]; 4],
    pub inv_proj: [[f32; 4]; 4],
    pub size: [f32; 4],
    pub ao: [f32; 4],
    pub ao_shape: [f32; 4],
    pub up: [f32; 4],
    pub look: [f32; 4],
    pub curve: [f32; 4],
    pub haze: [f32; 4],
    pub haze_shape: [f32; 4],
}

/// Size of [`ReliefUniform`] (and of `Relief` in WGSL).
pub const RELIEF_UNIFORM_SIZE: u64 = std::mem::size_of::<ReliefUniform>() as u64;
const _: () = assert!(RELIEF_UNIFORM_SIZE == 256);

const IDENTITY: [[f32; 4]; 4] =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `a * b` of column-major matrices.
fn mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

/// The camera the frame block describes, when it is a real one: its projection is not the identity (the host
/// never set it), every value is finite, and `inv_proj` is its inverse. Some(perspective).
pub fn frame_camera(frame: &FrameBlock) -> Option<bool> {
    let finite = |m: &[[f32; 4]; 4]| m.iter().flatten().all(|v| v.is_finite());
    if frame.proj == IDENTITY || !finite(&frame.proj) || !finite(&frame.inv_proj) {
        return None;
    }
    let prod = mul(&frame.proj, &frame.inv_proj);
    let exact = prod
        .iter()
        .enumerate()
        .all(|(c, col)| col.iter().enumerate().all(|(r, v)| (v - if c == r { 1.0 } else { 0.0 }).abs() < 1e-3));
    exact.then_some(frame.proj[2][3].abs() > 0.5)
}

impl ReliefUniform {
    /// The block for `params` on a `size` target seen through `frame`'s camera. AO and haze stay off without a
    /// real camera ([`frame_camera`]); the haze also needs a perspective view.
    // The frame block is read whole; the caller keeps its copy.
    #[allow(clippy::cast_precision_loss)]
    pub fn new(params: DepthReliefParams, frame: &FrameBlock, size: (u32, u32)) -> Self {
        let p = params.sanitized();
        let camera = frame_camera(frame);
        let perspective = camera == Some(true);
        let ao_on = camera.is_some() && p.ao_strength > 0.0;
        let (hw, hh) = half_size(size.0, size.1);
        let up = frame.view[1];
        let len = (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt();
        let up = if len > 1e-6 && len.is_finite() { [up[0] / len, up[1] / len, up[2] / len] } else { [0.0, 1.0, 0.0] };
        let max_px = (0.06 * size.1 as f32).clamp(8.0, 160.0);
        let haze = HAZE_COLOR;
        Self {
            proj: frame.proj,
            inv_proj: frame.inv_proj,
            size: [size.0 as f32, size.1 as f32, hw as f32, hh as f32],
            ao: [p.ao_strength, p.effective_ao_radius(), max_px, if perspective { 1.0 } else { 0.0 }],
            ao_shape: [AO_BIAS, AO_FACADE_WEIGHT, AO_MAX_DARKENING, AO_GAIN],
            up: [up[0], up[1], up[2], if ao_on { 1.0 } else { 0.0 }],
            look: [p.filmic_strength, p.cas_strength, if perspective { p.aerial_strength } else { 0.0 }, 0.0],
            curve: [FILMIC_TOE_SLOPE, FILMIC_MID_SLOPE, FILMIC_SHOULDER_SLOPE, FILMIC_PIVOT],
            haze: [haze[0], haze[1], haze[2], HAZE_START_M],
            haze_shape: [HAZE_SCALE_M, HAZE_MAX, 0.0, 0.0],
        }
    }

    /// Whether the AO pass runs for this block.
    pub fn ao_on(&self) -> bool {
        self.up[3] > 0.5
    }
}

/// What one run of the stage reads: the colour to grade, the depth target and its size, and the frame block
/// with the camera.
pub(crate) struct ReliefInputs<'a> {
    pub src: &'a wgpu::Texture,
    pub depth: &'a wgpu::Texture,
    pub size: (u32, u32),
    pub frame: &'a FrameBlock,
}

/// The pipelines and layouts, made on the first active frame and kept.
struct Pipelines {
    ao_bgl: wgpu::BindGroupLayout,
    comp_bgl: wgpu::BindGroupLayout,
    ao: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    /// A 1x1 "no occlusion" AO texture the composite binds while the AO pass is off.
    no_ao: wgpu::TextureView,
}

/// The half-resolution AO target.
struct HalfTarget {
    size: (u32, u32),
    view: wgpu::TextureView,
    /// Bumped at every new target, so cached bind groups that hold the old one are dropped.
    generation: u64,
}

/// The stage's output ring: two textures used in turn, so the one handed to the window or compositor is not
/// the one the next frame writes.
struct Outputs {
    size: (u32, u32),
    tex: [wgpu::Texture; 2],
    view: [wgpu::TextureView; 2],
    next: usize,
}

/// A composite bind group for one colour source and depth target.
struct CompositeGroup {
    src: wgpu::Texture,
    depth: wgpu::Texture,
    half_generation: u64,
    group: wgpu::BindGroup,
}

/// The renderer's relief stage: the settings and the GPU objects they need. Nothing on the GPU while
/// inactive; no half-resolution target while the AO is off.
pub(crate) struct DepthRelief {
    params: DepthReliefParams,
    pipelines: Option<Pipelines>,
    half: Option<HalfTarget>,
    out: Option<Outputs>,
    /// The AO bind group and the depth target it reads.
    ao_group: Option<(wgpu::Texture, u64, wgpu::BindGroup)>,
    groups: Vec<CompositeGroup>,
    generation: u64,
}

impl Default for DepthRelief {
    fn default() -> Self {
        Self::new()
    }
}

impl DepthRelief {
    /// An inactive stage: default settings, nothing on the GPU.
    pub fn new() -> Self {
        Self {
            params: DepthReliefParams::default(),
            pipelines: None,
            half: None,
            out: None,
            ao_group: None,
            groups: Vec::new(),
            generation: 0,
        }
    }

    /// The settings (sanitized).
    pub fn params(&self) -> DepthReliefParams {
        self.params
    }

    /// New settings, sanitized. Turning the AO off drops its target; turning everything off drops every
    /// texture (the pipelines stay, they hold no frame-sized memory).
    pub fn set_params(&mut self, params: DepthReliefParams) {
        self.params = params.sanitized();
        if !self.params.ao_active() {
            self.drop_half();
        }
        if !self.params.is_active() {
            self.out = None;
            self.groups.clear();
            self.ao_group = None;
        }
    }

    /// Whether the settings turn any part of the stage on.
    pub fn is_active(&self) -> bool {
        self.params.is_active()
    }

    /// The half-resolution AO target's size while it exists.
    pub fn half_target_size(&self) -> Option<(u32, u32)> {
        self.half.as_ref().map(|h| h.size)
    }

    /// The output ring's size while it exists.
    pub fn output_size(&self) -> Option<(u32, u32)> {
        self.out.as_ref().map(|o| o.size)
    }

    fn drop_half(&mut self) {
        if self.half.take().is_some() {
            self.groups.clear();
            self.ao_group = None;
        }
    }

    /// Encodes the stage into `enc` (the AO pass when on, then the fused pass) and answers the texture it
    /// writes; None while inactive. `timestamps` (a query set of two) gets the first pass's start and the last
    /// pass's end.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        inputs: &ReliefInputs<'_>,
        timestamps: Option<&wgpu::QuerySet>,
    ) -> Option<wgpu::Texture> {
        if !self.params.is_active() || inputs.size.0 == 0 || inputs.size.1 == 0 {
            return None;
        }
        let block = ReliefUniform::new(self.params, inputs.frame, inputs.size);
        let pipelines = self.pipelines.get_or_insert_with(|| Pipelines::new(device, queue));
        queue.write_buffer(&pipelines.uniform, 0, bytemuck::bytes_of(&block));
        let ao_on = block.ao_on();
        if ao_on {
            let half = half_size(inputs.size.0, inputs.size.1);
            if self.half.as_ref().is_none_or(|h| h.size != half) {
                self.generation += 1;
                self.half = Some(HalfTarget::new(device, half, self.generation));
                self.groups.clear();
            }
        } else {
            self.drop_half();
        }
        if self.out.as_ref().is_none_or(|o| o.size != inputs.size) {
            self.out = Some(Outputs::new(device, inputs.size));
        }
        let pipelines = self.pipelines.as_ref()?;
        let depth_view = |d: &wgpu::Texture| {
            d.create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() })
        };
        // The AO pass.
        let mut first = true;
        if let Some(half) = &self.half {
            if self.ao_group.as_ref().is_none_or(|(d, g, _)| d != inputs.depth || *g != half.generation) {
                let dv = depth_view(inputs.depth);
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("depth relief AO"),
                    layout: &pipelines.ao_bgl,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: pipelines.uniform.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&dv) },
                    ],
                });
                self.ao_group = Some((inputs.depth.clone(), half.generation, group));
            }
            let (_, _, group) = self.ao_group.as_ref()?;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth relief AO"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &half.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: timestamps.map(|q| wgpu::RenderPassTimestampWrites {
                    query_set: q,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.ao);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
            first = false;
        }
        // The fused pass.
        let half_generation = self.half.as_ref().map_or(0, |h| h.generation);
        let found = self
            .groups
            .iter()
            .position(|g| g.src == *inputs.src && g.depth == *inputs.depth && g.half_generation == half_generation);
        let at = if let Some(i) = found {
            i
        } else {
            let dv = depth_view(inputs.depth);
            let sv = inputs.src.create_view(&wgpu::TextureViewDescriptor::default());
            let ao_view = self.half.as_ref().map_or(&pipelines.no_ao, |h| &h.view);
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("depth relief composite"),
                layout: &pipelines.comp_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: pipelines.uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&dv) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&sv) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(ao_view) },
                ],
            });
            // The colour source alternates between at most a few textures (the scene target, a mod post
            // chain's two targets): a short list is enough.
            if self.groups.len() >= 4 {
                self.groups.remove(0);
            }
            self.groups.push(CompositeGroup {
                src: inputs.src.clone(),
                depth: inputs.depth.clone(),
                half_generation,
                group,
            });
            self.groups.len() - 1
        };
        let out = self.out.as_mut()?;
        let slot = out.next;
        out.next = (slot + 1) % 2;
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth relief composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out.view[slot],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: timestamps.map(|q| wgpu::RenderPassTimestampWrites {
                    query_set: q,
                    beginning_of_pass_write_index: first.then_some(0),
                    end_of_pass_write_index: Some(1),
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.composite);
            pass.set_bind_group(0, &self.groups[at].group, &[]);
            pass.draw(0..3, 0..1);
        }
        Some(out.tex[slot].clone())
    }
}

impl Pipelines {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(RELIEF_UNIFORM_SIZE),
            },
            count: None,
        };
        let depth_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let float_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let ao_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("depth relief AO"),
            entries: &[uniform_entry, depth_entry],
        });
        let comp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("depth relief composite"),
            entries: &[uniform_entry, depth_entry, float_entry(2), float_entry(3)],
        });
        let pipeline =
            |label: &str, source: &'static str, fs: &str, bgl: &wgpu::BindGroupLayout, format: wgpu::TextureFormat| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(source)),
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(label),
                    bind_group_layouts: &[Some(bgl)],
                    immediate_size: 0,
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs_relief"),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(fs),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        targets: &[Some(format.into())],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let ao = pipeline("depth relief AO", DEPTH_AO_HALF_WGSL, "fs_ao", &ao_bgl, wgpu::TextureFormat::R8Unorm);
        let composite = pipeline(
            "depth relief composite",
            DEPTH_RELIEF_COMPOSITE_WGSL,
            "fs_composite",
            &comp_bgl,
            super::render::COLOR_FORMAT,
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("depth relief"),
            size: RELIEF_UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let no_ao = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth relief no AO"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            no_ao.as_image_copy(),
            &[0],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: None, rows_per_image: None },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let no_ao = no_ao.create_view(&wgpu::TextureViewDescriptor::default());
        Self { ao_bgl, comp_bgl, ao, composite, uniform, no_ao }
    }
}

impl HalfTarget {
    fn new(device: &wgpu::Device, size: (u32, u32), generation: u64) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth relief AO (half resolution)"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Self { size, view, generation }
    }
}

impl Outputs {
    fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let make = || {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth relief output"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: super::render::COLOR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let tex = [make(), make()];
        let view = [
            tex[0].create_view(&wgpu::TextureViewDescriptor::default()),
            tex[1].create_view(&wgpu::TextureViewDescriptor::default()),
        ];
        Self { size, tex, view, next: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: the default settings run nothing, and neither does a radius alone; any strength turns the
    /// stage on, and only the AO strength turns the AO pass on. Why: port-only; the stage is opt-in and costs
    /// nothing while off.
    #[test]
    fn default_is_off_and_strengths_turn_parts_on() {
        let d = DepthReliefParams::default();
        assert!(!d.is_active() && !d.ao_active());
        assert!(!DepthReliefParams { ao_radius_m: 8.0, ..d }.is_active());
        for p in [
            DepthReliefParams { filmic_strength: 0.3, ..d },
            DepthReliefParams { cas_strength: 0.3, ..d },
            DepthReliefParams { aerial_strength: 0.3, ..d },
        ] {
            assert!(p.is_active() && !p.ao_active(), "{p:?}");
        }
        let ao = DepthReliefParams { ao_strength: 0.5, ..d };
        assert!(ao.is_active() && ao.ao_active());
    }

    /// Behaviour: NaN and negative strengths become 0, strengths above 1 become 1, an invalid radius means the
    /// default one and a valid radius is held to its limits. Why: port-only; a settings file or a mod can hand
    /// in anything, and the shader must never see a NaN.
    #[test]
    fn sanitize_holds_every_value_in_range() {
        let p = DepthReliefParams {
            ao_strength: f32::NAN,
            ao_radius_m: f32::NAN,
            filmic_strength: -0.5,
            cas_strength: 7.0,
            aerial_strength: f32::INFINITY,
        }
        .sanitized();
        assert_eq!(
            p,
            DepthReliefParams {
                ao_strength: 0.0,
                ao_radius_m: 0.0,
                filmic_strength: 0.0,
                cas_strength: 1.0,
                aerial_strength: 1.0
            }
        );
        let r = |v: f32| DepthReliefParams { ao_strength: 1.0, ao_radius_m: v, ..Default::default() };
        assert_eq!(r(0.0).effective_ao_radius(), DEFAULT_AO_RADIUS_M);
        assert_eq!(r(-3.0).effective_ao_radius(), DEFAULT_AO_RADIUS_M);
        assert_eq!(r(f32::INFINITY).effective_ao_radius(), DEFAULT_AO_RADIUS_M);
        assert_eq!(r(0.01).effective_ao_radius(), MIN_AO_RADIUS_M);
        assert_eq!(r(1000.0).effective_ao_radius(), MAX_AO_RADIUS_M);
        assert_eq!(r(6.0).effective_ao_radius(), 6.0);
        assert_eq!(p.sanitized(), p, "sanitizing is idempotent");
    }

    /// Behaviour: the half-resolution target rounds up and is never empty. Why: port-only; an odd target must
    /// still have a texel under its last column and row.
    #[test]
    fn half_size_rounds_up() {
        assert_eq!(half_size(1920, 1080), (960, 540));
        assert_eq!(half_size(1281, 721), (641, 361));
        assert_eq!(half_size(1, 1), (1, 1));
        assert_eq!(half_size(0, 0), (1, 1));
    }

    /// Behaviour: the filmic curve keeps black, white and its pivot, rises everywhere, stays within a few
    /// percent of the input, deepens the darkest shadows by at most 10% and rolls the highlights off with a
    /// slope below 1. Why: port-only; the grade must be subtle and never crush the game's pre-rendered shadows.
    #[test]
    fn filmic_curve_is_subtle_and_monotone() {
        assert!(filmic_curve(0.0).abs() < 1e-6);
        assert!((filmic_curve(1.0) - 1.0).abs() < 1e-6);
        assert!((filmic_curve(FILMIC_PIVOT) - FILMIC_PIVOT).abs() < 1e-6);
        let mut last = -1.0;
        for i in 0..=1000 {
            let x = i as f32 / 1000.0;
            let y = filmic_curve(x);
            assert!(y > last, "rises at {x}");
            assert!((y - x).abs() <= 0.035, "subtle at {x}: {y}");
            last = y;
        }
        for x in [0.02f32, 0.05, 0.1] {
            assert!(filmic_curve(x) >= 0.9 * x, "no crush at {x}");
        }
        let slope = (filmic_curve(1.0) - filmic_curve(0.99)) / 0.01;
        assert!(slope < 1.0 && slope > 0.4, "soft shoulder: {slope}");
    }

    /// Behaviour: the AO and the haze need a real camera (a projection the host set, with its inverse); the
    /// haze also needs a perspective one, the filmic curve and the sharpening need none. Why: port-only; without
    /// the camera depth cannot be turned into metres.
    #[test]
    fn ao_and_haze_need_a_real_camera() {
        let p = DepthReliefParams {
            ao_strength: 1.0,
            ao_radius_m: 0.0,
            filmic_strength: 0.5,
            cas_strength: 0.25,
            aerial_strength: 0.5,
        };
        let none = ReliefUniform::new(p, &FrameBlock::default(), (64, 48));
        assert!(!none.ao_on());
        assert_eq!(none.look, [0.5, 0.25, 0.0, 0.0]);
        assert_eq!(none.size, [64.0, 48.0, 32.0, 24.0]);
        assert_eq!(none.ao[1], DEFAULT_AO_RADIUS_M);

        // glFrustum(-1, 1, -1, 1, 1, 100) and its inverse.
        let (n, f) = (1.0f32, 100.0f32);
        let proj = [
            [n, 0.0, 0.0, 0.0],
            [0.0, n, 0.0, 0.0],
            [0.0, 0.0, -(f + n) / (f - n), -1.0],
            [0.0, 0.0, -2.0 * f * n / (f - n), 0.0],
        ];
        let inv_proj = [
            [1.0 / n, 0.0, 0.0, 0.0],
            [0.0, 1.0 / n, 0.0, 0.0],
            [0.0, 0.0, 0.0, -(f - n) / (2.0 * f * n)],
            [0.0, 0.0, -1.0, (f + n) / (2.0 * f * n)],
        ];
        let frame = FrameBlock { proj, inv_proj, ..FrameBlock::default() };
        assert_eq!(frame_camera(&frame), Some(true));
        let persp = ReliefUniform::new(p, &frame, (64, 48));
        assert!(persp.ao_on());
        assert_eq!(persp.ao[3], 1.0);
        assert_eq!(persp.look[2], 0.5);
        assert_eq!(persp.up, [0.0, 1.0, 0.0, 1.0]);

        // glOrtho(-2, 2, -2, 2, 1, 10): AO yes, haze no.
        let ortho =
            [[0.5, 0.0, 0.0, 0.0], [0.0, 0.5, 0.0, 0.0], [0.0, 0.0, -2.0 / 9.0, 0.0], [0.0, 0.0, -11.0 / 9.0, 1.0]];
        let inv_ortho = [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, -4.5, 0.0], [0.0, 0.0, -5.5, 1.0]];
        let frame = FrameBlock { proj: ortho, inv_proj: inv_ortho, ..FrameBlock::default() };
        assert_eq!(frame_camera(&frame), Some(false));
        let o = ReliefUniform::new(p, &frame, (64, 48));
        assert!(o.ao_on());
        assert_eq!((o.ao[3], o.look[2]), (0.0, 0.0));

        // A projection whose inverse is wrong is no camera.
        let bad = FrameBlock { proj, inv_proj: IDENTITY, ..FrameBlock::default() };
        assert_eq!(frame_camera(&bad), None);
        // Nor is one with a NaN.
        let mut nan = proj;
        nan[0][0] = f32::NAN;
        assert_eq!(frame_camera(&FrameBlock { proj: nan, inv_proj, ..FrameBlock::default() }), None);
    }

    /// Behaviour: both relief modules pass naga with every validation flag. Why: port-only; a broken built-in
    /// shader must fail here, not on a player's GPU.
    #[test]
    fn relief_wgsl_validates_with_naga() {
        for (name, src) in [("AO", DEPTH_AO_HALF_WGSL), ("composite", DEPTH_RELIEF_COMPOSITE_WGSL)] {
            if let Err(e) = validate_relief_wgsl(src) {
                panic!("{name}: {e}");
            }
        }
    }

    /// Behaviour: a new stage holds no target, a NaN strength leaves it off, and the settings it keeps are
    /// sanitized. Why: port-only; an inactive stage holds no frame-sized memory and the shader never sees NaN.
    #[test]
    fn stage_starts_empty_and_keeps_sanitized_settings() {
        let mut r = DepthRelief::new();
        assert!(!r.is_active());
        assert_eq!((r.half_target_size(), r.output_size()), (None, None));
        r.set_params(DepthReliefParams { filmic_strength: f32::NAN, ..Default::default() });
        assert!(!r.is_active(), "a NaN strength is off");
        r.set_params(DepthReliefParams { cas_strength: 2.0, ..Default::default() });
        assert_eq!(r.params().cas_strength, 1.0, "kept sanitized");
    }
}
