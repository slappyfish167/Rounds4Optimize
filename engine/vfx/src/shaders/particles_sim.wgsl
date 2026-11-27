// GPU particle simulation: update / emit / finalize, all on the GPU.
//
// Buffers (all GPU-resident, never read back):
//   particles : cap x Particle          the pool
//   alive     : 2 x cap x u32           ping-pong lists of live particle indices
//   free_list : cap x u32               stack of free particle slots
//   counters  : [free_count, alive_a, alive_b, -]
//   args      : [draw: 6, instances, 0, 0 | dispatch: groups, 1, 1]
//
// Frame: update (indirect, sized by last frame's survivor count) compacts the
// survivors into the "out" list and pushes the dead onto the free stack; emit
// pops free slots for the CPU's compact spawn requests; finalize writes the
// next indirect draw/dispatch args and recycles the old list's counter.

struct Particle {
    pos: vec2<f32>,
    vel: vec2<f32>,
    age: f32,
    life: f32,
    size: f32,
    // emitter index (bits 0..8) | owner colour slot (bits 8..16)
    info: u32,
    seed: u32,
    pad: u32,
};

struct Request {
    pos: vec2<f32>,
    dir: vec2<f32>,
    first: u32,
    count: u32,
    emit: u32,
    seed: u32,
    speed_mul: f32,
    size_mul: f32,
    life_mul: f32,
    pad: f32,
};

@group(3) @binding(0) var<storage, read_write> particles: array<Particle>;
@group(3) @binding(1) var<storage, read_write> alive: array<u32>;
@group(3) @binding(2) var<storage, read_write> free_list: array<u32>;
@group(3) @binding(3) var<storage, read_write> counters: array<atomic<u32>, 4>;
@group(3) @binding(4) var<storage, read> requests: array<Request>;
@group(3) @binding(5) var<storage, read_write> args: array<u32>;

fn rnd(st: ptr<function, u32>) -> f32 {
    *st = pcg(*st);
    return f32(*st >> 8u) / 16777216.0;
}

@compute @workgroup_size(64)
fn init_free(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cap = F.caps.x;
    if (gid.x < cap) {
        free_list[gid.x] = gid.x;
    }
    if (gid.x == 0u) {
        atomicStore(&counters[0], cap);
    }
}

@compute @workgroup_size(64)
fn update(@builtin(global_invocation_id) gid: vec3<u32>) {
    let parity = F.ints.y;
    let n_in = atomicLoad(&counters[1u + parity]);
    let i = gid.x;
    if (i >= n_in) {
        return;
    }
    let cap = F.caps.x;
    let pi = alive[parity * cap + i];
    var p = particles[pi];
    let dt = F.t.w;
    p.age += dt;
    if (p.age >= p.life) {
        // Dead: recycle the slot.
        let f = atomicAdd(&counters[0], 1u);
        free_list[f] = pi;
        return;
    }
    let e = E[p.info & 63u];
    // Gravity (negative = buoyant), then stable implicit drag.
    p.vel.y -= e.motion.z * dt;
    p.vel = p.vel / (1.0 + e.motion.y * dt);
    p.pos += p.vel * dt;
    particles[pi] = p;
    let o = atomicAdd(&counters[2u - parity], 1u);
    alive[(1u - parity) * cap + o] = pi;
}

@compute @workgroup_size(64)
fn emit(@builtin(global_invocation_id) gid: vec3<u32>) {
    let g = gid.x;
    if (g >= F.ints.z) {
        return;
    }
    // Which request owns particle g? Binary search over the CPU-built prefix sums.
    var lo = 0u;
    var hi = F.ints.w;
    while (hi - lo > 1u) {
        let mid = (lo + hi) >> 1u;
        if (requests[mid].first <= g) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let r = requests[lo];
    if (g - r.first >= r.count) {
        return;
    }
    // Pop a free slot; undo and bail when the pool is exhausted (silent drop).
    let old = atomicAdd(&counters[0], 0xFFFFFFFFu);
    if (old == 0u || old > F.caps.x) {
        atomicAdd(&counters[0], 1u);
        return;
    }
    let slot = free_list[old - 1u];

    let ei = r.emit & 63u;
    let e = E[ei];
    var st = pcg(r.seed ^ (g * 2654435761u) ^ F.ints.x);
    let spread = e.motion.x;
    // Triangular distribution tightens narrow cones toward the centre line.
    var u = rnd(&st) * 2.0 - 1.0;
    if (spread < 3.0) {
        u = (u + (rnd(&st) * 2.0 - 1.0)) * 0.5;
    }
    let ang = atan2(r.dir.y, r.dir.x) + u * spread;
    let d = vec2<f32>(cos(ang), sin(ang));
    let speed = mix(e.life_speed.z, e.life_speed.w, rnd(&st)) * r.speed_mul;
    let life = mix(e.life_speed.x, e.life_speed.y, rnd(&st)) * r.life_mul;
    let size = mix(e.size.x, e.size.y, rnd(&st)) * r.size_mul;
    let jitter = vec2<f32>(rnd(&st) - 0.5, rnd(&st) - 0.5) * 0.18;
    var p: Particle;
    p.pos = r.pos + jitter;
    p.vel = d * speed;
    p.age = 0.0;
    p.life = max(life, 0.02);
    p.size = size;
    p.info = r.emit & 0xFFFFu;
    p.seed = pcg(st);
    p.pad = 0u;
    particles[slot] = p;
    let o = atomicAdd(&counters[2u - F.ints.y], 1u);
    alive[(1u - F.ints.y) * F.caps.x + o] = slot;
}

@compute @workgroup_size(1)
fn finalize() {
    let parity = F.ints.y;
    let n = atomicLoad(&counters[2u - parity]);
    // Indirect draw: 6 vertices x n instances.
    args[0] = 6u;
    args[1] = n;
    args[2] = 0u;
    args[3] = 0u;
    // Indirect dispatch for next frame's update.
    args[4] = (n + 63u) / 64u;
    args[5] = 1u;
    args[6] = 1u;
    // The list we just consumed becomes next frame's (empty) output list.
    atomicStore(&counters[1u + parity], 0u);
}
