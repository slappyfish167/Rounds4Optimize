//! Fixed-timestep accumulator, decoupled from rendering.

/// Simulation tick rate.
pub const TICK_HZ: u32 = 120;
/// Seconds per simulation tick.
pub const DT: f32 = 1.0 / TICK_HZ as f32;

/// Accumulates real frame time and tells the caller how many fixed ticks to
/// run, plus the interpolation factor for rendering between the last two
/// sim states.
#[derive(Debug, Clone)]
pub struct FixedTimestep {
    accumulator: f64,
    step: f64,
    /// Upper bound on ticks per frame so a slow frame can't snowball
    /// ("spiral of death"). Excess time is dropped.
    pub max_steps_per_frame: u32,
}

impl Default for FixedTimestep {
    fn default() -> Self {
        Self::new(TICK_HZ)
    }
}

impl FixedTimestep {
    pub fn new(hz: u32) -> Self {
        Self { accumulator: 0.0, step: 1.0 / hz as f64, max_steps_per_frame: 8 }
    }

    /// Feed elapsed real seconds; returns number of ticks to simulate now.
    pub fn advance(&mut self, elapsed: f64) -> u32 {
        self.accumulator += elapsed.clamp(0.0, 0.25);
        let mut n = 0;
        while self.accumulator >= self.step && n < self.max_steps_per_frame {
            self.accumulator -= self.step;
            n += 1;
        }
        if n == self.max_steps_per_frame && self.accumulator >= self.step {
            self.accumulator = 0.0;
        }
        n
    }

    /// Interpolation factor in [0, 1) between previous and current sim state.
    pub fn alpha(&self) -> f32 {
        (self.accumulator / self.step) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_alpha() {
        let mut ts = FixedTimestep::new(100);
        assert_eq!(ts.advance(0.025), 2);
        assert!((ts.alpha() - 0.5).abs() < 1e-4);
        assert_eq!(ts.advance(0.005), 1);
    }

    #[test]
    fn spiral_guard() {
        let mut ts = FixedTimestep::new(120);
        assert_eq!(ts.advance(0.2), 8);
        assert_eq!(ts.alpha(), 0.0);
    }
}
