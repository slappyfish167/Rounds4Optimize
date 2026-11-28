//! Tracy profiling hooks. With the `tracy` feature off (the default) every
//! macro here expands to nothing, so the sim's zero-allocation and determinism
//! tests are unaffected. With it on, `zone!` opens a Tracy span for the rest of
//! the enclosing block.
//!
//! ```ignore
//! fn tick(&mut self) {
//!     ss_core::zone!("tick");
//!     ...
//! }
//! ```

#[cfg(feature = "tracy")]
pub use tracy_client;

/// Start the Tracy client (call once at startup; a no-op without the feature).
pub fn start() -> bool {
    #[cfg(feature = "tracy")]
    {
        tracy_client::Client::start();
        true
    }
    #[cfg(not(feature = "tracy"))]
    {
        false
    }
}

/// Mark the end of a rendered frame.
#[inline]
pub fn frame_mark() {
    #[cfg(feature = "tracy")]
    if let Some(c) = tracy_client::Client::running() {
        c.frame_mark();
    }
}

/// Open a named zone for the rest of the enclosing block.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        let _ss_zone = $crate::profile::tracy_client::Client::running().map(|_| $crate::profile::tracy_client::span!($name));
    };
}

#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {};
}

/// Plot a value on a named Tracy graph.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! plot {
    ($name:literal, $value:expr) => {
        if let Some(c) = $crate::profile::tracy_client::Client::running() {
            c.plot($crate::profile::tracy_client::plot_name!($name), $value as f64);
        }
    };
}

#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! plot {
    ($name:literal, $value:expr) => {
        let _ = || $value;
    };
}
