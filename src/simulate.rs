use revm::primitives::{ExecutionResult, Output, SpecId, U256};
use revm::Evm;

use crate::convert::to_tx_env;
use crate::error::SimError;
use crate::rpc;
use omni_transaction::evm::EVMTransaction;

/// Which block to fork from.
#[derive(Debug, Clone)]
pub enum BlockSpec {
    /// Latest finalized block.
    Latest,
    /// Specific block number.
    Number(u64),
}

impl BlockSpec {
    fn to_tag(&self) -> String {
        match self {
            BlockSpec::Latest => "latest".to_string(),
            BlockSpec::Number(n) => format!("0x{n:x}"),
        }
    }
}

/// Simulation configuration.
#[derive(Debug, Clone)]
pub struct SimConfig {
    /// HTTP RPC endpoint of the target EVM chain.
    ///
    /// **Security note:** Do not embed API keys in the URL path. Use header-based auth
    /// if your RPC provider supports it, as error messages may expose the URL host.
    pub rpc_url: String,
    /// Chain ID (1 = Ethereum, 42161 = Arbitrum, 8453 = Base, 5000 = Mantle).
    pub chain_id: u64,
    /// Block to fork from.
    pub block: BlockSpec,
    /// EVM specification version. Defaults to `CANCUN` if `None`.
    /// Use `SHANGHAI` for chains that haven't activated Cancun.
    pub spec_id: Option<SpecId>,
}

/// A log emitted during simulation.
#[derive(Debug, Clone)]
pub struct SimLog {
    pub address: [u8; 20],
    pub topics: Vec<[u8; 32]>,
    pub data: Vec<u8>,
}

/// Result of an EVM transaction simulation.
#[derive(Debug, Clone)]
pub struct SimResult {
    /// Whether the transaction executed successfully.
    pub success: bool,
    /// Gas consumed by execution.
    pub gas_used: u64,
    /// Return data (ABI-encoded function return or revert reason).
    pub output: Vec<u8>,
    /// Logs emitted during execution.
    pub logs: Vec<SimLog>,
    /// Decoded revert reason, if the transaction reverted.
    pub revert_reason: Option<String>,
}

/// Simulate a single EVM transaction against forked chain state.
///
/// Forks the target chain at the specified block, executes the transaction
/// locally via REVM, and returns the result **without** broadcasting.
///
/// Use this before calling NEAR Chain Signatures to avoid wasting MPC signing
/// gas on transactions that would revert.
///
/// **Note:** Makes blocking HTTP calls. Wrap with `tokio::task::spawn_blocking`
/// if calling from an async context.
pub fn simulate(
    tx: &EVMTransaction,
    sender: [u8; 20],
    config: &SimConfig,
) -> Result<SimResult, SimError> {
    let mut tx_env = to_tx_env(tx, sender)?;
    // Simulation mode: zero gas price bypasses sender balance check
    // (same behavior as eth_call)
    tx_env.gas_price = U256::ZERO;
    tx_env.gas_priority_fee = None;

    let block_tag = config.block.to_tag();
    let (mut db, block_env) =
        rpc::build_fork_db(&config.rpc_url, &block_tag).map_err(SimError::Rpc)?;
    let spec = config.spec_id.unwrap_or(SpecId::CANCUN);

    let result_and_state = {
        let mut evm = Evm::builder()
            .with_db(&mut db)
            .with_spec_id(spec)
            .modify_cfg_env(|cfg| {
                cfg.chain_id = config.chain_id;
            })
            .modify_block_env(|blk| {
                blk.number = U256::from(block_env.number);
                blk.timestamp = U256::from(block_env.timestamp);
                blk.basefee = U256::ZERO; // simulation: skip gas vs basefee check
                blk.coinbase = block_env.coinbase;
                blk.gas_limit = U256::from(block_env.gas_limit);
                blk.difficulty = block_env.difficulty;
            })
            .with_tx_env(tx_env)
            .build();

        evm.transact().map_err(|e| SimError::Evm(format!("{e}")))?
    };

    parse_result(result_and_state.result)
}

/// Simulate multiple transactions sequentially against the same fork.
/// State changes carry over between transactions (like a real block).
pub fn simulate_many(
    txs: &[(EVMTransaction, [u8; 20])],
    config: &SimConfig,
) -> Result<Vec<SimResult>, SimError> {
    let block_tag = config.block.to_tag();
    let (mut db, block_env) =
        rpc::build_fork_db(&config.rpc_url, &block_tag).map_err(SimError::Rpc)?;
    let spec = config.spec_id.unwrap_or(SpecId::CANCUN);
    let mut results = Vec::with_capacity(txs.len());

    for (tx, sender) in txs {
        let mut tx_env = to_tx_env(tx, *sender)?;
        tx_env.gas_price = U256::ZERO;
        tx_env.gas_priority_fee = None;

        let exec_result = {
            let mut evm = Evm::builder()
                .with_db(&mut db)
                .with_spec_id(spec)
                .modify_cfg_env(|cfg| {
                    cfg.chain_id = config.chain_id;
                })
                .modify_block_env(|blk| {
                    blk.number = U256::from(block_env.number);
                    blk.timestamp = U256::from(block_env.timestamp);
                    blk.basefee = U256::ZERO;
                    blk.coinbase = block_env.coinbase;
                    blk.gas_limit = U256::from(block_env.gas_limit);
                    blk.difficulty = block_env.difficulty;
                })
                .with_tx_env(tx_env)
                .build();

            evm.transact_commit()
                .map_err(|e| SimError::Evm(format!("{e}")))?
        };

        results.push(parse_result(exec_result)?);
    }

    Ok(results)
}

fn parse_result(exec_result: ExecutionResult) -> Result<SimResult, SimError> {
    let (success, gas_used, output_bytes, logs) = match &exec_result {
        ExecutionResult::Success {
            gas_used,
            logs,
            output,
            ..
        } => {
            let out = match output {
                Output::Call(b) => b.to_vec(),
                Output::Create(b, _) => b.to_vec(),
            };
            (true, *gas_used, out, logs.clone())
        }
        ExecutionResult::Revert { gas_used, output } => {
            (false, *gas_used, output.to_vec(), vec![])
        }
        ExecutionResult::Halt { gas_used, .. } => (false, *gas_used, vec![], vec![]),
    };

    let revert_reason = if !success {
        decode_revert(&output_bytes)
    } else {
        None
    };

    let sim_logs = logs
        .iter()
        .map(|log| SimLog {
            address: log.address.0 .0,
            topics: log.topics().iter().map(|t| t.0).collect(),
            data: log.data.data.to_vec(),
        })
        .collect();

    Ok(SimResult {
        success,
        gas_used,
        output: output_bytes,
        logs: sim_logs,
        revert_reason,
    })
}

fn decode_revert(data: &[u8]) -> Option<String> {
    if data.len() < 4 {
        return if data.is_empty() {
            Some("reverted without reason".into())
        } else {
            Some(format!("reverted: 0x{}", hex::encode(data)))
        };
    }

    let selector = &data[..4];

    // Error(string)
    if selector == [0x08, 0xc3, 0x79, 0xa0] && data.len() >= 68 {
        let offset = abi_u64(&data[4..36]) as usize;
        if 4 + offset + 32 <= data.len() {
            let len = abi_u64(&data[4 + offset..4 + offset + 32]) as usize;
            if 4 + offset + 32 + len <= data.len() {
                let msg = &data[4 + offset + 32..4 + offset + 32 + len];
                return Some(String::from_utf8_lossy(msg).to_string());
            }
        }
    }

    // Panic(uint256)
    if selector == [0x4e, 0x48, 0x7b, 0x71] && data.len() >= 36 {
        let code = abi_u64(&data[4..36]);
        let reason = match code {
            0x01 => "assert failed",
            0x11 => "arithmetic overflow/underflow",
            0x12 => "division by zero",
            0x32 => "array index out of bounds",
            0x41 => "out of memory",
            _ => "unknown panic",
        };
        return Some(format!("Panic({code:#x}): {reason}"));
    }

    Some(format!("custom error: 0x{}", hex::encode(data)))
}

fn abi_u64(data: &[u8]) -> u64 {
    if data.len() < 32 {
        return 0;
    }
    let bytes: [u8; 8] = data[24..32].try_into().unwrap_or_default();
    u64::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_error_string() {
        let mut data = vec![0x08, 0xc3, 0x79, 0xa0];
        data.extend_from_slice(&[0u8; 31]);
        data.push(0x20);
        data.extend_from_slice(&[0u8; 31]);
        data.push(20);
        data.extend_from_slice(b"Insufficient balance");
        data.extend_from_slice(&[0u8; 12]);

        assert_eq!(
            decode_revert(&data),
            Some("Insufficient balance".into())
        );
    }

    #[test]
    fn decode_panic_overflow() {
        let mut data = vec![0x4e, 0x48, 0x7b, 0x71];
        data.extend_from_slice(&[0u8; 31]);
        data.push(0x11);

        assert!(decode_revert(&data).unwrap().contains("arithmetic overflow"));
    }

    #[test]
    fn decode_empty_revert() {
        assert_eq!(
            decode_revert(&[]),
            Some("reverted without reason".into())
        );
    }
}
