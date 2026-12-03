//! Errors of the operator tool. Every refusal is a variant: the pipeline
//! returns it before anything is signed.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CliError {
    /// The configuration is incomplete or invalid; every problem is listed.
    #[error("configuration refused:\n  - {}", .0.join("\n  - "))]
    Config(Vec<String>),

    /// The RPC endpoint is not the configured cluster.
    #[error(
        "wrong cluster: the endpoint's genesis hash is {actual}, expected {expected} ({cluster})"
    )]
    WrongCluster {
        cluster: String,
        expected: String,
        actual: String,
    },

    /// The program at the configured id is not the expected binary (or not a program).
    #[error("program refused: {0}")]
    ProgramMismatch(String),

    /// An amount is above the configured per-command ceiling.
    #[error("refused: {what} is {amount} USDC, above the ceiling of {ceiling} USDC (VIGIL_MAX_USDC_PER_COMMAND)")]
    AboveCeiling {
        what: String,
        amount: String,
        ceiling: String,
    },

    /// The transaction would exceed Solana's packet limit, and no usable
    /// lookup table brings it under: refused before simulating.
    #[error("refused before simulating: the transaction is {size} bytes, above Solana's limit of {limit} bytes ({accounts} accounts); {reason}")]
    TooLarge {
        size: usize,
        limit: usize,
        accounts: usize,
        reason: String,
    },

    /// The simulation failed: nothing may be sent.
    #[error("simulation failed: {error}")]
    SimulationFailed { error: String, logs: Vec<String> },

    /// The keypair file holds another key than the configured signer.
    #[error("keypair refused: the file holds the key of {actual}, but the configured signer (VIGIL_SIGNER_PUBKEY) is {expected}")]
    KeypairMismatch { expected: String, actual: String },

    /// The keypair could not be loaded (the path is never printed).
    #[error("keypair: {0}")]
    Keypair(String),

    /// The RPC failed (the URL is never printed).
    #[error("rpc: {0}")]
    Rpc(String),

    /// An account the command needs is missing or malformed.
    #[error("chain state: {0}")]
    Chain(String),

    /// The command does not apply to what the chain holds, or its arguments are wrong.
    #[error("refused: {0}")]
    Refused(String),

    /// A local input file (risk parameters, calendar) is unusable.
    #[error("input file: {0}")]
    Input(String),

    /// The transaction was sent but its outcome is not a success.
    #[error("send: {0}")]
    Send(String),

    /// The receipt could not be written (its JSON is printed instead).
    #[error("receipt: {0}")]
    Receipt(String),
}

pub type CliResult<T> = Result<T, CliError>;
