//! Read-only measurement of Phoenix equity perps outside market hours
//! (the night and weekend measurements): depth both ways, the after-hours band, funding
//! and the oracles' cadence.
//!
//! Every Phoenix call is a `simulateTransaction` with `sigVerify` off, or a
//! `getAccountInfo`. Nothing is signed and nothing is sent; no key file is
//! read. The fee payer of the simulations only has to exist and hold SOL.

pub mod cadence;
pub mod clock;
pub mod log;
pub mod pass;
pub mod phoenix;
pub mod rpc;
