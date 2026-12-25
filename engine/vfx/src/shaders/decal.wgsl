// Decals: persistent ink splats / scorch marks in a world-mapped accumulation
// texture. Stamping is a tiny instanced pass that only runs when new stamps
// exist; compositing is one fullscreen texture fetch, so a decal costs nothing
// after it has been placed.
//
// Mapping: world (0..arena) -> texture uv (x / w, 1 - y / h).

struct StampIn {
    // x, y, radius, rotation
    @location(0) a: vec4<f32>,
    // rgb (linear), alpha
    @location(1) b: vec4<f32>,
    // kind (0 ink, 1 scorch), seed
    @location(2) c: vec4<f32>,
};

struct StampOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) world: vec2<f32>,
    @location(2) b: vec4<f32>,
    @location(3) c: vec4<f32>,
};

const STAMP_EXTENT: f32 = 1.7;

@vertex
fn vs_stamp(@builtin(vertex_index) vi: u32, inst: StampIn) -> StampOut {
    let q = quad_corner(vi);
    let w = inst.a.xy + q * inst.a.z * STAMP_EXTENT;
    var o: StampOut;
    // Texture-space clip: x right, y up (row 0 of the texture is the arena top).
    o.clip = vec4<f32>(w.x / F.map.x * 2.0 - 1.0, w.y / F.map.y * 2.0 - 1.0, 0.0, 1.0);
    o.local = q * STAMP_EXTENT;
    o.world = w;
    o.b = inst.b;
    o.c = vec4<f32>(inst.c.xy, inst.a.w, 0.0);
    return o;
}

// 1 on map blocks, a fainter mark on the open backdrop.
fn surface_mask(w: vec2<f32>) -> f32 {
    let n = u32(F.map.z);
    for (var i = 0u; i < n; i = i + 1u) {
        let r = F.rects[i];
        let u = F.turns[i];
        let d = w - (r.xy + r.zw) * 0.5;
        let l = abs(vec2<f32>(d.x * u.x + d.y * u.y, d.y * u.x - d.x * u.y));
        let h = (r.zw - r.xy) * 0.5 + 0.05;
        if (l.x < h.x && l.y < h.y) {
            return 1.0;
        }
    }
    return 0.45;
}

@fragment
fn fs_stamp(i: StampOut) -> @location(0) vec4<f32> {
    let kind = i.c.x;
    let seed = i.c.y;
    let rot = i.c.z;
    let ca = cos(rot);
    let sa = sin(rot);
    let l = vec2<f32>(i.local.x * ca - i.local.y * sa, i.local.x * sa + i.local.y * ca);
    let r = length(l);
    let ang = atan2(l.y, l.x);
    let dir = vec2<f32>(cos(ang), sin(ang));
    var a = 0.0;
    if (kind < 0.5) {
        // Ink blot: lumpy two-octave outline plus a few short, round-ended splashes.
        let n1 = value_noise(dir * 1.6 + vec2<f32>(seed * 37.0, seed * 11.0));
        let n2 = value_noise(dir * 4.3 + vec2<f32>(seed * 13.0, seed * 71.0));
        let arms = 3.0 + floor(seed * 4.0);
        let splash = pow(max(sin(ang * arms + seed * 6.283), 0.0), 6.0) * 0.26;
        let edge = 0.34 + 0.2 * n1 + 0.1 * n2 + splash;
        a = 1.0 - smoothstep(edge - 0.05, edge + 0.03, r);
        // A few tiny satellite flecks just outside the blot.
        let fleck = value_noise(l * 6.0 + vec2<f32>(seed * 91.0, 3.0));
        a = max(a, step(0.86, fleck) * (1.0 - smoothstep(0.55, 0.95, r)) * 0.8);
    } else {
        // Scorch: soft dark core with a ragged halo.
        let n = value_noise(dir * 1.7 + vec2<f32>(seed * 23.0, 5.0));
        let edge = 0.5 + 0.25 * n;
        let k = 1.0 - smoothstep(0.0, edge, r);
        a = k * k * 0.85;
    }
    a = a * i.b.a * surface_mask(i.world);
    if (a <= 0.003) {
        discard;
    }
    // Premultiplied; ink keeps its owner colour, scorch is dark.
    return vec4<f32>(i.b.rgb * a, a);
}

// ------------------------------------------------------------ composite

@group(3) @binding(0) var decal_tex: texture_2d<f32>;
@group(3) @binding(1) var decal_samp: sampler;

struct FsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_decal_comp(@builtin(vertex_index) vi: u32) -> FsOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: FsOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_decal_comp(i: FsOut) -> @location(0) vec4<f32> {
    let clip = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0);
    let w = clip_to_world(clip);
    let uv = vec2<f32>(w.x / F.map.x, 1.0 - w.y / F.map.y);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return vec4<f32>(0.0);
    }
    let c = textureSampleLevel(decal_tex, decal_samp, uv, 0.0);
    // Decals sit under the neon: slightly dimmed with density so chaos stays readable.
    let k = mix(0.55, 1.0, F.t.z);
    return vec4<f32>(c.rgb * k, c.a * k);
}
