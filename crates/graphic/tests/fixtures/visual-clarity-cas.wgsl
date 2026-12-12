// Visual Clarity's contrast adaptive sharpening as a package post pass (`[[shader]] slot = "post"`).
// The strength is `params[0].x` in 0..1 (0: the frame unchanged), set by the guest with `SetShaderParam`.
// The same filter as the engine's built-in CAS preset, written the way a package author would: per channel,
// the weight of the four-neighbour cross shrinks where the local range already reaches 0 or 1.
fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32> {
    let strength = saturate(f.params[0].x);
    if (strength == 0.0) {
        return color;
    }
    let t = avenue_texel_size();
    let c = color.rgb;
    let up = avenue_sample_color(uv - vec2<f32>(0.0, t.y)).rgb;
    let left = avenue_sample_color(uv - vec2<f32>(t.x, 0.0)).rgb;
    let right = avenue_sample_color(uv + vec2<f32>(t.x, 0.0)).rgb;
    let down = avenue_sample_color(uv + vec2<f32>(0.0, t.y)).rgb;
    let lo = min(min(min(up, left), min(right, down)), c);
    let hi = max(max(max(up, left), max(right, down)), c);
    // Headroom to 0 or 1 relative to the local peak: flat or saturated areas get no weight.
    let headroom = min(lo, 1.0 - hi) * (1.0 / max(hi, vec3<f32>(1.0e-5)));
    let amp = sqrt(saturate(headroom));
    // The cross weight runs from -1/8 (strength 0) to -1/5 (strength 1).
    let w = amp * (-1.0 / (8.0 - 3.0 * strength));
    let sharp = (c + (up + left + right + down) * w) * (1.0 / (1.0 + 4.0 * w));
    return vec4<f32>(saturate(sharp), color.a);
}
