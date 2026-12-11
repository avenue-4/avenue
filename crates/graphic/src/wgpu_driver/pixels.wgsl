// glDrawPixels(GL_DEPTH_COMPONENT, GL_FLOAT): writes the depth values of
// a rectangle (an R32Float texture) into the depth buffer. A full-target
// triangle, cut down to the rectangle by the scissor; `at` is the
// rectangle's top left corner in target pixels.

struct Origin {
    at: vec4<i32>,
};

@group(0) @binding(0) var<uniform> u: Origin;
@group(0) @binding(1) var depth_tex: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_depth(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
    let t = vec2<i32>(pos.xy) - u.at.xy;
    return textureLoad(depth_tex, t, 0).r;
}
