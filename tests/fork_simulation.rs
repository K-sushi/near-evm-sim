//! Integration tests against live Ethereum mainnet fork.
//!
//! These tests require a working RPC endpoint. Set ETH_RPC_URL env var.
//! Run with: ETH_RPC_URL=https://eth.llamarpc.com cargo test --test fork_simulation -- --ignored

use near_evm_sim::{simulate, simulate_many, BlockSpec, SimConfig};
use omni_transaction::evm::EVMTransaction;

fn rpc_url() -> String {
    std::env::var("ETH_RPC_URL").unwrap_or_else(|_| "https://eth.llamarpc.com".into())
}

fn eth_config() -> SimConfig {
    SimConfig {
        rpc_url: rpc_url(),
        chain_id: 1,
        block: BlockSpec::Latest,
        spec_id: None,
    }
}

/// Zero-value ETH transfer to a dead address (guaranteed EOA) — should always succeed.
#[test]
#[ignore = "requires RPC"]
fn simulate_zero_value_transfer() {
    let tx = EVMTransaction {
        chain_id: 1,
        nonce: 0,
        to: Some([0x00; 20]), // zero address — no code, pure EOA
        value: 0,
        input: vec![],
        gas_limit: 21_000,
        max_fee_per_gas: 50_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let result = simulate(&tx, [0xAB; 20], &eth_config()).unwrap();
    assert!(result.success, "zero-value transfer to EOA should succeed");
    assert_eq!(result.gas_used, 21_000);
}

/// USDC transfer with no balance — should revert.
#[test]
#[ignore = "requires RPC"]
fn simulate_usdc_transfer_no_balance() {
    let tx = EVMTransaction {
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
            d.extend_from_slice(&[0x01; 20]); // to address
            d.extend_from_slice(&[0u8; 31]);
            d.push(100); // amount = 100
            d
        },
        gas_limit: 100_000,
        max_fee_per_gas: 50_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let result = simulate(&tx, [0xAB; 20], &eth_config()).unwrap();

    assert!(!result.success, "USDC transfer with no balance should revert");
    assert!(result.revert_reason.is_some());
}

/// USDC balanceOf — read-only call, always succeeds.
#[test]
#[ignore = "requires RPC"]
fn simulate_usdc_balance_of() {
    let tx = EVMTransaction {
        chain_id: 1,
        nonce: 0,
        to: Some([
            0xA0, 0xb8, 0x69, 0x91, 0xc6, 0x21, 0x8b, 0x36, 0xc1, 0xd1, 0x9D, 0x4a, 0x2e,
            0x9E, 0xb0, 0xcE, 0x36, 0x06, 0xeB, 0x48,
        ]),
        value: 0,
        input: {
            let mut d = vec![0x70, 0xa0, 0x82, 0x31]; // balanceOf(address)
            d.extend_from_slice(&[0u8; 12]);
            d.extend_from_slice(&[0xAB; 20]); // query address
            d
        },
        gas_limit: 50_000,
        max_fee_per_gas: 50_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let result = simulate(&tx, [0xAB; 20], &eth_config()).unwrap();

    assert!(result.success, "balanceOf should succeed");
    assert_eq!(result.output.len(), 32, "should return uint256");
}

/// Sequential simulation: nonce increments correctly.
#[test]
#[ignore = "requires RPC"]
fn simulate_many_sequential() {
    let tx1 = EVMTransaction {
        chain_id: 1,
        nonce: 0,
        to: Some([0x01; 20]),
        value: 0,
        input: vec![],
        gas_limit: 21_000,
        max_fee_per_gas: 50_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let tx2 = EVMTransaction {
        chain_id: 1,
        nonce: 1, // next nonce
        to: Some([0x02; 20]),
        value: 0,
        input: vec![],
        gas_limit: 21_000,
        max_fee_per_gas: 50_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        access_list: vec![],
    };

    let sender = [0xAB; 20];
    let results = simulate_many(&[(tx1, sender), (tx2, sender)], &eth_config()).unwrap();

    assert_eq!(results.len(), 2);
    assert!(results[0].success);
    assert!(results[1].success);
}
