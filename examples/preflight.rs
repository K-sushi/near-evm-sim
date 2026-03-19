//! Chain Signatures preflight check example.
//!
//! Demonstrates how to validate an EVM transaction BEFORE requesting
//! an MPC signature from NEAR Chain Signatures, preventing wasted gas.
//!
//! ```bash
//! ETH_RPC_URL=https://eth.llamarpc.com cargo run --example preflight
//! ```

use near_evm_sim::{simulate, BlockSpec, SimConfig};
use omni_transaction::evm::EVMTransaction;

fn main() -> eyre::Result<()> {
    let rpc_url =
        std::env::var("ETH_RPC_URL").unwrap_or_else(|_| "https://eth.llamarpc.com".into());

    let config = SimConfig {
        rpc_url,
        chain_id: 1,
        block: BlockSpec::Latest,
        spec_id: None,
    };

    // === Scenario 1: Simple ETH transfer (0 value — always succeeds) ===
    println!("=== Scenario 1: Zero-value ETH transfer ===");
    let transfer = EVMTransaction {
        chain_id: 1,
        nonce: 0,
        to: Some([
            0xd8, 0xdA, 0x6B, 0xF2, 0x69, 0x64, 0xaF, 0x9D, 0x7e, 0xEd, 0x9e, 0x03, 0xE5,
            0x34, 0x15, 0xD3, 0x7a, 0xA9, 0x60, 0x45,
        ]),
        value: 0,
        input: vec![],
        gas_limit: 21_000,
        max_fee_per_gas: 20_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let sender = [0xAB; 20]; // Chain Signatures derived address
    let result = simulate(&transfer, sender, &config)?;

    println!("  Success: {}", result.success);
    println!("  Gas used: {}", result.gas_used);

    // === Scenario 2: USDC transfer with no balance (should revert) ===
    println!("\n=== Scenario 2: USDC transfer (no balance) ===");
    let bad_transfer = EVMTransaction {
        chain_id: 1,
        nonce: 0,
        to: Some([
            0xA0, 0xb8, 0x69, 0x91, 0xc6, 0x21, 0x8b, 0x36, 0xc1, 0xd1, 0x9D, 0x4a, 0x2e,
            0x9E, 0xb0, 0xcE, 0x36, 0x06, 0xeB, 0x48,
        ]), // USDC
        value: 0,
        input: {
            let mut d = vec![0xa9, 0x05, 0x9c, 0xbb]; // transfer(address,uint256)
            d.extend_from_slice(&[0u8; 12]);
            d.extend_from_slice(&[0x01; 20]); // to
            d.extend_from_slice(&[0u8; 31]);
            d.push(1); // amount = 1
            d
        },
        gas_limit: 100_000,
        max_fee_per_gas: 20_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let result = simulate(&bad_transfer, sender, &config)?;
    println!("  Success: {}", result.success);
    println!("  Gas used: {}", result.gas_used);
    if let Some(reason) = &result.revert_reason {
        println!("  Revert: {reason}");
    }

    // === Decision ===
    println!("\n=== Preflight Decision ===");
    if result.success {
        println!("  SIGN — safe to request Chain Signatures MPC signature");
    } else {
        println!("  SKIP — transaction would revert, MPC signing gas saved");
    }

    Ok(())
}
