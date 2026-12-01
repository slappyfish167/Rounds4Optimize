// World entities (HDR scene pass) and screen-space UI (LDR, after tonemapping):
// decoys, turrets, fields, domes, props, grapple tethers, anchors, fuses, the
// closing ring, per-player shield/ability pips; card-pick and law-vote cards,
// panels and the picker's big blob avatar. One pipeline each, instanced.

struct XIn {
    @location(0) a: vec4<f32>,
    @location(1) b: vec4<f32>,
    @location(2) c: vec4<f32>,
    @location(3) d: vec4<f32>,
};

struct XOut {
    @builtin(position) clip: vec4<f32>,
    // Local coordinates: world metres (entities) or pixels, y up (UI).
    @location(0) local: vec2<f32>,
    @location(1) a: vec4<f32>,
    @location(2) b: vec4<f32>,
    @location(3) c: vec4<f32>,
    @location(4) d: vec4<f32>,
    @location(5) world: vec2<f32>,
};

const PI: f32 = 3.14159265;

fn aa_fill(d: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-aa, aa, d);
}

fn sd_box2(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

fn blend(dst: vec4<f32>, rgb: vec3<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(rgb * a + dst.rgb * (1.0 - a), a + dst.a * (1.0 - a));
}

// ------------------------------------------------------------------ entities (world space)

@vertex
fn vs_entity(@builtin(vertex_index) vi: u32, i: XIn) -> XOut {
    let q = quad_corner(vi);
    let kind = u32(i.c.x + 0.5);
    var o: XOut;
    var world: vec2<f32>;
    if (kind == 8u || kind == 20u) {
        // Segment a.xy -> a.zw with half-width d.x.
        let dv = i.a.zw - i.a.xy;
        let len = max(length(dv), 1e-3);
        let dir = dv / len;
        let perp = vec2<f32>(-dir.y, dir.x);
        let w = i.d.x * 2.5;
        let along = (q.x * 0.5 + 0.5) * (len + w * 2.0) - w;
        world = i.a.xy + dir * along + perp * (q.y * w);
        o.local = vec2<f32>(along, q.y * w);
    } else {
        let pad = select(1.35, 1.02, kind == 11u);
        o.local = q * i.a.zw * pad;
        world = i.a.xy + o.local;
    }
    o.clip = world_to_clip(world);
    o.world = world;
    o.a = i.a;
    o.b = i.b;
    o.c = i.c;
    o.d = i.d;
    return o;
}

@fragment
fn fs_entity(i: XOut) -> @location(0) vec4<f32> {
    let kind = u32(i.c.x + 0.5);
    let t = G.t.x;
    let p = i.local;
    let col = i.b.rgb;
    let aa = fwidth(p.x) * 1.2 + 1e-4;
    var o = vec4<f32>(0.0);
    let r = i.a.z;
    let life = i.c.y;
    switch kind {
        case 0u: {
            // Holo-decoy: translucent flickering blob that copies the owner.
            let d = length(p) - r;
            let scan = 0.65 + 0.35 * sin(i.world.y * 40.0 + t * 12.0);
            let flick = 0.75 + 0.25 * step(0.08, fract(t * 7.3 + i.d.y));
            let body = aa_fill(d, aa) * 0.45 * scan * flick;
            let rim = smoothstep(0.07, 0.0, abs(d)) * flick;
            o = blend(o, col * 1.6, max(body, rim * 0.9));
            let look = i.c.zw * 0.07;
            for (var k = 0; k < 2; k = k + 1) {
                let side = select(-1.0, 1.0, k == 1);
                let e = length(p - vec2<f32>(side * 0.19, 0.1) - look) - 0.09;
                o = blend(o, vec3<f32>(1.6), aa_fill(e, aa) * 0.8 * flick);
            }
        }
        case 1u: {
            // Mini-turret: dark drone, coloured ring, barrel toward its target, bobbing rotors.
            let bob = vec2<f32>(0.0, sin(t * 6.0 + i.d.y * 10.0) * 0.05);
            let q = p - bob;
            let barrel = sd_seg(q, vec2<f32>(0.0), i.c.zw * (r + 0.25), 0.08);
            o = blend(o, vec3<f32>(0.05, 0.055, 0.07), aa_fill(barrel, aa));
            let d = length(q) - r;
            o = blend(o, P.outline.rgb, aa_fill(d - 0.06, aa));
            o = blend(o, vec3<f32>(0.08, 0.09, 0.12), aa_fill(d, aa));
            o = blend(o, col * 2.2, smoothstep(0.05, 0.0, abs(length(q) - r * 0.55)) * aa_fill(d, aa));
            for (var k = 0; k < 2; k = k + 1) {
                let side = select(-1.0, 1.0, k == 1);
                let rot = sd_box2(q - vec2<f32>(side * r * 0.9, r * 0.85), vec2<f32>(0.22 * abs(sin(t * 30.0 + f32(k))), 0.025), 0.02);
                o = blend(o, vec3<f32>(0.7, 0.75, 0.85), aa_fill(rot, aa) * 0.8);
            }
            // HP pip.
            let hp = sd_box2(q - vec2<f32>(0.0, -r - 0.22), vec2<f32>(r, 0.04), 0.03);
            let fill = step(q.x, (life * 2.0 - 1.0) * r);
            o = blend(o, mix(P.outline.rgb, col * 1.4, fill), aa_fill(hp, aa));
        }
        case 2u: {
            // Gravity Pulse: spiralling arms collapsing inward.
            let dist = length(p);
            let ang = atan2(p.y, p.x);
            let arms = pow(max(sin(ang * 4.0 + dist * 3.0 - t * 14.0), 0.0), 6.0);
            let fade = smoothstep(r, r * 0.6, dist) * life;
            let edge = smoothstep(0.12, 0.0, abs(dist - r * (0.4 + 0.6 * life)));
            o = vec4<f32>(col * (arms * 0.9 * fade + edge * 1.6 * life), (arms * 0.5 * fade + edge * 0.6 * life));
        }
        case 3u: {
            // Nullify dome: translucent shell with a hex shimmer and a bright rim.
            let dist = length(p);
            let inside = aa_fill(dist - r, aa);
            let rim = smoothstep(0.12, 0.0, abs(dist - r));
            let hex = abs(sin(p.x * 5.0 + t) * sin(p.y * 5.0 - t * 0.7));
            let pulse = 0.6 + 0.4 * sin(t * 5.0);
            let a = inside * (0.1 + 0.08 * hex) + rim * 0.7 * pulse;
            o = vec4<f32>(mix(col, vec3<f32>(1.0), 0.5) * a * 1.8, a) * min(life * 4.0, 1.0);
        }
        case 4u, 5u: {
            // Slow fields (bullet slow / ghost ping): soft disc with ripples.
            let dist = length(p);
            let ripple = 0.5 + 0.5 * sin(dist * 9.0 - t * 6.0);
            let inside = aa_fill(dist - r, aa);
            let dash = select(1.0, step(0.5, fract(atan2(p.y, p.x) * 4.0 / PI + t * 0.5)), kind == 5u);
            let rim = smoothstep(0.08, 0.0, abs(dist - r)) * dash;
            let a = (inside * (0.08 + 0.08 * ripple) + rim * 0.55) * min(life * 3.0, 1.0);
            o = vec4<f32>(col * a * 1.5, a);
        }
        case 6u, 7u: {
            // Props: crates (flat block with planks) and explosive barrels (red, striped).
            let half = i.a.zw;
            let d = sd_box2(p, half, select(0.06, 0.18, kind == 7u));
            let outline = aa_fill(d - 0.06, aa);
            var fill: vec3<f32>;
            if (kind == 6u) {
                let plank = step(0.85, fract((p.y / half.y) * 2.0 + 0.5)) * 0.25;
                let cross = smoothstep(0.08, 0.0, abs(abs(p.x / half.x) - abs(p.y / half.y))) * 0.3;
                fill = col * (0.75 + 0.15 * (p.y / half.y)) * (1.0 - plank - cross);
            } else {
                let stripe = step(0.5, fract(p.y / half.y * 1.6 + 0.25));
                fill = mix(col, vec3<f32>(1.0, 0.85, 0.2), stripe * 0.6) * (0.85 + 0.2 * (p.x / half.x));
                let warn = 0.5 + 0.5 * sin(t * 8.0);
                fill += vec3<f32>(1.0, 0.3, 0.1) * (1.0 - life) * warn * 1.5;
            }
            // Cracks as it takes damage.
            let crack = step(0.82, value_noise(p * 9.0 + i.d.y * 13.0)) * (1.0 - life);
            fill *= 1.0 - crack * 0.7;
            o = blend(o, P.outline.rgb, outline);
            o = blend(o, fill, aa_fill(d, aa));
        }
        case 8u: {
            // Grapple tether.
            let w = i.d.x;
            let d = abs(p.y) - w;
            let glow = exp(-abs(p.y) / (w * 2.5)) * 0.6;
            let a = max(aa_fill(d, aa), glow);
            o = vec4<f32>(col * (1.2 + glow), a);
        }
        case 9u: {
            // Phase Anchor marker: pulsing diamond with a countdown ring.
            let dia = abs(p.x) + abs(p.y) - r * 0.55;
            let pulse = 0.7 + 0.3 * sin(t * 10.0);
            o = blend(o, col * 2.0 * pulse, aa_fill(dia, aa) * 0.8);
            let ang = fract(atan2(-p.x, p.y) / (2.0 * PI) + 0.5);
            let ring = smoothstep(0.06, 0.0, abs(length(p) - r)) * step(ang, life);
            o = blend(o, col * 2.2, ring);
        }
        case 10u: {
            // Fuse: blinking, swelling warning dot.
            let blink = step(0.5, fract(t * (4.0 + life * 12.0)));
            let d = length(p) - r * (0.4 + 0.6 * life);
            o = blend(o, mix(col, vec3<f32>(3.0, 2.0, 0.6), blink), aa_fill(d, aa));
        }
        case 11u: {
            // Closing ring: tint outside the safe circle, glowing boundary.
            let c = i.d.xy;
            let rr = i.d.z;
            let dist = length(i.world - c);
            let outside = smoothstep(rr - 0.1, rr + 0.4, dist);
            let edge = smoothstep(0.25, 0.0, abs(dist - rr));
            let stripes = 0.5 + 0.5 * sin((i.world.x + i.world.y) * 3.0 - t * 4.0);
            let a = outside * (0.2 + 0.08 * stripes) + edge * 0.9;
            o = vec4<f32>(vec3<f32>(1.0, 0.15, 0.25) * (outside * 0.35 + edge * 2.5), a);
        }
        case 12u: {
            // Shield meter under a player (only drawn when not full or while guarding).
            let half = vec2<f32>(0.5, 0.05);
            let d = sd_box2(p, half, 0.04);
            let fill = step(p.x, (life * 2.0 - 1.0) * half.x);
            let guard = i.c.z;
            o = blend(o, P.outline.rgb, aa_fill(d - 0.025, aa) * 0.9);
            o = blend(o, mix(vec3<f32>(0.6, 0.7, 0.9), vec3<f32>(1.6, 1.8, 2.2), guard) * fill, aa_fill(d, aa) * fill);
        }
        case 13u: {
            // Ability pip: pie that fills as the next charge recharges; dots per stored charge.
            let dist = length(p);
            let ang = fract(atan2(-p.x, p.y) / (2.0 * PI) + 0.5);
            let disc = aa_fill(dist - r, aa);
            let filled = step(ang, life);
            o = blend(o, P.outline.rgb, aa_fill(dist - r - 0.04, aa));
            o = blend(o, col * mix(0.35, 1.8, filled), disc);
            let charges = i.c.z;
            for (var k = 0; k < 4; k = k + 1) {
                if (f32(k) < charges) {
                    let dc = length(p - vec2<f32>(r + 0.14 + f32(k) * 0.16, 0.0)) - 0.05;
                    o = blend(o, col * 2.0, aa_fill(dc, aa));
                }
            }
        }
        case 14u: {
            // Frozen: icy block around the player.
            let d = sd_box2(p, vec2<f32>(r), 0.12);
            let facet = 0.8 + 0.2 * sign(sin(p.x * 6.0 + p.y * 4.0));
            o = vec4<f32>(vec3<f32>(0.6, 0.85, 1.2) * facet * 0.6, 0.45) * aa_fill(d, aa);
            o = blend(o, vec3<f32>(1.5, 1.8, 2.2), smoothstep(0.05, 0.0, abs(d)) * 0.8);
        }
        case 15u: {
            // Bounty: golden halo + crown over the leader.
            let dist = length(p);
            let halo = smoothstep(0.15, 0.0, abs(dist - r)) * (0.6 + 0.4 * sin(t * 6.0));
            o = vec4<f32>(vec3<f32>(2.2, 1.6, 0.4) * halo, halo * 0.8);
            let cp = p - vec2<f32>(0.0, r * 0.95);
            let crown = max(sd_box2(cp, vec2<f32>(0.22, 0.07), 0.02), -(abs(fract(cp.x * 6.0) - 0.5) - 0.25 + cp.y * 3.0 - 0.2));
            o = blend(o, vec3<f32>(2.4, 1.8, 0.4), aa_fill(sd_box2(cp, vec2<f32>(0.24, 0.09), 0.03), aa));
        }
        case 16u: {
            // Objective zone: soft tinted disc, rotating dashed rim, a bright arc for
            // capture progress (c.y) and a red flicker while contested (c.z).
            let dist = length(p);
            let ang = atan2(p.y, p.x);
            let inside = aa_fill(dist - r, aa);
            let dash = step(0.35, fract(ang * 6.0 / PI - t * 0.4));
            let rim = smoothstep(0.09, 0.0, abs(dist - r));
            let frac = fract(0.25 - ang / (2.0 * PI));
            let arc = step(frac, life) * smoothstep(0.16, 0.0, abs(dist - r * 0.9));
            let flick = i.c.z * (0.5 + 0.5 * sin(t * 18.0));
            var zc = mix(col, vec3<f32>(1.0, 0.25, 0.2), flick);
            let a = inside * 0.07 + rim * (0.35 + 0.45 * dash);
            o = vec4<f32>(zc * a * 1.6, a);
            o = blend(o, zc * 2.6, arc * 0.9);
        }
        case 17u: {
            // Hot Potato bomb: dark sphere, sparking fuse that flickers faster as it burns.
            let d = length(p) - r;
            o = blend(o, P.outline.rgb, aa_fill(d - 0.05, aa));
            o = blend(o, vec3<f32>(0.08, 0.08, 0.1), aa_fill(d, aa));
            o = blend(o, vec3<f32>(0.6, 0.6, 0.7), aa_fill(length(p - vec2<f32>(-r * 0.35, r * 0.35)) - r * 0.18, aa) * 0.7);
            let rate = mix(30.0, 6.0, life);
            let spark = 0.5 + 0.5 * sin(t * rate);
            let tip = p - vec2<f32>(r * 0.55, r * 1.05);
            o = blend(o, vec3<f32>(2.6, 1.6, 0.3) * (1.0 + spark), aa_fill(length(tip) - 0.06 - 0.05 * spark, aa));
            // Fuse-left ring around the bomb.
            let ang = fract(0.25 - atan2(p.y, p.x) / (2.0 * PI));
            let ring = smoothstep(0.05, 0.0, abs(length(p) - r * 1.35)) * step(ang, life);
            o = blend(o, mix(vec3<f32>(2.4, 0.4, 0.2), vec3<f32>(2.2, 1.8, 0.4), life), ring);
        }
        case 18u: {
            // Sawblade: toothed steel disc spinning fast (c.z = spin direction), a
            // hot rim, a darker inner ring and a hub; faint motion arcs.
            let dist = length(p);
            let spin = t * 16.0 * i.c.z + i.d.y;
            let ang = atan2(p.y, p.x) - spin;
            let tooth = fract(ang * 14.0 / (2.0 * PI));
            let edge = r * (0.84 + 0.16 * tooth);
            let d = dist - edge;
            o = blend(o, P.outline.rgb, aa_fill(d - 0.05, aa));
            let sheen = 0.78 + 0.22 * sin(ang * 2.0);
            o = blend(o, col * sheen, aa_fill(d, aa));
            o = blend(o, vec3<f32>(2.4, 0.75, 0.3), smoothstep(r * 0.74, r * 0.95, dist) * aa_fill(d, aa) * 0.55);
            o = blend(o, vec3<f32>(0.3, 0.32, 0.38), aa_fill(abs(dist - r * 0.55) - 0.035, aa));
            for (var k = 0; k < 3; k = k + 1) {
                let a = spin + f32(k) * 2.0 * PI / 3.0;
                let slot = sd_seg(p, vec2<f32>(cos(a), sin(a)) * r * 0.25, vec2<f32>(cos(a), sin(a)) * r * 0.45, 0.04);
                o = blend(o, vec3<f32>(0.14, 0.14, 0.17), aa_fill(slot, aa));
            }
            o = blend(o, P.outline.rgb, aa_fill(dist - r * 0.2, aa));
            o = blend(o, vec3<f32>(0.55, 0.57, 0.62), aa_fill(dist - r * 0.13, aa));
            let blur = smoothstep(0.2, 0.0, abs(dist - r * 1.12)) * (0.5 + 0.5 * sin(ang * 3.0)) * 0.35;
            o = blend(o, vec3<f32>(1.6, 1.0, 0.7), blur);
        }
        case 19u: {
            // Steel block: brushed plate, bevelled border, corner rivets.
            let half = i.a.zw;
            let d = sd_box2(p, half, 0.05);
            o = blend(o, P.outline.rgb, aa_fill(d - 0.06, aa));
            var fill = col * (0.78 + 0.2 * (p.y / half.y));
            let inner = sd_box2(p, half - vec2<f32>(0.11), 0.03);
            fill *= select(0.72, 1.0, inner < 0.0);
            fill += vec3<f32>(0.07) * step(0.88, fract((p.x + p.y) * 3.5));
            let cp = abs(p) - (half - vec2<f32>(0.2));
            fill = mix(fill, vec3<f32>(0.92, 0.94, 0.98), aa_fill(length(cp) - 0.06, aa));
            o = blend(o, fill, aa_fill(d, aa));
        }
        case 20u: {
            // Sawblade track: dark slot with a dashed centre line and end pins.
            let w = i.d.x;
            let len = length(i.a.zw - i.a.xy);
            o = blend(o, vec3<f32>(0.05, 0.05, 0.07), aa_fill(abs(p.y) - w, aa) * 0.85);
            let dash = step(0.5, fract(p.x * 1.4));
            o = blend(o, col, aa_fill(abs(p.y) - w * 0.3, aa) * dash * 0.7);
            let pin = min(length(p), length(p - vec2<f32>(len, 0.0))) - w * 1.6;
            o = blend(o, col * 1.3, aa_fill(pin, aa));
        }
        default: {}
    }
    return o;
}

// ------------------------------------------------------------------ UI (screen space, LDR)

@vertex
fn vs_ui(@builtin(vertex_index) vi: u32, i: XIn) -> XOut {
    let q = quad_corner(vi);
    let kind = u32(i.c.x + 0.5);
    var o: XOut;
    // Card flip squashes x: back face for flip < 0.5, front after.
    var sx = 1.0;
    if (kind == 1u) {
        sx = max(abs(cos(i.c.y * PI)), 0.02);
    }
    let pad = select(1.0, 1.25, kind == 1u || kind == 3u);
    o.local = q * i.a.zw * pad;
    let px = i.a.xy + vec2<f32>(o.local.x * sx, -o.local.y);
    o.clip = vec4<f32>(px.x * G.screen.z * 2.0 - 1.0, 1.0 - px.y * G.screen.w * 2.0, 0.0, 1.0);
    o.world = px;
    o.a = i.a;
    o.b = i.b;
    o.c = i.c;
    o.d = i.d;
    return o;
}

// Card icons in [-1, 1] space; returns a signed distance (negative inside).
fn icon_sdf(id: u32, p: vec2<f32>) -> f32 {
    switch id {
        case 0u: { // Bullets
            var d = 1e9;
            for (var k = -1; k <= 1; k = k + 1) {
                let o = vec2<f32>(f32(k) * 0.42, f32(k) * -0.1);
                d = min(d, sd_seg(p, o + vec2<f32>(-0.05, -0.55), o + vec2<f32>(0.05, 0.45), 0.13));
            }
            return d;
        }
        case 1u: { // Bounce
            let a = sd_seg(p, vec2<f32>(-0.8, 0.6), vec2<f32>(0.0, -0.55), 0.09);
            let b = sd_seg(p, vec2<f32>(0.0, -0.55), vec2<f32>(0.8, 0.6), 0.09);
            let floor = sd_box2(p - vec2<f32>(0.0, -0.78), vec2<f32>(0.85, 0.06), 0.03);
            return min(min(a, b), min(floor, length(p - vec2<f32>(0.8, 0.6)) - 0.18));
        }
        case 2u: { // Burst
            let ang = atan2(p.y, p.x);
            let rr = 0.45 + 0.35 * pow(abs(cos(ang * 4.0)), 3.0);
            return length(p) - rr;
        }
        case 3u: { // Bolt
            let a = sd_seg(p, vec2<f32>(0.25, 0.85), vec2<f32>(-0.25, 0.05), 0.11);
            let b = sd_seg(p, vec2<f32>(-0.25, 0.05), vec2<f32>(0.25, -0.05), 0.11);
            let c = sd_seg(p, vec2<f32>(0.25, -0.05), vec2<f32>(-0.2, -0.85), 0.11);
            return min(a, min(b, c));
        }
        case 4u: { // Heart
            let q = vec2<f32>(abs(p.x), p.y + 0.3);
            let lobe = length(q - vec2<f32>(0.32, 0.45)) - 0.36;
            let tip = sd_seg(q, vec2<f32>(0.0, -0.45), vec2<f32>(0.42, 0.25), 0.18);
            return min(lobe, max(tip, -q.y - 0.55));
        }
        case 5u: { // Snow
            var d = 1e9;
            for (var k = 0; k < 3; k = k + 1) {
                let a = f32(k) * PI / 3.0;
                let v = vec2<f32>(cos(a), sin(a)) * 0.85;
                d = min(d, sd_seg(p, -v, v, 0.08));
            }
            return min(d, length(p) - 0.2);
        }
        case 6u: { // Flame
            let q = vec2<f32>(p.x * (1.0 + (p.y + 0.3) * 0.6), p.y);
            return min(length(q - vec2<f32>(0.0, -0.25)) - 0.5, sd_seg(q, vec2<f32>(0.0, -0.2), vec2<f32>(0.0, 0.8), 0.08 + max(0.0, 0.3 - p.y) * 0.5));
        }
        case 7u: { // Shield
            let top = sd_box2(p - vec2<f32>(0.0, 0.25), vec2<f32>(0.62, 0.5), 0.15);
            let tip = sd_seg(p, vec2<f32>(0.0, -0.75), vec2<f32>(0.0, 0.0), 0.62 * 0.0) - max(0.0, 0.62 - (p.y + 0.75) * 0.0);
            return min(top, max(abs(p.x) - (p.y + 0.8) * 0.75, -p.y - 0.8));
        }
        case 8u: { // Arrow (up)
            let shaft = sd_seg(p, vec2<f32>(0.0, -0.8), vec2<f32>(0.0, 0.3), 0.12);
            let head = max(abs(p.x) * 1.2 + p.y - 0.85, -p.y + 0.15);
            return min(shaft, head);
        }
        case 9u: { // Clock
            let ring = abs(length(p) - 0.75) - 0.09;
            let h1 = sd_seg(p, vec2<f32>(0.0), vec2<f32>(0.0, 0.5), 0.08);
            let h2 = sd_seg(p, vec2<f32>(0.0), vec2<f32>(0.38, -0.12), 0.08);
            return min(ring, min(h1, h2));
        }
        case 10u: { // Target
            let l = length(p);
            return min(min(abs(l - 0.75) - 0.08, abs(l - 0.42) - 0.08), l - 0.14);
        }
        case 11u: { // Weight
            let body = max(abs(p.x) - (0.45 + (0.35 - p.y) * 0.35), abs(p.y + 0.15) - 0.55);
            let loop_ = abs(length(p - vec2<f32>(0.0, 0.55)) - 0.22) - 0.07;
            return min(body, loop_);
        }
        case 12u: { // Ring of dots
            var d = 1e9;
            for (var k = 0; k < 8; k = k + 1) {
                let a = f32(k) * PI / 4.0;
                d = min(d, length(p - vec2<f32>(cos(a), sin(a)) * 0.65) - 0.14);
            }
            return d;
        }
        case 13u: { // Spray
            var d = 1e9;
            for (var k = -2; k <= 2; k = k + 1) {
                let a = PI * 0.5 + f32(k) * 0.3;
                d = min(d, sd_seg(p, vec2<f32>(0.0, -0.7), vec2<f32>(0.0, -0.7) + vec2<f32>(cos(a), sin(a)) * 1.4, 0.08));
            }
            return d;
        }
        case 14u: { // Dash
            let body = length(p - vec2<f32>(0.35, 0.0)) - 0.35;
            var d = body;
            for (var k = -1; k <= 1; k = k + 1) {
                d = min(d, sd_seg(p, vec2<f32>(-0.85, f32(k) * 0.28), vec2<f32>(-0.15, f32(k) * 0.28), 0.07));
            }
            return d;
        }
        case 15u: { // Hook
            let line = sd_seg(p, vec2<f32>(0.2, 0.85), vec2<f32>(0.2, -0.2), 0.09);
            let arc = max(abs(length(p - vec2<f32>(-0.1, -0.2)) - 0.3) - 0.09, p.y + 0.2);
            return min(line, arc);
        }
        case 16u: { // Ghost
            let body = min(length(p - vec2<f32>(0.0, 0.15)) - 0.6, sd_box2(p - vec2<f32>(0.0, -0.35), vec2<f32>(0.6, 0.45), 0.0));
            let wave = -0.8 + 0.12 * sin(p.x * 12.0);
            let eyes = min(length(p - vec2<f32>(-0.22, 0.2)) - 0.12, length(p - vec2<f32>(0.22, 0.2)) - 0.12);
            return max(max(body, wave - p.y), -eyes);
        }
        case 17u: { // Drone
            let body = length(p) - 0.38;
            let arms = min(sd_seg(p, vec2<f32>(-0.75, 0.45), vec2<f32>(0.75, 0.45), 0.06), sd_seg(p, vec2<f32>(0.0, 0.0), vec2<f32>(0.0, -0.75), 0.1));
            return min(body, arms);
        }
        case 18u: { // Dome
            let shell = max(abs(length(p + vec2<f32>(0.0, 0.4)) - 0.8) - 0.08, -(p.y + 0.4));
            let base = sd_box2(p + vec2<f32>(0.0, 0.48), vec2<f32>(0.9, 0.06), 0.03);
            return min(shell, base);
        }
        case 19u: { // Anchor
            let bar = sd_seg(p, vec2<f32>(0.0, 0.6), vec2<f32>(0.0, -0.6), 0.09);
            let cross = sd_seg(p, vec2<f32>(-0.35, 0.35), vec2<f32>(0.35, 0.35), 0.08);
            let arc = max(abs(length(p - vec2<f32>(0.0, -0.05)) - 0.6) - 0.09, p.y + 0.05);
            let top = abs(length(p - vec2<f32>(0.0, 0.75)) - 0.14) - 0.06;
            return min(min(bar, cross), min(arc, top));
        }
        case 20u: { // Mirror
            let diag = sd_seg(p, vec2<f32>(-0.7, -0.7), vec2<f32>(0.7, 0.7), 0.07);
            let a1 = sd_seg(p, vec2<f32>(-0.8, 0.3), vec2<f32>(-0.15, 0.3), 0.08);
            let a2 = sd_seg(p, vec2<f32>(0.3, -0.15), vec2<f32>(0.3, -0.8), 0.08);
            return min(diag, min(a1, a2));
        }
        default: {
            return length(p) - 0.5;
        }
    }
}

fn to_output(c: vec4<f32>) -> vec4<f32> {
    if (G.post2.w > 0.5 && c.a > 0.0) {
        let s = c.rgb / c.a;
        let lo = s * 12.92;
        let hi = 1.055 * pow(max(s, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
        return vec4<f32>(select(hi, lo, s <= vec3<f32>(0.0031308)) * c.a, c.a);
    }
    return c;
}

@fragment
fn fs_ui(i: XOut) -> @location(0) vec4<f32> {
    let kind = u32(i.c.x + 0.5);
    let p = i.local;
    let hs = i.a.zw;
    let aa = 1.0;
    let t = G.t.x;
    var o = vec4<f32>(0.0);
    switch kind {
        case 0u: {
            // Dim backdrop with a soft vignette.
            let v = length(p / hs);
            o = vec4<f32>(i.b.rgb * i.b.a, i.b.a) * (0.85 + 0.15 * v);
        }
        case 1u: {
            // Card. c.y flip, c.z hover, c.w icon; d.x rarity, d.y seed, d.z chosen, d.w kind (0 card, 1 ability, 2 mod, 3 law).
            let flip = i.c.y;
            let hover = i.c.z;
            let chosen = i.d.z;
            let cr = hs.x * 0.08;
            let d = sd_box2(p, hs, cr);
            var border = vec3<f32>(0.82, 0.85, 0.95);
            if (i.d.x > 1.5) {
                border = vec3<f32>(1.0, 0.78, 0.2);
            } else if (i.d.x > 0.5) {
                border = vec3<f32>(0.25, 0.9, 1.0);
            }
            if (i.d.w > 2.5) {
                border = vec3<f32>(1.0, 0.45, 0.3);
            } else if (i.d.w > 0.5) {
                border = mix(border, vec3<f32>(0.9, 0.4, 1.0), 0.6);
            }
            // Outer glow when hovered / chosen.
            let glow = exp(-max(d, 0.0) / (hs.x * 0.08)) * (hover * 0.55 + chosen * 0.9) * step(0.0, d);
            o = vec4<f32>(border * glow, glow);
            let body_a = aa_fill(d, aa);
            if (flip < 0.5) {
                // Back face: navy with diagonal stripes and an emblem.
                let stripes = step(0.5, fract((p.x + p.y) / (hs.x * 0.18)));
                var back = mix(vec3<f32>(0.06, 0.07, 0.14), vec3<f32>(0.09, 0.1, 0.2), stripes);
                let em = abs(length(p) - hs.x * 0.35) - hs.x * 0.04;
                back = mix(back, border * 0.6, aa_fill(em, aa));
                o = blend(o, back, body_a);
            } else {
                let art = i.b.rgb;
                // Body: dark base, card-colour header band, faceted shards.
                let gy = p.y / hs.y;
                var fill = mix(vec3<f32>(0.05, 0.055, 0.075), vec3<f32>(0.09, 0.095, 0.13), gy * 0.5 + 0.5);
                let header = smoothstep(0.42, 0.44, gy);
                fill = mix(fill, art * 0.55, header);
                let shard = step(0.0, sin(p.x * 0.031 + p.y * 0.05 + i.d.y * 6.0) * cos(p.x * 0.047 - p.y * 0.023 + i.d.y * 3.0));
                fill *= 0.94 + 0.08 * shard;
                // Art circle with the icon.
                let ic = vec2<f32>(0.0, hs.y * 0.3);
                let ir = hs.x * 0.42;
                let ad = length(p - ic) - ir;
                let art_bg = mix(art * 0.35, art * 0.85, smoothstep(ir, 0.0, length(p - ic - vec2<f32>(ir * 0.3, ir * 0.3))));
                fill = mix(fill, art_bg, aa_fill(ad, aa));
                fill = mix(fill, border * 0.9, smoothstep(2.0, 0.0, abs(ad)) * 0.8);
                let ip = (p - ic) / (ir * 0.72);
                let id = icon_sdf(u32(i.c.w + 0.5), ip) * ir * 0.72;
                fill = mix(fill, vec3<f32>(0.04, 0.045, 0.06), aa_fill(id - 3.0, aa) * aa_fill(ad, aa));
                fill = mix(fill, vec3<f32>(0.97, 0.97, 1.0), aa_fill(id, aa) * aa_fill(ad, aa));
                // Shimmer sweep while hovered.
                let sweep = smoothstep(18.0, 0.0, abs((p.x + p.y * 0.6) - (fract(t * 0.6) * 4.0 - 2.0) * hs.x)) * hover;
                fill += vec3<f32>(0.35) * sweep;
                o = blend(o, fill, body_a);
            }
            // Border line.
            let bw = 3.0 + hover * 1.5 + chosen * 2.0;
            o = blend(o, border * (1.0 + chosen * 0.3), smoothstep(bw, bw - 1.5, abs(d + bw * 0.5)) * body_a);
            o *= i.b.a;
        }
        case 2u: {
            // Big blob avatar peeking from the bottom edge: body, outline, eyes looking at the card.
            let r = hs.x;
            let wob = 1.0 + 0.02 * sin(t * 3.0);
            let d = length(p / vec2<f32>(1.0, wob)) - r;
            o = blend(o, P.outline.rgb, aa_fill(d - r * 0.03, aa));
            let shade = 0.8 + 0.25 * smoothstep(-r, r, p.y + p.x * 0.3);
            var body = i.b.rgb * shade;
            let shard = step(0.0, sin(p.x * 0.02 + p.y * 0.035) * cos(p.x * 0.013 - p.y * 0.02 + 1.3));
            body *= 0.9 + 0.12 * shard;
            o = blend(o, body, aa_fill(d, aa));
            let look = i.c.yz * r * 0.08;
            for (var k = 0; k < 2; k = k + 1) {
                let side = select(-1.0, 1.0, k == 1);
                let ec = vec2<f32>(side * r * 0.28, r * 0.35) + look;
                let ep = (p - ec) / vec2<f32>(1.0, max(1.0 - i.c.w, 0.1));
                let e = length(ep) - r * 0.12;
                o = blend(o, vec3<f32>(0.95, 0.95, 0.97), aa_fill(e, aa));
                let pu = length(ep - look * 0.5) - r * 0.06;
                o = blend(o, P.outline.rgb, aa_fill(pu, aa));
            }
            let mouth = sd_seg(p, vec2<f32>(-r * 0.18, r * 0.1), vec2<f32>(r * 0.18, r * 0.1), r * 0.035);
            o = blend(o, P.outline.rgb, aa_fill(mouth, aa));
        }
        case 3u: {
            // Panel / banner.
            let d = sd_box2(p, hs, min(hs.y * 0.5, 10.0));
            o = blend(o, i.b.rgb, aa_fill(d, aa) * i.b.a);
            o = blend(o, i.d.rgb, smoothstep(2.0, 0.5, abs(d + 1.0)) * i.d.a);
        }
        case 4u: {
            // Vote marker: filled dot (voted) or hollow ring (still choosing).
            let dist = length(p) - hs.x;
            let voted = i.c.y;
            let ring = smoothstep(2.0, 0.5, abs(dist + 1.5));
            o = blend(o, P.outline.rgb, aa_fill(dist - 1.5, aa));
            o = blend(o, i.b.rgb, max(aa_fill(dist, aa) * voted, ring));
        }
        case 5u: {
            // Phase wipe: the screen starts covered and a slanted edge sweeps
            // left to right, revealing the new phase. Accent stripes ride the edge.
            let k = i.c.y;
            let e = k * k * (3.0 - 2.0 * k);
            let s = p.x / hs.x + p.y / hs.y * 0.28;
            let edge = mix(-1.35, 1.45, e);
            let px = 2.0 / hs.x;
            let cover = smoothstep(edge - px, edge + px, s);
            o = blend(o, i.b.rgb, cover * i.b.a * 0.96);
            let band = 1.0 - smoothstep(0.0, px * 2.0, abs(s - edge - 0.06) - 0.06);
            let thin = 1.0 - smoothstep(0.0, px * 2.0, abs(s - edge - 0.2) - 0.015);
            o = blend(o, i.d.rgb, max(band, thin * 0.9));
            // Faint diagonal hatching on the cover so it reads as a panel.
            let hatch = step(0.5, fract((p.x + p.y * 0.6) / 18.0));
            o = blend(o, i.d.rgb, cover * hatch * 0.05);
        }
        default: {}
    }
    return to_output(o);
}
