// Declarations shared by every VFX shader module (concatenated in Rust).
// The VFX bind groups live at @group(2) (frame data) and @group(3) (per-pass
// resources) so they never disturb the renderer's own @group(0) globals.

struct Emitter {
    // lifetime min/max, speed min/max
    life_speed: vec4<f32>,
    // spread (rad), drag, gravity, shape (0 blob / 1 streak)
    motion: vec4<f32>,
    // size min/max, stretch, width
    size: vec4<f32>,
    size_curve: vec4<f32>,
    alpha_curve: vec4<f32>,
    // rgb + owner mix
    col: array<vec4<f32>, 4>,
    col_t: vec4<f32>,
    // intensity, additive, -, -
    misc: vec4<f32>,
};

struct Frame {
    // world -> clip scale (xy) and offset (zw); includes shake and punch zoom
    view: vec4<f32>,
    // w, h, 1/w, 1/h
    screen: vec4<f32>,
    // time, pixels per metre, density (1 = sparse), dt (0 while frozen)
    t: vec4<f32>,
    // frame seed, ping-pong parity, spawn total, request count
    ints: vec4<u32>,
    // particle capacity, -, -, -
    caps: vec4<u32>,
    // arena size xy, rect count, -
    map: vec4<f32>,
    owners: array<vec4<f32>, 17>, // vfx::OWNER_SLOTS: 16 players + neutral
    rects: array<vec4<f32>, 64>,
    // turn of each rect about its centre: cos, sin
    turns: array<vec4<f32>, 64>,
};

@group(2) @binding(0) var<uniform> F: Frame;
@group(2) @binding(1) var<uniform> E: array<Emitter, 64>;

fn world_to_clip(p: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(p * F.view.xy + F.view.zw, 0.0, 1.0);
}

fn clip_to_world(c: vec2<f32>) -> vec2<f32> {
    return (c - F.view.zw) / F.view.xy;
}

fn quad_corner(vi: u32) -> vec2<f32> {
    var c = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    return c[vi];
}

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn luma3(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Piecewise-linear curve through 4 values at t = 0, 1/3, 2/3, 1.
fn curve4(c: vec4<f32>, t: f32) -> f32 {
    let s = clamp(t, 0.0, 1.0) * 3.0;
    if (s < 1.0) {
        return mix(c.x, c.y, s);
    }
    if (s < 2.0) {
        return mix(c.y, c.z, s - 1.0);
    }
    return mix(c.z, c.w, s - 2.0);
}

// Colour over lifetime: 4 stops at col_t, each blended toward the owner colour.
fn emitter_color(e: Emitter, t: f32, owner: vec3<f32>) -> vec3<f32> {
    let tt = clamp(t, 0.0, 1.0);
    var a = e.col[0];
    var b = e.col[1];
    var t0 = e.col_t.x;
    var t1 = e.col_t.y;
    if (tt > e.col_t.z) {
        a = e.col[2];
        b = e.col[3];
        t0 = e.col_t.z;
        t1 = e.col_t.w;
    } else if (tt > e.col_t.y) {
        a = e.col[1];
        b = e.col[2];
        t0 = e.col_t.y;
        t1 = e.col_t.z;
    }
    let k = clamp((tt - t0) / max(t1 - t0, 1e-4), 0.0, 1.0);
    let ca = mix(a.rgb, owner, a.w);
    let cb = mix(b.rgb, owner, b.w);
    return mix(ca, cb, k);
}
