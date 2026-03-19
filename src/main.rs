//! CLI for near-evm-sim: preflight check for NEAR Chain Signatures.

use clap::{Parser, Subcommand};
use near_evm_sim::{simulate, BlockSpec, SimConfig};
use omni_transaction::evm::EVMTransaction;

#[derive(Parser)]
#[command(name = "near-evm-sim", version, about = "EVM transaction preflight check for NEAR Chain Signatures")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Simulate an EVM transaction against forked chain state.
    Check {
        /// RPC endpoint URL
        #[arg(long, env = "ETH_RPC_URL")]
        rpc: String,

        /// Chain ID (1=Ethereum, 42161=Arbitrum, 8453=Base, 5000=Mantle)
        #[arg(long, default_value = "1")]
        chain_id: u64,

        /// Sender address (hex, 0x-prefixed)
        #[arg(long)]
        sender: String,

        /// Target address (hex, 0x-prefixed). Omit for contract creation.
        #[arg(long)]
        to: Option<String>,

        /// Calldata (hex, 0x-prefixed)
        #[arg(long, default_value = "0x")]
        data: String,

        /// Value in wei
        #[arg(long, default_value = "0")]
        value: u128,

        /// Gas limit
        #[arg(long, default_value = "100000")]
        gas_limit: u128,

        /// Block number (default: latest)
        #[arg(long)]
        block: Option<u64>,

        /// Nonce
        #[arg(long, default_value = "0")]
        nonce: u64,
    },
}

fn main() -> eyre::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Check {
            rpc,
            chain_id,
            sender,
            to,
            data,
            value,
            gas_limit,
            block,
            nonce,
        } => {
            let sender_bytes = parse_address(&sender)?;
            let to_bytes = to.as_deref().map(parse_address).transpose()?;
            let input = parse_hex(&data)?;

            let config = SimConfig {
                rpc_url: rpc,
                chain_id,
                block: block.map(BlockSpec::Number).unwrap_or(BlockSpec::Latest),
                spec_id: None, // default CANCUN
            };

            let tx = EVMTransaction {
                chain_id,
                nonce,
                to: to_bytes,
                value,
                input,
                gas_limit,
                max_fee_per_gas: 0, // zeroed in simulation anyway
                max_priority_fee_per_gas: 0,
                access_list: vec![],
            };

            let result = simulate(&tx, sender_bytes, &config)?;

            if result.success {
                println!("STATUS:  SUCCESS");
                println!("GAS:     {}", result.gas_used);
                println!("LOGS:    {}", result.logs.len());
                if !result.output.is_empty() {
                    println!("OUTPUT:  0x{}", hex::encode(&result.output));
                }
                println!("\nVERDICT: SIGN — safe to request MPC signature");
            } else {
                println!("STATUS:  REVERT");
                println!("GAS:     {}", result.gas_used);
                if let Some(reason) = &result.revert_reason {
                    println!("REASON:  {reason}");
                }
                println!("\nVERDICT: SKIP — do NOT sign");
                std::process::exit(1);
            }
        }
    }

    Ok(())
}

fn parse_address(hex_str: &str) -> eyre::Result<[u8; 20]> {
    let hex_str = hex_str.trim_start_matches("0x");
    if hex_str.len() != 40 {
        eyre::bail!("invalid address: expected 40 hex chars, got {}", hex_str.len());
    }
    let bytes = hex::decode(hex_str)
        .map_err(|e| eyre::eyre!("invalid address hex: {e}"))?;
    let mut arr = [0u8; 20];
    arr.copy_from_slice(&bytes);
    Ok(arr)
}

fn parse_hex(hex_str: &str) -> eyre::Result<Vec<u8>> {
    let hex_str = hex_str.trim_start_matches("0x");
    if hex_str.is_empty() {
        return Ok(vec![]);
    }
    hex::decode(hex_str).map_err(|e| eyre::eyre!("invalid hex: {e}"))
}
