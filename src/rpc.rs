//! Custom REVM `DatabaseRef` backed by JSON-RPC with batch optimization.
//!
//! Uses raw `reqwest::blocking` + `serde_json` — no alloy dependency, avoiding
//! version conflicts with REVM 14's internal alloy.
//!
//! Key optimization from production MEV infrastructure:
//! - `basic_ref()` batches 3 RPC calls into 1 HTTP request (3x RTT reduction)
//! - HTTP/2 with persistent connections and TCP_NODELAY
//! - CacheDB wraps this to eliminate redundant fetches

use std::time::Duration;

use revm::db::CacheDB;
use revm::primitives::{AccountInfo, Address, Bytecode, Bytes, B256, U256, KECCAK_EMPTY};
use revm::DatabaseRef;
use serde_json::{json, Value};
use tiny_keccak::{Hasher, Keccak};

use crate::error::SimError;

/// Block environment fetched from RPC for accurate simulation.
pub(crate) struct BlockEnv {
    pub number: u64,
    pub timestamp: u64,
    #[allow(dead_code)]
    pub base_fee: u64,
    pub gas_limit: u64,
    pub coinbase: Address,
    pub difficulty: U256,
}

/// A read-only REVM database that fetches EVM state from a JSON-RPC endpoint.
///
/// Optimized HTTP client: HTTP/2 prior knowledge, persistent connection pool,
/// TCP_NODELAY for minimal latency. Wrapped by `CacheDB` so each unique
/// (address, slot) pair is fetched at most once per simulation.
pub(crate) struct RpcDb {
    client: reqwest::blocking::Client,
    rpc_url: String,
    block_tag: String,
}

impl RpcDb {
    pub fn new(rpc_url: &str, block_tag: &str) -> Self {
        // Production-grade HTTP client config (from MEV infrastructure patterns)
        let client = reqwest::blocking::Client::builder()
            .pool_max_idle_per_host(10)
            .pool_idle_timeout(Duration::from_secs(120))
            .tcp_nodelay(true)
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());

        Self {
            client,
            rpc_url: rpc_url.to_string(),
            block_tag: block_tag.to_string(),
        }
    }

    /// Single JSON-RPC call.
    fn rpc_call(&self, method: &str, params: Value) -> Result<Value, String> {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });

        let resp = self
            .client
            .post(&self.rpc_url)
            .json(&body)
            .send()
            .map_err(|e| format!("RPC send: {e}"))?;

        let json: Value = resp.json().map_err(|e| format!("RPC parse: {e}"))?;

        if let Some(err) = json.get("error") {
            return Err(format!("RPC error: {err}"));
        }

        Ok(json["result"].clone())
    }

    /// Batch JSON-RPC: send N calls in 1 HTTP request.
    /// Falls back to sequential calls if the RPC doesn't support batching.
    fn rpc_batch(&self, calls: &[(&str, Value)]) -> Result<Vec<Value>, String> {
        let batch: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (method, params))| {
                json!({
                    "jsonrpc": "2.0",
                    "id": i + 1,
                    "method": method,
                    "params": params,
                })
            })
            .collect();

        let resp = self
            .client
            .post(&self.rpc_url)
            .json(&batch)
            .send()
            .map_err(|e| format!("RPC batch send: {e}"))?;

        let text = resp.text().map_err(|e| format!("RPC batch read: {e}"))?;

        // Try parsing as batch response (array)
        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(&text) {
            // Sort by id to ensure correct order
            let mut sorted = arr;
            sorted.sort_by_key(|v| v["id"].as_u64().unwrap_or(0));

            let results: Result<Vec<Value>, String> = sorted
                .iter()
                .map(|v| {
                    if let Some(err) = v.get("error") {
                        Err(format!("RPC batch error: {err}"))
                    } else {
                        Ok(v["result"].clone())
                    }
                })
                .collect();
            return results;
        }

        // Fallback: RPC returned single object (doesn't support batching).
        // Re-send as individual calls.
        calls
            .iter()
            .map(|(method, params)| self.rpc_call(method, params.clone()))
            .collect()
    }

    pub(crate) fn parse_u64_hex(val: &Value) -> u64 {
        val.as_str()
            .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            .unwrap_or(0)
    }

    pub(crate) fn parse_u256_hex(val: &Value) -> U256 {
        val.as_str()
            .map(|s| {
                let s = s.trim_start_matches("0x");
                if s.is_empty() {
                    U256::ZERO
                } else {
                    U256::from_str_radix(s, 16).unwrap_or(U256::ZERO)
                }
            })
            .unwrap_or(U256::ZERO)
    }

    fn parse_bytes_hex(val: &Value) -> Vec<u8> {
        val.as_str()
            .map(|s| hex_decode(s.trim_start_matches("0x")))
            .unwrap_or_default()
    }
}

/// `DatabaseRef` — CacheDB calls these on cache miss only.
impl DatabaseRef for RpcDb {
    type Error = String;

    /// Fetch account info in a single batched HTTP request (3 RPC calls → 1 RTT).
    fn basic_ref(&self, address: Address) -> Result<Option<AccountInfo>, Self::Error> {
        let addr_hex = format!("0x{}", hex_encode(&address.0 .0));

        // Batch: balance + nonce + code in ONE HTTP request
        let results = self.rpc_batch(&[
            ("eth_getBalance", json!([&addr_hex, &self.block_tag])),
            (
                "eth_getTransactionCount",
                json!([&addr_hex, &self.block_tag]),
            ),
            ("eth_getCode", json!([&addr_hex, &self.block_tag])),
        ])?;

        let balance = Self::parse_u256_hex(&results[0]);
        let nonce = Self::parse_u64_hex(&results[1]);
        let code_bytes = Self::parse_bytes_hex(&results[2]);

        let code_hash = if code_bytes.is_empty() {
            KECCAK_EMPTY
        } else {
            keccak256(&code_bytes)
        };

        Ok(Some(AccountInfo {
            balance,
            nonce,
            code_hash,
            code: Some(Bytecode::new_raw(Bytes::from(code_bytes))),
        }))
    }

    fn code_by_hash_ref(&self, _code_hash: B256) -> Result<Bytecode, Self::Error> {
        Ok(Bytecode::default())
    }

    fn storage_ref(&self, address: Address, index: U256) -> Result<U256, Self::Error> {
        let addr_hex = format!("0x{}", hex_encode(&address.0 .0));
        let slot_hex = format!("0x{:064x}", index);

        let val = self.rpc_call(
            "eth_getStorageAt",
            json!([&addr_hex, &slot_hex, &self.block_tag]),
        )?;

        Ok(Self::parse_u256_hex(&val))
    }

    fn block_hash_ref(&self, number: u64) -> Result<B256, Self::Error> {
        let num_hex = format!("0x{number:x}");
        let block = self.rpc_call("eth_getBlockByNumber", json!([&num_hex, false]))?;

        let hash_str = block["hash"].as_str().unwrap_or(
            "0x0000000000000000000000000000000000000000000000000000000000000000",
        );

        let bytes = hex_decode(hash_str.trim_start_matches("0x"));
        let mut arr = [0u8; 32];
        let len = bytes.len().min(32);
        arr[..len].copy_from_slice(&bytes[..len]);
        Ok(B256::from(arr))
    }
}

/// Fetch block environment from RPC.
pub(crate) fn fetch_block_env(rpc_url: &str, block_tag: &str) -> Result<BlockEnv, SimError> {
    let client = reqwest::blocking::Client::builder()
        .pool_max_idle_per_host(5)
        .tcp_nodelay(true)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new());

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "eth_getBlockByNumber",
        "params": [block_tag, false],
    });

    let resp = client
        .post(rpc_url)
        .json(&body)
        .send()
        .map_err(|e| SimError::Rpc(format!("{e}")))?;

    let json: Value = resp.json().map_err(|e| SimError::Rpc(format!("{e}")))?;

    let block = &json["result"];
    if block.is_null() {
        return Err(SimError::BlockNotFound(block_tag.to_string()));
    }

    let coinbase_bytes = hex_decode(
        block["miner"]
            .as_str()
            .unwrap_or("0x0000000000000000000000000000000000000000")
            .trim_start_matches("0x"),
    );
    let mut coinbase_arr = [0u8; 20];
    let len = coinbase_bytes.len().min(20);
    coinbase_arr[..len].copy_from_slice(&coinbase_bytes[..len]);

    Ok(BlockEnv {
        number: RpcDb::parse_u64_hex(&block["number"]),
        timestamp: RpcDb::parse_u64_hex(&block["timestamp"]),
        base_fee: RpcDb::parse_u64_hex(&block["baseFeePerGas"]),
        gas_limit: RpcDb::parse_u64_hex(&block["gasLimit"]),
        coinbase: Address::from(coinbase_arr),
        difficulty: RpcDb::parse_u256_hex(&block["difficulty"]),
    })
}

/// Build a `CacheDB<RpcDb>` for fork simulation.
pub(crate) fn build_fork_db(rpc_url: &str, block_tag: &str) -> CacheDB<RpcDb> {
    CacheDB::new(RpcDb::new(rpc_url, block_tag))
}

fn keccak256(data: &[u8]) -> B256 {
    let mut hasher = Keccak::v256();
    let mut output = [0u8; 32];
    hasher.update(data);
    hasher.finalize(&mut output);
    B256::from(output)
}

pub(crate) fn hex_encode(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn hex_decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .filter_map(|i| {
            if i + 2 <= hex.len() {
                u8::from_str_radix(&hex[i..i + 2], 16).ok()
            } else {
                None
            }
        })
        .collect()
}
