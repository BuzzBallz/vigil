//! The cluster behind a small trait, so the whole pipeline runs without a
//! network: [`crate::rpc::JsonRpcCluster`] speaks JSON-RPC to a real
//! endpoint; the tests implement the same trait over LiteSVM.

use solana_account::Account;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_transaction::versioned::VersionedTransaction;

use crate::error::CliResult;

/// What a simulation returned.
#[derive(Clone, Debug, Default)]
pub struct Simulation {
    /// `None` on success; the transaction error as text otherwise.
    pub error: Option<String>,
    /// The custom error code and instruction index, when the failure was
    /// `InstructionError(index, Custom(code))`.
    pub custom_error: Option<(u8, u32)>,
    pub logs: Vec<String>,
    pub units_consumed: Option<u64>,
    /// `(program id, data)` of the transaction's return data, if any.
    pub return_data: Option<(Pubkey, Vec<u8>)>,
    /// The state of each requested account after the simulated transaction.
    pub post_accounts: Vec<(Pubkey, Option<Account>)>,
    pub slot: u64,
}

/// What a confirmed transaction left.
#[derive(Clone, Debug, Default)]
pub struct Confirmation {
    pub signature: String,
    pub slot: u64,
    pub units_consumed: Option<u64>,
    pub fee_lamports: Option<u64>,
    pub logs: Vec<String>,
    /// `None` when the transaction succeeded.
    pub error: Option<String>,
}

/// The minimum a cluster must answer.
pub trait Cluster {
    /// Genesis hash, base58.
    fn genesis_hash(&mut self) -> CliResult<String>;
    /// Current slot.
    fn slot(&mut self) -> CliResult<u64>;
    /// The accounts at `keys`, in order (`None` for an absent account).
    fn get_accounts(&mut self, keys: &[Pubkey]) -> CliResult<Vec<Option<Account>>>;
    /// A blockhash to build a transaction with.
    fn latest_blockhash(&mut self) -> CliResult<Hash>;
    /// Rent-exempt minimum of `data_len` bytes, as the cluster computes it.
    fn minimum_balance(&mut self, data_len: usize) -> CliResult<u64>;
    /// Simulate an **unsigned** transaction, legacy or v0 (signatures are
    /// not verified), returning the state of `watch` afterwards.
    fn simulate(&mut self, tx: &VersionedTransaction, watch: &[Pubkey]) -> CliResult<Simulation>;
    /// Send a signed transaction, legacy or v0, and wait for its confirmation.
    fn send_and_confirm(&mut self, tx: &VersionedTransaction) -> CliResult<Confirmation>;

    /// One account.
    fn get_account(&mut self, key: &Pubkey) -> CliResult<Option<Account>> {
        Ok(self
            .get_accounts(std::slice::from_ref(key))?
            .pop()
            .flatten())
    }
}
