//! Custom REVM `DatabaseRef` backed by JSON-RPC with batch optimization.
//!
//! Uses `reqwest::blocking` + `serde_json` — no alloy dependency, avoiding
//! version conflicts with REVM 14's internal alloy.
//!
//! Key optimizations:
//! - `basic_ref()` batches 3 RPC calls into 1 HTTP request (3x RTT reduction)
//! - HTTP/2 persistent connections with TCP_NODELAY
//! - CacheDB wraps this to eliminate redundant fetches

use std::time::Duration;

use revm::db::CacheDB;
use revm::primitives::{AccountInfo, Address, Bytecode, Bytes, B256, U256, KECCAK_EMPTY};
use revm::DatabaseRef;
use serde_json::{json, Value};
use tiny_keccak::{Hasher, Keccak};


/// Block environment fetched from RPC for accurate simulation.
pub(crate) struct BlockEnv {
    pub number: u64,
    pub timestamp: u64,
    pub gas_limit: u64,
    pub coinbase: Address,
    pub difficulty: U256,
}

/// A read-only REVM database that fetches EVM state from a JSON-RPC endpoint.
///
/// Optimized: HTTP/2, persistent connection pool, TCP_NODELAY.
/// Wrapped by `CacheDB` so each unique (address, slot) is fetched at most once.
pub(crate) struct RpcDb {
    client: reqwest::blocking::Client,
    rpc_url: String,
    block_tag: String,
}

fn build_http_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .pool_max_idle_per_host(10)
        .pool_idle_timeout(Duration::from_secs(120))
        .tcp_nodelay(true)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new())
}

impl RpcDb {
    pub fn new(rpc_url: &str, block_tag: &str) -> Self {
        Self {
            client: build_http_client(),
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
            .map_err(|e| format!("RPC request failed: {}", redact_url(&e.to_string())))?;

        let json: Value = resp
            .json()
            .map_err(|e| format!("RPC response parse failed: {e}"))?;

        if let Some(err) = json.get("error") {
            return Err(format!("RPC error: {err}"));
        }

        Ok(json["result"].clone())
    }

    /// Batch JSON-RPC: N calls in 1 HTTP request.
    /// Falls back to sequential if RPC doesn't support batching.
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
            .map_err(|e| format!("RPC batch failed: {}", redact_url(&e.to_string())))?;

        let text = resp
            .text()
            .map_err(|e| format!("RPC batch read failed: {e}"))?;

        // Try batch response (array)
        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(&text) {
            // Validate response count
            if arr.len() < calls.len() {
                return Err(format!(
                    "batch response count mismatch: expected {}, got {}",
                    calls.len(),
                    arr.len()
                ));
            }

            // X3: Match responses by id (1-indexed), reject malformed/missing ids
            let mut ordered = vec![Value::Null; calls.len()];
            for item in &arr {
                if let Some(id) = item["id"].as_u64() {
                    let idx = id.wrapping_sub(1) as usize;
                    if idx < calls.len() {
                        ordered[idx] = item.clone();
                    }
                }
            }
            if ordered.iter().any(|v| v.is_null()) {
                return Err("batch response has missing or malformed id fields".into());
            }

            return ordered
                .iter()
                .map(|v| {
                    if let Some(err) = v.get("error") {
                        Err(format!("RPC batch item error: {err}"))
                    } else {
                        Ok(v["result"].clone())
                    }
                })
                .collect();
        }

        // Fallback: sequential calls (RPC doesn't support batching)
        calls
            .iter()
            .map(|(method, params)| self.rpc_call(method, params.clone()))
            .collect()
    }

    /// Fetch block env using the same HTTP client (no redundant TCP/TLS handshake).
    pub fn fetch_block_env(&self) -> Result<BlockEnv, String> {
        let block = self.rpc_call("eth_getBlockByNumber", json!([&self.block_tag, false]))?;

        if block.is_null() {
            return Err(format!("block not found: {}", self.block_tag));
        }

        let number = parse_u64_hex_strict(&block["number"], "block.number")?;
        let timestamp = parse_u64_hex_strict(&block["timestamp"], "block.timestamp")?;
        let gas_limit = parse_u64_hex_strict(&block["gasLimit"], "block.gasLimit")?;

        let coinbase_hex = block["miner"]
            .as_str()
            .unwrap_or("0x0000000000000000000000000000000000000000");
        let coinbase_bytes =
            hex::decode(coinbase_hex.trim_start_matches("0x")).unwrap_or_else(|_| vec![0u8; 20]);
        let mut coinbase_arr = [0u8; 20];
        let len = coinbase_bytes.len().min(20);
        coinbase_arr[..len].copy_from_slice(&coinbase_bytes[..len]);

        Ok(BlockEnv {
            number,
            timestamp,
            gas_limit,
            coinbase: Address::from(coinbase_arr),
            difficulty: parse_u256_hex(&block["difficulty"]),
        })
    }
}

/// `DatabaseRef` — CacheDB calls these on cache miss only.
impl DatabaseRef for RpcDb {
    type Error = String;

    /// Fetch account info in a single batched HTTP request (3 calls → 1 RTT).
    fn basic_ref(&self, address: Address) -> Result<Option<AccountInfo>, Self::Error> {
        let addr_hex = format!("0x{}", hex::encode(address.0 .0));

        let results = self.rpc_batch(&[
            ("eth_getBalance", json!([&addr_hex, &self.block_tag])),
            (
                "eth_getTransactionCount",
                json!([&addr_hex, &self.block_tag]),
            ),
            ("eth_getCode", json!([&addr_hex, &self.block_tag])),
        ])?;

        let balance = parse_u256_hex(&results[0]);
        let nonce = parse_u64_hex(&results[1]);
        let code_bytes = parse_bytes_hex(&results[2])?;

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
        // CacheDB populates code via basic_ref; this path is unreachable in normal use.
        Err("code_by_hash_ref: code should have been cached via basic_ref".into())
    }

    fn storage_ref(&self, address: Address, index: U256) -> Result<U256, Self::Error> {
        let addr_hex = format!("0x{}", hex::encode(address.0 .0));
        let slot_hex = format!("0x{:064x}", index);

        let val = self.rpc_call(
            "eth_getStorageAt",
            json!([&addr_hex, &slot_hex, &self.block_tag]),
        )?;

        Ok(parse_u256_hex(&val))
    }

    fn block_hash_ref(&self, number: u64) -> Result<B256, Self::Error> {
        let num_hex = format!("0x{number:x}");
        let block = self.rpc_call("eth_getBlockByNumber", json!([&num_hex, false]))?;

        let hash_hex = block["hash"]
            .as_str()
            .unwrap_or("0x0000000000000000000000000000000000000000000000000000000000000000")
            .trim_start_matches("0x");

        let bytes = hex::decode(hash_hex).unwrap_or_else(|_| vec![0u8; 32]);
        let mut arr = [0u8; 32];
        let len = bytes.len().min(32);
        arr[..len].copy_from_slice(&bytes[..len]);
        Ok(B256::from(arr))
    }
}

/// Build a `CacheDB<RpcDb>` for fork simulation.
/// Returns error if block env cannot be fetched (X1: no panic).
pub(crate) fn build_fork_db(
    rpc_url: &str,
    block_tag: &str,
) -> Result<(CacheDB<RpcDb>, BlockEnv), String> {
    let db = RpcDb::new(rpc_url, block_tag);
    let block_env = db.fetch_block_env()?;
    Ok((CacheDB::new(db), block_env))
}

// --- Parsing helpers ---

fn parse_u64_hex(val: &Value) -> u64 {
    val.as_str()
        .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        .unwrap_or(0)
}

/// Strict parse: returns error instead of silent 0 for critical block fields.
fn parse_u64_hex_strict(val: &Value, field: &str) -> Result<u64, String> {
    let s = val
        .as_str()
        .ok_or_else(|| format!("{field}: expected hex string, got {val}"))?;
    u64::from_str_radix(s.trim_start_matches("0x"), 16)
        .map_err(|e| format!("{field}: invalid hex '{s}': {e}"))
}

fn parse_u256_hex(val: &Value) -> U256 {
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

fn parse_bytes_hex(val: &Value) -> Result<Vec<u8>, String> {
    let s = val.as_str().unwrap_or("0x");
    let s = s.trim_start_matches("0x");
    if s.is_empty() {
        return Ok(vec![]);
    }
    hex::decode(s).map_err(|e| format!("invalid hex in RPC response: {e}"))
}

fn keccak256(data: &[u8]) -> B256 {
    let mut hasher = Keccak::v256();
    let mut output = [0u8; 32];
    hasher.update(data);
    hasher.finalize(&mut output);
    B256::from(output)
}

/// Strip potential API keys from error messages (urls with path/query).
/// X2: no unwrap — all paths are safe even with malformed URLs.
fn redact_url(msg: &str) -> String {
    if let Some(start) = msg.find("http") {
        if let Some(end) = msg[start..].find(|c: char| c.is_whitespace() || c == ')' || c == '\'')
        {
            let url = &msg[start..start + end];
            if let Some(scheme_end) = url.find("://") {
                if let Some(path_start) = url[scheme_end + 3..].find('/') {
                    let host_end = scheme_end + 3 + path_start;
                    let redacted = format!("{}[REDACTED]", &url[..host_end]);
                    return msg.replace(url, &redacted);
                }
            }
        }
    }
    msg.to_string()
}
