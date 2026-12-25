// Shared declarations, prepended to every shader module.

struct Globals {
    // xy = world->clip scale, zw = world->clip offset
    view: vec4<f32>,
    // w, h, 1/w, 1/h (pixels)
    screen: vec4<f32>,
    // time (s), interpolation alpha, pixels per metre, unused
    t: vec4<f32>,
    // chromatic aberration, bloom intensity, exposure, grain
    post: vec4<f32>,
    // vignette, bloom threshold, bloom knee, manual sRGB encode (1/0)
    post2: vec4<f32>,
};

struct Palette {
    owner: array<vec4<f32>, 16>, // color::OWNER_COLORS
    // x = trail seconds, y = glow, zw unused
    arch: array<vec4<f32>, 64>,
    map_fill: vec4<f32>,
    map_rim: vec4<f32>,
    outline: vec4<f32>,
    bg_a: vec4<f32>,
    bg_b: vec4<f32>,
    // rgb = streak colour, a = streak amount
    map_fx: vec4<f32>,
    // rgb = light shaft colour, a = shaft strength
    bg_shaft: vec4<f32>,
    // x = shadow strength, y = shadow length (m), z = dust mote strength, w = caster count
    style: vec4<f32>,
    // x, y = map size (m), z = total rect count
    info: vec4<f32>,
    // Map rects (min.xy, max.xy): shadow casters first, then the arena shell.
    rects: array<vec4<f32>, 32>,
    // Turn of each rect about its centre: cos, sin.
    turns: array<vec4<f32>, 32>,
    // x = 1: open arena, no walls
    arena: vec4<f32>,
};

@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var<uniform> P: Palette;

fn world_to_clip(p: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(p * G.view.xy + G.view.zw, 0.0, 1.0);
}

// Two triangles covering [-1, 1]^2, indexed by vertex_index 0..5.
fn quad_corner(vi: u32) -> vec2<f32> {
    var c = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    return c[vi];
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

fn rot2(v: vec2<f32>, a: f32) -> vec2<f32> {
    let s = sin(a);
    let c = cos(a);
    return vec2<f32>(v.x * c - v.y * s, v.x * s + v.y * c);
}

struct FullscreenOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Single oversized triangle; uv in [0,1] with (0,0) top-left.
fn fullscreen(vi: u32) -> FullscreenOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: FullscreenOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}
