//! Deterministic math helpers.
//!
//! `std`'s `sin`/`cos`/`atan2` call into the platform libm, which differs
//! between operating systems. These wrappers use the pure-Rust `libm` crate so
//! every platform produces bit-identical results.

use glam::Vec2;

#[inline]
pub fn sin(x: f32) -> f32 {
    libm::sinf(x)
}

#[inline]
pub fn cos(x: f32) -> f32 {
    libm::cosf(x)
}

#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    libm::atan2f(y, x)
}

/// Unit vector for an angle in radians.
#[inline]
pub fn from_angle(a: f32) -> Vec2 {
    Vec2::new(cos(a), sin(a))
}

/// Quantised aim angle (u16, full turn = 65536) to a unit vector.
#[inline]
pub fn aim_to_dir(aim: u16) -> Vec2 {
    from_angle(aim as f32 * (core::f32::consts::TAU / 65536.0))
}

/// Unit vector to quantised aim angle.
#[inline]
pub fn dir_to_aim(d: Vec2) -> u16 {
    let a = atan2(d.y, d.x);
    let t = a / core::f32::consts::TAU;
    let t = if t < 0.0 { t + 1.0 } else { t };
    ((t * 65536.0) as u32 & 0xFFFF) as u16
}

/// Normalise, returning `fallback` for (near) zero vectors. Uses only sqrt.
#[inline]
pub fn normalize_or(v: Vec2, fallback: Vec2) -> Vec2 {
    let l2 = v.x * v.x + v.y * v.y;
    if l2 > 1e-12 { v / l2.sqrt() } else { fallback }
}

/// Rotate `v` by angle `a` (radians).
#[inline]
pub fn rotate(v: Vec2, a: f32) -> Vec2 {
    let (s, c) = (sin(a), cos(a));
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aim_roundtrip() {
        for i in 0..64u32 {
            let aim = (i * 1024) as u16;
            let d = aim_to_dir(aim);
            let back = dir_to_aim(d);
            let diff = (back as i32 - aim as i32).rem_euclid(65536);
            assert!(diff <= 1 || diff >= 65535, "aim {aim} -> {back}");
        }
    }
}
