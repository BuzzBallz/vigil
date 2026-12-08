//! The effective ScaledUiAmount multiplier read from real mainnet mint bytes
//! (`tests/fixtures/mints`, fetched read-only at slots 476,500,173 to
//! 476,500,192 on 2026-12-02 around 08:25 UTC), against the values of
//! our earlier read-only mainnet read of the collateral tokens (slot 476,303,396,
//! 2026-12-01 20:40 UTC).
//!
//! The fixed-point value is `floor(m * 10^12)` of the f64 stored on chain;
//! the expected integers below are that floor computed exactly (Python
//! `fractions.Fraction`) from the same bits.

use vigil::constants::MULTIPLIER_SCALE;
use vigil::sessions::{days_from_civil, SECONDS_PER_DAY};
use vigil::token_ext::{effective_multiplier, parse_mint, ScaledUiAmount};
use vigil_tests::mints::{load_mint, TOKEN_2022_PROGRAM_ID};

/// When `collateral-tokens.md` read the mints: 2026-12-01 20:40 UTC.
fn md_read_time() -> i64 {
    days_from_civil(2026, 12, 1) * SECONDS_PER_DAY + 20 * 3_600 + 40 * 60
}

/// When the fixtures were fetched: 2026-12-02 08:25 UTC.
fn fetch_time() -> i64 {
    days_from_civil(2026, 12, 2) * SECONDS_PER_DAY + 8 * 3_600 + 25 * 60
}

struct Expected {
    name: &'static str,
    decimals: u8,
    token_2022: bool,
    /// (multiplier bits, new multiplier timestamp, new multiplier bits), or None.
    scaled: Option<(u64, i64, u64)>,
    /// Effective multiplier as `collateral-tokens.md` gives it, when it is still recoverable.
    md_effective: Option<f64>,
    /// `floor(m * 10^12)` at the md's read time and at the fetch time.
    fixed_at_md: u64,
    fixed_at_fetch: u64,
}

fn expected() -> Vec<Expected> {
    vec![
        Expected {
            name: "SPYx",
            decimals: 8,
            token_2022: true,
            // Staged on a Saturday: 2026-10-31 13:45 UTC.
            scaled: Some((0x3ff0177a99e573a4, 1_793_454_300, 0x3ff01e9d30990c8a)),
            md_effective: Some(1.007_474_1),
            fixed_at_md: 1_007_474_126_658,
            fixed_at_fetch: 1_007_474_126_658,
        },
        Expected {
            name: "QQQx",
            decimals: 8,
            token_2022: true,
            scaled: Some((0x3ff00b296693fd29, 1_789_858_800, 0x3ff00e27f54f30ca)),
            md_effective: Some(1.003_456_1),
            fixed_at_md: 1_003_456_075_896,
            fixed_at_fetch: 1_003_456_075_896,
        },
        Expected {
            name: "NVDAx",
            decimals: 8,
            token_2022: true,
            // A new multiplier was staged after the md's read, effective
            // 2026-12-02 01:30 UTC: the md's value is now the stored
            // `multiplier`, the one in force before that instant.
            scaled: Some((0x3ff006f7d589fea9, 1_796_175_000, 0x3ff00b8d155d749e)),
            md_effective: Some(1.001_701_2),
            fixed_at_md: 1_001_701_196_801,
            fixed_at_fetch: 1_002_820_094_544,
        },
        Expected {
            name: "TSLAx",
            decimals: 8,
            token_2022: true,
            scaled: Some((0x3ff0000000000000, 0, 0x3ff0000000000000)),
            md_effective: Some(1.0),
            fixed_at_md: MULTIPLIER_SCALE,
            fixed_at_fetch: MULTIPLIER_SCALE,
        },
        Expected {
            name: "NVDAon",
            decimals: 9,
            token_2022: true,
            // Both fields rewritten after the md's read (activation
            // 2026-12-02 01:04 UTC): the md's 1.0017152 is not in these bytes.
            scaled: Some((0x3ff00b9acc4eed02, 1_796_173_444, 0x3ff00b9acc4eed02)),
            md_effective: None,
            fixed_at_md: 1_002_833_173_827,
            fixed_at_fetch: 1_002_833_173_827,
        },
        Expected {
            name: "NVDA_BP",
            decimals: 6,
            token_2022: true,
            // The md gave 1; Backpack rewrote both fields since (timestamp 0).
            scaled: Some((0x3ff00493422dce16, 0, 0x3ff00493422dce16)),
            md_effective: None,
            fixed_at_md: 1_001_116_999_160,
            fixed_at_fetch: 1_001_116_999_160,
        },
        Expected {
            name: "JitoSOL",
            decimals: 9,
            token_2022: false,
            // Legacy SPL Token: no extension, multiplier 1.
            scaled: None,
            md_effective: Some(1.0),
            fixed_at_md: MULTIPLIER_SCALE,
            fixed_at_fetch: MULTIPLIER_SCALE,
        },
    ]
}

#[test]
fn effective_multipliers_of_real_mints() {
    for e in expected() {
        let mint = load_mint(e.name);
        assert_eq!(
            mint.owner == TOKEN_2022_PROGRAM_ID,
            e.token_2022,
            "{}",
            e.name
        );
        let info = parse_mint(&mint.data, e.token_2022)
            .unwrap_or_else(|error| panic!("{}: {error:?}", e.name));
        assert_eq!(info.decimals, e.decimals, "{}", e.name);
        assert_eq!(
            info.transfer_hook_program, None,
            "{}: no hook today",
            e.name
        );
        assert!(!info.paused, "{}: not paused today", e.name);
        assert_eq!(
            info.scaled_ui_amount,
            e.scaled.map(|(m, ts, n)| ScaledUiAmount {
                multiplier_bits: m,
                new_multiplier_effective_timestamp: ts,
                new_multiplier_bits: n,
            }),
            "{}",
            e.name
        );
        let at_md = effective_multiplier(info.scaled_ui_amount.as_ref(), md_read_time());
        let at_fetch = effective_multiplier(info.scaled_ui_amount.as_ref(), fetch_time());
        assert_eq!(
            at_md,
            Some(e.fixed_at_md),
            "{} at the md's read time",
            e.name
        );
        assert_eq!(
            at_fetch,
            Some(e.fixed_at_fetch),
            "{} at the fetch time",
            e.name
        );
        if let Some(md) = e.md_effective {
            let got = e.fixed_at_md as f64 / MULTIPLIER_SCALE as f64;
            // The md gives 7 decimals.
            assert!(
                (got - md).abs() < 6e-8,
                "{}: {got} against the md's {md}",
                e.name
            );
        }
        // Rounding is toward zero: never above the f64 on chain.
        if let Some((m, ts, n)) = e.scaled {
            let bits = if fetch_time() >= ts { n } else { m };
            assert!(
                e.fixed_at_fetch as f64 <= f64::from_bits(bits) * 1e12,
                "{}",
                e.name
            );
        }
        println!(
            "SCALED_UI | {} | slot {} | decimals {} | effective at md {} | at fetch {}",
            e.name, mint.slot, e.decimals, e.fixed_at_md, e.fixed_at_fetch
        );
    }
}

#[test]
fn the_staged_nvdax_multiplier_switches_at_its_timestamp() {
    let mint = load_mint("NVDAx");
    let info = parse_mint(&mint.data, true).expect("NVDAx");
    let scaled = info.scaled_ui_amount.expect("scaled");
    let ts = scaled.new_multiplier_effective_timestamp;
    assert_eq!(
        effective_multiplier(Some(&scaled), ts - 1),
        Some(1_001_701_196_801)
    );
    assert_eq!(
        effective_multiplier(Some(&scaled), ts),
        Some(1_002_820_094_544)
    );
    // A reader of the stored `multiplier` field alone would undervalue NVDAx
    // by 11.2 bps after the activation.
    let gap_bps = (1_002_820_094_544u64 - 1_001_701_196_801) as f64 / 1e8;
    assert!((gap_bps - 11.19).abs() < 0.01, "{gap_bps}");
}
