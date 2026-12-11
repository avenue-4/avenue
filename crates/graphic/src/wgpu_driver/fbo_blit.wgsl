// glBlitFramebufferEXT with GL_NEAREST between two framebuffers (colour
// Rgba8Unorm, depth Depth32Float): a full-target triangle cut down to the
// destination rectangle by the scissor. Each destination pixel centre is
// mapped into the source rectangle in GL window coordinates (origin bottom
// left, per framebuffer) and the nearest texel is copied; a pixel whose
// source falls outside the read framebuffer is left as it was.

struct Blit {
    // (x0, y0, x1, y1) in GL window coordinates.
    dst: vec4<f32>,
    src: vec4<f32>,
    // x: destination height, y: source width, z: source height.
    dims: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Blit;
@group(0) @binding(1) var src_color: texture_2d<f32>;
@group(0) @binding(2) var src_depth: texture_depth_2d;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// The source texel (target rows, top first) of a destination pixel; z is 0
// when it is off the source.
fn source_texel(pos: vec4<f32>) -> vec3<i32> {
    let gx = pos.x;
    let gy = u.dims.x - pos.y;
    let sx = u.src.x + (gx - u.dst.x) * (u.src.z - u.src.x) / (u.dst.z - u.dst.x);
    let sy = u.src.y + (gy - u.dst.y) * (u.src.w - u.src.y) / (u.dst.w - u.dst.y);
    let tx = i32(floor(sx));
    let ty = i32(floor(sy));
    let w = i32(u.dims.y);
    let h = i32(u.dims.z);
    if tx < 0 || ty < 0 || tx >= w || ty >= h {
        return vec3<i32>(0, 0, 0);
    }
    return vec3<i32>(tx, h - 1 - ty, 1);
}

@fragment
fn fs_color(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let t = source_texel(pos);
    if t.z == 0 {
        discard;
    }
    return textureLoad(src_color, t.xy, 0);
}

@fragment
fn fs_depth(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let t = source_texel(pos);
    if t.z == 0 {
        discard;
    }
    return textureLoad(src_depth, t.xy, 0);
}

struct Both {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_both(@builtin(position) pos: vec4<f32>) -> Both {
    let t = source_texel(pos);
    if t.z == 0 {
        discard;
    }
    var o: Both;
    o.color = textureLoad(src_color, t.xy, 0);
    o.depth = textureLoad(src_depth, t.xy, 0);
    return o;
}
