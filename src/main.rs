//! CLI for near-evm-sim: preflight check for NEAR Chain Signatures.
//!
//! ```bash
//! cargo run --features cli -- check \
//!   --rpc https://eth.llamarpc.com \
//!   --chain-id 1 \
//!   --sender 0xABCD...1234 \
//!   --to 0xA0b8...eB48 \
//!   --data 0xa9059cbb... \
//!   --value 0 \
//!   --gas-limit 100000
//! ```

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

        /// Sender address (Chain Signatures derived address), hex with 0x prefix
        #[arg(long)]
        sender: String,

        /// Target contract address, hex with 0x prefix
        #[arg(long)]
        to: String,

        /// Calldata, hex with 0x prefix (empty for plain transfer)
        #[arg(long, default_value = "0x")]
        data: String,

        /// Value in wei
        #[arg(long, default_value = "0")]
        value: u128,

        /// Gas limit
        #[arg(long, default_value = "100000")]
        gas_limit: u128,

        /// Block number to fork from (default: latest)
        #[arg(long)]
        block: Option<u64>,

        /// Nonce (default: 0)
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
            let to_bytes = parse_address(&to)?;
            let input = parse_hex(&data)?;

            let config = SimConfig {
                rpc_url: rpc,
                chain_id,
                block: block.map(BlockSpec::Number).unwrap_or(BlockSpec::Latest),
            };

            let tx = EVMTransaction {
                chain_id,
                nonce,
                to: Some(to_bytes),
                value,
                input,
                gas_limit,
                max_fee_per_gas: 20_000_000_000,
                max_priority_fee_per_gas: 1_000_000_000,
                access_list: vec![],
            };

            let result = simulate(&tx, sender_bytes, &config)?;

            // Structured output
            if result.success {
                println!("STATUS:  SUCCESS");
                println!("GAS:     {}", result.gas_used);
                println!("LOGS:    {}", result.logs.len());
                if !result.output.is_empty() {
                    println!(
                        "OUTPUT:  0x{}",
                        result.output.iter().map(|b| format!("{b:02x}")).collect::<String>()
                    );
                }
                println!("\nVERDICT: SIGN — safe to request Chain Signatures MPC signature");
            } else {
                println!("STATUS:  REVERT");
                println!("GAS:     {}", result.gas_used);
                if let Some(reason) = &result.revert_reason {
                    println!("REASON:  {reason}");
                }
                println!("\nVERDICT: SKIP — do NOT sign, transaction would revert");
                std::process::exit(1);
            }
        }
    }

    Ok(())
}

fn parse_address(hex: &str) -> eyre::Result<[u8; 20]> {
    let hex = hex.trim_start_matches("0x");
    if hex.len() != 40 {
        eyre::bail!("invalid address length: expected 40 hex chars, got {}", hex.len());
    }
    let bytes = parse_hex_raw(hex)?;
    let mut arr = [0u8; 20];
    arr.copy_from_slice(&bytes);
    Ok(arr)
}

fn parse_hex(hex: &str) -> eyre::Result<Vec<u8>> {
    let hex = hex.trim_start_matches("0x");
    if hex.is_empty() {
        return Ok(vec![]);
    }
    parse_hex_raw(hex)
}

fn parse_hex_raw(hex: &str) -> eyre::Result<Vec<u8>> {
    (0..hex.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|e| eyre::eyre!("invalid hex at position {i}: {e}"))
        })
        .collect()
}
