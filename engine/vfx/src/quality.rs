//! Quality presets and per-effect sliders.
//!
//! A preset fixes the *ceilings* (particle capacity, per-frame spawn budget,
//! light/shockwave counts, bloom resolution). The [`crate::budget::VfxBudget`]
//! scaler then moves a factor in [0.1, 1] underneath those ceilings at runtime.

/// Overall visual quality. `Low` must be cheap enough for integrated GPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Low,
    Medium,
    High,
    Insane,
}

impl Quality {
    pub const ALL: [Quality; 4] = [Quality::Low, Quality::Medium, Quality::High, Quality::Insane];

    pub fn next(self) -> Quality {
        match self {
            Quality::Low => Quality::Medium,
            Quality::Medium => Quality::High,
            Quality::High => Quality::Insane,
            Quality::Insane => Quality::Low,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Quality::Low => "low",
            Quality::Medium => "medium",
            Quality::High => "high",
            Quality::Insane => "insane",
        }
    }

    pub fn parse(s: &str) -> Option<Quality> {
        match s.to_ascii_lowercase().as_str() {
            "low" | "l" => Some(Quality::Low),
            "medium" | "med" | "m" => Some(Quality::Medium),
            "high" | "h" => Some(Quality::High),
            "insane" | "i" | "ultra" => Some(Quality::Insane),
            _ => None,
        }
    }

    pub fn params(self) -> QualityParams {
        match self {
            Quality::Low => QualityParams {
                particle_capacity: 32_768,
                max_spawn_per_frame: 2_048,
                max_requests_per_frame: 512,
                spawn_mult: 0.5,
                lifetime_mult: 0.7,
                impact_budget: 24,
                max_lights: 16,
                max_shockwaves: 4,
                max_decals_per_frame: 24,
                decals: true,
                distortion: false,
                bloom_div: 4,
                bloom_levels: 4,
                bloom_mult: 0.85,
                frame_target_ms: 14.0,
            },
            Quality::Medium => QualityParams {
                particle_capacity: 131_072,
                max_spawn_per_frame: 8_192,
                max_requests_per_frame: 1_024,
                spawn_mult: 0.75,
                lifetime_mult: 0.85,
                impact_budget: 96,
                max_lights: 64,
                max_shockwaves: 16,
                max_decals_per_frame: 64,
                decals: true,
                distortion: true,
                bloom_div: 2,
                bloom_levels: 5,
                bloom_mult: 1.0,
                frame_target_ms: 11.0,
            },
            Quality::High => QualityParams {
                particle_capacity: 524_288,
                max_spawn_per_frame: 24_576,
                max_requests_per_frame: 2_048,
                spawn_mult: 1.0,
                lifetime_mult: 1.0,
                impact_budget: 256,
                max_lights: 128,
                max_shockwaves: 32,
                max_decals_per_frame: 128,
                decals: true,
                distortion: true,
                bloom_div: 2,
                bloom_levels: 6,
                bloom_mult: 1.0,
                frame_target_ms: 8.0,
            },
            Quality::Insane => QualityParams {
                particle_capacity: 1_048_576,
                max_spawn_per_frame: 65_536,
                max_requests_per_frame: 4_096,
                spawn_mult: 1.5,
                lifetime_mult: 1.15,
                impact_budget: 768,
                max_lights: MAX_LIGHTS as u32,
                max_shockwaves: MAX_SHOCKWAVES as u32,
                max_decals_per_frame: 256,
                decals: true,
                distortion: true,
                bloom_div: 2,
                bloom_levels: 6,
                bloom_mult: 1.1,
                frame_target_ms: 6.5,
            },
        }
    }
}

/// Hard upper bounds of the fixed-size GPU lists.
pub const MAX_LIGHTS: usize = 256;
pub const MAX_SHOCKWAVES: usize = 64;
pub const MAX_DECALS: usize = 4096;

/// Ceilings and switches fixed by a [`Quality`] preset.
#[derive(Clone, Copy, Debug)]
pub struct QualityParams {
    /// Live-particle capacity (GPU buffer size).
    pub particle_capacity: u32,
    /// Max particles requested per rendered frame (before budget scaling).
    pub max_spawn_per_frame: u32,
    /// Max spawn requests (emitter bursts) per frame.
    pub max_requests_per_frame: u32,
    /// Multiplier on every burst count.
    pub spawn_mult: f32,
    /// Multiplier on particle lifetime.
    pub lifetime_mult: f32,
    /// Wall impacts turned into effects per frame; the rest are stride-sampled away.
    pub impact_budget: u32,
    pub max_lights: u32,
    pub max_shockwaves: u32,
    pub max_decals_per_frame: u32,
    pub decals: bool,
    pub distortion: bool,
    /// Bloom base resolution divisor (2 = half-res, 4 = quarter-res).
    pub bloom_div: u32,
    /// Bloom mip count (<= the renderer's chain length).
    pub bloom_levels: usize,
    pub bloom_mult: f32,
    /// Frame-time budget the scaler tries to stay under.
    pub frame_target_ms: f32,
}

/// Per-effect sliders (0 disables, 1 = default, up to 2).
#[derive(Clone, Copy, Debug)]
pub struct Sliders {
    pub particles: f32,
    pub decals: f32,
    pub lights: f32,
    pub distortion: f32,
    pub shake: f32,
}

impl Default for Sliders {
    fn default() -> Self {
        Self { particles: 1.0, decals: 1.0, lights: 1.0, distortion: 1.0, shake: 1.0 }
    }
}

/// Accessibility switch: scales shake, flashes, distortion and lights down and
/// disables hit-stop.
#[derive(Clone, Copy, Debug)]
pub struct Reduced {
    pub shake: f32,
    pub punch: f32,
    pub pulse: f32,
    pub distortion: f32,
    pub lights: f32,
    pub hitstop: bool,
}

impl Reduced {
    pub const OFF: Reduced = Reduced { shake: 1.0, punch: 1.0, pulse: 1.0, distortion: 1.0, lights: 1.0, hitstop: true };
    pub const ON: Reduced = Reduced { shake: 0.2, punch: 0.3, pulse: 0.25, distortion: 0.35, lights: 0.5, hitstop: false };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_monotonic() {
        let p: Vec<_> = Quality::ALL.iter().map(|q| q.params()).collect();
        for w in p.windows(2) {
            assert!(w[0].particle_capacity < w[1].particle_capacity);
            assert!(w[0].max_spawn_per_frame < w[1].max_spawn_per_frame);
            assert!(w[0].spawn_mult <= w[1].spawn_mult);
            assert!(w[0].max_lights <= w[1].max_lights);
            assert!(w[0].frame_target_ms >= w[1].frame_target_ms);
        }
    }

    #[test]
    fn insane_hits_the_million_particle_target() {
        let p = Quality::Insane.params();
        assert_eq!(p.particle_capacity, 1 << 20);
        assert!(p.max_lights as usize <= MAX_LIGHTS && p.max_shockwaves as usize <= MAX_SHOCKWAVES);
    }

    #[test]
    fn low_is_cheap() {
        let l = Quality::Low.params();
        assert!(l.particle_capacity <= 65_536);
        assert!(!l.distortion);
        assert_eq!(l.bloom_div, 4);
    }

    #[test]
    fn parse_and_cycle() {
        assert_eq!(Quality::parse("LOW"), Some(Quality::Low));
        assert_eq!(Quality::parse("insane"), Some(Quality::Insane));
        assert_eq!(Quality::parse("nope"), None);
        let mut q = Quality::Low;
        for _ in 0..4 {
            q = q.next();
        }
        assert_eq!(q, Quality::Low);
        for q in Quality::ALL {
            assert_eq!(Quality::parse(q.name()), Some(q));
        }
    }

    #[test]
    fn reduced_mode_is_gentler() {
        let r = Reduced::ON;
        assert!(r.shake < 1.0 && r.pulse < 1.0 && r.distortion < 1.0 && !r.hitstop);
    }
}
