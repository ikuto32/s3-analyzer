//! Battles in numbers: stat.ink's records (the user's export, the world's archive), the win/loss
//! models (insights), the report's analysis, stat.ink payloads and the accuracy comparison.

pub mod statink3;
pub mod insights;
// (the command line's tables and reports: not part of the browser build)
#[cfg(not(target_arch = "wasm32"))]
pub mod analysis;
#[cfg(not(target_arch = "wasm32"))]
pub mod report;
// (the payloads and their check go into the browser build too: its review page sends them)
pub mod statink;
#[cfg(not(target_arch = "wasm32"))]
pub mod compare;
