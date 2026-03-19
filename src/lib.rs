#![deny(unsafe_code)]
//! # near-evm-sim
//!
//! REVM-based EVM transaction simulator for NEAR Chain Signatures.
//!
//! Simulates EVM transactions against forked chain state **before** signing
//! via NEAR's MPC network, preventing wasted signing gas from reverted transactions.
//!
//! **Note:** This library uses blocking HTTP (`reqwest::blocking`). If calling from
//! within a `tokio` runtime, wrap calls in `tokio::task::spawn_blocking`.

mod convert;
mod error;
mod rpc;
mod simulate;

pub use convert::to_tx_env;
pub use error::SimError;
pub use simulate::{simulate, simulate_many, BlockSpec, SimConfig, SimLog, SimResult};
