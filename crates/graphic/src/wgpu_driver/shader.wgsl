// OpenGL 1.x fixed-function pipeline as the Mac shim configures it:
// vertex transform, ambient-only lighting with colour material, texture
// coordinate selection and texture matrices, two GL_COMBINE texture units,
// linear fog and the alpha test. See wgpu_driver/render.rs for the
// uniform layout and gl_state.rs for the state it encodes.
//
// Port (speed): each recorded draw's state block is an element of one
// storage array for the whole batch, and every vertex carries the index of
// its draw's block (`draw`, flat to the fragment stage). Draws whose state
// differs only in these blocks (each object's model matrix, colours) then
// share one bind group and one `draw_indexed`; the values each primitive
// reads are its own draw's, so the pixels are those of separate draws.

struct Unit {
    // x: enabled (unit on and texture complete), y: coordinate source
    // (0 set 0, 1 set 1, 2 position, 3 none), z: combine rgb, w: combine alpha
    cfg: vec4<u32>,
    src_rgb: vec4<u32>,
    src_alpha: vec4<u32>,
    op_rgb: vec4<u32>,
    op_alpha: vec4<u32>,
    // x: rgb scale, y: alpha scale
    scale: vec4<f32>,
    env_color: vec4<f32>,
    matrix: mat4x4<f32>,
};

struct Uniforms {
    projection: mat4x4<f32>,
    modelview: mat4x4<f32>,
    light_ambient: vec4<f32>,
    mat_ambient: vec4<f32>,
    mat_diffuse: vec4<f32>,
    // x: lighting, y: colour material (0 off, 1 ambient, 2 diffuse,
    // 3 ambient and diffuse), z: flat shading, w: fog
    flags: vec4<u32>,
    // x: start, y: end, z: density; w: port-only, a flora draw's model height (render.rs
    // flora_model_top; mod shaders only, never read here)
    fog: vec4<f32>,
    fog_color: vec4<f32>,
    // x: alpha func (GL enum - 0x200), y: enabled; z: reference; w: port-only draw class for
    // mod shaders (wgpu_driver/shaders.rs DrawClass), never read here
    alpha: vec4<f32>,
    // GL viewport as a remap of NDC onto the whole target: x' = x * vp.x +
    // w * vp.z, y' = y * vp.y + w * vp.w (the scissor clips to it).
    vp: vec4<f32>,
    units: array<Unit, 2>,
};

@group(0) @binding(0) var<storage, read> draws: array<Uniforms>;

// Avenue addition (speed, render/retained.rs): the camera of a retained static scene replayed from
// VRAM. While `on.x` is 0 (every normal batch, deterministic runs, readback scopes) nothing
// here is read and each vertex takes the draw's own modelview and projection. Otherwise its eye
// position is `delta_view * (modelview * pos)` (delta_view = new view * inverse(capture view))
// and its clip position `proj * eye`. `on.y` (live play only, never in deterministic runs or a
// readback scope) biases texture sampling half a mip level sharper in `fs_main`. `on.z` (replay
// only) relights the scene: every lit draw's light model ambient (the game's
// `ColorMultiplier(factor * global light)`) is scaled per channel by `light_scale.rgb` (the
// global light now over the one at capture), so a day/night step replays instead of capturing.
struct CameraOverride {
    delta_view: mat4x4<f32>,
    proj: mat4x4<f32>,
    on: vec4<u32>,
    light_scale: vec4<f32>,
};

@group(0) @binding(1) var<uniform> camera_override: CameraOverride;

// The vertex in eye space: its draw's modelview, re-aimed by a replayed camera.
fn eye_of(di: u32, pos: vec3<f32>) -> vec4<f32> {
    let eye = draws[di].modelview * vec4<f32>(pos, 1.0);
    if (camera_override.on.x == 0u) {
        return eye;
    }
    return camera_override.delta_view * eye;
}

// The eye position in GL clip space: its draw's projection, or a replayed camera's. A retained
// scene's blocks hold in `projection` only what the draw's own projection added to the capture
// camera's depth row (the game's depth offset; zero for most draws), which the replay keeps.
fn clip_of(di: u32, eye: vec4<f32>) -> vec4<f32> {
    if (camera_override.on.x == 0u) {
        return draws[di].projection * eye;
    }
    return camera_override.proj * eye + draws[di].projection * eye;
}

@group(1) @binding(0) var tex0: texture_2d<f32>;
@group(1) @binding(1) var samp0: sampler;
@group(1) @binding(2) var tex1: texture_2d<f32>;
@group(1) @binding(3) var samp1: sampler;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv0: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    // Index of the draw's block in `draws`.
    @location(4) draw: u32,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) @interpolate(flat) flat_color: vec4<f32>,
    @location(2) tc0: vec4<f32>,
    @location(3) tc1: vec4<f32>,
    @location(4) fog_c: f32,
    @location(5) @interpolate(flat) draw: u32,
};

fn lit(di: u32, c: vec4<f32>) -> vec4<f32> {
    if (draws[di].flags.x == 0u) {
        return c;
    }
    // GL lighting with no light enabled: emission (0) + ambient material ×
    // light model ambient; alpha is the diffuse material's. Colour material
    // replaces the tracked material colours by the vertex colour.
    var amb = draws[di].mat_ambient;
    var dif = draws[di].mat_diffuse;
    let cm = draws[di].flags.y;
    if (cm == 1u || cm == 3u) {
        amb = c;
    }
    if (cm == 2u || cm == 3u) {
        dif = c;
    }
    var light = draws[di].light_ambient.rgb;
    if (camera_override.on.z != 0u) {
        light = light * camera_override.light_scale.rgb;
    }
    let rgb = clamp(amb.rgb * light, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(rgb, clamp(dif.a, 0.0, 1.0));
}

fn coord(src: u32, v: VsIn) -> vec4<f32> {
    if (src == 0u) {
        return vec4<f32>(v.uv0, 0.0, 1.0);
    }
    if (src == 1u) {
        return vec4<f32>(v.uv1, 0.0, 1.0);
    }
    if (src == 2u) {
        return vec4<f32>(v.pos, 1.0);
    }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var o: VsOut;
    let di = v.draw;
    o.draw = di;
    let eye = eye_of(di, v.pos);
    var clip = clip_of(di, eye);
    // GL clip depth [-w, w] to wgpu's [0, w].
    clip.z = (clip.z + clip.w) * 0.5;
    clip.x = clip.x * draws[di].vp.x + clip.w * draws[di].vp.z;
    clip.y = clip.y * draws[di].vp.y + clip.w * draws[di].vp.w;
    o.clip = clip;
    let c = lit(di, v.color);
    o.color = c;
    o.flat_color = c;
    o.tc0 = draws[di].units[0].matrix * coord(draws[di].units[0].cfg.y, v);
    o.tc1 = draws[di].units[1].matrix * coord(draws[di].units[1].cfg.y, v);
    o.fog_c = abs(eye.z);
    return o;
}

const GL_ZERO: u32 = 0u;
const GL_SRC_COLOR: u32 = 0x300u;
const GL_ONE_MINUS_SRC_COLOR: u32 = 0x301u;
const GL_SRC_ALPHA: u32 = 0x302u;
const GL_ONE_MINUS_SRC_ALPHA: u32 = 0x303u;
const GL_REPLACE: u32 = 0x1e01u;
const GL_MODULATE: u32 = 0x2100u;
const GL_ADD: u32 = 0x104u;
const GL_ADD_SIGNED: u32 = 0x8574u;
const GL_INTERPOLATE: u32 = 0x8575u;
const GL_SUBTRACT: u32 = 0x84e7u;
const GL_DOT3_RGB: u32 = 0x86aeu;
const GL_DOT3_RGBA: u32 = 0x86afu;
const GL_CONSTANT: u32 = 0x8576u;
const GL_PRIMARY_COLOR: u32 = 0x8577u;
const GL_PREVIOUS: u32 = 0x8578u;
const GL_TEXTURE: u32 = 0x1702u;

fn source(s: u32, texel: vec4<f32>, prim: vec4<f32>, prev: vec4<f32>, env: vec4<f32>) -> vec4<f32> {
    if (s == GL_TEXTURE) {
        return texel;
    }
    if (s == GL_PRIMARY_COLOR) {
        return prim;
    }
    if (s == GL_PREVIOUS) {
        return prev;
    }
    return env;
}

fn operand_rgb(op: u32, c: vec4<f32>) -> vec3<f32> {
    if (op == GL_ONE_MINUS_SRC_COLOR) {
        return vec3<f32>(1.0) - c.rgb;
    }
    if (op == GL_SRC_ALPHA) {
        return vec3<f32>(c.a);
    }
    if (op == GL_ONE_MINUS_SRC_ALPHA) {
        return vec3<f32>(1.0 - c.a);
    }
    return c.rgb;
}

fn operand_alpha(op: u32, c: vec4<f32>) -> f32 {
    if (op == GL_ONE_MINUS_SRC_ALPHA) {
        return 1.0 - c.a;
    }
    return c.a;
}

fn combine_rgb(f: u32, a0: vec3<f32>, a1: vec3<f32>, a2: vec3<f32>) -> vec3<f32> {
    if (f == GL_REPLACE) {
        return a0;
    }
    if (f == GL_MODULATE) {
        return a0 * a1;
    }
    if (f == GL_ADD) {
        return a0 + a1;
    }
    if (f == GL_ADD_SIGNED) {
        return a0 + a1 - vec3<f32>(0.5);
    }
    if (f == GL_INTERPOLATE) {
        return a0 * a2 + a1 * (vec3<f32>(1.0) - a2);
    }
    if (f == GL_SUBTRACT) {
        return a0 - a1;
    }
    let d = 4.0 * dot(a0 - vec3<f32>(0.5), a1 - vec3<f32>(0.5));
    return vec3<f32>(d);
}

fn combine_alpha(f: u32, a0: f32, a1: f32, a2: f32) -> f32 {
    if (f == GL_REPLACE) {
        return a0;
    }
    if (f == GL_MODULATE) {
        return a0 * a1;
    }
    if (f == GL_ADD) {
        return a0 + a1;
    }
    if (f == GL_ADD_SIGNED) {
        return a0 + a1 - 0.5;
    }
    if (f == GL_INTERPOLATE) {
        return a0 * a2 + a1 * (1.0 - a2);
    }
    if (f == GL_SUBTRACT) {
        return a0 - a1;
    }
    return a0;
}

fn apply_unit(di: u32, i: u32, texel: vec4<f32>, prim: vec4<f32>, prev: vec4<f32>) -> vec4<f32> {
    let un = draws[di].units[i];
    let env = un.env_color;
    let s0 = source(un.src_rgb.x, texel, prim, prev, env);
    let s1 = source(un.src_rgb.y, texel, prim, prev, env);
    let s2 = source(un.src_rgb.z, texel, prim, prev, env);
    let rgb = combine_rgb(un.cfg.z, operand_rgb(un.op_rgb.x, s0), operand_rgb(un.op_rgb.y, s1), operand_rgb(un.op_rgb.z, s2));
    let t0 = source(un.src_alpha.x, texel, prim, prev, env);
    let t1 = source(un.src_alpha.y, texel, prim, prev, env);
    let t2 = source(un.src_alpha.z, texel, prim, prev, env);
    var a = combine_alpha(un.cfg.w, operand_alpha(un.op_alpha.x, t0), operand_alpha(un.op_alpha.y, t1), operand_alpha(un.op_alpha.z, t2));
    if (un.cfg.z == GL_DOT3_RGBA) {
        a = rgb.r;
    }
    let out_rgb = clamp(rgb * un.scale.x, vec3<f32>(0.0), vec3<f32>(1.0));
    let out_a = clamp(a * un.scale.y, 0.0, 1.0);
    return vec4<f32>(out_rgb, out_a);
}

fn alpha_pass(di: u32, a: f32) -> bool {
    let f = u32(draws[di].alpha.x);
    let r = draws[di].alpha.z;
    switch f {
        case 0u: { return false; }
        case 1u: { return a < r; }
        case 2u: { return a == r; }
        case 3u: { return a <= r; }
        case 4u: { return a > r; }
        case 5u: { return a != r; }
        case 6u: { return a >= r; }
        default: { return true; }
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let di = in.draw;
    var prim = in.color;
    if (draws[di].flags.z != 0u) {
        prim = in.flat_color;
    }
    // Sampled unconditionally (uniform control flow), used when enabled. Live play
    // (`camera_override.on.y`, a uniform, so the branch is uniform) samples half a mip level
    // sharper; deterministic runs and readback scopes keep the exact `textureSample`.
    var t0: vec4<f32>;
    var t1: vec4<f32>;
    if (camera_override.on.y != 0u) {
        t0 = textureSampleBias(tex0, samp0, in.tc0.xy / in.tc0.w, -0.5);
        t1 = textureSampleBias(tex1, samp1, in.tc1.xy / in.tc1.w, -0.5);
    } else {
        t0 = textureSample(tex0, samp0, in.tc0.xy / in.tc0.w);
        t1 = textureSample(tex1, samp1, in.tc1.xy / in.tc1.w);
    }
    var c = prim;
    if (draws[di].units[0].cfg.x != 0u) {
        c = apply_unit(di, 0u, t0, prim, c);
    }
    if (draws[di].units[1].cfg.x != 0u) {
        c = apply_unit(di, 1u, t1, prim, c);
    }
    if (draws[di].flags.w != 0u) {
        // GL_LINEAR fog (the only mode the shim sets).
        let f = clamp((draws[di].fog.y - in.fog_c) / (draws[di].fog.y - draws[di].fog.x), 0.0, 1.0);
        c = vec4<f32>(mix(draws[di].fog_color.rgb, c.rgb, f), c.a);
    }
    if (draws[di].alpha.y != 0.0 && !alpha_pass(di, c.a)) {
        discard;
    }
    return c;
}

