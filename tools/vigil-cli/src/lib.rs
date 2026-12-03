//! `vigil`: the operator command line of the Vigil program.
//!
//! Every state-changing command goes through one pipeline
//! ([`pipeline::run`]): build with the shared builders (`vigil_ix`), print a
//! plain summary, check the cluster and the program binary, simulate, refuse
//! on any failure or on an amount above the configured ceiling, and only with
//! `--send` read the keypair, sign, send, confirm, read back and write a
//! receipt. The cluster is behind [`cluster::Cluster`]: JSON-RPC in the
//! binary ([`rpc::JsonRpcCluster`]), LiteSVM in the tests.

pub mod chain;
pub mod cluster;
pub mod commands;
pub mod config;
pub mod cu;
pub mod error;
pub mod idl;
pub mod inputs;
pub mod log;
pub mod pipeline;
pub mod receipt;
pub mod rpc;
pub mod signer;
pub mod snapshot;
pub mod state;
pub mod transaction;
pub mod units;
