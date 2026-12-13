//! `Instant` that also exists on wasm32-unknown-unknown (where std's panics): there it is a stub that reads zero.
#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct Instant;
#[cfg(target_arch = "wasm32")]
impl std::ops::Sub for Instant { type Output = std::time::Duration; fn sub(self, _: Instant) -> std::time::Duration { std::time::Duration::ZERO } }
#[cfg(target_arch = "wasm32")]
impl Instant {
    pub fn now() -> Self { Instant }
    pub fn elapsed(&self) -> std::time::Duration { std::time::Duration::ZERO }
    pub fn duration_since(&self, _: Instant) -> std::time::Duration { std::time::Duration::ZERO }
}
