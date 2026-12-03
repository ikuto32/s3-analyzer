//! A monotonic clock for timings that also works in the browser: std's `Instant` panics on
//! wasm32-unknown-unknown, `web_time` reads `performance.now()` there.

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;
#[cfg(target_arch = "wasm32")]
pub use web_time::Instant;
