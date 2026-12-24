// Bloom (dual-filter style down/up chain) and final composite.

@group(1) @binding(0) var src_tex: texture_2d<f32>;
@group(1) @binding(1) var src_samp: sampler;

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> FullscreenOut {
    return fullscreen(vi);
}

fn s(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src_tex, src_samp, uv, 0.0).rgb;
}

// 13-tap downsample (CoD: Advanced Warfare), weights sum to 1.
fn down13(uv: vec2<f32>) -> vec3<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    let a = s(uv + t * vec2<f32>(-2.0, 2.0));
    let b = s(uv + t * vec2<f32>(0.0, 2.0));
    let c = s(uv + t * vec2<f32>(2.0, 2.0));
    let d = s(uv + t * vec2<f32>(-2.0, 0.0));
    let e = s(uv);
    let f = s(uv + t * vec2<f32>(2.0, 0.0));
    let g = s(uv + t * vec2<f32>(-2.0, -2.0));
    let h = s(uv + t * vec2<f32>(0.0, -2.0));
    let i = s(uv + t * vec2<f32>(2.0, -2.0));
    let j = s(uv + t * vec2<f32>(-1.0, 1.0));
    let k = s(uv + t * vec2<f32>(1.0, 1.0));
    let l = s(uv + t * vec2<f32>(-1.0, -1.0));
    let m = s(uv + t * vec2<f32>(1.0, -1.0));
    return e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_bloom_prefilter(i: FullscreenOut) -> @location(0) vec4<f32> {
    var c = down13(i.uv);
    // Soft-knee threshold: the muted map barely blooms, neon blooms hard.
    let th = G.post2.y;
    let knee = G.post2.z;
    let br = max(c.r, max(c.g, c.b));
    var soft = clamp(br - th + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee + 1e-4);
    let contrib = max(soft, br - th) / max(br, 1e-4);
    c *= max(contrib, 0.0);
    // Karis-style average to tame single-pixel fireflies.
    c /= 1.0 + luma(c) * 0.25;
    return vec4<f32>(c, 1.0);
}

@fragment
fn fs_bloom_down(i: FullscreenOut) -> @location(0) vec4<f32> {
    return vec4<f32>(down13(i.uv), 1.0);
}

// 9-tap tent upsample, added onto the next larger mip (additive blend).
@fragment
fn fs_bloom_up(i: FullscreenOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src_tex));
    let r = 1.0;
    var c = s(i.uv) * 4.0;
    c += (s(i.uv + t * vec2<f32>(-r, 0.0)) + s(i.uv + t * vec2<f32>(r, 0.0))
        + s(i.uv + t * vec2<f32>(0.0, -r)) + s(i.uv + t * vec2<f32>(0.0, r))) * 2.0;
    c += s(i.uv + t * vec2<f32>(-r, -r)) + s(i.uv + t * vec2<f32>(r, -r))
       + s(i.uv + t * vec2<f32>(-r, r)) + s(i.uv + t * vec2<f32>(r, r));
    return vec4<f32>(c / 16.0, 1.0);
}

// ---------------------------------------------------------------- composite

@group(1) @binding(2) var bloom_tex: texture_2d<f32>;
// VFX shockwave refraction: screen-UV offsets (half-res Rg16Float), zero when idle.
@group(1) @binding(3) var distort_tex: texture_2d<f32>;

fn aces(x: vec3<f32>) -> vec3<f32> {
    // Narkowicz fit. Desaturates very bright neon toward white-hot cores.
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_composite(i: FullscreenOut) -> @location(0) vec4<f32> {
    let uv = i.uv + textureSampleLevel(distort_tex, src_samp, i.uv, 0.0).rg;
    let off = (uv - 0.5);
    let ca = G.post.x * (0.4 + dot(off, off) * 2.5);
    let hr = textureSampleLevel(src_tex, src_samp, uv - off * ca, 0.0).r;
    let hg = textureSampleLevel(src_tex, src_samp, uv, 0.0).g;
    let hb = textureSampleLevel(src_tex, src_samp, uv + off * ca, 0.0).b;
    let bloom = textureSampleLevel(bloom_tex, src_samp, uv, 0.0).rgb;
    var col = (vec3<f32>(hr, hg, hb) + bloom * G.post.y) * G.post.z;
    col = aces(col);
    // Vignette.
    let v = 1.0 - G.post2.x * smoothstep(0.15, 0.85, length(off * vec2<f32>(1.0, 0.8)));
    col *= v;
    // Animated grain (applied post-tonemap, before encode).
    let gpx = floor(uv * G.screen.xy);
    let n = hash21(gpx + vec2<f32>(fract(G.t.x * 7.13) * 917.0, fract(G.t.x * 3.7) * 311.0)) - 0.5;
    col += vec3<f32>(n * G.post.w);
    col = clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    if (G.post2.w > 0.5) {
        col = linear_to_srgb(col);
    }
    return vec4<f32>(col, 1.0);
}

// ---------------------------------------------------------------- text overlay

struct TextIn {
    // x, y (pixels, top-left origin), glyph index, scale
    @location(0) a: vec4<f32>,
    @location(1) color: vec4<f32>,
    // cos, sin of the tilt (clockwise)
    @location(2) rot: vec2<f32>,
};

struct TextOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // Pixels per text unit.
    @location(2) @interpolate(flat) scale: f32,
};

@vertex
fn vs_text(@builtin(vertex_index) vi: u32, inst: TextIn) -> TextOut {
    let q = quad_corner(vi) * 0.5 + 0.5; // [0,1], y up
    let corner = vec2<f32>(q.x, 1.0 - q.y);   // y down
    // A cell covers 12 units, 2 of them left of and above the glyph origin.
    let l = (corner * 12.0 - 2.0) * inst.a.w;
    let px = inst.a.xy + vec2<f32>(l.x * inst.rot.x - l.y * inst.rot.y, l.x * inst.rot.y + l.y * inst.rot.x);
    var o: TextOut;
    o.clip = vec4<f32>(px.x * G.screen.z * 2.0 - 1.0, 1.0 - px.y * G.screen.w * 2.0, 0.0, 1.0);
    let g = u32(inst.a.z);
    let cell = vec2<f32>(f32(g % 16u), f32(g / 16u));
    o.uv = (cell + corner) * vec2<f32>(1.0 / 16.0, 1.0 / 8.0);
    o.color = inst.color;
    o.scale = inst.a.w;
    return o;
}

@fragment
fn fs_text(i: TextOut) -> @location(0) vec4<f32> {
    // Distance to the glyph edge in pixels (the atlas stores +-1.2 units).
    let d = (textureSampleLevel(src_tex, src_samp, i.uv, 0.0).r - 0.5) * 2.4 * i.scale;
    let a = clamp(d + 0.5, 0.0, 1.0) * i.color.a;
    if (a < 0.01) {
        discard;
    }
    var c = i.color.rgb;
    if (G.post2.w > 0.5) {
        c = linear_to_srgb(c);
    }
    return vec4<f32>(c * a, a);
}
