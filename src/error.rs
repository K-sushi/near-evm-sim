/// Errors that can occur during EVM simulation.
#[derive(Debug, thiserror::Error)]
pub enum SimError {
    #[error("RPC error: {0}")]
    Rpc(String),

    #[error("EVM execution error: {0}")]
    Evm(String),

    #[error("gas_limit {0} overflows u64")]
    GasLimitOverflow(u128),

    #[error("block not found: {0}")]
    BlockNotFound(String),

    #[error("hex decode error: {0}")]
    HexDecode(String),

    #[error("malformed RPC response: {0}")]
    MalformedResponse(String),
}
