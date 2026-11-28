// Particle draw: one indirect draw (6 vertices x alive_count instances).
// Soft filled blobs and thin velocity-aligned streaks, premultiplied alpha.
// The `additive` emitter parameter slides the blend from "over" (solid blob)
// to fully additive (sparks) by scaling the output alpha.

struct Particle {
    pos: vec2<f32>,
    vel: vec2<f32>,
    age: f32,
    life: f32,
    size: f32,
    info: u32,
    seed: u32,
    pad: u32,
};

@group(3) @binding(0) var<storage, read> particles: array<Particle>;
@group(3) @binding(1) var<storage, read> alive: array<u32>;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) alpha: f32,
    @location(3) @interpolate(flat) shape: f32,
    @location(4) @interpolate(flat) add: f32,
};

@vertex
fn vs_particle(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VOut {
    // The list written by this frame's compute pass is the "out" list.
    let base = (1u - F.ints.y) * F.caps.x;
    let p = particles[alive[base + ii]];
    let e = E[p.info & 63u];
    let t = clamp(p.age / p.life, 0.0, 1.0);
    let owner = F.owners[min((p.info >> 8u) & 0xFFu, 16u)].rgb;
    // Readability under chaos: cosmetic particles shrink, fade and desaturate
    // as the arena fills (F.t.z is the renderer's density factor).
    let dens = F.t.z;
    let size_k = mix(0.55, 1.0, dens);
    let size_c = curve4(e.size_curve, t) * size_k;
    var col = emitter_color(e, t, owner) * e.misc.x;
    let jit = f32(p.seed & 255u) / 255.0;
    col *= 0.85 + 0.3 * jit;
    col = mix(vec3<f32>(luma3(col)), col, mix(0.45, 1.0, dens));
    let alpha = curve4(e.alpha_curve, t) * mix(0.3, 1.0, dens);

    let c = quad_corner(vi);
    let minpx = 0.6 / F.t.y;
    var world: vec2<f32>;
    if (e.motion.w > 0.5) {
        let speed = length(p.vel);
        var dir = vec2<f32>(0.0, 1.0);
        if (speed > 1e-3) {
            dir = p.vel / speed;
        }
        let perp = vec2<f32>(-dir.y, dir.x);
        let half_l = max((p.size + e.size.z * speed) * size_c, minpx * 2.0);
        let half_w = max(p.size * e.size.w * size_c, minpx);
        world = p.pos + dir * (c.x * half_l) + perp * (c.y * half_w);
    } else {
        let r = max(p.size * size_c, minpx);
        world = p.pos + c * r;
    }
    var o: VOut;
    o.clip = world_to_clip(world);
    o.uv = c;
    o.color = col;
    o.alpha = alpha;
    o.shape = e.motion.w;
    o.add = e.misc.y;
    return o;
}

@fragment
fn fs_particle(i: VOut) -> @location(0) vec4<f32> {
    var a = 0.0;
    var shade = 1.0;
    if (i.shape < 0.5) {
        // Soft-edged filled circle with a gentle inner gradient (no fuzzy glow).
        let d = length(i.uv);
        a = 1.0 - smoothstep(0.72, 1.0, d);
        shade = 1.18 - 0.35 * d * d;
    } else {
        // Streak: bright head at +x, thin tapered tail.
        let tail = i.uv.x * 0.5 + 0.5;
        let w = mix(0.2, 1.0, tail);
        let edge = abs(i.uv.y) / w;
        a = (1.0 - smoothstep(0.55, 1.0, edge)) * smoothstep(0.0, 0.2, tail);
        shade = mix(0.55, 1.2, tail);
    }
    let al = a * i.alpha;
    return vec4<f32>(i.color * shade * al, al * (1.0 - i.add));
}
