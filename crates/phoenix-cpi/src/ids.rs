//! Program ids and global accounts.
//!
//! The top-level constants are the same on mainnet and on the SDK's LiteSVM
//! fixture exchange, because they are program ids or PDAs derived only from
//! program ids. The [`mainnet`] module holds the addresses that exist only on
//! mainnet: keypair-created accounts (perp asset map, withdraw queue) and
//! anything derived from the real mints.

use solana_pubkey::{pubkey, Pubkey};

/// Phoenix "Eternal", the perp exchange program.
pub const PHOENIX_PROGRAM_ID: Pubkey = pubkey!("EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih");
/// Log authority passed as account 1 of every Phoenix instruction.
pub const PHOENIX_LOG_AUTHORITY: Pubkey = pubkey!("GdxfTLSsdSY37G6fZoYtdGDSfgFnbT2EmRpuePZxWShS");
/// Phoenix global configuration account.
pub const PHOENIX_GLOBAL_CONFIG: Pubkey = pubkey!("2zskx2iyCvb6Stg7RBZkt1f6MrF4dpYtMG3yMvKwqtUZ");
/// Global trader index header, PDA `["global_trader_index", 0u16 LE]`.
pub const GLOBAL_TRADER_INDEX_HEADER: Pubkey =
    pubkey!("HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK");
/// Active trader buffer header, PDA `["active_trader_buffer", 0u16 LE]`.
pub const ACTIVE_TRADER_BUFFER_HEADER: Pubkey =
    pubkey!("2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok");

/// Ember, the USDC <-> PhUSD wrapper program.
pub const EMBER_PROGRAM_ID: Pubkey = pubkey!("EMBERpYNE6ehWmXymZZS2skiFmCa9V5dp14e1iduM5qy");
/// Ember state, PDA `[PHOENIX_PROGRAM_ID, "state"]` under Ember.
pub const EMBER_STATE: Pubkey = pubkey!("6ur7v6AXNpnHeEb6xuk7PyezvZ1i5GrgYyWZkNCpzbRz");
/// Ember vault, PDA `[PHOENIX_PROGRAM_ID, "vault"]` under Ember.
pub const EMBER_VAULT: Pubkey = pubkey!("FKcEb4TdPDTRuMnQDpSEPQBcrm15S73xiUD6Qf8ZLUkq");

/// Hawkeye, the read-only view program.
pub const HAWKEYE_PROGRAM_ID: Pubkey = pubkey!("RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj");
/// Flight, the builder-code proxy program (not called by Vigil; listed for the fixtures).
pub const FLIGHT_PROGRAM_ID: Pubkey = pubkey!("F1ightu9cujFYo34k9CabifLrJT8qzfDVM2Q7BqhJn2W");
/// Flicker, the TWAP program (not called by Vigil; listed for the fixtures).
pub const FLICKER_PROGRAM_ID: Pubkey = pubkey!("FLickryJ5sBSyBRj7sSzMnsP93jvPxEqNKjvG49q9CEU");

/// Legacy SPL Token program. PhUSD and USDC are both legacy SPL mints.
pub const SPL_TOKEN_PROGRAM_ID: Pubkey = pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
/// System program.
pub const SYSTEM_PROGRAM_ID: Pubkey = pubkey!("11111111111111111111111111111111");

/// Seed prefix of a trader account PDA.
pub const TRADER_SEED: &[u8] = b"trader";
/// Seed prefix of the Phoenix global vault PDA for a collateral mint.
pub const GLOBAL_VAULT_SEED: &[u8] = b"vault";

/// The Phoenix global vault for a collateral mint: PDA `["vault", mint]`.
pub fn find_global_vault(collateral_mint: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[GLOBAL_VAULT_SEED, collateral_mint.as_ref()],
        &PHOENIX_PROGRAM_ID,
    )
}

/// Addresses that exist only on mainnet-beta.
pub mod mainnet {
    use solana_pubkey::{pubkey, Pubkey};

    /// Circle USDC.
    pub const USDC_MINT: Pubkey = pubkey!("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
    /// PhUSD, Phoenix's canonical collateral mint (Ember output mint).
    pub const PHUSD_MINT: Pubkey = pubkey!("PhUsd11YkbjSaWjFncfAAmatntsjx3MgDR9B6g1ks3A");
    /// Phoenix global vault for PhUSD, PDA `["vault", PHUSD_MINT]`.
    pub const PHUSD_GLOBAL_VAULT: Pubkey = pubkey!("csZXgw2G58hbiWc9ndxaxrQVYVvqdXgQzYLuznEzHJu");
    /// Perp asset map (keypair account).
    pub const PERP_ASSET_MAP: Pubkey = pubkey!("2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC");
    /// Withdraw queue (keypair account).
    pub const WITHDRAW_QUEUE: Pubkey = pubkey!("3c3NTwpg7yW91FxijkHBXwVH1xUifun3Z8TC5eW5Si3K");
}
