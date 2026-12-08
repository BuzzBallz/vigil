//! Host-run LiteSVM tests of Vigil against the mainnet Phoenix binaries.
//!
//! - [`fixtures`]: the five pinned mainnet program dumps and their SHA-256 guard.
//! - [`harness`]: the LiteSVM world (mainnet binaries on the SDK fixture exchange) and helpers.
//! - [`client`]: host-side builders for Vigil instructions and PDAs.
//! - [`desk`]: a linked borrower on the fixture exchange (health and borrowing scenarios).
//! - [`calendar_data`]: the NYSE calendar loaded into the `Calendar` account.
//! - [`mints`]: real mainnet mint accounts and token accounts forged around them.
//! - [`pam`]: Phoenix's mainnet `PerpAssetMap`, fetched once, and the API values of the same moment.
//!
//! The scenarios live next to this crate's manifest: `g0_local.rs` (G0,
//! local half: the project's first check), `probes.rs` (facts about Phoenix and Ember the design relies
//! on) and `fixture_guard.rs` (the guard itself).

pub mod calendar_data;
pub mod client;
pub mod desk;
pub mod fixtures;
pub mod harness;
pub mod mints;
pub mod pam;
