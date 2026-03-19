//! # near-evm-sim
//!
//! REVM-based EVM transaction simulator for NEAR Chain Signatures.
//!
//! Simulates EVM transactions against forked chain state **before** signing
//! via NEAR's MPC network, preventing wasted signing gas from reverted transactions.

mod convert;
mod error;
mod rpc;
mod simulate;

pub use convert::to_tx_env;
pub use error::SimError;
pub use simulate::{simulate, simulate_many, SimConfig, SimResult, SimLog, BlockSpec};
