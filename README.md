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

```rust
use near_evm_sim::{simulate, SimConfig, BlockSpec};
use omni_transaction::evm::evm_transaction::EVMTransaction;

let tx = EVMTransaction { /* built via omni-transaction-rs */ };
let sender = [0xAB; 20]; // Chain Signatures derived address

let config = SimConfig {
    rpc_url: "https://eth.llamarpc.com".into(),
    chain_id: 1,
    block: BlockSpec::Latest,
};

let result = simulate(&tx, sender, &config).await?;

if result.success {
    // Safe to request MPC signature
    let payload = keccak256(&tx.build_for_signing());
    // sign_request(payload, path, key_version)
} else {
    // Don't waste signing gas
    eprintln!("Would revert: {}", result.revert_reason.unwrap_or_default());
}
```

## Features

- **`omni-transaction-rs` native** — accepts `EVMTransaction` directly, zero conversion overhead
- **Multi-chain** — Ethereum, Arbitrum, Base, Optimism, Mantle, Polygon — any EVM chain with an RPC
- **Fork simulation** — forks real chain state via [REVM](https://github.com/bluealloy/revm) + AlloyDB
- **Revert decoding** — `Error(string)` and `Panic(uint256)` decoded automatically
- **Batch simulation** — `simulate_many()` runs sequential transactions with shared state
- **No nearcore dependency** — pure Rust, usable in CLIs, bots, backends

## Why not...

| Tool | Gap |
|------|-----|
| `aurora-evm` | SputnikVM-based, Aurora L2 only. No RPC fork. [Known stack overflow issue](https://github.com/aurora-is-near/aurora-engine/issues/627). |
| Tenderly API | External SaaS. API key required. Can't embed in Rust CLIs without HTTP dep. |
| `simulate_intents` | NEAR VM only. Cannot simulate EVM transactions. |

## Install

```toml
[dependencies]
near-evm-sim = "0.1"
omni-transaction = { version = "0.4", default-features = false, features = ["evm"] }
```

## Run the example

```bash
ETH_RPC_URL=https://eth.llamarpc.com cargo run --example preflight
```

## License

MIT OR Apache-2.0
