//! Host-run LiteSVM tests of Vigil against the mainnet Phoenix binaries.
//!
//! - [`fixtures`]: the five pinned mainnet program dumps and their SHA-256 guard.
//! - [`harness`]: the LiteSVM world (mainnet binaries on the SDK fixture exchange) and helpers.
//! - [`client`]: host-side builders for Vigil instructions and PDAs.
//!
//! The scenarios live next to this crate's manifest: `g0_local.rs` (gate G0,
//! local half), `probes.rs` (facts about Phoenix and Ember the design relies
//! on) and `fixture_guard.rs` (the guard itself).

pub mod client;
pub mod fixtures;
pub mod harness;
