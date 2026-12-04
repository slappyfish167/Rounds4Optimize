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
    var pad = select(1.0, 1.25, kind == 1u || kind == 3u);
    if (kind == 1u) {
        // Room for the hover glow and the ray burst when the card is taken.
        pad = 1.25 + i.d.z * 0.45;
    }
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

// ------------------------------------------------------------------ animated card art

fn cglow(d: f32, w: f32) -> f32 {
    return exp(-max(d, 0.0) / w);
}

fn cfill(d: f32, px: f32) -> f32 {
    return clamp(0.5 - d / px, 0.0, 1.0);
}

// Animated card art (procedural, one motif per id; ids match `CardAnim`).
// q: art-window space, y in [-1, 1], x in [-asp, asp]. t: seconds, s: per-card
// seed, c: card colour, px: one pixel in q units. Returns light added over the
// window's dark background.
fn card_art(m: u32, q: vec2<f32>, t: f32, s: f32, c: vec3<f32>, px: f32, asp: f32) -> vec3<f32> {
    var l = vec3<f32>(0.0);
    let hot = mix(c, vec3<f32>(1.0), 0.55);
    switch m {
        case 0u: { // Ricochet: a ball bouncing off the frame, with a fading trail.
            for (var k = 0; k < 7; k = k + 1) {
                let tt = t * 1.1 - f32(k) * 0.03;
                let bx = (abs(fract(tt * 0.37 + s) * 2.0 - 1.0) * 2.0 - 1.0) * (asp - 0.12);
                let by = (abs(fract(tt * 0.53 + s * 1.7) * 2.0 - 1.0) * 2.0 - 1.0) * 0.86;
                let d = length(q - vec2<f32>(bx, by)) - 0.11 * (1.0 - f32(k) * 0.12);
                let w = select(0.3, 1.0, k == 0);
                l += (hot * cfill(d, px) + c * cglow(d, 0.12) * 0.5) * w;
            }
        }
        case 1u: { // Volley: a fan of bullets streaming out of a muzzle.
            let o = vec2<f32>(-asp + 0.1, 0.0);
            for (var k = 0; k < 5; k = k + 1) {
                let a = (f32(k) - 2.0) * 0.17;
                let dir = vec2<f32>(cos(a), sin(a));
                for (var j = 0; j < 2; j = j + 1) {
                    let ph = fract(t * 0.9 + f32(k) * 0.05 + f32(j) * 0.5);
                    let pos = o + dir * ph * (asp * 2.4);
                    let d = sd_seg(q, pos - dir * 0.26, pos, 0.045);
                    l += hot * cfill(d, px) + c * cglow(d, 0.1) * 0.5;
                }
            }
            let mf = pow(1.0 - fract(t * 1.8), 5.0);
            l += c * cglow(length(q - o) - 0.05, 0.22) * mf * 2.0;
        }
        case 2u: { // Impact: a heavy slug slams in, shockwave and cracks.
            let ph = fract(t * 0.6 + s);
            let x = mix(-asp - 0.5, 0.0, min(ph / 0.3, 1.0));
            let slug = sd_box2(q - vec2<f32>(x, 0.0), vec2<f32>(0.26, 0.12), 0.12);
            let vis = 1.0 - step(0.3, ph);
            l += (hot * cfill(slug, px) + c * cglow(slug, 0.12)) * vis;
            let k = max(ph - 0.3, 0.0) / 0.7;
            let hit = step(0.3, ph);
            let ring = abs(length(q) - k * 1.5) - 0.05 * (1.0 - k);
            l += hot * cglow(ring, 0.05) * (1.0 - k) * hit * 1.5;
            let ang = atan2(q.y, q.x);
            let cr = pow(abs(sin(ang * 5.0 + s * 9.0)), 40.0) * (1.0 - smoothstep(0.2, 1.0, length(q))) * (1.0 - k);
            l += c * cr * hit * 1.5;
        }
        case 3u: { // Seeker: missiles curving onto a moving reticle.
            let tgt = vec2<f32>(asp * 0.55, 0.3 * sin(t * 0.8 + s * 6.0));
            let rd = abs(length(q - tgt) - 0.22) - 0.02;
            let cx = min(sd_seg(q, tgt - vec2<f32>(0.34, 0.0), tgt + vec2<f32>(0.34, 0.0), 0.012),
                         sd_seg(q, tgt - vec2<f32>(0.0, 0.34), tgt + vec2<f32>(0.0, 0.34), 0.012));
            l += c * (cfill(rd, px) + cfill(cx, px) * 0.6);
            for (var k = 0; k < 3; k = k + 1) {
                let fk = f32(k);
                let ph = fract(t * 0.5 + fk / 3.0);
                let start = vec2<f32>(-asp, (fk - 1.0) * 0.8);
                let ctrl = vec2<f32>(-0.2, (fk - 1.0) * -1.3);
                for (var j = 0; j < 6; j = j + 1) {
                    let pp = ph - f32(j) * 0.022;
                    if (pp < 0.0) {
                        continue;
                    }
                    let pos = mix(mix(start, ctrl, pp), mix(ctrl, tgt, pp), pp);
                    let d = length(q - pos) - 0.07 * (1.0 - f32(j) * 0.14);
                    let w = 1.0 - f32(j) * 0.16;
                    l += mix(c, hot, select(0.0, 1.0, j == 0)) * (cfill(d, px) + cglow(d, 0.08) * 0.4) * w;
                }
            }
        }
        case 4u: { // Split: a bullet forks into three.
            let ph = fract(t * 0.7 + s);
            let x = -asp + ph * (asp * 2.6);
            let sx = -0.3;
            if (x < sx) {
                let d = sd_seg(q, vec2<f32>(x - 0.3, 0.0), vec2<f32>(x, 0.0), 0.06);
                l += hot * cfill(d, px) + c * cglow(d, 0.1);
            } else {
                let dx = x - sx;
                for (var k = -1; k <= 1; k = k + 1) {
                    let dir = normalize(vec2<f32>(1.0, f32(k) * 0.7));
                    let head = vec2<f32>(sx, 0.0) + dir * dx;
                    let tail = vec2<f32>(sx, 0.0) + dir * max(dx - 0.3, 0.0);
                    let d = sd_seg(q, tail, head, 0.05);
                    l += hot * cfill(d, px) + c * cglow(d, 0.1);
                }
                l += hot * cglow(length(q - vec2<f32>(sx, 0.0)) - 0.05, 0.15) * exp(-dx * 5.0) * 2.0;
            }
            l += c * 0.5 * cglow(length(q - vec2<f32>(sx, 0.0)) - 0.03, 0.05);
        }
        case 5u: { // Nova: a ring of bullets bursting outward.
            let ph = fract(t * 0.6 + s);
            let rr = ph * 1.6;
            for (var k = 0; k < 10; k = k + 1) {
                let a = f32(k) * PI * 0.2 + ph * 0.6;
                let d = length(q - vec2<f32>(cos(a), sin(a)) * rr) - 0.07;
                l += (hot * cfill(d, px) + c * cglow(d, 0.1) * 0.7) * (1.0 - ph * 0.6);
            }
            l += c * cglow(abs(length(q) - rr), 0.04) * 0.35 * (1.0 - ph);
        }
        case 6u: { // Blast: a pulsing fireball, shock ring and debris.
            let ph = fract(t * 0.55 + s);
            let ang = atan2(q.y, q.x);
            let n = value_noise(vec2<f32>(ang * 2.0 + 10.0, t * 3.0)) * 0.3;
            let rad = (0.2 + ph * 0.9) * (1.0 + n);
            let core = cfill(length(q) - rad, px * 4.0) * (1.0 - ph);
            l += mix(hot, vec3<f32>(1.0, 0.95, 0.8), 1.0 - ph) * core;
            l += c * cglow(abs(length(q) - ph * 1.7), 0.05) * (1.0 - ph) * 1.5;
            for (var k = 0; k < 7; k = k + 1) {
                let a = f32(k) * 0.9 + s * 6.0;
                let dd = length(q - vec2<f32>(cos(a), sin(a)) * ph * 1.5) - 0.045 * (1.0 - ph);
                l += hot * cfill(dd, px) * (1.0 - ph);
            }
        }
        case 7u: { // Arc: flickering lightning.
            let st = floor(t * 12.0);
            for (var k = 0; k < 2; k = k + 1) {
                let fk = f32(k);
                let a = vec2<f32>(-asp * 0.95, (hash21(vec2<f32>(st, fk + s)) - 0.5) * 1.6);
                let b = vec2<f32>(asp * 0.95, (hash21(vec2<f32>(st + 3.1, fk + s)) - 0.5) * 1.6);
                var prev = a;
                var dmin = 1e9;
                for (var j = 1; j <= 6; j = j + 1) {
                    var nxt = mix(a, b, f32(j) / 6.0);
                    if (j < 6) {
                        nxt.y += (hash21(vec2<f32>(st + f32(j), fk * 7.0 + s)) - 0.5) * 0.8;
                    }
                    dmin = min(dmin, sd_seg(q, prev, nxt, 0.012));
                    prev = nxt;
                }
                let fl = 0.55 + 0.45 * hash21(vec2<f32>(st, fk + 9.0));
                l += (vec3<f32>(1.0) * cfill(dmin, px) + hot * cglow(dmin, 0.07)) * fl;
            }
        }
        case 8u: { // Fire: licking flames and rising embers.
            let fy = q.y + 1.0;
            let nz = value_noise(vec2<f32>(q.x * 3.0, q.y * 2.0 - t * 3.0));
            let fl = clamp(1.1 - fy * 0.85 - nz * 0.8 + 0.3 * (1.0 - abs(q.x) / asp), 0.0, 1.0);
            l += mix(c, vec3<f32>(1.0, 0.9, 0.5), fl * fl) * fl * 1.1;
            for (var k = 0; k < 9; k = k + 1) {
                let fk = f32(k);
                let ph = fract(t * (0.3 + hash21(vec2<f32>(fk, s)) * 0.3) + hash21(vec2<f32>(fk, 2.0)));
                let pos = vec2<f32>((hash21(vec2<f32>(fk, 5.0)) * 2.0 - 1.0) * asp * 0.9 + sin(t * 2.0 + fk) * 0.1, -1.0 + ph * 2.2);
                let d = length(q - pos) - 0.035 * (1.0 - ph);
                l += hot * (cfill(d, px) + cglow(d, 0.05) * 0.5) * (1.0 - ph);
            }
        }
        case 9u: { // Frost: drifting snowflakes and creeping rime.
            for (var k = 0; k < 12; k = k + 1) {
                let fk = f32(k);
                let ph = fract(t * (0.12 + hash21(vec2<f32>(fk, 1.0)) * 0.1) + hash21(vec2<f32>(fk, 3.0)));
                let pos = vec2<f32>((hash21(vec2<f32>(fk, 7.0)) * 2.0 - 1.0) * asp + sin(t + fk) * 0.08, 1.1 - ph * 2.2);
                let sz = 0.04 + hash21(vec2<f32>(fk, 11.0)) * 0.05;
                let lp = rot2(q - pos, t * 0.5 + fk);
                let arm = pow(abs(cos(atan2(lp.y, lp.x) * 3.0)), 8.0);
                let d = length(lp) - sz * (0.35 + 0.65 * arm);
                l += hot * cfill(d, px) * 0.9 + c * cglow(d, 0.05) * 0.3;
            }
            let fr = value_noise(q * 6.0);
            let edge = 1.0 - smoothstep(0.0, 0.4 + 0.1 * sin(t), q.y + 1.0 - fr * 0.25);
            l += mix(c, vec3<f32>(1.0), 0.6) * edge * 0.5;
        }
        case 10u: { // Heal: a heartbeat trace and rising crosses.
            let x = q.x / asp;
            let ph = fract(x * 0.5 + 0.5 - t * 0.5);
            let y = 0.7 * exp(-pow((ph - 0.5) * 40.0, 2.0)) - 0.35 * exp(-pow((ph - 0.53) * 30.0, 2.0)) + 0.15 * exp(-pow((ph - 0.72) * 12.0, 2.0));
            let d = abs(q.y - y) - 0.02;
            let head = fract(t * 0.5);
            let fade = 0.35 + 0.65 * fract((x * 0.5 + 0.5) - head + 1.0);
            l += (hot * cfill(d, px * 1.5) + c * cglow(d, 0.06) * 0.5) * fade;
            for (var k = 0; k < 5; k = k + 1) {
                let fk = f32(k);
                let p2 = fract(t * 0.25 + fk / 5.0);
                let lp = q - vec2<f32>((hash21(vec2<f32>(fk, s)) * 2.0 - 1.0) * asp * 0.85, -1.0 + p2 * 2.2);
                let pd = min(sd_box2(lp, vec2<f32>(0.09, 0.03), 0.01), sd_box2(lp, vec2<f32>(0.03, 0.09), 0.01));
                let w = sin(p2 * PI);
                l += (hot * cfill(pd, px) + c * cglow(pd, 0.06) * 0.4) * w;
            }
        }
        case 11u: { // Shield: a hex barrier rippling where shots land.
            let hq = q * 4.0;
            let r = vec2<f32>(1.0, 1.732);
            let h = r * 0.5;
            let ga = hq - r * floor(hq / r) - h;
            let gb = (hq - h) - r * floor((hq - h) / r) - h;
            let g = select(gb, ga, dot(ga, ga) < dot(gb, gb));
            let ag = abs(g);
            let hd = max(dot(ag, vec2<f32>(0.5, 0.866)), ag.x);
            let line = 1.0 - smoothstep(0.0, 0.07, abs(hd - 0.5));
            let ph = fract(t * 0.7);
            let idx = floor(t * 0.7);
            let ip = vec2<f32>((hash21(vec2<f32>(idx, s)) * 2.0 - 1.0) * asp * 0.7, (hash21(vec2<f32>(idx, s + 4.0)) * 2.0 - 1.0) * 0.7);
            let wave = exp(-abs(length(q - ip) - ph * 1.8) * 8.0) * (1.0 - ph);
            l += c * line * (0.22 + wave * 1.6);
            l += hot * cglow(length(q - ip) - 0.02, 0.06) * (1.0 - ph) * 1.5;
        }
        case 12u: { // Speed: streaking lines.
            for (var k = 0; k < 11; k = k + 1) {
                let fk = f32(k);
                let y = (hash21(vec2<f32>(fk, s)) * 2.0 - 1.0) * 0.92;
                let sp = 1.5 + hash21(vec2<f32>(fk, 3.0)) * 2.0;
                let ln = 0.3 + hash21(vec2<f32>(fk, 4.0)) * 0.6;
                let x = asp + 0.5 - fract(t * sp * 0.4 + hash21(vec2<f32>(fk, 6.0))) * (asp * 2.0 + 1.6);
                let d = sd_seg(q, vec2<f32>(x, y), vec2<f32>(x + ln, y), 0.012);
                l += mix(c, vec3<f32>(1.0), 0.4) * (cfill(d, px) * 0.8 + cglow(d, 0.04) * 0.3);
            }
        }
        case 13u: { // Gears: two cogs turning and a sweeping hand.
            for (var k = 0; k < 2; k = k + 1) {
                let cen = select(vec2<f32>(asp * 0.5, -0.4), vec2<f32>(-asp * 0.5, 0.35), k == 0);
                let rr = select(0.42, 0.55, k == 0);
                let dir = select(-1.0, 1.0, k == 0);
                let lp = q - cen;
                let ang = atan2(lp.y, lp.x) + t * dir * 0.6 / rr;
                let teeth = 0.07 * smoothstep(-0.3, 0.3, sin(ang * 10.0));
                let d = max(length(lp) - rr - teeth, -(length(lp) - rr * 0.45));
                l += c * (cfill(d, px) * 0.25 + cfill(abs(d) - 0.012, px) * 0.9);
            }
            let ha = -t * 2.0;
            let hd = sd_seg(q, vec2<f32>(0.0), vec2<f32>(cos(ha), sin(ha)) * 0.9, 0.015);
            l += hot * cglow(hd, 0.03) * 0.8;
        }
        case 14u: { // Ghost: drifting mist and wisps.
            let n = value_noise(q * 2.5 + vec2<f32>(t * 0.4, t * 0.2)) * value_noise(q * 1.3 - vec2<f32>(t * 0.3, 0.0));
            l += c * smoothstep(0.12, 0.6, n) * 0.7;
            for (var k = 0; k < 3; k = k + 1) {
                let fk = f32(k);
                let ph = fract(t * 0.2 + fk / 3.0);
                let pos = vec2<f32>(-asp - 0.3 + ph * (asp * 2.0 + 0.6), sin(ph * 9.0 + fk * 2.0) * 0.55);
                let body = length((q - pos) * vec2<f32>(1.0, 0.8)) - 0.12;
                l += hot * cglow(body, 0.09) * sin(ph * PI) * 0.8;
            }
        }
        case 15u: { // Drones: three little drones on orbit.
            l += c * 0.25 * cfill(abs(length(q / vec2<f32>(asp * 0.72, 0.68)) - 1.0) * 0.68 - 0.006, px);
            for (var k = 0; k < 3; k = k + 1) {
                let fk = f32(k);
                let a = t * 1.3 + fk * 2.094;
                let lp = q - vec2<f32>(cos(a) * asp * 0.72, sin(a) * 0.68);
                let body = sd_box2(lp, vec2<f32>(0.11, 0.055), 0.045);
                let rot = max(abs(lp.y - 0.1) - 0.012, abs(lp.x) - 0.18 * abs(sin(t * 30.0 + fk)));
                let d = min(body, rot);
                l += hot * cfill(d, px) + c * cglow(d, 0.08) * 0.5;
                let blink = step(0.5, fract(t * 2.0 + fk * 0.3));
                l += vec3<f32>(1.0, 0.3, 0.3) * cfill(length(lp) - 0.025, px) * blink;
            }
        }
        case 16u: { // Vortex: spiral arms and infalling motes.
            let r = length(q);
            let ang = atan2(q.y, q.x);
            let sp = sin(ang * 3.0 + log(r + 0.05) * 5.0 + t * 4.0);
            l += c * smoothstep(0.55, 1.0, sp) * smoothstep(1.3, 0.15, r) * 0.9;
            l += hot * cglow(r - 0.08, 0.1) * 0.8;
            for (var k = 0; k < 8; k = k + 1) {
                let fk = f32(k);
                let ph = fract(t * 0.4 + fk / 8.0);
                let rr = (1.0 - ph) * 1.35;
                let a = fk * 2.4 + ph * 6.0;
                let d = length(q - vec2<f32>(cos(a), sin(a)) * rr) - 0.03;
                l += hot * cfill(d, px) * ph;
            }
        }
        case 17u: { // Beam: a sweeping laser.
            let a = sin(t * 1.3 + s * 6.0) * 0.55;
            let o = vec2<f32>(-asp - 0.05, 0.0);
            let d = sd_seg(q, o, o + vec2<f32>(cos(a), sin(a)) * 4.0, 0.0);
            let w = 0.035 + 0.012 * sin(t * 40.0);
            l += vec3<f32>(1.0) * cfill(d - w * 0.4, px) + hot * cglow(d - w, 0.08) * 1.2;
            l += c * cglow(length(q - o) - 0.1, 0.15) * 1.5;
        }
        case 18u: { // Chaos: glitch blocks and rainbow tears.
            let blk = floor(q * vec2<f32>(6.0, 8.0));
            let st = floor(t * 8.0);
            let nn = hash21(blk + vec2<f32>(st, s * 13.0));
            let hue = fract(q.y * 0.4 + t * 0.3 + nn * 0.3);
            let rgb = clamp(abs(fract(vec3<f32>(hue) + vec3<f32>(0.0, 0.333, 0.667)) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
            l += rgb * step(0.72, nn) * 0.9;
            let band = step(0.92, hash21(vec2<f32>(floor(q.y * 14.0), st)));
            l += mix(c, rgb, 0.5) * band * 0.7;
        }
        case 19u: { // Hook: a chain swinging from the top.
            let a = sin(t * 2.0 + s * 3.0) * 0.8;
            let top = vec2<f32>(0.0, 1.05);
            let dir = vec2<f32>(sin(a), -cos(a));
            let ln = 1.45;
            var d = 1e9;
            for (var k = 0; k < 8; k = k + 1) {
                d = min(d, length(q - (top + dir * (f32(k) + 0.5) * ln / 8.0)) - 0.045);
            }
            let lp = rot2(q - (top + dir * ln), -a);
            let ringd = abs(length(lp - vec2<f32>(0.0, -0.17)) - 0.17) - 0.035;
            let cut = max(-lp.x, -(lp.y + 0.17));
            d = min(d, max(ringd, -cut));
            l += hot * cfill(d, px) + c * cglow(d, 0.08) * 0.6;
        }
        case 20u: { // Grow: a bullet swelling up, rings rippling off.
            let ph = fract(t * 0.45 + s);
            let rr = 0.1 + ph * ph * 0.85;
            let d = length(q) - rr;
            l += c * cfill(d, px) * 0.35 * (1.0 - ph * 0.5) + hot * cglow(abs(d) - 0.01, 0.04);
            for (var k = 1; k <= 3; k = k + 1) {
                let r2 = rr + f32(k) * 0.16 * (1.0 - ph);
                l += c * cfill(abs(length(q) - r2) - 0.008, px) * (0.5 / f32(k));
            }
        }
        case 21u: { // Charge: energy streaking into a growing core.
            let ph = fract(t * 0.5 + s);
            for (var k = 0; k < 12; k = k + 1) {
                let fk = f32(k);
                let p2 = fract(ph * 2.0 + hash21(vec2<f32>(fk, 1.0)));
                let a = fk * 0.523 + hash21(vec2<f32>(fk, s)) * 0.5;
                let dir = vec2<f32>(cos(a), sin(a));
                let rr = (1.0 - p2) * 1.35;
                let d = sd_seg(q, dir * rr, dir * min(rr + 0.18, 1.5), 0.012);
                l += hot * cfill(d, px) * p2;
            }
            l += hot * cglow(length(q) - 0.05 - ph * 0.15, 0.08 + ph * 0.1) * (0.5 + ph);
            l += vec3<f32>(1.0) * pow(max(ph - 0.92, 0.0) / 0.08, 2.0) * 0.6;
        }
        default: {}
    }
    return l;
}

// Per-motif icon motion: returns (offset.xy, rotation, scale) in icon space.
fn icon_motion(m: u32, t: f32) -> vec4<f32> {
    switch m {
        case 0u: { let b = abs(sin(t * 3.0)); return vec4<f32>(0.0, b * 0.22 - 0.08, 0.0, 1.0 + 0.08 * pow(1.0 - b, 6.0)); }
        case 1u: { return vec4<f32>(-0.1 * pow(1.0 - fract(t * 1.8), 6.0), 0.0, 0.0, 1.0); }
        case 2u: { let ph = fract(t * 0.6); return vec4<f32>(0.0, 0.0, 0.0, 1.0 + 0.16 * max(0.0, 1.0 - abs(ph - 0.33) * 7.0)); }
        case 3u: { return vec4<f32>(0.0, 0.0, sin(t * 2.0) * 0.12, 1.0); }
        case 5u, 9u: { return vec4<f32>(0.0, 0.0, t * select(0.3, 0.6, m == 5u), 1.0); }
        case 6u: { return vec4<f32>(0.0, 0.0, 0.0, 1.0 + 0.1 * pow(1.0 - fract(t * 0.55), 3.0)); }
        case 7u, 18u: { let st = floor(t * 12.0); return vec4<f32>((hash21(vec2<f32>(st, 1.0)) - 0.5) * 0.06, (hash21(vec2<f32>(st, 2.0)) - 0.5) * 0.06, 0.0, 1.0); }
        case 8u: { return vec4<f32>(sin(t * 6.0) * 0.02, sin(t * 4.0) * 0.03, sin(t * 5.0) * 0.05, 1.0); }
        case 10u: { let hb = exp(-pow(fract(t * 0.8) * 6.0 - 0.6, 2.0) * 6.0); return vec4<f32>(0.0, 0.0, 0.0, 1.0 + 0.13 * hb); }
        case 11u, 15u: { return vec4<f32>(0.0, sin(t * 1.8) * 0.05, 0.0, 1.0); }
        case 12u: { return vec4<f32>(sin(t * 25.0) * 0.015, 0.0, -0.12, 1.0); }
        case 13u, 16u: { return vec4<f32>(0.0, 0.0, -t * select(0.5, 1.2, m == 16u), 1.0); }
        case 14u: { return vec4<f32>(0.0, sin(t * 1.2) * 0.07, 0.0, 1.0); }
        case 19u: { return vec4<f32>(0.0, 0.0, sin(t * 2.0) * 0.25, 1.0); }
        case 20u: { let ph = fract(t * 0.45); return vec4<f32>(0.0, 0.0, 0.0, 0.88 + 0.22 * ph * ph); }
        case 21u: { let ph = fract(t * 0.5); let st = floor(t * 20.0); return vec4<f32>((hash21(vec2<f32>(st, 3.0)) - 0.5) * 0.08 * ph, (hash21(vec2<f32>(st, 4.0)) - 0.5) * 0.08 * ph, 0.0, 1.0 + 0.06 * ph); }
        default: { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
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
            // Card. c.y flip, c.z hover, c.w icon; d.x rarity, d.y seed, d.z chosen,
            // d.w = kind (0 card, 1 ability, 2 mod, 3 law) + 4 * art motif (`CardAnim`).
            let flip = i.c.y;
            let hover = i.c.z;
            let chosen = i.d.z;
            let packed = u32(i.d.w + 0.5);
            let ckind = packed % 4u;
            let motif = packed / 4u;
            let tt = t + i.d.y * 3.7;
            let cr = hs.x * 0.08;
            let d = sd_box2(p, hs, cr);
            var border = vec3<f32>(0.78, 0.82, 0.95);
            if (i.d.x > 1.5) {
                border = vec3<f32>(1.0, 0.78, 0.2);
            } else if (i.d.x > 0.5) {
                border = vec3<f32>(0.25, 0.9, 1.0);
            }
            if (ckind == 3u) {
                border = vec3<f32>(1.0, 0.45, 0.3);
            } else if (ckind > 0u) {
                border = mix(border, vec3<f32>(0.9, 0.4, 1.0), 0.6);
            }
            let art = i.b.rgb;
            // Outer glow when hovered / chosen; a ray burst + shock ring when taken.
            let outside = step(0.0, d);
            // Everything outside the card fades out before the quad's edge (no hard box).
            let ext = hs * (1.25 + chosen * 0.45);
            let edge = clamp(min(ext.x - abs(p.x), ext.y - abs(p.y)) / (hs.x * 0.2), 0.0, 1.0)
                * clamp((1.0 - length(p / ext)) / 0.3 + 0.3, 0.0, 1.0);
            let glow = exp(-max(d, 0.0) / (hs.x * 0.06)) * (hover * 0.55 + chosen * 0.9) * outside * edge;
            o = vec4<f32>(border * glow, glow);
            if (chosen > 0.0 && flip >= 0.5) {
                let ang = atan2(p.y, p.x);
                let rays = pow(abs(sin(ang * 7.0 + tt * 0.8)), 24.0) * exp(-max(d, 0.0) / (hs.x * 0.35));
                let k = clamp((chosen - 0.2) / 0.8, 0.0, 1.0);
                let ring = exp(-abs(d - k * hs.x * 0.55) / 4.0) * (1.0 - k);
                let burst = (rays * 0.8 * chosen + ring * 1.2) * outside * edge;
                o = blend(o, mix(art, vec3<f32>(1.0), 0.4), clamp(burst, 0.0, 1.0));
            }
            let body_a = aa_fill(d, aa);
            if (flip < 0.5) {
                // Back face: navy with diagonal stripes and an emblem.
                let stripes = step(0.5, fract((p.x + p.y) / (hs.x * 0.18)));
                var back = mix(vec3<f32>(0.06, 0.07, 0.14), vec3<f32>(0.09, 0.1, 0.2), stripes);
                let em = abs(length(p) - hs.x * 0.35) - hs.x * 0.04;
                back = mix(back, border * 0.6, aa_fill(em, aa));
                o = blend(o, back, body_a);
            } else {
                // Body: dark, faintly tinted by the card colour.
                let gy = p.y / hs.y;
                var fill = mix(vec3<f32>(0.045, 0.05, 0.07), vec3<f32>(0.08, 0.085, 0.12), gy * 0.5 + 0.5);
                fill = mix(fill, art * 0.18, 0.25);
                // Art window: the animated motif with the big icon in front.
                let ac = vec2<f32>(0.0, hs.y * 0.27);
                let ah = vec2<f32>(hs.x * 0.88, hs.y * 0.59);
                let wd = sd_box2(p - ac, ah, hs.x * 0.06);
                let win_a = aa_fill(wd, aa);
                if (win_a > 0.0) {
                    let q = (p - ac) / ah.y;
                    let asp = ah.x / ah.y;
                    let px = 1.0 / ah.y;
                    let vig = 1.0 - 0.45 * dot(q / vec2<f32>(asp, 1.0), q / vec2<f32>(asp, 1.0)) * 0.5;
                    var wbg = mix(vec3<f32>(0.02, 0.022, 0.035), art * 0.22, 0.6 + 0.4 * (1.0 - length(q) * 0.6)) * vig;
                    let energy = 0.8 + hover * 0.25 + chosen * 0.5;
                    wbg += card_art(motif, q, tt, fract(i.d.y * 0.37), art, px, asp) * energy;
                    // The icon: big, centred, with its own motion.
                    let mo = icon_motion(motif, tt);
                    let ir = 0.6;
                    let ip = rot2(q / ir - mo.xy, -mo.z) / mo.w;
                    let id = icon_sdf(u32(i.c.w + 0.5), ip) * ir * mo.w / px;
                    var ia = 1.0;
                    if (motif == 14u) {
                        ia = 0.45 + 0.55 * (0.5 + 0.5 * sin(tt * 1.5));
                    }
                    let halo = exp(-max(id, 0.0) / (ah.y * 0.12)) * 0.55 * ia;
                    wbg += art * halo;
                    wbg = mix(wbg, vec3<f32>(0.03, 0.035, 0.05), aa_fill(id - 3.5, aa) * ia);
                    wbg = mix(wbg, mix(vec3<f32>(1.0), art, 0.12), aa_fill(id, aa) * ia);
                    fill = mix(fill, wbg, win_a);
                }
                fill = mix(fill, mix(art, border, 0.4) * 0.9, smoothstep(1.6, 0.0, abs(wd)) * 0.9);
                // Rarity gems along the bottom edge: 1 common, 2 uncommon, 3 rare.
                if (ckind != 3u) {
                    let n = i32(i.d.x + 0.5) + 1;
                    let gc = vec2<f32>(0.0, -hs.y * 0.92);
                    let gs = hs.x * 0.045;
                    for (var k = 0; k < n; k = k + 1) {
                        let gx = (f32(k) - f32(n - 1) * 0.5) * gs * 3.0;
                        let gp = abs(p - gc - vec2<f32>(gx, 0.0));
                        let gd = (gp.x + gp.y) - gs;
                        fill = mix(fill, border, aa_fill(gd, aa));
                    }
                }
                // Shimmer sweep while hovered (and always on rares, slowly).
                let sh = max(hover, select(0.0, 0.35, i.d.x > 1.5 && ckind != 3u));
                let sweep = smoothstep(18.0, 0.0, abs((p.x + p.y * 0.6) - (fract(tt * 0.35) * 4.0 - 2.0) * hs.x)) * sh;
                fill += vec3<f32>(0.3) * sweep;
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
