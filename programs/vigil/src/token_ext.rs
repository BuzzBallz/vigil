//! Hand parsing of SPL Token and Token-2022 mints and token accounts, and the
//! effective ScaledUiAmount multiplier.
//!
//! Only the fields Vigil needs are read, at fixed offsets pinned by tests on
//! real mainnet bytes (`tests/fixtures/mints`). No token crate is linked into
//! the program for this: `spl-token-2022`'s extension parser would add tens of
//! kilobytes of deploy rent for four fields.
//!
//! Layouts (both programs share the base layouts):
//! - Mint, 82 bytes: mint authority `COption<Pubkey>` (36), supply u64 @36,
//!   decimals u8 @44, is_initialized @45, freeze authority @46..82.
//! - Account, 165 bytes: mint @0, owner @32, amount u64 @64, delegate @72,
//!   state u8 @108 (0 uninitialized, 1 initialized, 2 frozen), ...
//! - Token-2022 with extensions: the base, zero padding to 165 bytes, the
//!   account type at byte 165 (1 = mint, 2 = account), then TLV entries from
//!   166: type u16 LE, length u16 LE, value.

use anchor_lang::prelude::Pubkey;

use crate::constants::MULTIPLIER_SCALE;

pub const MINT_LEN: usize = 82;
pub const TOKEN_ACCOUNT_LEN: usize = 165;
const ACCOUNT_TYPE_OFFSET: usize = 165;
const TLV_START: usize = 166;
const ACCOUNT_TYPE_MINT: u8 = 1;
const ACCOUNT_TYPE_ACCOUNT: u8 = 2;

const EXT_TRANSFER_HOOK: u16 = 14;
const EXT_SCALED_UI_AMOUNT: u16 = 25;
const EXT_PAUSABLE: u16 = 26;

/// Token account `state` byte.
pub const ACCOUNT_STATE_INITIALIZED: u8 = 1;
pub const ACCOUNT_STATE_FROZEN: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenDataError {
    /// Wrong length, uninitialized, wrong account type, or a TLV entry that
    /// runs past the end of the data.
    Malformed,
}

/// `ScaledUiAmountConfig` (Token-2022 extension 25): authority (32),
/// multiplier f64 (8), new multiplier effective timestamp i64 (8), new
/// multiplier f64 (8). The f64 values are kept as their IEEE-754 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScaledUiAmount {
    pub multiplier_bits: u64,
    pub new_multiplier_effective_timestamp: i64,
    pub new_multiplier_bits: u64,
}

/// What Vigil reads from a mint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MintInfo {
    pub decimals: u8,
    /// `TransferHook.program_id`, when set (non-zero).
    pub transfer_hook_program: Option<Pubkey>,
    /// `PausableConfig.paused`.
    pub paused: bool,
    pub scaled_ui_amount: Option<ScaledUiAmount>,
}

/// What Vigil reads from a token account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenAccountInfo {
    pub mint: Pubkey,
    pub owner: Pubkey,
    pub amount: u64,
    pub state: u8,
}

fn read_u64(data: &[u8], offset: usize) -> Result<u64, TokenDataError> {
    let bytes: [u8; 8] = data
        .get(offset..offset + 8)
        .and_then(|s| s.try_into().ok())
        .ok_or(TokenDataError::Malformed)?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_key(data: &[u8], offset: usize) -> Result<Pubkey, TokenDataError> {
    let bytes: [u8; 32] = data
        .get(offset..offset + 32)
        .and_then(|s| s.try_into().ok())
        .ok_or(TokenDataError::Malformed)?;
    Ok(Pubkey::new_from_array(bytes))
}

/// Walk the TLV entries after byte 166, calling `visit(type, value)`.
fn walk_tlv(
    data: &[u8],
    mut visit: impl FnMut(u16, &[u8]) -> Result<(), TokenDataError>,
) -> Result<(), TokenDataError> {
    let mut offset = TLV_START;
    while offset + 4 <= data.len() {
        let kind = u16::from_le_bytes([data[offset], data[offset + 1]]);
        let len = usize::from(u16::from_le_bytes([data[offset + 2], data[offset + 3]]));
        if kind == 0 {
            // Uninitialized: the rest is padding.
            break;
        }
        let start = offset + 4;
        let value = data
            .get(start..start + len)
            .ok_or(TokenDataError::Malformed)?;
        visit(kind, value)?;
        offset = start + len;
    }
    Ok(())
}

/// Parse a mint owned by SPL Token (`token_2022 == false`, exactly 82 bytes)
/// or Token-2022 (82 bytes, or a mint with extensions).
pub fn parse_mint(data: &[u8], token_2022: bool) -> Result<MintInfo, TokenDataError> {
    let has_extensions = data.len() > MINT_LEN;
    if data.len() < MINT_LEN
        || (has_extensions
            && (!token_2022
                || data.len() < TLV_START
                || data[ACCOUNT_TYPE_OFFSET] != ACCOUNT_TYPE_MINT))
    {
        return Err(TokenDataError::Malformed);
    }
    if data[45] != 1 {
        return Err(TokenDataError::Malformed);
    }
    let mut info = MintInfo {
        decimals: data[44],
        transfer_hook_program: None,
        paused: false,
        scaled_ui_amount: None,
    };
    if has_extensions {
        walk_tlv(data, |kind, value| {
            match kind {
                EXT_TRANSFER_HOOK => {
                    let program = read_key(value, 32)?;
                    if program != Pubkey::default() {
                        info.transfer_hook_program = Some(program);
                    }
                }
                EXT_PAUSABLE => {
                    info.paused = *value.get(32).ok_or(TokenDataError::Malformed)? != 0;
                }
                EXT_SCALED_UI_AMOUNT => {
                    info.scaled_ui_amount = Some(ScaledUiAmount {
                        multiplier_bits: read_u64(value, 32)?,
                        new_multiplier_effective_timestamp: read_u64(value, 40)? as i64,
                        new_multiplier_bits: read_u64(value, 48)?,
                    });
                }
                _ => {}
            }
            Ok(())
        })?;
    }
    Ok(info)
}

/// Parse a token account of either program.
pub fn parse_token_account(data: &[u8]) -> Result<TokenAccountInfo, TokenDataError> {
    if data.len() < TOKEN_ACCOUNT_LEN
        || (data.len() > TOKEN_ACCOUNT_LEN && data[ACCOUNT_TYPE_OFFSET] != ACCOUNT_TYPE_ACCOUNT)
    {
        return Err(TokenDataError::Malformed);
    }
    let state = data[108];
    if state != ACCOUNT_STATE_INITIALIZED && state != ACCOUNT_STATE_FROZEN {
        return Err(TokenDataError::Malformed);
    }
    Ok(TokenAccountInfo {
        mint: read_key(data, 0)?,
        owner: read_key(data, 32)?,
        amount: read_u64(data, 64)?,
        state,
    })
}

/// `floor(x * scale)` for the f64 whose bits are `bits`, computed exactly
/// with integers (no floating-point operation). `None` for a value that is
/// not finite, not positive, or whose result is 0 or above `u64::MAX`.
///
/// An f64 is `mantissa * 2^exponent` exactly; the product with `scale` is
/// formed in u128 (mantissa < 2^53, scale < 2^40, so < 2^93) and shifted, so
/// the result never exceeds the true value: the conversion can only round
/// collateral down.
pub fn f64_bits_to_fixed_floor(bits: u64, scale: u64) -> Option<u64> {
    let negative = bits >> 63 != 0;
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    if negative || biased == 0x7ff || biased == 0 {
        // Negative or -0, infinite or NaN, zero or subnormal (below 2.3e-308).
        return None;
    }
    let mantissa = u128::from(fraction | (1u64 << 52));
    let exponent = biased - 1075;
    let product = mantissa.checked_mul(u128::from(scale))?;
    let value = if exponent >= 0 {
        let shift = u32::try_from(exponent).ok()?;
        if shift > product.leading_zeros() {
            return None;
        }
        product << shift
    } else {
        let shift = u32::try_from(-exponent).ok()?;
        if shift >= 128 {
            0
        } else {
            product >> shift
        }
    };
    match u64::try_from(value) {
        Ok(0) | Err(_) => None,
        Ok(fixed) => Some(fixed),
    }
}

/// Effective ScaledUiAmount multiplier at `now`, as `floor(m * 10^12)`:
/// `new_multiplier` once `now >= new_multiplier_effective_timestamp`, else
/// `multiplier` (the stored field is not rewritten on activation). A mint
/// without the extension has multiplier 1 (`MULTIPLIER_SCALE`).
pub fn effective_multiplier(scaled: Option<&ScaledUiAmount>, now: i64) -> Option<u64> {
    match scaled {
        None => Some(MULTIPLIER_SCALE),
        Some(s) => {
            let bits = if now >= s.new_multiplier_effective_timestamp {
                s.new_multiplier_bits
            } else {
                s.multiplier_bits
            };
            f64_bits_to_fixed_floor(bits, MULTIPLIER_SCALE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_floor_conversion() {
        let fix = |x: f64| f64_bits_to_fixed_floor(x.to_bits(), MULTIPLIER_SCALE);
        assert_eq!(fix(1.0), Some(MULTIPLIER_SCALE));
        assert_eq!(fix(2.5), Some(2_500_000_000_000));
        assert_eq!(fix(0.5), Some(500_000_000_000));
        // 0.1 is 0.1000000000000000055511151231257827... in binary: floor.
        assert_eq!(fix(0.1), Some(100_000_000_000));
        // 1e-13 * 1e12 = 0.1 floors to 0: refused, not rounded up to 1.
        assert_eq!(fix(1e-13), None);
        assert_eq!(fix(0.0), None);
        assert_eq!(fix(-0.0), None);
        assert_eq!(fix(-1.0), None);
        assert_eq!(fix(f64::INFINITY), None);
        assert_eq!(fix(f64::NAN), None);
        assert_eq!(fix(f64::MIN_POSITIVE / 2.0), None, "subnormal");
        // Largest multiplier that fits: about 1.8e7.
        assert_eq!(fix(18_446_744.0), Some(18_446_744_000_000_000_000));
        assert_eq!(fix(18_446_745.0), None);
        assert_eq!(fix(1e300), None);
    }

    #[test]
    fn the_conversion_never_exceeds_the_true_value() {
        // Against an exact decimal expansion: for x = m * 2^-k, x * 10^12 =
        // m * 10^12 / 2^k exactly, so the floor is integer division.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..20_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            // Multipliers between 0.5 and 4.
            let x = 0.5 + (state >> 11) as f64 / (1u64 << 53) as f64 * 3.5;
            let bits = x.to_bits();
            let exponent = ((bits >> 52) & 0x7ff) as i32 - 1075;
            let mantissa = u128::from((bits & ((1u64 << 52) - 1)) | (1u64 << 52));
            assert!(exponent < 0);
            let exact = (mantissa * u128::from(MULTIPLIER_SCALE)) >> (-exponent) as u32;
            let got = f64_bits_to_fixed_floor(bits, MULTIPLIER_SCALE).unwrap();
            assert_eq!(u128::from(got), exact);
            // And the float product, which rounds to nearest, is never below it by more than 1.
            let approx = (x * 1e12).floor() as u128;
            assert!(approx + 1 >= exact && exact + 1 >= approx);
        }
    }

    #[test]
    fn the_staged_multiplier_switches_at_its_timestamp() {
        let s = ScaledUiAmount {
            multiplier_bits: 1.5f64.to_bits(),
            new_multiplier_effective_timestamp: 100,
            new_multiplier_bits: 2.0f64.to_bits(),
        };
        assert_eq!(effective_multiplier(Some(&s), 99), Some(1_500_000_000_000));
        assert_eq!(effective_multiplier(Some(&s), 100), Some(2_000_000_000_000));
        assert_eq!(effective_multiplier(None, 0), Some(MULTIPLIER_SCALE));
        let broken = ScaledUiAmount {
            new_multiplier_bits: (-1.0f64).to_bits(),
            ..s
        };
        assert_eq!(effective_multiplier(Some(&broken), 100), None);
    }

    fn mint_base(decimals: u8) -> Vec<u8> {
        let mut data = vec![0u8; MINT_LEN];
        data[44] = decimals;
        data[45] = 1;
        data
    }

    fn with_extensions(mut data: Vec<u8>, tlv: &[(u16, Vec<u8>)]) -> Vec<u8> {
        data.resize(ACCOUNT_TYPE_OFFSET, 0);
        data.push(ACCOUNT_TYPE_MINT);
        for (kind, value) in tlv {
            data.extend_from_slice(&kind.to_le_bytes());
            data.extend_from_slice(&(value.len() as u16).to_le_bytes());
            data.extend_from_slice(value);
        }
        data
    }

    #[test]
    fn mint_layouts_are_checked() {
        assert_eq!(parse_mint(&mint_base(6), false).map(|m| m.decimals), Ok(6));
        assert_eq!(parse_mint(&mint_base(6), true).map(|m| m.decimals), Ok(6));
        assert_eq!(
            parse_mint(&mint_base(6)[..81], false),
            Err(TokenDataError::Malformed)
        );
        let mut uninit = mint_base(6);
        uninit[45] = 0;
        assert_eq!(parse_mint(&uninit, false), Err(TokenDataError::Malformed));
        let ext = with_extensions(mint_base(8), &[(EXT_PAUSABLE, vec![0; 33])]);
        // Extensions on a legacy mint, or a wrong account type, are refused.
        assert_eq!(parse_mint(&ext, false), Err(TokenDataError::Malformed));
        let mut wrong_type = ext.clone();
        wrong_type[ACCOUNT_TYPE_OFFSET] = ACCOUNT_TYPE_ACCOUNT;
        assert_eq!(
            parse_mint(&wrong_type, true),
            Err(TokenDataError::Malformed)
        );
        // A TLV entry that runs past the end.
        let mut truncated = ext.clone();
        truncated.truncate(truncated.len() - 1);
        assert_eq!(parse_mint(&truncated, true), Err(TokenDataError::Malformed));
        assert_eq!(parse_mint(&ext, true).map(|m| m.paused), Ok(false));
    }

    #[test]
    fn hook_pause_and_multiplier_are_read() {
        let hook_program = [7u8; 32];
        let mut hook = vec![1u8; 32];
        hook.extend_from_slice(&hook_program);
        let mut pause = vec![2u8; 32];
        pause.push(1);
        let mut scaled = vec![3u8; 32];
        scaled.extend_from_slice(&1.25f64.to_bits().to_le_bytes());
        scaled.extend_from_slice(&50i64.to_le_bytes());
        scaled.extend_from_slice(&1.5f64.to_bits().to_le_bytes());
        let data = with_extensions(
            mint_base(9),
            &[
                (EXT_TRANSFER_HOOK, hook),
                (EXT_PAUSABLE, pause),
                (EXT_SCALED_UI_AMOUNT, scaled),
            ],
        );
        let info = parse_mint(&data, true).unwrap();
        assert_eq!(info.decimals, 9);
        assert_eq!(
            info.transfer_hook_program,
            Some(Pubkey::new_from_array(hook_program))
        );
        assert!(info.paused);
        assert_eq!(
            effective_multiplier(info.scaled_ui_amount.as_ref(), 49),
            Some(1_250_000_000_000)
        );
        // A hook extension with a zero program is no hook.
        let mut no_hook = vec![1u8; 32];
        no_hook.extend_from_slice(&[0u8; 32]);
        let data = with_extensions(mint_base(9), &[(EXT_TRANSFER_HOOK, no_hook)]);
        assert_eq!(parse_mint(&data, true).unwrap().transfer_hook_program, None);
    }

    #[test]
    fn token_accounts_are_read() {
        let mut data = vec![0u8; TOKEN_ACCOUNT_LEN];
        data[..32].copy_from_slice(&[1; 32]);
        data[32..64].copy_from_slice(&[2; 32]);
        data[64..72].copy_from_slice(&77u64.to_le_bytes());
        data[108] = ACCOUNT_STATE_FROZEN;
        let info = parse_token_account(&data).unwrap();
        assert_eq!(info.mint, Pubkey::new_from_array([1; 32]));
        assert_eq!(info.owner, Pubkey::new_from_array([2; 32]));
        assert_eq!((info.amount, info.state), (77, ACCOUNT_STATE_FROZEN));
        data[108] = 0;
        assert_eq!(parse_token_account(&data), Err(TokenDataError::Malformed));
        data[108] = 1;
        data.push(ACCOUNT_TYPE_MINT);
        assert_eq!(parse_token_account(&data), Err(TokenDataError::Malformed));
        data[ACCOUNT_TYPE_OFFSET] = ACCOUNT_TYPE_ACCOUNT;
        assert!(parse_token_account(&data).is_ok());
    }
}
