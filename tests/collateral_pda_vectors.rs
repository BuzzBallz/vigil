//! Frozen vectors for the seeds the collateral side introduced on
//! 2026-12-02: `["asset", pool, mint]`, `["calendar", pool]`,
//! `["escrow", margin_account, mint]`, `["allowed", pool, owner]`.
//!
//! Like `pda_vectors.rs`, the program id is a literal (the spike's id on
//! 2026-12-02), so the vectors move only when a seed or a derivation does.
//! The expected addresses were computed once with these seeds and are now
//! part of the interface (`docs/contracts/program-interface.md`).

use solana_pubkey::{pubkey, Pubkey};
use vigil::constants::{
    ALLOWED_SEED, ASSET_SEED, CALENDAR_SEED, ESCROW_SEED, MARGIN_SEED, POOL_SEED,
};

const PROGRAM: Pubkey = pubkey!("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY");
const USDC: Pubkey = pubkey!("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
const SPYX: Pubkey = pubkey!("XsoCS1TfEyfFhfvj8EtZ528L3CaKBDBRqRapnBbDF2W");
const JITOSOL: Pubkey = pubkey!("J1toso1uCk3RLmjorhTtrVwY9HJ7X8V9yYac6Y7kGCPn");
const OWNER: Pubkey = Pubkey::new_from_array([2; 32]);

fn pda(seeds: &[&[u8]]) -> (Pubkey, u8) {
    Pubkey::find_program_address(seeds, &PROGRAM)
}

#[test]
fn seed_literals_are_frozen() {
    assert_eq!(ASSET_SEED, b"asset");
    assert_eq!(CALENDAR_SEED, b"calendar");
    assert_eq!(ESCROW_SEED, b"escrow");
    assert_eq!(ALLOWED_SEED, b"allowed");
}

#[test]
fn collateral_pdas_are_frozen() {
    let (pool, _) = pda(&[POOL_SEED, USDC.as_ref()]);
    let (margin, _) = pda(&[MARGIN_SEED, pool.as_ref(), OWNER.as_ref()]);
    let derived = [
        (
            "asset SPYx",
            pda(&[ASSET_SEED, pool.as_ref(), SPYX.as_ref()]),
        ),
        (
            "asset JitoSOL",
            pda(&[ASSET_SEED, pool.as_ref(), JITOSOL.as_ref()]),
        ),
        ("calendar", pda(&[CALENDAR_SEED, pool.as_ref()])),
        (
            "escrow SPYx",
            pda(&[ESCROW_SEED, margin.as_ref(), SPYX.as_ref()]),
        ),
        (
            "escrow JitoSOL",
            pda(&[ESCROW_SEED, margin.as_ref(), JITOSOL.as_ref()]),
        ),
        (
            "allowed",
            pda(&[ALLOWED_SEED, pool.as_ref(), OWNER.as_ref()]),
        ),
    ];
    for (name, (address, bump)) in &derived {
        println!("PDA | {name} | {address} | bump {bump}");
    }
    let expected: [(&str, &str, u8); 6] = EXPECTED;
    for ((name, (address, bump)), (exp_name, exp_address, exp_bump)) in derived.iter().zip(expected)
    {
        assert_eq!(*name, exp_name);
        assert_eq!(address.to_string(), exp_address, "{name}");
        assert_eq!(*bump, exp_bump, "{name}");
    }
}

/// Pool of mainnet USDC under the spike's program id; owner `[2; 32]`.
const EXPECTED: [(&str, &str, u8); 6] = [
    (
        "asset SPYx",
        "DMBUk2Fci1onEUPfuCvejMKMbQQiLeeghRChrEwTCWno",
        255,
    ),
    (
        "asset JitoSOL",
        "4HiKdCJc6miKv7dsaYwNdTBfncFSJYoHioKkVQLbNemx",
        252,
    ),
    (
        "calendar",
        "4MznYgGcjTrLCy1NCwUw9x4wNdeoaUMXneJ4YU4gyeoB",
        249,
    ),
    (
        "escrow SPYx",
        "6qDypMhsuPbrv4pPsAKWkxef7miHiGrfK1cm49ozVbkX",
        253,
    ),
    (
        "escrow JitoSOL",
        "2jxWiAv2QrYsqygGeZceRwXh1cYgjeMLD8KPht9y4EtZ",
        254,
    ),
    (
        "allowed",
        "BXzoFUwjiuRu57Q1GEsV2tTPAFvQrrgBszcMiy4ZLqtb",
        255,
    ),
];

/// The seed the hedging slice introduced (2026-12-02):
/// `["hedge_phusd", margin_account]`, frozen the same way.
#[test]
fn the_hedge_phusd_seed_is_frozen() {
    assert_eq!(vigil::constants::HEDGE_PHUSD_SEED, b"hedge_phusd");
    let (pool, _) = pda(&[POOL_SEED, USDC.as_ref()]);
    let (margin, _) = pda(&[MARGIN_SEED, pool.as_ref(), OWNER.as_ref()]);
    let (address, bump) = pda(&[vigil::constants::HEDGE_PHUSD_SEED, margin.as_ref()]);
    println!("PDA | hedge_phusd | {address} | bump {bump}");
    assert_eq!(
        (address.to_string().as_str(), bump),
        (HEDGE_PHUSD_EXPECTED, HEDGE_PHUSD_BUMP)
    );
}

/// Pool of mainnet USDC under the spike's program id; owner `[2; 32]`.
const HEDGE_PHUSD_EXPECTED: &str = "BtcRRNpx3iy8jUgA6bCW53RBHUS29FFf2hT7ooqXtu96";
const HEDGE_PHUSD_BUMP: u8 = 255;
