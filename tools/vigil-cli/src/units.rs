//! Amounts in human units: USDC (6 decimals), tokens (their own decimals),
//! SOL (9 decimals), and the rent of an account.

/// Our first rent rate (3,480 lamports per byte-year × 2 years), used by
/// `docs/g0-predeploy.md` and the decisions of 2 Dec: `(bytes + 128) × 6,960`.
pub const RENT_LAMPORTS_PER_BYTE: u64 = 6_960;
/// The rate mainnet-beta answered on 2026-12-02 (`getMinimumBalanceForRentExemption`:
/// 650,240 for 0 bytes, 27,879,040 for 5,360 bytes, 3,533,592,120 for
/// 695,461 bytes): `(bytes + 128) × 5,080`. Always re-read it (`solana rent`).
pub const MAINNET_RENT_LAMPORTS_PER_BYTE_2026_12_02: u64 = 5_080;
/// Bytes the runtime adds to every account for rent.
pub const ACCOUNT_STORAGE_OVERHEAD: u64 = 128;
/// One USDC in atoms.
pub const USDC: u64 = 1_000_000;

/// Rent-exempt minimum of an account of `data_len` bytes:
/// `(data_len + 128) × 6,960` lamports.
pub const fn rent_exempt_lamports(data_len: u64) -> u64 {
    rent_exempt_lamports_at(data_len, RENT_LAMPORTS_PER_BYTE)
}

/// Rent-exempt minimum at `per_byte` lamports per byte (overhead included).
pub const fn rent_exempt_lamports_at(data_len: u64, per_byte: u64) -> u64 {
    (data_len + ACCOUNT_STORAGE_OVERHEAD) * per_byte
}

/// Parse a decimal amount with at most `decimals` decimals into atoms.
pub fn parse_decimal(text: &str, decimals: u8) -> Result<u64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("empty amount".to_string());
    }
    let (whole, frac) = match text.split_once('.') {
        Some((w, f)) => (w, f),
        None => (text, ""),
    };
    if !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("{text:?} is not a decimal amount"));
    }
    if frac.len() > usize::from(decimals) {
        return Err(format!("{text:?} has more than {decimals} decimals"));
    }
    let scale = 10u128.pow(u32::from(decimals));
    let whole: u128 = if whole.is_empty() {
        0
    } else {
        whole
            .parse()
            .map_err(|_| format!("{text:?} is too large"))?
    };
    let mut frac_atoms: u128 = 0;
    if !frac.is_empty() {
        frac_atoms = frac
            .parse()
            .map_err(|_| format!("{text:?} is not a decimal amount"))?;
        frac_atoms *= 10u128.pow(u32::from(decimals) - frac.len() as u32);
    }
    let atoms = whole
        .checked_mul(scale)
        .and_then(|w| w.checked_add(frac_atoms))
        .ok_or_else(|| format!("{text:?} is too large"))?;
    u64::try_from(atoms).map_err(|_| format!("{text:?} is too large"))
}

/// Parse USDC (6 decimals) into atoms.
pub fn parse_usdc(text: &str) -> Result<u64, String> {
    parse_decimal(text, 6)
}

/// Format atoms with `decimals` decimals, trailing zeros kept.
pub fn format_decimal(atoms: u128, decimals: u8) -> String {
    if decimals == 0 {
        return atoms.to_string();
    }
    let scale = 10u128.pow(u32::from(decimals));
    format!(
        "{}.{:0width$}",
        atoms / scale,
        atoms % scale,
        width = usize::from(decimals)
    )
}

/// Format a signed amount of atoms.
pub fn format_signed(atoms: i128, decimals: u8) -> String {
    let sign = if atoms < 0 { "-" } else { "+" };
    format!("{sign}{}", format_decimal(atoms.unsigned_abs(), decimals))
}

pub fn usdc(atoms: u64) -> String {
    format_decimal(u128::from(atoms), 6)
}

pub fn sol(lamports: u64) -> String {
    format_decimal(u128::from(lamports), 9)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_round_trip() {
        assert_eq!(parse_usdc("1"), Ok(1_000_000));
        assert_eq!(parse_usdc("0.5"), Ok(500_000));
        assert_eq!(parse_usdc("200.000001"), Ok(200_000_001));
        assert_eq!(parse_usdc(".25"), Ok(250_000));
        assert!(parse_usdc("1.0000001").is_err());
        assert!(parse_usdc("-1").is_err());
        assert!(parse_usdc("1e3").is_err());
        assert!(parse_usdc("").is_err());
        assert!(parse_usdc("99999999999999999999").is_err());
        assert_eq!(usdc(200_000_001), "200.000001");
        assert_eq!(sol(4_841_299_440), "4.841299440");
        assert_eq!(format_signed(-1_500_000, 6), "-1.500000");
        assert_eq!(parse_decimal("0.5", 8), Ok(50_000_000));
    }

    #[test]
    fn rent_follows_the_formula() {
        // The 695,416-byte program's ProgramData (45 bytes of metadata).
        assert_eq!(rent_exempt_lamports(695_416 + 45), 4_841_299_440);
        // A Phoenix trader account (5,360 bytes): our first rate, and the
        // rate mainnet answered (`scripts/g0-mainnet/RUNBOOK.md`'s 27,879,040).
        assert_eq!(rent_exempt_lamports(5_360), 38_196_480);
        assert_eq!(
            rent_exempt_lamports_at(5_360, MAINNET_RENT_LAMPORTS_PER_BYTE_2026_12_02),
            27_879_040
        );
        assert_eq!(
            rent_exempt_lamports_at(695_461, MAINNET_RENT_LAMPORTS_PER_BYTE_2026_12_02),
            3_533_592_120
        );
        // An SPL token account.
        assert_eq!(rent_exempt_lamports(165), 2_039_280);
    }
}
