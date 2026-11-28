// neon_pack:plasma bullet style. One function, exact signature, no loops / bindings.
// uv is in bullet radii with x along the flight direction.
fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> {
    // Stretched orb with a swirling bright core and a wobbling plasma sheath.
    let q = vec2<f32>(uv.x * 0.75, uv.y);
    let d = length(q);
    let ang = atan2(q.y, q.x);
    let swirl = 0.5 + 0.5 * sin(ang * 3.0 + t * 18.0 + seed * 6.28 - d * 4.0);
    let core = exp(-d * d * 3.0);
    let sheath = exp(-abs(d - 1.1 - 0.15 * swirl) * 6.0) * 0.8;
    let tail = exp(-(q.y * q.y) * 6.0) * smoothstep(0.0, -2.5, uv.x) * smoothstep(-3.5, -1.0, uv.x);
    let hot = vec3<f32>(1.0, 0.95, 1.0) * core * 1.1;
    let violet = mix(color, vec3<f32>(0.55, 0.25, 1.0), 0.45);
    return (hot + violet * (sheath * 1.3 + tail * 0.8 + core * 0.6) * (0.6 + 0.7 * swirl)) * glow * 0.8;
}
