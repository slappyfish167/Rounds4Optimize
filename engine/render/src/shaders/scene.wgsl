// Scene passes rendered into the HDR target: background, map, trails,
// projectiles, flashes and players.

// ---------------------------------------------------------------- background

@vertex
fn vs_background(@builtin(vertex_index) vi: u32) -> FullscreenOut {
    return fullscreen(vi);
}

@fragment
fn fs_background(i: FullscreenOut) -> @location(0) vec4<f32> {
    let clip = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0);
    let w = (clip - G.view.zw) / G.view.xy;
    let centre = vec2<f32>(20.0, 11.25);
    let d = length((w - centre) / vec2<f32>(26.0, 15.0));
    var col = mix(P.bg_b.rgb, P.bg_a.rgb, smoothstep(1.25, 0.0, d));
    // Slowly drifting "ink stains".
    let n = value_noise(w * 0.12 + vec2<f32>(G.t.x * 0.015, 0.0)) * 0.6
          + value_noise(w * 0.31 - vec2<f32>(0.0, G.t.x * 0.02)) * 0.4;
    col *= 0.82 + 0.36 * n;
    // Faint dot grid.
    let g = fract(w) - 0.5;
    let dotv = smoothstep(0.055, 0.025, length(g));
    col += vec3<f32>(0.010, 0.011, 0.016) * dotv;
    return vec4<f32>(col, 1.0);
}

// ---------------------------------------------------------------- map rects

struct RectOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) half: vec2<f32>,
    @location(2) world: vec2<f32>,
};

const OUTLINE: f32 = 0.07;

@vertex
fn vs_rect(@builtin(vertex_index) vi: u32, @location(0) r: vec4<f32>) -> RectOut {
    let c = quad_corner(vi);
    let centre = (r.xy + r.zw) * 0.5;
    let half = (r.zw - r.xy) * 0.5;
    let local = c * (half + vec2<f32>(OUTLINE * 2.0));
    var o: RectOut;
    o.clip = world_to_clip(centre + local);
    o.local = local;
    o.half = half;
    o.world = centre + local;
    return o;
}

fn sd_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_rect(i: RectOut) -> @location(0) vec4<f32> {
    let d = sd_box(i.local, i.half, 0.08);
    let aa = fwidth(d) * 1.2;
    let outer = 1.0 - smoothstep(OUTLINE - aa, OUTLINE + aa, d);
    if (outer <= 0.0) {
        discard;
    }
    let inner = 1.0 - smoothstep(-aa, aa, d);
    // Fill: slate with a soft vertical gradient and subtle noise.
    let gy = clamp(i.local.y / max(i.half.y, 0.001), -1.0, 1.0);
    var fill = P.map_fill.rgb * (0.85 + 0.25 * (gy * 0.5 + 0.5));
    fill *= 0.92 + 0.16 * value_noise(i.world * 2.3);
    // Bright rim along the top surface (where players stand), faintly emissive.
    let top = i.half.y - i.local.y;
    let rim = smoothstep(0.09, 0.0, top) * inner;
    fill = mix(fill, P.map_rim.rgb, rim);
    let col = mix(P.outline.rgb, fill, inner);
    return vec4<f32>(col * outer, outer);
}

// ---------------------------------------------------------------- projectiles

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
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) glow: f32,
};

const HALO: f32 = 3.0;

// G.t.w = screen density factor in (0, 1]: 1 = sparse, small = extreme chaos.
// Halos (cosmetic) shrink and dim with density; owner-coloured cores (gameplay
// information) always stay readable.
fn halo_extent() -> f32 {
    return mix(1.35, HALO, G.t.w);
}

@vertex
fn vs_projectile(@builtin(vertex_index) vi: u32, inst: ProjIn) -> ProjOut {
    let p = mix(inst.prev, inst.pos, G.t.y);
    let owner = (inst.pmeta >> 16u) & 7u;
    let arch = inst.pmeta & 63u;
    let c = quad_corner(vi);
    // Never smaller than ~1.5 px so tiny bullets stay visible.
    let r = max(inst.radius, 1.5 / G.t.z);
    let ext = halo_extent();
    var o: ProjOut;
    o.clip = world_to_clip(p + c * r * ext);
    o.uv = c * ext;
    o.color = P.owner[owner].rgb;
    o.glow = P.arch[arch].y;
    return o;
}

@fragment
fn fs_projectile(i: ProjOut) -> @location(0) vec4<f32> {
    let d = length(i.uv);
    let ext = halo_extent();
    if (d > ext) {
        discard;
    }
    let dens = G.t.w;
    let core = smoothstep(1.0, 0.7, d);
    let hot = smoothstep(0.5, 0.0, d);
    let halo = exp(-d * d * 1.1) * (1.0 - d / ext) * dens;
    let col = i.color * (core * 1.5 + halo * 2.4) * i.glow
            + vec3<f32>(1.0, 0.96, 0.92) * hot * i.glow * (0.6 + 1.6 * dens);
    return vec4<f32>(col, 0.0);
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
    let owner = (inst.pmeta >> 16u) & 7u;
    let arch = inst.pmeta & 63u;
    let speed = length(inst.vel);
    var o: TrailOut;
    o.color = P.owner[owner].rgb * P.arch[arch].y * mix(0.3, 1.0, G.t.w);
    let len = min(speed * P.arch[arch].x, distance(head, inst.anchor));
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
    return vec4<f32>(i.color * body * 1.6, 0.0);
}

// ---------------------------------------------------------------- flashes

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
    let q = quad_corner(vi);
    var o: FlashOut;
    o.clip = world_to_clip(inst.a.xy + q * inst.a.z);
    o.uv = q;
    o.a = inst.a;
    o.b = inst.b;
    o.c = inst.c;
    return o;
}

@fragment
fn fs_flash(i: FlashOut) -> @location(0) vec4<f32> {
    let d = length(i.uv);
    if (d > 1.0) {
        discard;
    }
    let t = i.a.w;
    let kind = u32(i.b.w + 0.5);
    let fade = (1.0 - t);
    var v = 0.0;
    if (kind == 0u) {
        // Burst: hot core + expanding ring.
        let ring_r = mix(0.15, 0.95, sqrt(t));
        let ring = smoothstep(0.12 * fade + 0.02, 0.0, abs(d - ring_r)) * fade;
        let core = exp(-d * d * 18.0) * fade * fade * 2.0;
        v = ring + core;
    } else if (kind == 1u) {
        // Ring only (block / kill shockwave).
        let ring_r = mix(0.2, 1.0, 1.0 - (1.0 - t) * (1.0 - t));
        v = smoothstep(0.09 * fade + 0.015, 0.0, abs(d - ring_r)) * fade * 1.5;
    } else if (kind == 2u) {
        // Sparks: radial streaks biased toward `dir`.
        let ang = atan2(i.uv.y, i.uv.x);
        let rays = pow(max(cos(ang * 7.0 + i.c.w * 6.283), 0.0), 24.0);
        let facing = max(dot(normalize(i.uv + vec2<f32>(1e-5)), i.c.xy), 0.0);
        let band = smoothstep(1.0, 0.2, d) * smoothstep(t * 0.9, t * 0.9 + 0.2, d);
        v = rays * band * (0.3 + facing) * fade * 2.0 + exp(-d * d * 30.0) * fade * fade;
    } else {
        // Dust puff (landing): soft, low intensity, non-neon.
        let puff = smoothstep(1.0, 0.2, d) * smoothstep(0.0, 0.3, d);
        v = puff * fade * 0.35;
    }
    return vec4<f32>(i.b.rgb * v * i.c.z * (0.35 + 0.65 * G.t.w), 0.0);
}

// ---------------------------------------------------------------- players

struct PlayerIn {
    // centre.xy, scale.xy (squash & stretch)
    @location(0) a: vec4<f32>,
    // aim.xy, lean (rad), recoil
    @location(1) b: vec4<f32>,
    // color.rgb, hit flash
    @location(2) c: vec4<f32>,
    // hp fraction, shield, blink, block cooldown fraction
    @location(3) d: vec4<f32>,
};

struct PlayerOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) a: vec4<f32>,
    @location(2) b: vec4<f32>,
    @location(3) c: vec4<f32>,
    @location(4) d: vec4<f32>,
};

const PLAYER_QUAD: f32 = 1.7;

@vertex
fn vs_player(@builtin(vertex_index) vi: u32, inst: PlayerIn) -> PlayerOut {
    let q = quad_corner(vi);
    var o: PlayerOut;
    o.local = q * PLAYER_QUAD;
    o.clip = world_to_clip(inst.a.xy + o.local);
    o.a = inst.a;
    o.b = inst.b;
    o.c = inst.c;
    o.d = inst.d;
    return o;
}

fn sd_capsule(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

fn sd_ellipse_approx(p: vec2<f32>, r: vec2<f32>) -> f32 {
    // Cheap scaled-circle approximation; good enough for gentle squash.
    let k = length(p / r);
    return (k - 1.0) * min(r.x, r.y);
}

fn over(dst: vec4<f32>, src_rgb: vec3<f32>, a: f32) -> vec4<f32> {
    // Premultiplied "src over dst".
    return vec4<f32>(src_rgb * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a));
}

fn shade_player(i: PlayerOut, outline_w: f32) -> vec4<f32> {
    let p = i.local;
    let aim = i.b.xy;
    let lean = i.b.z;
    let recoil = i.b.w;
    let color = i.c.rgb;
    let flash = i.c.w;
    let hp = i.d.x;
    let shield = i.d.y;
    let blink = i.d.z;
    let aa = fwidth(p.x) * 1.5;

    // Body space: lean + squash/stretch around the feet-ish pivot.
    let bp = rot2(p, -lean);
    let body_r = vec2<f32>(0.56, 0.56) * i.a.zw;
    let body_c = vec2<f32>(0.0, (i.a.w - 1.0) * 0.3);
    let d_body = sd_ellipse_approx(bp - body_c, body_r);

    // Gun: capsule along aim, pulled back by recoil.
    let g0 = aim * (0.30 - recoil * 0.12);
    let g1 = aim * (1.02 - recoil * 0.18);
    let d_gun = sd_capsule(p, g0, g1, 0.115);
    let d_tip = sd_capsule(p, g1 - aim * 0.12, g1, 0.12);

    var col = vec4<f32>(0.0);

    // Shield bubble (emissive, behind the body).
    if (shield > 0.0) {
        let dr = abs(length(p) - 1.15);
        let ring = smoothstep(0.08, 0.0, dr) * shield;
        let fillb = smoothstep(1.15, 0.6, length(p)) * 0.18 * shield;
        col = vec4<f32>(color * (ring * 5.0 + fillb), max(ring, fillb) * 0.9);
    }

    // Outline of the union (thick dark ink line).
    let d_union = min(d_body, d_gun);
    let outline_a = 1.0 - smoothstep(outline_w - aa, outline_w + aa, d_union);
    col = over(col, P.outline.rgb, outline_a);

    // Gun fill (dark metal) + coloured emissive tip.
    let gun_a = 1.0 - smoothstep(-aa, aa, d_gun);
    col = over(col, vec3<f32>(0.035, 0.038, 0.05), gun_a);
    let tip_a = (1.0 - smoothstep(-aa, aa, d_tip)) * gun_a;
    col = over(col, color * 1.6, tip_a);

    // Body fill: flat colour, slight top highlight + emissive rim.
    let body_a = 1.0 - smoothstep(-aa, aa, d_body);
    let shade = 0.82 + 0.25 * smoothstep(-0.5, 0.6, bp.y - body_c.y);
    // Flat body below the bloom threshold, thin neon rim that does bloom.
    let rim = smoothstep(-0.07, -0.01, d_body);
    var body = color * shade * 0.62 + color * rim * 1.4;
    body = mix(body, vec3<f32>(3.0), flash);
    col = over(col, body, body_a);

    // Eyes look toward the aim direction.
    let look = aim * 0.07;
    let eye_y = 0.1 + body_c.y;
    for (var k = 0; k < 2; k = k + 1) {
        let side = select(-1.0, 1.0, k == 1);
        let ec = vec2<f32>(side * 0.19 + aim.x * 0.08, eye_y + aim.y * 0.05);
        let ep = (bp - ec) / vec2<f32>(1.0, max(1.0 - blink, 0.08));
        let d_eye = length(ep) - 0.115;
        let eye_a = (1.0 - smoothstep(-aa, aa, d_eye)) * body_a;
        col = over(col, vec3<f32>(0.95, 0.95, 0.97), eye_a);
        let d_pupil = length(ep - look) - 0.055;
        let pupil_a = (1.0 - smoothstep(-aa, aa, d_pupil)) * eye_a;
        col = over(col, P.outline.rgb, pupil_a);
    }

    // HP bar (unrotated, above the head).
    let bar_c = vec2<f32>(0.0, 1.0);
    let bp2 = p - bar_c;
    let bar_half = vec2<f32>(0.55, 0.06);
    let d_bar = max(abs(bp2.x) - bar_half.x, abs(bp2.y) - bar_half.y);
    let bar_a = 1.0 - smoothstep(0.025 - aa, 0.025 + aa, d_bar);
    if (bar_a > 0.0) {
        let filled = select(0.0, 1.0, bp2.x < (hp * 2.0 - 1.0) * bar_half.x && d_bar < 0.0);
        let bar_col = mix(P.outline.rgb, color * 1.4, filled);
        col = over(col, bar_col, bar_a * 0.95);
    }
    return col;
}

// Drawn into HDR: contributes the rim/shield glow to bloom.
@fragment
fn fs_player(i: PlayerOut) -> @location(0) vec4<f32> {
    return shade_player(i, 0.075);
}

// Drawn again after tonemapping, straight onto the output, so players stay
// crisp and readable no matter how much bloom the chaos produces.
@fragment
fn fs_player_ldr(i: PlayerOut) -> @location(0) vec4<f32> {
    var c = shade_player(i, 0.1);
    c = vec4<f32>(min(c.rgb, vec3<f32>(c.a)), c.a);
    if (G.post2.w > 0.5 && c.a > 0.0) {
        let straight = c.rgb / c.a;
        let lo = straight * 12.92;
        let hi = 1.055 * pow(straight, vec3<f32>(1.0 / 2.4)) - 0.055;
        c = vec4<f32>(select(hi, lo, straight <= vec3<f32>(0.0031308)) * c.a, c.a);
    }
    return c;
}
