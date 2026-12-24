// Character parts (eyes, brows, mouths, face details, headwear) for player
// looks built in the character creator. Every part is an original procedural
// signed-distance shape in its own quad space q in [-1, 1]^2 (y up): a thin ink
// outline, a flat fill and a few ink / highlight details, matching the blob
// style of the player shader. Drawn in two places:
//   vs_world  - over the players (LDR overlay, after `fs_player_ldr`)
//   vs_screen - the creator's preview and part palette (pixels, y down)

struct PartIn {
    // centre.xy, half size, rotation (rad, CCW)
    @location(0) a: vec4<f32>,
    // colour rgb (linear), visibility
    @location(1) b: vec4<f32>,
    // style id, flip (+1/-1), blink 0..1, outline width (q units)
    @location(2) c: vec4<f32>,
    // look.xy (part frame), selected, use theme ink as the fill
    @location(3) d: vec4<f32>,
    // body colour rgb, time seed
    @location(4) e: vec4<f32>,
};

struct PartOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) q: vec2<f32>,
    @location(1) b: vec4<f32>,
    @location(2) c: vec4<f32>,
    @location(3) d: vec4<f32>,
    @location(4) e: vec4<f32>,
};

// Quads are a little larger than [-1, 1] so outlines and glows never clip.
const AV_PAD: f32 = 1.12;
const AV_PI: f32 = 3.14159265;

@vertex
fn vs_world(@builtin(vertex_index) vi: u32, i: PartIn) -> PartOut {
    let q = quad_corner(vi) * AV_PAD;
    var o: PartOut;
    o.clip = world_to_clip(i.a.xy + rot2(q * i.a.z, i.a.w));
    o.q = q;
    o.b = i.b;
    o.c = i.c;
    o.d = i.d;
    o.e = i.e;
    return o;
}

@vertex
fn vs_screen(@builtin(vertex_index) vi: u32, i: PartIn) -> PartOut {
    let q = quad_corner(vi) * AV_PAD;
    let l = rot2(q * i.a.z, i.a.w);
    let px = i.a.xy + vec2<f32>(l.x, -l.y);
    var o: PartOut;
    o.clip = vec4<f32>(px.x * G.screen.z * 2.0 - 1.0, 1.0 - px.y * G.screen.w * 2.0, 0.0, 1.0);
    o.q = q;
    o.b = i.b;
    o.c = i.c;
    o.d = i.d;
    o.e = i.e;
    return o;
}

// ------------------------------------------------------------------ helpers

struct Pc {
    aa: f32,
    ow: f32,
    ink: vec3<f32>,
    fill: vec3<f32>,
    body: vec3<f32>,
    look: vec2<f32>,
    blink: f32,
    t: f32,
};

fn av_over(dst: vec4<f32>, rgb: vec3<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(rgb * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a));
}

fn av_cov(d: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, d);
}

// Outlined flat shape.
fn solid(c: vec4<f32>, d: f32, rgb: vec3<f32>, x: Pc) -> vec4<f32> {
    let o = av_over(c, x.ink, av_cov(d - x.ow, x.aa));
    return av_over(o, rgb, av_cov(d, x.aa));
}

// Flat shape, no outline.
fn paint(c: vec4<f32>, d: f32, rgb: vec3<f32>, x: Pc) -> vec4<f32> {
    return av_over(c, rgb, av_cov(d, x.aa));
}

fn sd_seg2(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

fn sd_rbox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_ell(p: vec2<f32>, r: vec2<f32>) -> f32 {
    return (length(p / r) - 1.0) * min(r.x, r.y);
}

// Arc of radius `ra`, thickness `rb`, centred on the +y axis with half-aperture `ap`.
fn sd_arc(p0: vec2<f32>, ap: f32, ra: f32, rb: f32) -> f32 {
    let sc = vec2<f32>(sin(ap), cos(ap));
    let p = vec2<f32>(abs(p0.x), p0.y);
    if (sc.y * p.x > sc.x * p.y) {
        return length(p - sc * ra) - rb;
    }
    return abs(length(p) - ra) - rb;
}

fn sd_tri(p: vec2<f32>, p0: vec2<f32>, p1: vec2<f32>, p2: vec2<f32>) -> f32 {
    let e0 = p1 - p0;
    let e1 = p2 - p1;
    let e2 = p0 - p2;
    let v0 = p - p0;
    let v1 = p - p1;
    let v2 = p - p2;
    let pq0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let pq1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let pq2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d = min(min(vec2<f32>(dot(pq0, pq0), s * (v0.x * e0.y - v0.y * e0.x)),
                    vec2<f32>(dot(pq1, pq1), s * (v1.x * e1.y - v1.y * e1.x))),
                    vec2<f32>(dot(pq2, pq2), s * (v2.x * e2.y - v2.y * e2.x)));
    return -sqrt(d.x) * sign(d.y);
}

fn sd_star5(p0: vec2<f32>, r: f32, rf: f32) -> f32 {
    let k1 = vec2<f32>(0.809016994375, -0.587785252292);
    let k2 = vec2<f32>(-k1.x, k1.y);
    var p = vec2<f32>(abs(p0.x), p0.y);
    p -= 2.0 * max(dot(k1, p), 0.0) * k1;
    p -= 2.0 * max(dot(k2, p), 0.0) * k2;
    p.x = abs(p.x);
    p.y -= r;
    let ba = rf * vec2<f32>(-k1.y, k1.x) - vec2<f32>(0.0, 1.0);
    let h = clamp(dot(p, ba) / dot(ba, ba), 0.0, r);
    return length(p - ba * h) * sign(p.y * ba.x - p.x * ba.y);
}

// Heart with its point at the origin and its top near y = 1.
fn sd_heart(p0: vec2<f32>) -> f32 {
    let p = vec2<f32>(abs(p0.x), p0.y);
    if (p.y + p.x > 1.0) {
        return length(p - vec2<f32>(0.25, 0.75)) - 0.35355339;
    }
    let a = p - vec2<f32>(0.0, 1.0);
    let b = p - 0.5 * max(p.x + p.y, 0.0);
    return sqrt(min(dot(a, a), dot(b, b))) * sign(p.x - p.y);
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

const WHITE: vec3<f32> = vec3<f32>(0.92, 0.9, 0.86);
const MOUTH_IN: vec3<f32> = vec3<f32>(0.16, 0.025, 0.05);

// Eye blink: squash y about the eye centre. Returns the squashed point; `bl` scales distances.
fn blink_q(q: vec2<f32>, x: Pc) -> vec2<f32> {
    let bl = max(1.0 - x.blink, 0.08);
    return vec2<f32>(q.x, q.y / bl);
}

// Glint: a small white dot that disappears while blinking.
fn glint(c: vec4<f32>, q: vec2<f32>, at: vec2<f32>, r: f32, mask: f32, x: Pc) -> vec4<f32> {
    return av_over(c, vec3<f32>(1.0), av_cov(length(q - at) - r, x.aa) * mask * (1.0 - smoothstep(0.2, 0.5, x.blink)));
}

// ------------------------------------------------------------------ parts

fn eyes(style: u32, q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    let bl = max(1.0 - x.blink, 0.08);
    let qe = blink_q(q, x);
    let lk = x.look;
    switch style {
        case 0u: { // DOT
            let d = sd_ell(qe, vec2<f32>(0.5, 0.85)) * bl;
            c = solid(c, d, x.fill, x);
            c = glint(c, qe, vec2<f32>(-0.14, 0.33) + lk * 0.08, 0.16, 1.0, x);
        }
        case 1u: { // ROUND
            let d = (length(qe) - 0.78) * bl;
            c = solid(c, d, WHITE, x);
            let pc = lk * 0.36;
            let dp = (length(qe - pc) - 0.38) * bl;
            c = paint(c, max(dp, d), x.fill, x);
            c = glint(c, qe, pc + vec2<f32>(-0.12, 0.13), 0.11, 1.0, x);
        }
        case 2u: { // SLEEPY: heavy lid in the fill colour
            let d = (length(qe) - 0.78) * bl;
            c = solid(c, d, WHITE, x);
            let pc = lk * vec2<f32>(0.34, 0.15) + vec2<f32>(0.0, -0.3);
            c = paint(c, max((length(qe - pc) - 0.34) * bl, d), x.ink, x);
            let lid = max(d, -(q.y + 0.08 - 0.12 * q.x));
            c = paint(c, lid, x.fill, x);
            c = paint(c, max(d, abs(q.y + 0.08 - 0.12 * q.x) - 0.07), x.ink, x);
        }
        case 3u: { // GRUMPY: cut by a slanted lid, low on the inner side
            let k = vec2<f32>(-0.42, 1.0) / length(vec2<f32>(-0.42, 1.0));
            let cut = dot(q - vec2<f32>(0.0, 0.18), k);
            let d = max((length(qe) - 0.78) * bl, cut);
            c = solid(c, d, WHITE, x);
            let pc = lk * 0.3 + vec2<f32>(0.0, -0.18);
            c = paint(c, max((length(qe - pc) - 0.34) * bl, d), x.fill, x);
            c = paint(c, max(abs(cut) - 0.07, (length(q) - 0.86)), x.ink, x);
        }
        case 4u: { // STAR
            let d = sd_star5(qe, 0.85, 0.5) * bl;
            c = solid(c, d - 0.04, x.fill, x);
            c = glint(c, qe, vec2<f32>(-0.12, 0.22), 0.11, 1.0, x);
        }
        case 5u: { // SPIRAL: slowly turning
            let d = (length(qe) - 0.78) * bl;
            c = solid(c, d, WHITE, x);
            let r = length(qe);
            let a = atan2(qe.y, qe.x) + x.t * 3.0;
            let turns = r / 0.2 - a / (2.0 * AV_PI);
            let s = (abs(fract(turns) - 0.5) - 0.2) * 0.2;
            c = paint(c, max(s, r - 0.66), x.fill, x);
        }
        case 6u: { // CROSS
            let d = min(sd_seg2(qe, vec2<f32>(-0.55, -0.55), vec2<f32>(0.55, 0.55), 0.15),
                        sd_seg2(qe, vec2<f32>(-0.55, 0.55), vec2<f32>(0.55, -0.55), 0.15)) * bl;
            c = solid(c, d, x.fill, x);
        }
        case 7u: { // BIG EYE: iris in the part colour
            let d = (length(qe) - 0.86) * bl;
            c = solid(c, d, WHITE, x);
            let pc = lk * 0.34;
            let di = (length(qe - pc) - 0.46) * bl;
            c = solid(c, max(di, d), x.fill, x);
            let ring = abs(length(qe - pc) - 0.3) - 0.025;
            c = av_over(c, x.fill * 0.6, av_cov(max(ring, d), x.aa) * 0.6);
            c = paint(c, max((length(qe - pc) - 0.2) * bl, d), x.ink, x);
            c = glint(c, qe, pc + vec2<f32>(-0.15, 0.17), 0.1, 1.0, x);
            // Lid line while blinking.
            c = paint(c, max(abs(q.y) - 0.06 * x.blink, length(q) - 0.86) + (1.0 - x.blink) * 0.2, x.ink, x);
        }
        case 8u: { // HAPPY: closed upturned arc
            let d = sd_arc(q - vec2<f32>(0.0, -0.35), 1.05, 0.6, 0.12);
            c = solid(c, d, x.fill, x);
        }
        case 9u: { // PIXEL
            let d = sd_rbox(qe, vec2<f32>(0.66, 0.66), 0.14) * bl;
            c = solid(c, d, WHITE, x);
            let pc = lk * 0.3;
            c = paint(c, max(sd_rbox(qe - pc, vec2<f32>(0.27, 0.27), 0.05) * bl, d), x.fill, x);
            c = paint(c, max(sd_rbox(qe - pc - vec2<f32>(-0.12, 0.12), vec2<f32>(0.07, 0.07), 0.0) * bl, d) + smoothstep(0.2, 0.5, x.blink), WHITE, x);
        }
        case 10u: { // SHINY: tall glossy eye with a gradient
            let d = sd_ell(qe, vec2<f32>(0.56, 0.86)) * bl;
            let g = smoothstep(0.25, -0.75, qe.y);
            let col = mix(x.fill * 0.55, x.fill * 1.35 + vec3<f32>(0.08), g);
            c = solid(c, d, col, x);
            c = paint(c, max((length(qe - lk * 0.12 - vec2<f32>(0.0, 0.05)) - 0.3) * bl, d), x.ink, x);
            c = glint(c, qe, vec2<f32>(-0.18, 0.36) + lk * 0.06, 0.19, 1.0, x);
            c = glint(c, qe, vec2<f32>(0.2, -0.42), 0.09, 1.0, x);
        }
        case 11u: { // HEART
            let d = sd_heart((qe - vec2<f32>(0.0, -0.72)) / 1.45) * 1.45 * bl;
            c = solid(c, d, x.fill, x);
            c = glint(c, qe, vec2<f32>(-0.33, 0.33), 0.12, 1.0, x);
        }
        default: {}
    }
    return c;
}

fn brows(style: u32, q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    switch style {
        case 20u: { c = solid(c, sd_seg2(q, vec2<f32>(-0.6, 0.0), vec2<f32>(0.6, 0.0), 0.14), x.fill, x); }
        case 21u: { c = solid(c, sd_arc(q - vec2<f32>(0.0, -0.62), 0.85, 0.72, 0.11), x.fill, x); }
        case 22u: { c = solid(c, sd_rbox(rot2(q, 0.12), vec2<f32>(0.66, 0.2), 0.12), x.fill, x); }
        case 23u: { c = solid(c, sd_ell(q, vec2<f32>(0.32, 0.24)), x.fill, x); }
        case 24u: { c = solid(c, sd_seg2(q, vec2<f32>(-0.62, -0.3), vec2<f32>(0.62, 0.22), 0.14), x.fill, x); }
        default: {}
    }
    return c;
}

fn mouths(style: u32, q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    switch style {
        case 40u: { // LINE
            c = solid(c, sd_seg2(q, vec2<f32>(-0.55, 0.0), vec2<f32>(0.55, 0.0), 0.1), x.fill, x);
        }
        case 41u: { // SMILE
            c = solid(c, sd_arc(vec2<f32>(q.x, -(q.y - 0.5)), 0.78, 0.78, 0.1), x.fill, x);
        }
        case 42u: { // GRIN: open half-disc with a row of teeth
            let m = max(length(q - vec2<f32>(0.0, 0.25)) - 0.75, q.y - 0.25);
            c = solid(c, m, MOUTH_IN, x);
            let tongue = length(q - vec2<f32>(0.0, -0.75)) - 0.42;
            c = paint(c, max(tongue, m), vec3<f32>(0.85, 0.3, 0.38), x);
            let teeth = max(m, -(q.y - 0.02));
            c = paint(c, teeth, x.fill, x);
            c = paint(c, max(teeth, abs(q.x) - 0.025), x.ink * 0.9 + x.fill * 0.1, x);
        }
        case 43u: { // OH
            let d = sd_ell(q, vec2<f32>(0.48, 0.6));
            c = solid(c, d - 0.06, x.fill, x);
            c = paint(c, sd_ell(q, vec2<f32>(0.3, 0.42)), MOUTH_IN, x);
        }
        case 44u: { // FROWN
            c = solid(c, sd_arc(q - vec2<f32>(0.0, -0.55), 0.72, 0.78, 0.1), x.fill, x);
        }
        case 45u: { // ZIGZAG
            var d = 1e3;
            for (var k = 0; k < 5; k = k + 1) {
                let x0 = -0.6 + f32(k) * 0.24;
                let y0 = select(-0.13, 0.13, k % 2 == 0);
                d = min(d, sd_seg2(q, vec2<f32>(x0, y0), vec2<f32>(x0 + 0.24, -y0), 0.075));
            }
            c = solid(c, d, x.fill, x);
            c = paint(c, d, x.ink, x);
        }
        case 46u: { // FANGS
            let line = sd_seg2(q, vec2<f32>(-0.58, 0.1), vec2<f32>(0.58, 0.1), 0.085);
            let f1 = sd_tri(q, vec2<f32>(-0.42, 0.1), vec2<f32>(-0.18, 0.1), vec2<f32>(-0.3, -0.38)) - 0.02;
            let f2 = sd_tri(q, vec2<f32>(0.18, 0.1), vec2<f32>(0.42, 0.1), vec2<f32>(0.3, -0.38)) - 0.02;
            c = solid(c, min(f1, f2), x.fill, x);
            c = solid(c, line, x.ink, x);
        }
        case 47u: { // TONGUE: smile with a tongue poking out
            let t = max(sd_ell(q - vec2<f32>(0.14, -0.38), vec2<f32>(0.25, 0.34)), -(q.y + 0.06));
            c = solid(c, t, x.fill, x);
            c = paint(c, max(abs(q.x - 0.14) - 0.025, max(q.y + 0.18, -(q.y + 0.5))), x.fill * 0.6, x);
            c = solid(c, sd_arc(vec2<f32>(q.x, -(q.y - 0.5)), 0.78, 0.66, 0.09), x.ink, x);
        }
        case 48u: { // CAT
            let a = sd_arc(vec2<f32>(q.x + 0.26, -(q.y - 0.22)), 1.2, 0.26, 0.075);
            let b = sd_arc(vec2<f32>(q.x - 0.26, -(q.y - 0.22)), 1.2, 0.26, 0.075);
            c = solid(c, min(a, b), x.fill, x);
            c = paint(c, min(a, b), x.ink, x);
        }
        case 49u: { // CLENCHED
            let d = sd_rbox(q, vec2<f32>(0.62, 0.28), 0.14);
            c = solid(c, d, x.fill, x);
            var g = abs(q.y) - 0.025;
            for (var k = -1; k <= 1; k = k + 1) {
                g = min(g, abs(q.x - f32(k) * 0.3) - 0.025);
            }
            c = paint(c, max(g, d + 0.02), x.ink, x);
        }
        case 50u: { // SMIRK
            let p = rot2(q - vec2<f32>(0.0, 0.0), 0.28);
            let d = sd_arc(vec2<f32>(p.x, -(p.y - 0.62)), 0.5, 0.78, 0.095);
            let tick = sd_seg2(q, vec2<f32>(0.5, 0.0), vec2<f32>(0.6, 0.14), 0.06);
            c = solid(c, min(d, tick), x.fill, x);
            c = paint(c, min(d, tick), x.fill, x);
        }
        default: {}
    }
    return c;
}

fn face(style: u32, q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    switch style {
        case 60u: { // SPECS: two round lenses with a bridge
            var lens = 1e3;
            var ring = 1e3;
            for (var k = 0; k < 2; k = k + 1) {
                let cx = select(-0.49, 0.49, k == 1);
                let l = length(q - vec2<f32>(cx, 0.0));
                lens = min(lens, l - 0.3);
                ring = min(ring, abs(l - 0.3) - 0.045);
            }
            c = av_over(c, vec3<f32>(0.75, 0.9, 1.0), av_cov(lens, x.aa) * 0.18);
            let bridge = sd_arc(q - vec2<f32>(0.0, -0.06), 0.8, 0.2, 0.035);
            let arms = min(sd_seg2(q, vec2<f32>(-0.79, 0.04), vec2<f32>(-0.97, 0.1), 0.035), sd_seg2(q, vec2<f32>(0.79, 0.04), vec2<f32>(0.97, 0.1), 0.035));
            c = solid(c, min(ring, min(bridge, arms)), x.fill, x);
            c = av_over(c, vec3<f32>(1.0), av_cov(sd_seg2(q, vec2<f32>(-0.62, 0.1), vec2<f32>(-0.52, 0.2), 0.025), x.aa) * 0.7);
            c = av_over(c, vec3<f32>(1.0), av_cov(sd_seg2(q, vec2<f32>(0.36, 0.1), vec2<f32>(0.46, 0.2), 0.025), x.aa) * 0.7);
        }
        case 61u: { // SHADES
            let p = vec2<f32>(abs(q.x), q.y);
            let lens = sd_rbox(rot2(p - vec2<f32>(0.47, -0.02), -0.08), vec2<f32>(0.33, 0.19), 0.13);
            let bar = sd_rbox(q - vec2<f32>(0.0, 0.12), vec2<f32>(0.85, 0.045), 0.03);
            c = solid(c, min(lens, bar), x.fill, x);
            let sheen = max(abs(dot(p - vec2<f32>(0.5, 0.0), vec2<f32>(0.6, 0.8))) - 0.05, lens + 0.04);
            c = av_over(c, vec3<f32>(1.0), av_cov(sheen, x.aa) * 0.45);
        }
        case 62u: { // MONOCLE
            let l = length(q);
            c = av_over(c, vec3<f32>(0.75, 0.9, 1.0), av_cov(l - 0.62, x.aa) * 0.2);
            let chain = sd_arc(rot2(q - vec2<f32>(0.75, -0.55), 0.6), 0.9, 0.35, 0.025);
            c = solid(c, min(abs(l - 0.62) - 0.08, chain), x.fill, x);
            c = av_over(c, vec3<f32>(1.0), av_cov(sd_arc(rot2(q, 0.8), 0.4, 0.45, 0.035), x.aa) * 0.6);
        }
        case 63u: { // MOUSTACHE
            let p = vec2<f32>(abs(q.x), q.y);
            let lobe = sd_ell(rot2(p - vec2<f32>(0.36, -0.05), 0.32), vec2<f32>(0.42, 0.2));
            let curl = sd_arc(rot2(p - vec2<f32>(0.78, 0.1), -2.2), 1.4, 0.14, 0.05);
            let d = smin(lobe, curl, 0.05);
            c = solid(c, max(d, -(sd_ell(q - vec2<f32>(0.0, -0.28), vec2<f32>(0.12, 0.12)))), x.fill, x);
            c = av_over(c, x.fill * 1.4, av_cov(max(abs(p.y + 0.0 - 0.04 * sin(p.x * 18.0)) - 0.02, lobe + 0.06), x.aa) * 0.5);
        }
        case 64u: { // BEARD: a full chin beard around the mouth
            let outer = max(length(q - vec2<f32>(0.0, 0.25)) - 0.85, q.y - 0.3);
            let mouth = sd_ell(q - vec2<f32>(0.0, 0.28), vec2<f32>(0.34, 0.16));
            let d = max(outer, -mouth);
            c = solid(c, d, x.fill, x);
            let hatch = abs(fract(q.x * 6.0 + q.y * 1.5) - 0.5) - 0.12;
            c = av_over(c, x.fill * 0.65, av_cov(max(hatch * 0.15, d + 0.05), x.aa) * 0.5);
        }
        case 65u: { // BLUSH: soft, no outline
            let d = sd_ell(q, vec2<f32>(0.72, 0.42));
            c = av_over(c, x.fill, (1.0 - smoothstep(-0.25, 0.02, d)) * 0.55);
            var s = 1e3;
            for (var k = -1; k <= 1; k = k + 1) {
                let cx = f32(k) * 0.28;
                s = min(s, sd_seg2(q, vec2<f32>(cx - 0.06, -0.12), vec2<f32>(cx + 0.06, 0.12), 0.03));
            }
            c = av_over(c, x.fill * 1.5 + vec3<f32>(0.1), av_cov(s, x.aa) * 0.6);
        }
        case 66u: { // FRECKLES
            let d = min(min(length(q - vec2<f32>(-0.35, 0.12)) - 0.11, length(q - vec2<f32>(0.22, 0.28)) - 0.1),
                        min(length(q - vec2<f32>(0.0, -0.22)) - 0.12, length(q - vec2<f32>(0.42, -0.18)) - 0.08));
            c = paint(c, d, x.fill, x);
        }
        case 67u: { // SCAR with stitches
            let d = sd_seg2(q, vec2<f32>(-0.6, -0.55), vec2<f32>(0.55, 0.6), 0.075);
            c = solid(c, d, x.fill, x);
            var s = 1e3;
            for (var k = -1; k <= 1; k = k + 1) {
                let m = vec2<f32>(-0.025, 0.025) + vec2<f32>(0.33, 0.35) * f32(k);
                s = min(s, sd_seg2(q, m + vec2<f32>(-0.17, 0.16), m + vec2<f32>(0.17, -0.16), 0.03));
            }
            c = paint(c, s, x.ink, x);
        }
        case 68u: { // PLASTER
            let p = rot2(q, 0.55);
            let d = sd_rbox(p, vec2<f32>(0.75, 0.26), 0.14);
            c = solid(c, d, x.fill, x);
            c = paint(c, sd_rbox(p, vec2<f32>(0.24, 0.2), 0.05), x.fill * 0.8, x);
            var dots = 1e3;
            for (var k = 0; k < 4; k = k + 1) {
                let px = select(-0.5, 0.5, k >= 2);
                let py = select(-0.09, 0.09, k % 2 == 0);
                dots = min(dots, length(p - vec2<f32>(px, py)) - 0.035);
            }
            c = paint(c, dots, x.fill * 0.6, x);
        }
        case 69u: { // BANDANA with polka dots
            let d = sd_tri(q, vec2<f32>(-0.95, 0.38), vec2<f32>(0.95, 0.38), vec2<f32>(0.0, -0.8)) - 0.06;
            c = solid(c, d, x.fill, x);
            let g = fract(q * 3.2 + vec2<f32>(0.25, 0.1)) - vec2<f32>(0.5);
            c = paint(c, max(length(g) / 3.2 - 0.04, d + 0.05), WHITE, x);
            c = paint(c, max(abs(q.y - 0.3) - 0.04, d), x.fill * 0.7, x);
        }
        case 70u: { // VISOR with a scanline sweep
            let d = sd_rbox(q, vec2<f32>(0.95, 0.24), 0.2);
            c = solid(c, d, x.fill * 0.55, x);
            let sweep = fract(x.t * 0.5) * 2.6 - 1.3;
            let glow = exp(-abs(q.x - sweep) * 9.0) * 0.9 + 0.35;
            c = av_over(c, x.fill * 1.3 + vec3<f32>(0.1), av_cov(max(abs(q.y) - 0.06, d + 0.06), x.aa) * glow);
        }
        default: {}
    }
    return c;
}

fn head(style: u32, q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    switch style {
        case 80u: { // TOP HAT
            let brim = sd_rbox(q - vec2<f32>(0.0, -0.62), vec2<f32>(0.88, 0.1), 0.08);
            let crown = sd_rbox(q - vec2<f32>(0.0, 0.08), vec2<f32>(0.56, 0.64), 0.07);
            c = solid(c, min(brim, crown), x.fill, x);
            c = paint(c, max(abs(q.y + 0.36) - 0.1, crown), vec3<f32>(0.75, 0.12, 0.16), x);
            c = av_over(c, vec3<f32>(1.0), av_cov(max(abs(q.x + 0.36) - 0.04, crown + 0.06), x.aa) * 0.2);
        }
        case 81u: { // BEANIE with a pompom
            let dome = max(length(q - vec2<f32>(0.0, -0.3)) - 0.8, -(q.y + 0.35));
            let ribs = abs(fract(q.x * 3.0) - 0.5) - 0.18;
            c = solid(c, dome, x.fill, x);
            c = av_over(c, x.fill * 0.75, av_cov(max(ribs * 0.33, dome + 0.04), x.aa) * 0.5);
            let cuff = sd_rbox(q - vec2<f32>(0.0, -0.42), vec2<f32>(0.86, 0.17), 0.1);
            c = solid(c, cuff, x.fill * 0.8, x);
            c = solid(c, length(q - vec2<f32>(0.0, 0.66)) - 0.22, mix(x.fill, WHITE, 0.6), x);
        }
        case 82u: { // PARTY HAT
            let d = sd_tri(q, vec2<f32>(-0.55, -0.78), vec2<f32>(0.55, -0.78), vec2<f32>(0.0, 0.66)) - 0.04;
            c = solid(c, d, x.fill, x);
            let stripe = abs(fract((q.y + q.x * 0.6) * 2.2) - 0.5) - 0.17;
            c = paint(c, max(stripe * 0.45, d + 0.04), WHITE, x);
            c = solid(c, length(q - vec2<f32>(0.0, 0.74)) - 0.17, vec3<f32>(0.95, 0.8, 0.25), x);
        }
        case 83u: { // HORN: curved, tapering
            let t = clamp((q.y + 0.75) / 1.5, 0.0, 1.0);
            let bend = vec2<f32>(q.x - 0.32 * t * t, q.y);
            let w = mix(0.32, 0.03, t);
            let d = max(abs(bend.x) - w, abs(q.y) - 0.78);
            c = solid(c, d, x.fill, x);
            let rings = abs(fract(q.y * 3.0) - 0.5) - 0.06;
            c = av_over(c, x.ink, av_cov(max(rings * 0.33, d + 0.03), x.aa) * 0.35);
        }
        case 84u: { // ANTENNA with a pulsing tip
            c = solid(c, sd_seg2(q, vec2<f32>(0.0, -0.95), vec2<f32>(0.0, 0.25), 0.06), vec3<f32>(0.35, 0.37, 0.43), x);
            let pulse = 0.5 + 0.5 * sin(x.t * 5.0);
            let ball = length(q - vec2<f32>(0.0, 0.5)) - 0.26;
            c = av_over(c, x.fill, (1.0 - smoothstep(0.0, 0.25, ball)) * 0.35 * pulse);
            c = solid(c, ball, x.fill * (1.0 + 0.5 * pulse), x);
            c = glint(c, q, vec2<f32>(-0.08, 0.58), 0.07, 1.0, x);
        }
        case 85u: { // HALO
            let e = sd_ell(q, vec2<f32>(0.86, 0.3));
            let d = abs(e) - 0.075;
            c = av_over(c, x.fill, (1.0 - smoothstep(0.0, 0.22, d)) * 0.35);
            c = solid(c, d, x.fill * 1.2, x);
        }
        case 86u: { // EAR
            let d = sd_tri(q, vec2<f32>(-0.55, -0.65), vec2<f32>(0.5, -0.65), vec2<f32>(0.08, 0.72)) - 0.06;
            c = solid(c, d, x.fill, x);
            let inner = sd_tri(q, vec2<f32>(-0.28, -0.6), vec2<f32>(0.3, -0.6), vec2<f32>(0.07, 0.28)) - 0.04;
            c = paint(c, inner, vec3<f32>(0.95, 0.55, 0.65), x);
        }
        case 87u: { // SPROUT
            c = solid(c, sd_arc(rot2(q - vec2<f32>(-0.5, -0.3), -1.57), 0.7, 0.55, 0.055), x.fill * 0.7, x);
            let l1 = sd_ell(rot2(q - vec2<f32>(-0.33, 0.32), -0.55), vec2<f32>(0.36, 0.17));
            let l2 = sd_ell(rot2(q - vec2<f32>(0.3, 0.42), 0.5), vec2<f32>(0.36, 0.17));
            c = solid(c, min(l1, l2), x.fill, x);
            let v1 = max(abs(rot2(q - vec2<f32>(-0.33, 0.32), -0.55).y) - 0.02, l1 + 0.06);
            let v2 = max(abs(rot2(q - vec2<f32>(0.3, 0.42), 0.5).y) - 0.02, l2 + 0.06);
            c = paint(c, min(v1, v2), x.fill * 0.6, x);
        }
        case 88u: { // BOW
            let p = vec2<f32>(abs(q.x), q.y);
            let wing = sd_tri(p, vec2<f32>(0.08, 0.0), vec2<f32>(0.85, 0.45), vec2<f32>(0.85, -0.45)) - 0.1;
            c = solid(c, wing, x.fill, x);
            c = paint(c, max(abs(p.y - 0.12 * (p.x - 0.1)) - 0.025, wing + 0.12), x.fill * 0.65, x);
            c = solid(c, sd_rbox(q, vec2<f32>(0.16, 0.2), 0.08), x.fill * 0.85, x);
        }
        case 89u: { // HEADBAND (arched to sit on the head), knot at the side
            let p = vec2<f32>(q.x, q.y + 0.18 * q.x * q.x);
            let band = sd_rbox(p, vec2<f32>(0.98, 0.16), 0.08);
            let t1 = sd_tri(q, vec2<f32>(0.75, -0.2), vec2<f32>(1.0, -0.75), vec2<f32>(0.62, -0.62)) - 0.03;
            let t2 = sd_tri(q, vec2<f32>(0.8, -0.2), vec2<f32>(1.05, -0.5), vec2<f32>(0.98, -0.12)) - 0.03;
            c = solid(c, min(t1, t2), x.fill * 0.8, x);
            c = solid(c, band, x.fill, x);
            c = paint(c, max(abs(p.y) - 0.035, band + 0.03), WHITE, x);
        }
        case 90u: { // CAP with a brim towards +x
            let dome = max(length(q - vec2<f32>(-0.1, -0.35)) - 0.72, -(q.y + 0.38));
            let brim = sd_ell(q - vec2<f32>(0.62, -0.38), vec2<f32>(0.42, 0.1));
            c = solid(c, brim, x.fill * 0.75, x);
            c = solid(c, dome, x.fill, x);
            c = paint(c, max(abs(q.x + 0.1) - 0.03, dome + 0.04), x.fill * 0.7, x);
            c = solid(c, length(q - vec2<f32>(-0.1, 0.39)) - 0.08, x.fill * 0.8, x);
        }
        case 91u: { // MOHAWK
            var d = 1e3;
            for (var k = -2; k <= 2; k = k + 1) {
                let cx = f32(k) * 0.26;
                let hh = 0.75 - abs(f32(k)) * 0.17;
                d = min(d, sd_tri(q, vec2<f32>(cx - 0.2, -0.7), vec2<f32>(cx + 0.2, -0.7), vec2<f32>(cx + 0.12, hh)));
            }
            c = solid(c, d - 0.03, x.fill, x);
            c = av_over(c, x.fill * 1.4 + vec3<f32>(0.05), av_cov(max(abs(fract(q.x * 3.85 + 0.5) - 0.5) * 0.26 - 0.02, d + 0.06), x.aa) * 0.5);
        }
        case 92u: { // TIARA with a gem
            let band = sd_arc(q - vec2<f32>(0.0, -1.15), 0.55, 0.8, 0.07);
            var pts = 1e3;
            for (var k = -1; k <= 1; k = k + 1) {
                let a = f32(k) * 0.38;
                let b = vec2<f32>(sin(a), cos(a)) * 0.8 + vec2<f32>(0.0, -1.15);
                let up = vec2<f32>(sin(a), cos(a));
                let side = vec2<f32>(up.y, -up.x);
                let h = select(0.3, 0.42, k == 0);
                pts = min(pts, sd_tri(q, b - side * 0.13, b + side * 0.13, b + up * h));
            }
            c = solid(c, min(band, pts - 0.02), x.fill, x);
            c = solid(c, sd_ell(q - vec2<f32>(0.0, -0.2), vec2<f32>(0.12, 0.15)), vec3<f32>(0.2, 0.75, 0.9), x);
            c = glint(c, q, vec2<f32>(-0.03, -0.14), 0.035, 1.0, x);
        }
        default: {}
    }
    return c;
}

// The editor's body: the same dome blob as the player shader, simplified.
fn body(q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    let r = 1.0 / 1.08;
    var qn = q / r;
    qn.y *= 1.0 + 0.14 * smoothstep(0.1, -0.8, qn.y);
    let ang = atan2(q.y, q.x);
    let wob = 0.012 * sin(ang * 3.0 + x.t * 2.6) + 0.008 * sin(ang * 5.0 - x.t * 3.3);
    let d = (length(qn) - 1.0 - wob) * r;
    var fill = x.body * (1.0 - 0.16 * smoothstep(0.0, -0.9, q.y));
    fill += vec3<f32>(1.0) * 0.1 * smoothstep(0.75, 0.0, length(q - vec2<f32>(-0.3, 0.38)));
    let s = step(0.0, sin(q.x * 2.1 + q.y * 3.4 + 0.7) * cos(q.x * 1.3 - q.y * 2.2 + 1.3));
    fill *= 0.92 + 0.1 * s;
    let rim = smoothstep(-0.12, -0.02, d);
    c = solid(c, d, fill * 0.95 + x.body * rim * 0.5, x);
    return c;
}

// Editor handles: 253 = resize, 254 = rotate.
fn handle(style: u32, q: vec2<f32>, x: Pc) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    c = solid(c, length(q) - 0.8, vec3<f32>(0.97, 0.97, 1.0), x);
    var icon = 1e3;
    if (style == 253u) {
        icon = sd_seg2(q, vec2<f32>(-0.38, -0.38), vec2<f32>(0.38, 0.38), 0.07);
        icon = min(icon, sd_tri(q, vec2<f32>(0.45, 0.45), vec2<f32>(0.05, 0.4), vec2<f32>(0.4, 0.05)));
        icon = min(icon, sd_tri(q, vec2<f32>(-0.45, -0.45), vec2<f32>(-0.05, -0.4), vec2<f32>(-0.4, -0.05)));
    } else {
        icon = sd_arc(rot2(q, 0.6), 2.0, 0.42, 0.07);
        let tip = rot2(vec2<f32>(0.0, 0.42), -0.6 - 2.0);
        let dir = rot2(vec2<f32>(1.0, 0.0), -0.6 - 2.0);
        let nrm = vec2<f32>(-dir.y, dir.x);
        icon = min(icon, sd_tri(q, tip + nrm * 0.2, tip - nrm * 0.2, tip + dir * 0.25));
    }
    c = paint(c, icon, x.ink, x);
    return c;
}

@fragment
fn fs_part(i: PartOut) -> @location(0) vec4<f32> {
    let style = u32(i.c.x + 0.5);
    let q = vec2<f32>(i.q.x * i.c.y, i.q.y);
    var x: Pc;
    x.aa = max(length(fwidth(i.q)) * 0.75, 1e-4);
    x.ow = i.c.w;
    x.ink = P.outline.rgb;
    x.fill = select(i.b.rgb, P.outline.rgb, i.d.w > 0.5);
    x.body = i.e.rgb;
    x.look = clamp(i.d.xy, vec2<f32>(-1.0), vec2<f32>(1.0));
    x.blink = clamp(i.c.z, 0.0, 1.0);
    x.t = G.t.x + i.e.w;
    var c = vec4<f32>(0.0);
    if (style == 255u) {
        c = body(q, x);
    } else if (style >= 253u) {
        c = handle(style, i.q, x);
    } else if (style < 20u) {
        c = eyes(style, q, x);
    } else if (style < 40u) {
        c = brows(style, q, x);
    } else if (style < 60u) {
        c = mouths(style, q, x);
    } else if (style < 80u) {
        c = face(style, q, x);
    } else {
        c = head(style, q, x);
    }
    // Selected in the editor: a marching dashed ring.
    if (i.d.z > 0.0) {
        let l = length(i.q);
        let a = atan2(i.q.y, i.q.x);
        let dash = step(0.5, fract(a * 4.0 / AV_PI + G.t.x * 1.5));
        let ring = abs(l - 1.04) - 0.025;
        c = av_over(c, vec3<f32>(0.0), av_cov(ring - 0.02, x.aa) * 0.6 * i.d.z);
        c = av_over(c, vec3<f32>(1.0), av_cov(ring, x.aa) * dash * i.d.z);
    }
    c = c * clamp(i.b.a, 0.0, 1.0);
    // Manual sRGB encode when the output view is not sRGB (same as the UI shader).
    if (G.post2.w > 0.5 && c.a > 0.0) {
        let s = c.rgb / c.a;
        let lo = s * 12.92;
        let hi = 1.055 * pow(max(s, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
        c = vec4<f32>(select(hi, lo, s <= vec3<f32>(0.0031308)) * c.a, c.a);
    }
    return c;
}
