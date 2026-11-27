// Distortion shockwaves (<= 64) into a half-resolution Rg16Float buffer that
// holds a screen-UV offset. The composite pass adds it to its sampling UV, so
// the whole HDR frame (scene + bloom) refracts around kills, blocks and big hits.

struct ShockIn {
    // x, y, max radius, strength (metres of displacement at the ring)
    @location(0) a: vec4<f32>,
    // progress t
    @location(1) b: vec4<f32>,
};

struct ShockOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) a: vec4<f32>,
    @location(2) t: f32,
};

@vertex
fn vs_shock(@builtin(vertex_index) vi: u32, inst: ShockIn) -> ShockOut {
    let q = quad_corner(vi);
    var o: ShockOut;
    o.clip = world_to_clip(inst.a.xy + q * inst.a.z);
    o.uv = q;
    o.a = inst.a;
    o.t = inst.b.x;
    return o;
}

@fragment
fn fs_shock(i: ShockOut) -> @location(0) vec4<f32> {
    let t = i.t;
    let d = length(i.uv);
    // Ring expands with ease-out and thins as it fades.
    let ring_r = mix(0.1, 0.88, 1.0 - (1.0 - t) * (1.0 - t));
    let w = mix(0.24, 0.12, t);
    let x = (d - ring_r) / w;
    if (abs(x) >= 1.0) {
        return vec4<f32>(0.0);
    }
    // Lens-like S profile: pulls the front, pushes the back.
    let prof = x * (1.0 - x * x) * 2.6;
    let fade = (1.0 - t) * (1.0 - t);
    let disp = i.a.w * fade * prof;
    let dir = i.uv / max(d, 1e-4);
    // metres -> clip -> uv (x right, y down)
    let off = vec2<f32>(dir.x * F.view.x * 0.5, -dir.y * F.view.y * 0.5) * disp;
    return vec4<f32>(off, 0.0, 0.0);
}
