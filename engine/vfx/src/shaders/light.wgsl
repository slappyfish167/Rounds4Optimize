// 2D point lights (capped, <= 256).
//
// Design: each light is one instanced quad covering only its radius. The blend
// state multiplies what is already in the HDR target, dst' = dst * (1 + light),
// so lights illuminate whatever is below them (map blocks, decals, backdrop)
// without any per-pixel loop over lights, tile lists or extra G-buffer.
// Cost is bounded by sum(light area), which the light count and radius caps
// bound, and it is drawn before bullets/particles so those stay unlit/readable.

struct LightIn {
    // x, y, radius, intensity
    @location(0) a: vec4<f32>,
    // rgb, progress t in [0, 1]
    @location(1) b: vec4<f32>,
};

struct LightOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) b: vec4<f32>,
    @location(2) k: f32,
};

@vertex
fn vs_light(@builtin(vertex_index) vi: u32, inst: LightIn) -> LightOut {
    let q = quad_corner(vi);
    var o: LightOut;
    o.clip = world_to_clip(inst.a.xy + q * inst.a.z);
    o.uv = q;
    o.b = inst.b;
    // Quick flash: strong at birth, quadratic fade; dimmer in dense scenes.
    let fade = 1.0 - inst.b.w;
    o.k = inst.a.w * fade * fade * mix(0.35, 1.0, F.t.z);
    return o;
}

@fragment
fn fs_light(i: LightOut) -> @location(0) vec4<f32> {
    let d2 = dot(i.uv, i.uv);
    let f = max(1.0 - d2, 0.0);
    let fall = f * f;
    return vec4<f32>(i.b.rgb * (fall * i.k), 0.0);
}
