# near-evm-sim

REVM-based EVM transaction simulator for [NEAR Chain Signatures](https://docs.near.org/chain-abstraction/chain-signatures).

Simulates EVM transactions against forked chain state **before** requesting an MPC signature, preventing wasted signing gas from reverted transactions.

## Problem

NEAR Chain Signatures signs transactions on any EVM chain from a NEAR account. The current workflow is:

1. Build EVM transaction ([`omni-transaction-rs`](https://github.com/near/omni-transaction-rs))
2. Sign via MPC (`v1.signer`)
3. Broadcast to target chain

**There is no step between 1 and 2 to validate the transaction.** If it reverts on the target chain, the MPC signing cost on NEAR is lost.

## Solution

```rust,no_run
use near_evm_sim::{simulate, SimConfig, BlockSpec};
use omni_transaction::evm::EVMTransaction;

let tx = EVMTransaction { /* built via omni-transaction-rs */
    chain_id: 1, nonce: 0, to: Some([0u8; 20]), value: 0,
    input: vec![], gas_limit: 21_000,
    max_fee_per_gas: 0, max_priority_fee_per_gas: 0, access_list: vec![],
};
let sender = [0xAB; 20]; // Chain Signatures derived address

let config = SimConfig {
    rpc_url: "https://ethereum-rpc.publicnode.com".into(),
    chain_id: 1,
    block: BlockSpec::Latest,
    spec_id: None, // defaults to CANCUN
};

// NOTE: blocking call. Wrap with tokio::task::spawn_blocking in async contexts.
let result = simulate(&tx, sender, &config).unwrap();

if result.success {
    // Safe to request MPC signature
} else {
    eprintln!("Would revert: {}", result.revert_reason.unwrap_or_default());
}
```

## Features

- **`omni-transaction-rs` native** — accepts `EVMTransaction` directly
- **Multi-chain** — any EVM chain with an RPC endpoint
- **Fork simulation** — forks real chain state via [REVM](https://github.com/bluealloy/revm) with custom RPC database
- **Batch RPC** — `basic_ref()` sends 3 RPC calls in 1 HTTP request (3x RTT reduction)
- **Revert decoding** — `Error(string)` and `Panic(uint256)` decoded automatically
- **Batch simulation** — `simulate_many()` runs sequential transactions with shared state
- **Configurable spec** — `spec_id` field for Shanghai, Cancun, or any REVM `SpecId`
- **No alloy/nearcore dependency** — zero version conflicts

## Important: blocking API

This library uses `reqwest::blocking` for HTTP. If calling from within a `tokio` runtime, you **must** wrap calls:

```rust,no_run
# fn example() {
let result = tokio::task::spawn_blocking(move || {
    near_evm_sim::simulate(&tx, sender, &config)
}).await.unwrap();
# }
```

## CLI

```bash
cargo install near-evm-sim --features cli

near-evm-sim check \
  --rpc https://ethereum-rpc.publicnode.com \
  --chain-id 1 \
  --sender 0xABABABABABABABABABABABABABABABABABABABAB \
  --to 0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48 \
  --data 0x70a08231000000000000000000000000abababababababababababababababababababab \
  --gas-limit 50000
```

## Why not...

| Tool | Gap |
|------|-----|
| `aurora-evm` | SputnikVM-based, Aurora L2 only. No RPC fork. [Known issue](https://github.com/aurora-is-near/aurora-engine/issues/627). |
| Tenderly API | External SaaS. API key required. |
| `simulate_intents` | NEAR VM only. Cannot simulate EVM transactions. |

## License

MIT OR Apache-2.0
