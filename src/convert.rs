use omni_transaction::evm::EVMTransaction;
use revm::primitives::{AccessListItem, Address, Bytes, TxEnv, TxKind, B256, U256};

use crate::SimError;

/// Convert an `omni-transaction` [`EVMTransaction`] into a REVM [`TxEnv`].
///
/// `omni-transaction` uses raw primitives (`[u8; 20]`, `u128`, `Vec<u8>`),
/// so the conversion is a direct field mapping with no encoding overhead.
///
/// # Arguments
/// * `tx` — the unsigned EVM transaction built via `omni-transaction-rs`
/// * `sender` — the Chain Signatures derived address that will sign this TX
pub fn to_tx_env(tx: &EVMTransaction, sender: [u8; 20]) -> Result<TxEnv, SimError> {
    let gas_limit: u64 = tx
        .gas_limit
        .try_into()
        .map_err(|_| SimError::GasLimitOverflow(tx.gas_limit))?;

    let transact_to = match tx.to {
        Some(addr) => TxKind::Call(Address::from(addr)),
        None => TxKind::Create,
    };

    let access_list: Vec<AccessListItem> = tx
        .access_list
        .iter()
        .map(|(addr, keys)| AccessListItem {
            address: Address::from(*addr),
            storage_keys: keys.iter().map(|k| B256::from(*k)).collect(),
        })
        .collect();

    Ok(TxEnv {
        caller: Address::from(sender),
        gas_limit,
        gas_price: U256::from(tx.max_fee_per_gas),
        transact_to,
        value: U256::from(tx.value),
        data: Bytes::from(tx.input.clone()),
        nonce: Some(tx.nonce),
        chain_id: Some(tx.chain_id),
        access_list,
        gas_priority_fee: Some(U256::from(tx.max_priority_fee_per_gas)),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_simple_transfer() {
        let tx = EVMTransaction {
            chain_id: 1,
            nonce: 42,
            to: Some([
                0xd8, 0xdA, 0x6B, 0xF2, 0x69, 0x64, 0xaF, 0x9D, 0x7e, 0xEd, 0x9e, 0x03, 0xE5,
                0x34, 0x15, 0xD3, 0x7a, 0xA9, 0x60, 0x45,
            ]),
            value: 1_000_000_000_000_000_000, // 1 ETH
            input: vec![],
            gas_limit: 21_000,
            max_fee_per_gas: 20_000_000_000,
            max_priority_fee_per_gas: 1_000_000_000,
            access_list: vec![],
        };
        let sender = [0x01; 20];
        let tx_env = to_tx_env(&tx, sender).unwrap();

        assert_eq!(tx_env.caller, Address::from([0x01; 20]));
        assert_eq!(tx_env.gas_limit, 21_000);
        assert_eq!(tx_env.nonce, Some(42));
        assert_eq!(tx_env.chain_id, Some(1));
        assert_eq!(tx_env.value, U256::from(1_000_000_000_000_000_000u128));
    }

    #[test]
    fn convert_contract_creation() {
        let tx = EVMTransaction {
            chain_id: 1,
            nonce: 0,
            to: None,
            value: 0,
            input: vec![0x60, 0x80, 0x60, 0x40],
            gas_limit: 1_000_000,
            max_fee_per_gas: 20_000_000_000,
            max_priority_fee_per_gas: 1_000_000_000,
            access_list: vec![],
        };
        let tx_env = to_tx_env(&tx, [0x02; 20]).unwrap();
        assert_eq!(tx_env.transact_to, TxKind::Create);
    }

    #[test]
    fn gas_limit_overflow_rejected() {
        let tx = EVMTransaction {
            chain_id: 1,
            nonce: 0,
            to: Some([0x01; 20]),
            value: 0,
            input: vec![],
            gas_limit: u128::MAX,
            max_fee_per_gas: 1,
            max_priority_fee_per_gas: 1,
            access_list: vec![],
        };
        assert!(to_tx_env(&tx, [0x01; 20]).is_err());
    }
}
