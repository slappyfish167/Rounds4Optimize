// Scene passes rendered into the HDR target: background, map, trails,
// projectiles, flashes and players.

// ---------------------------------------------------------------- background
//
// Dark navy gradient, soft diagonal light shafts, shadow wedges cast by the map
// blocks (analytic ray-vs-box, no extra pass) and faint drifting dust motes.

// Direction the light travels (down-right, world y is up).
const LIGHT_DIR: vec2<f32> = vec2<f32>(0.5547, -0.8321);

@vertex
fn vs_background(@builtin(vertex_index) vi: u32) -> FullscreenOut {
    return fullscreen(vi);
}

// `p` in the frame where block `k` stands upright.
fn unturn(p: vec2<f32>, k: u32) -> vec2<f32> {
    let u = P.turns[k];
    let c = (P.rects[k].xy + P.rects[k].zw) * 0.5;
    let d = p - c;
    return c + vec2<f32>(d.x * u.x + d.y * u.y, d.y * u.x - d.x * u.y);
}

// 0..1: is `w` in the shadow of a block? Casts a ray toward the light and
// intersects it with every shadow-casting rect (slab test).
fn block_shadow(at: vec2<f32>) -> f32 {
    let n = u32(P.style.w);
    let len = P.style.y;
    let reach = abs(LIGHT_DIR) * len;
    var s = 0.0;
    for (var k = 0u; k < n; k = k + 1u) {
        let r = P.rects[k];
        let u = P.turns[k];
        // Cheap reject: the shadow only reaches `len` metres down-right of the rect.
        if (u.y == 0.0 && (at.x < r.x || at.x > r.z + reach.x || at.y > r.w || at.y < r.y - reach.y)) {
            continue;
        }
        let w = unturn(at, k);
        let l = -LIGHT_DIR;
        let inv = 1.0 / (vec2<f32>(l.x * u.x + l.y * u.y, l.y * u.x - l.x * u.y) + vec2<f32>(1e-5));
        let t0 = (r.xy - w) * inv;
        let t1 = (r.zw - w) * inv;
        let tmin = max(min(t0.x, t1.x), min(t0.y, t1.y));
        let tmax = min(max(t0.x, t1.x), max(t0.y, t1.y));
        let ov = min(tmax, len) - max(tmin, 0.0);
        let fall = 1.0 - clamp(max(tmin, 0.0) / len, 0.0, 1.0);
        s = max(s, smoothstep(0.0, 0.4, ov) * fall * fall);
    }
    return s;
}

// 1D value noise (cheap: two hashes).
fn vnoise1(x: f32) -> f32 {
    let i = floor(x);
    let f = fract(x);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(hash11(i), hash11(i + 1.0), u);
}

fn dust_motes(w: vec2<f32>, t: f32) -> f32 {
    var m = 0.0;
    for (var l = 0; l < 2; l = l + 1) {
        let fl = f32(l);
        let sz = 3.3 - fl * 1.3;
        let q = (w + vec2<f32>(t * (0.18 + fl * 0.12), t * (0.32 - fl * 0.1))) / sz;
        let cell = floor(q);
        let f = fract(q);
        let h1 = hash21(cell + vec2<f32>(fl * 17.0, 3.0));
        if (h1 < 0.62) {
            continue;
        }
        let h2 = hash21(cell.yx * 1.37 + vec2<f32>(5.0 + fl, 9.0));
        let c = vec2<f32>(0.2 + 0.6 * h1, 0.2 + 0.6 * h2);
        let d = length((f - c) * sz);
        let tw = 0.5 + 0.5 * sin(t * (0.7 + h1 * 1.4) + h2 * 6.2831);
        m += smoothstep(0.055, 0.015, d) * tw;
    }
    return m;
}

// ---- Layered shapes (theme `shapes`, P.info.w = 1).
//
// The map blocks are windows onto a field of bright shapes (circles, rounded
// squares, triangles) that drift, turn and keep sliding between the map's block
// shades. The backdrop uses the same idea in near-black shades with soft edges,
// lit by one slow point light whose rays the blocks cut into long shadows.

// Signed distance to an equilateral triangle with half-side `r` (Quilez).
fn sd_tri(p_in: vec2<f32>, r: f32) -> f32 {
    let k = 1.7320508;
    var p = vec2<f32>(abs(p_in.x) - r, p_in.y + r / k);
    if (p.x + k * p.y > 0.0) {
        p = vec2<f32>(p.x - k * p.y, -k * p.x - p.y) * 0.5;
    }
    p.x -= clamp(p.x, -2.0 * r, 0.0);
    return -length(p) * sign(p.y);
}

// Three-stop ramp: a -> b -> c (s in 0..1).
fn ramp3(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, s: f32) -> vec3<f32> {
    return mix(mix(a, b, clamp(s * 2.0, 0.0, 1.0)), c, clamp(s * 2.0 - 1.0, 0.0, 1.0));
}

// One layer of drifting shapes. `state.x` is the shade (0..1) painted so far;
// returns the shade with this layer on top. `blur` softens edges (cell units).
fn shape_layer(w: vec2<f32>, t: f32, seed: f32, cell_size: f32, speed: f32, blur: f32, strength: f32, shade_in: f32) -> f32 {
    var shade = shade_in;
    let drift = vec2<f32>(t * speed, sin(t * 0.11 + seed * 2.0) * speed * 4.0);
    let q = (w + drift) / cell_size + vec2<f32>(seed * 13.7, seed * 5.3);
    let base = floor(q);
    let aa = blur + 1.2 / (G.t.z * cell_size);
    for (var j = -1; j <= 1; j = j + 1) {
        for (var k = -1; k <= 1; k = k + 1) {
            let cell = base + vec2<f32>(f32(k), f32(j));
            let h = hash21(cell + vec2<f32>(seed * 37.1, seed * 11.7));
            if (h < 0.25) {
                continue;
            }
            let h2 = hash21(cell * 1.31 + vec2<f32>(7.0 + seed, 3.0));
            let h3 = hash21(cell * 0.73 + vec2<f32>(19.0, 5.0 + seed));
            let c = cell + vec2<f32>(0.5) + (vec2<f32>(h2, h3) - 0.5) * 0.7;
            let size = 0.30 + 0.38 * h2;
            let p = rot2(q - c, t * (h3 - 0.5) * 0.9 + h * 6.2832);
            let kind = u32(h3 * 3.0);
            var d: f32;
            if (kind == 0u) {
                d = length(p) - size;
            } else if (kind == 1u) {
                d = sd_box(p, vec2<f32>(size * 0.8), size * 0.2);
            } else {
                d = sd_tri(p, size * 1.1);
            }
            let a = 1.0 - smoothstep(-aa, aa, d);
            if (a <= 0.0) {
                continue;
            }
            // Every shape breathes through the shades on its own clock, and is
            // itself a gradient, so no area is ever one flat colour.
            let phase = 0.5 + 0.5 * sin(t * (0.6 + 0.9 * h) + h2 * 6.2832);
            let own = clamp(phase * 0.85 + 0.15 * h3 + p.y * 0.45, 0.0, 1.0);
            shade = mix(shade, own, a * strength);
        }
    }
    return shade;
}

// The bright field seen through the blocks.
fn block_field(w: vec2<f32>, t: f32) -> vec3<f32> {
    // Wide washes of colour that wander across the whole map...
    let wash = value_noise(w * 0.10 + vec2<f32>(t * 0.05, -t * 0.03));
    let drift = value_noise(w * 0.23 + vec2<f32>(9.0 - t * 0.08, t * 0.06));
    var sh = smoothstep(0.1, 0.9, wash * 0.65 + drift * 0.35);
    // ...with drifting shapes glazed over them...
    sh = shape_layer(w, t, 1.0, 5.2, 0.35, 0.02, 0.58, sh);
    sh = shape_layer(w, t, 2.0, 2.7, -0.5, 0.0, 0.44, sh);
    // ...and dry brush strokes along one diagonal.
    let b = vec2<f32>(dot(w, vec2<f32>(0.82, 0.57)), dot(w, vec2<f32>(-0.57, 0.82)));
    let stroke = value_noise(vec2<f32>(b.x * 0.55 + t * 0.05, b.y * 5.0)) * value_noise(b * vec2<f32>(1.3, 1.1) + 31.0);
    let col = ramp3(P.map_fx.rgb, P.map_fill.rgb, P.map_rim.rgb, clamp(sh + (stroke - 0.22) * 0.55, 0.0, 1.0));
    return col * (0.92 + 0.16 * value_noise(w * 6.0));
}

fn key_light(t: f32) -> vec2<f32> {
    return vec2<f32>(P.info.x * (0.5 + 0.28 * sin(t * 0.13)), P.info.y + 3.5);
}

// Shadow of the blocks from a point light: 0 = lit, 1 = dark. The edge softens
// with distance from the block.
fn point_shadow(at: vec2<f32>, l: vec2<f32>) -> f32 {
    let n = u32(P.style.w);
    let dv = l - at;
    let len = length(dv);
    var s = 0.0;
    for (var k = 0u; k < n; k = k + 1u) {
        let r = P.rects[k];
        let u = P.turns[k];
        if (u.y == 0.0 && r.w < at.y) {
            continue; // the light is above everything: only higher blocks matter
        }
        let w = unturn(at, k);
        let inv = 1.0 / (vec2<f32>(dv.x * u.x + dv.y * u.y, dv.y * u.x - dv.x * u.y) + vec2<f32>(1e-5));
        let t0 = (r.xy - w) * inv;
        let t1 = (r.zw - w) * inv;
        let tmin = max(min(t0.x, t1.x), min(t0.y, t1.y));
        let tmax = min(max(t0.x, t1.x), max(t0.y, t1.y));
        let near = max(tmin, 0.0) * len;
        let ov = tmax * len - near;
        let fall = exp(-near * 0.09);
        s = max(s, smoothstep(0.0, 0.12 + near * 0.12, ov) * fall);
    }
    return s;
}

fn shapes_background(w: vec2<f32>, t: f32) -> vec3<f32> {
    var sh = 0.25 + 0.2 * sin(w.x * 0.09 - w.y * 0.13 + t * 0.2);
    sh = shape_layer(w, t, 3.0, 10.0, 0.25, 0.08, 0.45, sh);
    sh = shape_layer(w, t, 4.0, 6.0, -0.4, 0.03, 0.35, sh);
    let col = ramp3(P.bg_b.rgb, P.bg_a.rgb, P.bg_shaft.rgb, sh);
    let l = key_light(t);
    let d = length((w - l) / vec2<f32>(P.info.x, P.info.y));
    let pool = exp(-d * d * 1.5);
    let lit = 1.0 - P.style.x * point_shadow(w, l);
    return col * (0.45 + 1.5 * pool) * lit;
}

@fragment
fn fs_background(i: FullscreenOut) -> @location(0) vec4<f32> {
    let clip = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0);
    let w = (clip - G.view.zw) / G.view.xy;
    let tt = G.t.x;
    if (P.info.w > 0.5) {
        var col = shapes_background(w, tt);
        // Outside the arena (narrow maps) the shapes sink into shadow.
        if (P.arena.x < 0.5) {
            if (w.x < 0.0 || w.y < 0.0 || w.x > P.info.x || w.y > P.info.y) {
                col *= 0.45;
            }
        } else {
            // No walls: the sides and bottom, which hurt, glow faintly along the edge.
            let e = min(min(w.x, P.info.x - w.x), w.y);
            col *= mix(0.5, 1.0, smoothstep(-0.05, 0.05, e));
            let pulse = 0.8 + 0.2 * sin(tt * 2.2 + (w.x + w.y) * 0.35);
            col += vec3<f32>(0.55, 0.07, 0.10) * pulse * (0.13 * exp(-max(e, 0.0) * 2.4) * step(0.0, e) + 0.5 * smoothstep(0.07, 0.02, abs(e)));
        }
        return vec4<f32>(col, 1.0);
    }
    let centre = vec2<f32>(20.0, 11.25);
    let d = length((w - centre) / vec2<f32>(26.0, 15.0));
    var col = mix(P.bg_b.rgb, P.bg_a.rgb, smoothstep(1.25, 0.0, d));
    // Soft painted mottling.
    col *= 0.86 + 0.28 * (0.5 + 0.28 * sin(w.x * 0.23 + tt * 0.07) + 0.22 * sin(w.y * 0.37 - w.x * 0.11 + 1.7));

    // Diagonal light shafts: wide soft bands across the light direction.
    let across = dot(w, vec2<f32>(-LIGHT_DIR.y, LIGHT_DIR.x));
    let along = dot(w, LIGHT_DIR);
    let sway = sin(tt * 0.08) * 1.2;
    let band = smoothstep(0.50, 0.92, vnoise1(across * 0.17 + sway * 0.2 + 7.3))
             + 0.5 * smoothstep(0.55, 0.95, vnoise1(across * 0.41 - 11.0));
    let reach = 1.0 - 0.75 * smoothstep(-18.0, 26.0, along);
    let shadow = block_shadow(w);
    let lit = 1.0 - shadow;
    col += P.bg_shaft.rgb * band * reach * lit * 0.085 * P.bg_shaft.a;
    // Shadow wedges.
    col *= 1.0 - P.style.x * shadow;

    // Dust motes catch the light.
    col += vec3<f32>(0.32, 0.42, 0.6) * dust_motes(w, tt) * (0.05 + 0.12 * band * lit) * P.style.z;
    return vec4<f32>(col, 1.0);
}

// ---------------------------------------------------------------- map rects

struct RectOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) half: vec2<f32>,
    @location(2) world: vec2<f32>,
    // Which top corners are chamfered: x = left, y = right (flat: 0 or 1).
    // z = 1 for the arena shell (drawn a little darker so it frames the play area).
    @location(3) @interpolate(flat) chamfer: vec3<f32>,
};

const EDGE_AA: f32 = 0.05;
const CHAMFER: f32 = 0.16;

// Is `q` inside the map's solid shell or any rect (outside the map counts as solid)?
fn solid_at(q: vec2<f32>) -> bool {
    if (q.x < 0.0 || q.y < 0.0 || q.x > P.info.x || q.y > P.info.y) {
        return P.arena.x < 0.5;
    }
    let n = u32(P.info.z);
    for (var k = 0u; k < n; k = k + 1u) {
        let r = P.rects[k];
        let l = unturn(q, k);
        if (l.x > r.x && l.y > r.y && l.x < r.z && l.y < r.w) {
            return true;
        }
    }
    return false;
}

@vertex
fn vs_rect(@builtin(vertex_index) vi: u32, @location(0) r: vec4<f32>, @location(1) u: vec4<f32>) -> RectOut {
    let c = quad_corner(vi);
    let centre = (r.xy + r.zw) * 0.5;
    let half = (r.zw - r.xy) * 0.5;
    let local = c * (half + vec2<f32>(EDGE_AA * 2.0));
    var o: RectOut;
    let at = centre + vec2<f32>(local.x * u.x - local.y * u.y, local.x * u.y + local.y * u.x);
    o.clip = world_to_clip(at);
    o.local = local;
    o.half = half;
    o.world = at;
    // A top corner is only cut when nothing solid touches it, so blocks resting
    // against walls or each other stay seamless.
    let e = 0.04;
    let tl = vec2<f32>(r.x, r.w);
    let tr = vec2<f32>(r.z, r.w);
    let free_l = !(solid_at(tl + vec2<f32>(-e, -e)) || solid_at(tl + vec2<f32>(e, e)) || solid_at(tl + vec2<f32>(-e, e)));
    let free_r = !(solid_at(tr + vec2<f32>(e, -e)) || solid_at(tr + vec2<f32>(-e, e)) || solid_at(tr + vec2<f32>(e, e)));
    if (u.y != 0.0) {
        // Tilted: keep the corners whole (their ends are often sunk into other blocks).
        o.chamfer = vec3<f32>(0.0);
        return o;
    }
    var shell = r.x <= 0.01 || r.y <= 0.01 || r.z >= P.info.x - 0.01 || r.w >= P.info.y - 0.01;
    if (P.info.w > 0.5 && r.y <= 0.01 && r.z - r.x > r.w - r.y) {
        shell = false; // the floor is ground like any platform, not frame
    }
    shell = shell && P.arena.x < 0.5;
    o.chamfer = vec3<f32>(select(0.0, 1.0, free_l), select(0.0, 1.0, free_r), select(0.0, 1.0, shell));
    return o;
}

fn sd_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_rect(i: RectOut) -> @location(0) vec4<f32> {
    let p = i.local;
    let h = i.half;
    // Crisp box, with the free top corners cut at 45 degrees.
    let q = abs(p) - h;
    var d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
    let cmax = min(CHAMFER, min(h.x, h.y) * 0.7);
    let cut = select(i.chamfer.x, i.chamfer.y, p.x > 0.0);
    if (cut > 0.5 && p.y > 0.0) {
        d = max(d, (q.x + q.y + cmax) * 0.70710678);
    }
    let aa = fwidth(d) * 0.9;
    let alpha = 1.0 - smoothstep(-aa, aa, d);
    if (alpha <= 0.0) {
        discard;
    }

    let w = i.world;
    let top = h.y - p.y;
    if (P.info.w > 0.5) {
        var f = block_field(w, G.t.x);
        // The outer shell sits back so the play area stands out.
        f *= 1.0 - 0.88 * i.chamfer.z;
        // Lit from above: a bright lip on top, falling off into the block.
        f *= 0.70 + 0.30 * exp(-top * 0.9);
        f += P.map_rim.rgb * 0.25 * smoothstep(0.10, 0.02, top) * (1.0 - i.chamfer.z);
        return vec4<f32>(f * alpha, alpha);
    }
    // Flat colour, a touch darker toward the bottom (soft inner shading).
    var fill = P.map_fill.rgb * (1.0 - 0.5 * i.chamfer.z);
    fill *= 1.0 - 0.20 * smoothstep(0.1, 2.2, top);
    // Soft inner shading toward the edges: rounded, pillowy look.
    fill *= 0.90 + 0.10 * smoothstep(0.0, 0.32, -d);
    // Cheap noise: faint mottling plus long thin diagonal streaks (ice / cracks).
    let sp = vec2<f32>(dot(w, vec2<f32>(0.9, -0.43)), dot(w, vec2<f32>(0.43, 0.9)));
    let st = smoothstep(0.70, 0.92, value_noise(vec2<f32>(sp.x * 2.3, sp.y * 0.16)))
           + 0.7 * smoothstep(0.72, 0.95, value_noise(vec2<f32>(sp.x * 4.1 + 9.0, sp.y * 0.30 + 4.0)));
    fill = mix(fill, P.map_fx.rgb, clamp(st * P.map_fx.a * 0.55, 0.0, 0.8));
    // Lighter top face with a soft falloff and a crisp hairline where it ends.
    let th = min(0.22, h.y * 0.9);
    let face = 1.0 - smoothstep(th * 0.55, th, top);
    var col = mix(fill, P.map_rim.rgb * (1.0 - 0.5 * i.chamfer.z), face);
    col += (P.map_rim.rgb - col) * 0.5 * smoothstep(0.03, 0.0, abs(top - th)) * 0.3;
    // Edge definition: very thin darker inner line keeps shapes crisp.
    col *= 0.93 + 0.07 * smoothstep(0.0, 0.05, -d);
    return vec4<f32>(col * alpha, alpha);
}

// ---------------------------------------------------------------- projectiles
//
// Each bullet is a small rocket capsule pointing along its velocity with a short
// flame tail in the owner colour. Under heavy load (G.t.w small) or for tiny
// bullets the capsule collapses into a simple bright dot.

struct ProjIn {
    @location(0) pos: vec2<f32>,
    @location(1) prev: vec2<f32>,
    @location(2) vel: vec2<f32>,
    @location(3) anchor: vec2<f32>,
    @location(4) radius: f32,
    @location(5) pmeta: u32,
};

struct ProjOut {
    @builtin(position) clip: vec4<f32>,
    // Local coordinates in bullet radii: x along the flight direction.
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) glow: f32,
    // x = capsule half-length (radii), y = flame length (radii), z = flicker seed
    @location(3) shape: vec3<f32>,
    // Mod bullet style slot (0 = built-in look).
    @location(4) @interpolate(flat) style: u32,
};

const HALO: f32 = 2.6;

// G.t.w = screen density factor in (0, 1]: 1 = sparse, small = extreme chaos.
// Halos (cosmetic) shrink and dim with density; owner-coloured cores (gameplay
// information) always stay readable.
fn halo_extent() -> f32 {
    return mix(1.35, HALO, G.t.w);
}

@vertex
fn vs_projectile(@builtin(vertex_index) vi: u32, inst: ProjIn) -> ProjOut {
    let p = mix(inst.prev, inst.pos, G.t.y);
    let owner = (inst.pmeta >> 16u) & 15u;
    let arch = inst.pmeta & 63u;
    let c = quad_corner(vi);
    // Never smaller than ~1.5 px so tiny bullets stay visible.
    let r = max(inst.radius, 1.5 / G.t.z);
    let rpx = r * G.t.z;
    // How "rocket-like" this bullet may be: big on screen and not in a crowd.
    let rich = clamp((rpx - 2.5) / 3.5, 0.0, 1.0) * smoothstep(0.3, 0.8, G.t.w);
    let e = 1.0 + 0.3 * rich;
    let fl = 1.8 * rich;
    let ext = halo_extent();
    let speed = length(inst.vel);
    var dir = vec2<f32>(1.0, 0.0);
    if (speed > 0.01) {
        dir = inst.vel / speed;
    }
    let perp = vec2<f32>(-dir.y, dir.x);
    let xf = e - 1.0 + ext;
    let xb = e - 1.0 + ext + fl;
    let x = select(-xb, xf, c.x > 0.0);
    let y = c.y * ext;
    var o: ProjOut;
    o.clip = world_to_clip(p + (dir * x + perp * y) * r);
    o.uv = vec2<f32>(x, y);
    o.color = P.owner[owner].rgb;
    o.glow = P.arch[arch].y;
    o.shape = vec3<f32>(e, fl, hash21(inst.prev * 3.7 + inst.vel));
    o.style = u32(P.arch[arch].w + 0.5);
    return o;
}

@fragment
fn fs_projectile(i: ProjOut) -> @location(0) vec4<f32> {
    // Screen-space derivatives must be taken in uniform control flow (WebGPU enforces it), so
    // measure the capsule edge before any style branch, discard or early return below.
    let hx0 = max(i.shape.x - 1.0, 0.0);
    let edge_aa = fwidth(length(vec2<f32>(i.uv.x - clamp(i.uv.x, -hx0, hx0), i.uv.y)) - 1.0);
    if (i.style > 0u) {
        // Mod bullet style (validated snippet, see mod_shaders.rs).
        if (length(i.uv) > halo_extent() + 2.0) {
            discard;
        }
        let c = dispatch_style(i.style, i.uv, i.color, i.glow, G.t.x, i.shape.z);
        return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(64.0)) * mix(0.4, 1.0, G.t.w), 0.0);
    }
    let e = i.shape.x;
    let fl = i.shape.y;
    let ext = halo_extent();
    let hx = max(e - 1.0, 0.0);
    if (e < 1.001) {
        // Crowd / tiny bullet: a plain bright dot (cheap path, same as the classic look).
        let d = length(i.uv);
        if (d > ext) {
            discard;
        }
        let dens = G.t.w;
        let core = smoothstep(1.0, 0.7, d);
        let hot = smoothstep(0.5, 0.0, d);
        let halo = exp(-d * d * 1.1) * (1.0 - d / ext) * dens;
        let c = i.color * (core * 1.45 + halo * 1.5) * i.glow + vec3<f32>(1.0, 0.97, 0.9) * hot * i.glow * (0.35 + 1.1 * dens);
        return vec4<f32>(c * mix(0.4, 1.0, dens), 0.0);
    }
    // Distance to the capsule's axis segment (in radii).
    let ax = i.uv.x - clamp(i.uv.x, -hx, hx);
    let dd = length(vec2<f32>(ax, i.uv.y));
    if (dd > ext && i.uv.x > -hx - 0.5) {
        discard;
    }
    let dens = G.t.w;
    let t = G.t.x;

    // Capsule body: crisp edge, white-hot nose and centre stripe.
    let bd = dd - 1.0;
    let aa = max(edge_aa, 0.02);
    let body = 1.0 - smoothstep(-aa, aa, bd);
    let nose = smoothstep(hx - 0.1, hx + 0.9, i.uv.x) * smoothstep(0.0, 0.3, hx);
    let stripe = smoothstep(0.55, 0.0, abs(i.uv.y)) * 0.4;
    let white = vec3<f32>(1.0, 0.97, 0.9);
    var col = (mix(i.color * 1.45, white, nose * 0.85 + stripe)) * body * i.glow;

    // Flame: teardrop tail, hot at the body, owner colour at the tip.
    if (fl > 0.0) {
        let s = (0.5 - e - i.uv.x) / fl;
        if (s > 0.0 && s < 1.0) {
            let flick = 0.88 + 0.12 * sin(t * 55.0 + i.shape.z * 40.0 + s * 9.0);
            let wd = 0.95 * (1.0 - s) * flick + 0.05;
            let f = smoothstep(1.0, 0.25, abs(i.uv.y) / wd) * pow(1.0 - s, 1.2);
            col += mix(vec3<f32>(1.0, 0.92, 0.6), i.color * 1.2, smoothstep(0.0, 0.8, s)) * f * 2.0 * i.glow;
        }
    }

    // Soft halo (toned down, shrinks with density) and a hot centre for tiny dots.
    let halo = exp(-dd * dd * 1.1) * (1.0 - min(dd / ext, 1.0)) * dens;
    let hot = smoothstep(0.55, 0.0, dd) * (0.35 + 1.1 * dens) * (1.0 - nose);
    col += i.color * halo * 1.5 * i.glow + white * hot * i.glow * body;
    // Crowds of bullets would otherwise stack up into a white-out: dim each one a bit.
    return vec4<f32>(col * mix(0.4, 1.0, dens), 0.0);
}

// ---------------------------------------------------------------- trails

struct TrailOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs_trail(@builtin(vertex_index) vi: u32, inst: ProjIn) -> TrailOut {
    let head = mix(inst.prev, inst.pos, G.t.y);
    let owner = (inst.pmeta >> 16u) & 15u;
    let arch = inst.pmeta & 63u;
    let speed = length(inst.vel);
    var o: TrailOut;
    o.color = P.owner[owner].rgb * P.arch[arch].y * mix(0.22, 1.15, G.t.w);
    let len = min(speed * P.arch[arch].x * 1.8, distance(head, inst.anchor));
    let r = max(inst.radius, 1.5 / G.t.z);
    if (len < r || speed < 0.01) {
        o.clip = vec4<f32>(2.0, 2.0, 0.0, 1.0); // degenerate, culled
        o.uv = vec2<f32>(0.0);
        return o;
    }
    let dir = inst.vel / speed;
    let perp = vec2<f32>(-dir.y, dir.x);
    let tail = head - dir * len;
    let c = quad_corner(vi);
    let along = c.x * 0.5 + 0.5;
    let width = r * 0.95;
    o.clip = world_to_clip(mix(tail, head, along) + perp * c.y * width);
    o.uv = vec2<f32>(along, c.y);
    return o;
}

@fragment
fn fs_trail(i: TrailOut) -> @location(0) vec4<f32> {
    let taper = max(i.uv.x, 0.0001);
    let edge = abs(i.uv.y) / taper;
    if (edge > 1.0) {
        discard;
    }
    let body = (1.0 - edge * edge) * i.uv.x * i.uv.x;
    return vec4<f32>(i.color * body * 1.2, 0.0);
}

// ---------------------------------------------------------------- flashes
//
// Impact and explosion flashes are built from a handful of soft overlapping
// circles (hash-seeded, expanding and fading from white-hot to the owner colour)
// plus thin streak sparks. Everything is analytic inside one quad per flash.

struct FlashIn {
    // pos.xy, radius, progress t in [0,1]
    @location(0) a: vec4<f32>,
    // color.rgb, kind
    @location(1) b: vec4<f32>,
    // dir.xy, intensity, seed
    @location(2) c: vec4<f32>,
};

struct FlashOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) a: vec4<f32>,
    @location(2) b: vec4<f32>,
    @location(3) c: vec4<f32>,
};

@vertex
fn vs_flash(@builtin(vertex_index) vi: u32, inst: FlashIn) -> FlashOut {
    var q = quad_corner(vi);
    // Sparks only occupy the area their streaks have reached so far.
    if (u32(inst.b.w + 0.5) == 2u) {
        let t = inst.a.w;
        q *= min(0.2 + 0.95 * (1.0 - (1.0 - t) * (1.0 - t)), 1.0);
    }
    var o: FlashOut;
    o.clip = world_to_clip(inst.a.xy + q * inst.a.z);
    o.uv = q;
    o.a = inst.a;
    o.b = inst.b;
    o.c = inst.c;
    return o;
}

fn hash11(n: f32) -> f32 {
    var p = fract(n * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

fn hash12(n: f32) -> vec2<f32> {
    return vec2<f32>(hash11(n), hash11(n + 31.7));
}

// White-hot -> yellow -> owner colour as a blob ages (lt in 0..1).
fn heat(lt: f32, owner: vec3<f32>) -> vec3<f32> {
    let hot = vec3<f32>(1.0, 0.97, 0.88);
    let mid = mix(vec3<f32>(1.0, 0.72, 0.25), owner, 0.45);
    return mix(mix(hot, mid, smoothstep(0.0, 0.2, lt)), owner * 1.25, smoothstep(0.15, 0.6, lt));
}

// A cluster of `n` soft overlapping discs. Returns additive colour.
fn blob_cluster(uv: vec2<f32>, t: f32, seed: f32, dir: vec2<f32>, owner: vec3<f32>, n: i32, edge: f32) -> vec3<f32> {
    var acc = vec3<f32>(0.0);
    let bias = dir * 0.16;
    for (var k = 0; k < n; k = k + 1) {
        let fk = f32(k);
        let h = hash12(seed * 91.7 + fk * 7.31);
        let h2 = hash12(seed * 13.1 + fk * 3.7 + 100.0);
        var off = vec2<f32>(0.0);
        if (k > 0) {
            off = normalize(vec2<f32>(h.x, h2.x) * 2.0 - 1.0 + vec2<f32>(1e-3)) * (0.2 + 0.34 * h2.y) + bias;
        }
        let delay = select(h2.y * 0.3, 0.0, k == 0);
        let lt = clamp((t - delay) / (1.0 - delay), 0.0, 1.0);
        let grow = sqrt(lt);
        let rad = (0.11 + 0.13 * h.y) * (0.3 + 0.95 * grow) * select(1.0, 1.7, k == 0);
        let c = off * (0.3 + 0.7 * grow);
        let dist = length(uv - c);
        // Cheap reject: most pixels of the quad are outside most discs.
        if (dist >= rad) {
            continue;
        }
        let disc = 1.0 - smoothstep(rad * (1.0 - edge), rad, dist);
        let life = pow(1.0 - lt, 1.3) * smoothstep(0.0, 0.04, t - delay + 0.04);
        acc += heat(lt, owner) * disc * life * select(0.5, 0.7, k == 0);
    }
    return acc;
}

// Thin streak sparks flying out from the centre, biased toward `dir`.
// The angle around the centre is split into `n` sectors with one tapered streak
// each, so a pixel only evaluates the streak of its own sector (O(1), not O(n)).
fn spark_streaks(uv: vec2<f32>, t: f32, seed: f32, dir: vec2<f32>, owner: vec3<f32>, radius: f32, n: i32) -> vec3<f32> {
    let dl = length(dir);
    let spread = select(3.1416, 1.25, dl > 0.1);
    let base = select(0.0, atan2(dir.y, dir.x), dl > 0.1);
    let r = length(uv);
    var rel = atan2(uv.y, uv.x) - base;
    rel = rel - 6.2832 * floor((rel + 3.1416) / 6.2832);
    if (abs(rel) >= spread || r < 0.02) {
        return vec3<f32>(0.0);
    }
    let fn_ = f32(n);
    let sector = min(floor((rel + spread) / (2.0 * spread) * fn_), fn_ - 1.0);
    let h = hash12(seed * 57.3 + sector * 5.17);
    // Streak angle inside its sector (kept off the sector borders).
    let a = -spread + (sector + 0.15 + 0.7 * h.x) / fn_ * 2.0 * spread;
    let da = rel - a;
    let along = r * cos(da);
    let perp = r * sin(da);
    let sp = 0.5 + 0.5 * h.y;
    let head = 0.05 + sp * 0.95 * (1.0 - (1.0 - t) * (1.0 - t));
    let len = (0.18 + 0.32 * h.y) * (1.0 - 0.35 * t);
    let tail = max(head - len, 0.0);
    // ~1.3 px half-width at the head regardless of zoom or flash size.
    let wd = max(1.3 / (G.t.z * radius), 0.003) * (1.0 - 0.4 * t);
    let aa = max(0.6 / (G.t.z * radius), 0.002);
    let hh = clamp((along - tail) / max(head - tail, 1e-4), 0.0, 1.0);
    let d = length(vec2<f32>(along - clamp(along, tail, head), perp)) - wd * mix(0.2, 1.0, hh);
    let line = 1.0 - smoothstep(-aa, aa, d);
    let col = mix(vec3<f32>(1.0, 0.86, 0.42), owner, 0.3);
    return col * line * pow(1.0 - t, 0.7) * (1.0 + 0.5 * h.x) * 1.3;
}

@fragment
fn fs_flash(i: FlashOut) -> @location(0) vec4<f32> {
    let d = length(i.uv);
    if (d > 1.0) {
        discard;
    }
    let t = i.a.w;
    let kind = u32(i.b.w + 0.5);
    let fade = 1.0 - t;
    let owner = i.b.rgb;
    let seed = i.c.w;
    var col = vec3<f32>(0.0);
    if (kind == 0u) {
        // Burst: cluster of soft round blobs, white-hot core.
        col = blob_cluster(i.uv, t, seed, i.c.xy, owner, 6, 0.28);
    } else if (kind == 1u) {
        // Shockwave ring (block / kill): crisp thin ring plus a faint inner wash.
        let ring_r = mix(0.2, 1.0, 1.0 - fade * fade);
        // 1.5 .. 4 px thick, thinning as it fades.
        let w = (1.2 + 1.6 * fade) / (G.t.z * i.a.z);
        let ring = smoothstep(w, w * 0.3, abs(d - ring_r)) * fade;
        let wash = smoothstep(ring_r, 0.0, d) * fade * fade * 0.12;
        col = mix(owner, vec3<f32>(1.0), 0.25) * (ring * 1.6 + wash);
    } else if (kind == 2u) {
        // Sparks: thin streaks plus a tiny soft puff at the source.
        let puff = (1.0 - smoothstep(0.05, 0.22, d)) * fade * fade;
        col = spark_streaks(i.uv, t, seed, i.c.xy, owner, i.a.z, select(6, 10, i.a.z > 1.5)) + heat(t, owner) * puff * 0.7;
    } else {
        // Dust puff (landing): three soft low-key blobs, non-neon.
        col = blob_cluster(i.uv, t * 0.9, seed, vec2<f32>(0.0, 0.4), owner, 3, 0.7) * 0.4;
    }
    return vec4<f32>(col * i.c.z * 0.22 * (0.35 + 0.65 * G.t.w), 0.0);
}

// ---------------------------------------------------------------- players
//
// Jelly blobs: a wobbly dome body with faceted translucent shards, big oval
// eyes that follow the aim, a tiny mouth that reflects the current state and a
// stubby arm holding a simple gun.

struct PlayerIn {
    // centre.xy, scale.xy (squash & stretch)
    @location(0) a: vec4<f32>,
    // aim.xy, lean (rad), recoil
    @location(1) b: vec4<f32>,
    // color.rgb, hit flash
    @location(2) c: vec4<f32>,
    // hp fraction, shield, blink, block cooldown fraction
    @location(3) d: vec4<f32>,
    // spawn scale, spawn glow, recent-damage hp fraction, creator look: HP bar height (0 = stock face)
    @location(4) e: vec4<f32>,
    // left foot.xy, right foot.xy (from the player position)
    @location(5) f: vec4<f32>,
    // free hand.xy, zw unused
    @location(6) g: vec4<f32>,
};

struct PlayerOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) a: vec4<f32>,
    @location(2) b: vec4<f32>,
    @location(3) c: vec4<f32>,
    @location(4) d: vec4<f32>,
    @location(5) e: vec4<f32>,
    @location(6) f: vec4<f32>,
    @location(7) g: vec4<f32>,
};

const PLAYER_QUAD: f32 = 1.7;
// Mirrored in avatar.rs: the body is a ball riding above the feet on two legs.
const BODY_RADIUS: f32 = 0.40;
const BODY_LIFT: f32 = 0.22;
// Distance from the body centre to the gun's receiver (the body radius is 0.57).
const GUN_REACH: f32 = 0.80;

@vertex
fn vs_player(@builtin(vertex_index) vi: u32, inst: PlayerIn) -> PlayerOut {
    let q = quad_corner(vi);
    var o: PlayerOut;
    o.local = q * PLAYER_QUAD;
    // Spawn pop: the whole sprite scales about the body centre (local stays
    // unscaled, so the shading is identical, just smaller/larger).
    o.clip = world_to_clip(inst.a.xy + o.local * max(inst.e.x, 0.001));
    o.a = inst.a;
    o.b = inst.b;
    o.c = inst.c;
    o.d = inst.d;
    o.e = inst.e;
    o.f = inst.f;
    o.g = inst.g;
    return o;
}

fn sd_capsule(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

// A bendy limb: a quadratic curve from `a` to `b` pulled sideways by `bend`.
fn sd_noodle(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, bend: vec2<f32>, r: f32) -> f32 {
    let c = (a + b) * 0.5 + bend;
    var prev = a;
    var d = 1e3;
    for (var k = 1; k <= 6; k = k + 1) {
        let t = f32(k) / 6.0;
        let q = mix(mix(a, c, t), mix(c, b, t), t);
        d = min(d, sd_capsule(p, prev, q, r));
        prev = q;
    }
    return d;
}

fn over(dst: vec4<f32>, src_rgb: vec3<f32>, a: f32) -> vec4<f32> {
    // Premultiplied "src over dst".
    return vec4<f32>(src_rgb * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a));
}

fn cov(d: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, d);
}

// Signed distance to a line through the origin at angle `ang`, offset `off`.
fn facet(q: vec2<f32>, ang: f32, off: f32) -> f32 {
    return dot(q, vec2<f32>(cos(ang), sin(ang))) - off;
}

fn shade_player(i: PlayerOut, outline_w: f32) -> vec4<f32> {
    let p = i.local;
    let aim = i.b.xy;
    let lean = i.b.z;
    let recoil = i.b.w;
    let color = i.c.rgb;
    // c.w < 0: cloaked, |c.w| = visibility; otherwise the hit flash.
    let flash = max(i.c.w, 0.0);
    let vis = select(1.0, -i.c.w, i.c.w < 0.0);
    let hp = i.d.x;
    let shield = i.d.y;
    let blink = i.d.z;
    let aa = fwidth(p.x) * 1.4;
    let tt = G.t.x;
    let ink = P.outline.rgb;
    // Deterministic per-player seed from the owner colour.
    let seed = hash21(color.rg * 17.3 + vec2<f32>(color.b * 3.1, 0.7));

    // Mood weights (the flash decays slowly; whiteness uses a higher power).
    let hurt = smoothstep(0.07, 0.4, flash);
    let guard = smoothstep(0.3, 0.8, shield);
    let fire = smoothstep(0.15, 0.6, recoil) * (1.0 - hurt);
    let weak = smoothstep(0.38, 0.2, hp) * (1.0 - hurt);

    // ---- Body: a ball with a gentle wobble.
    let sc = i.a.zw;
    let breath = 1.0 + 0.018 * sin(tt * 3.2 + seed * 6.28);
    let rxy = vec2<f32>(BODY_RADIUS) * sc * breath;
    let body_c = vec2<f32>(0.0, BODY_LIFT + (sc.y - 1.0) * 0.5);
    let bp = rot2(p, -lean);
    let q = bp - body_c;
    let qn = q / rxy;
    let ang = atan2(q.y, q.x);
    let amp = 0.006 + 0.015 * min(abs(lean) * 3.0 + hurt * 0.4, 0.6);
    let wob = amp * sin(ang * 3.0 + tt * 2.6 + seed * 6.28) + amp * 0.7 * sin(ang * 5.0 - tt * 3.3 + seed * 3.0);
    let d_body = (length(qn) - 1.0 - wob) * min(rxy.x, rxy.y);

    // ---- Gun (simple blocky pistol) held out on a little arm, clear of the body.
    // GUN_REACH is mirrored in hud.rs (ammo pips) and visuals.rs (muzzle flash).
    let flip = select(1.0, -1.0, aim.x < 0.0);
    let perp = vec2<f32>(-aim.y, aim.x) * flip;
    let g_c = aim * (GUN_REACH - recoil * 0.07);
    let gp = vec2<f32>(dot(p - g_c, aim), dot(p - g_c, perp));
    let d_recv = sd_box(gp - vec2<f32>(0.10, 0.0), vec2<f32>(0.17, 0.075), 0.035);
    let d_barrel = sd_box(gp - vec2<f32>(0.38, 0.015), vec2<f32>(0.13, 0.04), 0.02);
    let d_grip = sd_box(rot2(gp - vec2<f32>(0.03, -0.13), 0.25), vec2<f32>(0.045, 0.085), 0.02);
    let d_muzzle = sd_box(gp - vec2<f32>(0.50, 0.015), vec2<f32>(0.03, 0.05), 0.012);
    let d_gun = min(min(d_recv, d_barrel), d_grip);
    let hand_c = g_c + aim * 0.03 - perp * 0.06;
    let d_hand = length(p - hand_c) - 0.095;
    // Noodle arm: sags below the line to the gun, and buckles with the recoil.
    let d_arm_raw = sd_noodle(p, body_c, hand_c, -perp * (0.16 + 0.22 * recoil), 0.055);
    // The arm only shows where it leaves the body.
    let d_arm = max(d_arm_raw, -d_body - 0.015);

    // ---- Legs and the free arm (behind the body). Feet and hand are animated on
    // the CPU (visuals.rs); the knees bend toward the side the player faces.
    var d_legs = 1e3;
    var d_feet = 1e3;
    for (var k = 0; k < 2; k = k + 1) {
        let side = select(-1.0, 1.0, k == 1);
        let hip = rot2(body_c + vec2<f32>(side * 0.17, -0.30) * sc, lean);
        let foot = select(i.f.xy, i.f.zw, k == 1);
        let slack = max(0.40 - length(foot - hip), 0.0);
        let knee = vec2<f32>(flip * (0.05 + slack * 0.6), slack * 0.25);
        d_legs = min(d_legs, sd_noodle(p, hip, foot, knee, 0.042));
        let fp = (p - foot - vec2<f32>(flip * 0.035, 0.0)) / vec2<f32>(0.115, 0.075);
        d_feet = min(d_feet, (length(fp) - 1.0) * 0.075);
    }
    let free_hand = i.g.xy;
    let d_free = sd_noodle(p, body_c, free_hand, vec2<f32>(-flip * 0.10, -0.12), 0.05);
    let d_fhand = length(p - free_hand) - 0.09;
    let d_limbs = min(min(d_legs, d_feet), min(d_free, d_fhand));

    var col = vec4<f32>(0.0);

    // Shield bubble (emissive, behind the body).
    if (shield > 0.0) {
        let dr = abs(length(p) - 1.15);
        let ring = smoothstep(0.07, 0.0, dr) * shield;
        let fillb = smoothstep(1.15, 0.6, length(p)) * 0.16 * shield;
        col = vec4<f32>(color * (ring * 3.0 + fillb), max(ring, fillb) * 0.9);
    }

    // Thin ink outline around the whole silhouette.
    let d_union = min(min(min(d_body, d_gun), min(d_hand, d_arm)), d_limbs);
    col = over(col, ink, 1.0 - smoothstep(outline_w - aa, outline_w + aa, d_union));
    col = over(col, mix(color * 0.72, vec3<f32>(2.0), pow(flash, 6.0)), cov(d_limbs, aa));
    // Ink line between the limbs and the ball in front of them.
    col = over(col, ink, 1.0 - smoothstep(outline_w * 0.7 - aa, outline_w * 0.7 + aa, d_body));

    // ---- Body fill: flat colour, soft shading and faceted translucent shards.
    let body_a = cov(d_body, aa);
    var fillc = color * (1.0 - 0.16 * smoothstep(0.0, -0.55, q.y));
    fillc += vec3<f32>(1.0) * 0.10 * smoothstep(0.42, 0.0, length(q - vec2<f32>(-0.17, 0.22)));
    let a0 = hash11(seed * 10.0 + 1.0) * 6.2832;
    let a1 = hash11(seed * 10.0 + 2.0) * 6.2832;
    let a2 = hash11(seed * 10.0 + 3.0) * 6.2832;
    let a3 = hash11(seed * 10.0 + 4.0) * 6.2832;
    let o0 = (hash11(seed * 10.0 + 5.0) - 0.5) * 0.5;
    let o1 = (hash11(seed * 10.0 + 6.0) - 0.5) * 0.5;
    let o2 = (hash11(seed * 10.0 + 7.0) - 0.5) * 0.5;
    let o3 = (hash11(seed * 10.0 + 8.0) - 0.5) * 0.5;
    let sa = aa * 1.2;
    let s_dark = 1.0 - smoothstep(-sa, sa, -facet(q, a0, o0));
    let s_light = (1.0 - smoothstep(-sa, sa, -facet(q, a1, o1))) * (1.0 - smoothstep(-sa, sa, -facet(q, a2, o2)));
    let s_dark2 = (1.0 - smoothstep(-sa, sa, -facet(q, a3, o3))) * (1.0 - s_dark);
    fillc *= 1.0 - 0.15 * s_dark - 0.09 * s_dark2;
    fillc = mix(fillc, fillc * 1.2 + vec3<f32>(0.05), 0.55 * s_light);
    // Thin emissive rim (the HDR pass blooms this a little; the LDR pass clamps it).
    let rim = smoothstep(-0.07, -0.01, d_body);
    var body = fillc * 0.95 + color * rim * 0.9;
    body = mix(body, vec3<f32>(2.0), pow(flash, 6.0));
    col = over(col, body, body_a);

    // ---- Arm, gun and hand.
    let arm_a = cov(d_arm, aa);
    col = over(col, ink, arm_a);
    col = over(col, color * 0.84, cov(d_arm + 0.02, aa));
    let gun_a = cov(d_gun, aa);
    col = over(col, vec3<f32>(0.17, 0.19, 0.26), gun_a);
    col = over(col, vec3<f32>(0.27, 0.30, 0.40), gun_a * cov(d_recv + 0.03, aa) * smoothstep(0.0, 0.05, gp.y - 0.02));
    col = over(col, color * 1.4, cov(d_muzzle, aa) * gun_a);
    col = over(col, ink, cov(d_hand, aa));
    col = over(col, color * (1.04 - 0.1 * hurt), cov(d_hand + 0.015, aa));

    // ---- Face: big oval eyes follow the aim; a tiny mouth shows the state.
    // e.w = 1: the player wears a creator look, drawn on top by avatar.wgsl instead.
    let stock_face = i.e.w < 0.5;
    let shift = aim * vec2<f32>(0.12, 0.085) * sc;
    // The face is authored for a 0.57 ball; scale it to this one.
    let fk = BODY_RADIUS / 0.57;
    let fq = (q - shift) / fk;
    let eye_open = 1.0 - max(blink, 0.0);
    var ery = 0.15 * (1.0 - 0.3 * fire - 0.4 * guard - 0.55 * hurt - 0.15 * weak);
    ery = max(ery * eye_open, 0.012);
    let erx = 0.09 * (1.0 + 0.5 * hurt + 0.25 * guard);
    let glint_k = 1.0 - max(hurt, max(guard, blink));
    for (var k = 0; k < 2; k = k + 1) {
        let side = select(-1.0, 1.0, k == 1);
        let tilt = side * (0.65 * hurt + 0.28 * guard) - side * 0.12 * weak;
        let ep = rot2(fq - vec2<f32>(side * 0.215, 0.085), -tilt);
        let eq = ep / vec2<f32>(erx, ery);
        let d_eye = (length(eq) - 1.0) * min(erx, ery);
        let eye_a = cov(d_eye, aa) * body_a * select(0.0, 1.0, stock_face);
        col = over(col, ink, eye_a);
        let d_glint = length(ep - vec2<f32>(-0.026, 0.06 * (ery / 0.15))) - 0.024;
        col = over(col, vec3<f32>(1.0), cov(d_glint, aa) * eye_a * glint_k * 0.9);
    }
    // Mouth: a capsule that morphs between a flat line, an "o", a wavy line and a frown.
    var hl = 0.10;
    var mr = 0.026;
    var curve = 0.0;
    var wave = 0.0;
    hl = mix(hl, 0.16, guard);
    mr = mix(mr, 0.031, guard);
    hl = mix(hl, 0.085, weak);
    curve = mix(curve, 0.05, weak);
    hl = mix(hl, 0.12, hurt);
    wave = hurt * 0.022;
    hl = mix(hl, 0.012, fire);
    mr = mix(mr, 0.05, fire);
    var mp = fq - vec2<f32>(0.0, -0.17);
    let mx = clamp(mp.x / max(hl, 0.05), -1.5, 1.5);
    mp.y -= curve * (1.0 - mx * mx) - curve * 0.5;
    mp.y -= wave * sin(mp.x * 55.0);
    let d_mouth = sd_capsule(mp, vec2<f32>(-hl, 0.0), vec2<f32>(hl, 0.0), mr);
    col = over(col, ink, cov(d_mouth, aa) * body_a * select(0.0, 1.0, stock_face));

    // ---- HP bar (unrotated, above the head): a small rounded pill.
    // e.w > 0.5: a creator look; it carries the bar height (raised over tall hats).
    let bp2 = p - vec2<f32>(0.0, select(0.95, i.e.w, i.e.w > 0.5));
    let bar_half = vec2<f32>(0.5, 0.055);
    let d_bar = sd_box(bp2, bar_half, 0.05);
    let bar_a = cov(d_bar - 0.025, aa);
    if (bar_a > 0.0) {
        let inner = cov(d_bar, aa);
        let filled = select(0.0, 1.0, bp2.x < (hp * 2.0 - 1.0) * bar_half.x);
        // Recent damage: a bright chip between the new HP and where it was.
        let lag = select(0.0, 1.0, bp2.x < (max(i.e.z, hp) * 2.0 - 1.0) * bar_half.x) * (1.0 - filled);
        var fill_col = mix(color * 0.35, color * 1.3, filled);
        fill_col = mix(fill_col, vec3<f32>(1.0, 0.95, 0.85), lag);
        let bar_col = mix(ink, fill_col, inner);
        col = over(col, bar_col, bar_a * 0.95);
    }
    // Spawn glow: the blob arrives white-hot and cools to its own colour.
    let glow = i.e.y;
    if (glow > 0.0 && col.a > 0.0) {
        col = vec4<f32>(mix(col.rgb, mix(color, vec3<f32>(1.0), 0.6) * col.a * 1.6, glow), col.a);
    }
    // Premultiplied: scaling everything fades the whole player.
    return col * vis;
}

// Drawn into HDR: contributes the rim/shield glow to bloom.
@fragment
fn fs_player(i: PlayerOut) -> @location(0) vec4<f32> {
    return shade_player(i, 0.04);
}

// Drawn again after tonemapping, straight onto the output, so players stay
// crisp and readable no matter how much bloom the chaos produces.
@fragment
fn fs_player_ldr(i: PlayerOut) -> @location(0) vec4<f32> {
    var c = shade_player(i, 0.045);
    c = vec4<f32>(min(c.rgb, vec3<f32>(c.a)), c.a);
    if (G.post2.w > 0.5 && c.a > 0.0) {
        let straight = c.rgb / c.a;
        let lo = straight * 12.92;
        let hi = 1.055 * pow(straight, vec3<f32>(1.0 / 2.4)) - 0.055;
        c = vec4<f32>(select(hi, lo, straight <= vec3<f32>(0.0031308)) * c.a, c.a);
    }
    return c;
}
