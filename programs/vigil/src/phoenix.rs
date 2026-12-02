//! Verification of Phoenix trader accounts and the CPI entry point.
//!
//! `RegisterTrader` is permissionless: anyone can create the trader account of
//! one of our PDAs with parameters of their choosing. Vigil therefore never
//! trusts a trader account it is handed; [`load_verified_trader`] proves, from
//! the account's owner, address and bytes, that it is the cross account of the
//! expected program-derived authority and that it is safe to fund.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::Instruction;
use anchor_lang::solana_program::program::invoke_signed;
use phoenix_cpi::ix::TraderIndex;
use phoenix_cpi::{
    decode_trader_header, find_trader_account, TraderHeader, ACTIVE_TRADER_BUFFER_HEADER,
    GLOBAL_TRADER_INDEX_HEADER, PHOENIX_PROGRAM_ID,
};

use crate::constants::{
    MAX_TRADER_MAX_POSITIONS, MIN_TRADER_MAX_POSITIONS, REQUIRED_TRADER_CAPABILITIES,
    TRADER_PDA_INDEX, TRADER_SUBACCOUNT_INDEX,
};
use crate::error::VigilError;

/// Checks that depend only on the header bytes and on two addresses.
///
/// `address` is the account that was passed; `expected_address` is the Phoenix
/// PDA `["trader", expected_authority, [0, 0]]`. Kept free of `AccountInfo`
/// so every branch is unit-tested on the host.
pub fn validate_trader_header(
    address: &Pubkey,
    expected_address: &Pubkey,
    expected_authority: &Pubkey,
    header: &TraderHeader,
) -> core::result::Result<(), VigilError> {
    if address != expected_address {
        return Err(VigilError::TraderAddressMismatch);
    }
    if header.authority != *expected_authority {
        return Err(VigilError::TraderAuthorityMismatch);
    }
    if header.key != *address {
        return Err(VigilError::TraderKeyMismatch);
    }
    if header.pda_index != TRADER_PDA_INDEX || header.subaccount_index != TRADER_SUBACCOUNT_INDEX {
        return Err(VigilError::TraderNotCrossAccount);
    }
    if !header.has_capabilities(REQUIRED_TRADER_CAPABILITIES) {
        return Err(VigilError::TraderCapabilitiesInactive);
    }
    if header.max_positions < MIN_TRADER_MAX_POSITIONS
        || header.max_positions > MAX_TRADER_MAX_POSITIONS
    {
        return Err(VigilError::TraderMaxPositionsOutOfRange);
    }
    if !header.position_authority_swap_disabled() {
        return Err(VigilError::PositionAuthoritySwapEnabled);
    }
    Ok(())
}

/// Decode the header of an account owned by Phoenix. No other check.
pub fn read_trader(trader: &AccountInfo) -> Result<TraderHeader> {
    require_keys_eq!(
        *trader.owner,
        PHOENIX_PROGRAM_ID,
        VigilError::TraderNotOwnedByPhoenix
    );
    let data = trader.try_borrow_data()?;
    decode_trader_header(&data).map_err(|_| error!(VigilError::TraderDataInvalid))
}

/// Prove that `trader` is the Phoenix cross account of `expected_authority`
/// and satisfies every acceptance rule, then return its header.
pub fn load_verified_trader(
    trader: &AccountInfo,
    expected_authority: &Pubkey,
) -> Result<TraderHeader> {
    let header = read_trader(trader)?;
    let (expected_address, _) = find_trader_account(
        expected_authority,
        TRADER_PDA_INDEX,
        TRADER_SUBACCOUNT_INDEX,
    );
    validate_trader_header(trader.key, &expected_address, expected_authority, &header)
        .map_err(|code| error!(code))?;
    Ok(header)
}

/// Where the active trader buffer list starts inside the remaining accounts.
///
/// Phoenix's global trader index (GTI) and active trader buffer (ATB) are each
/// a header account followed by zero or more overflow arenas; the header's
/// superblock says how many. Mainnet has one account of each today. So that a
/// new arena on Phoenix's side does not brick Vigil, every instruction that
/// hands them to Phoenix takes them as remaining accounts, in this order:
///
/// ```text
/// GTI header, GTI arena 1, ..., ATB header, ATB arena 1, ...
/// ```
///
/// Checked here: the first account is the pinned GTI header; the ATB list
/// starts at the first occurrence of the pinned ATB header, after at least the
/// GTI header; every account is owned by Phoenix and writable. Order is passed
/// through unchanged, and Phoenix itself checks that the arenas are the ones
/// its headers register, complete and in order. Each item is
/// `(address, owner, is_writable)`; kept free of `AccountInfo` so every branch
/// is unit-tested on the host.
pub fn locate_trader_index<'a>(
    accounts: impl IntoIterator<Item = (&'a Pubkey, &'a Pubkey, bool)>,
) -> core::result::Result<usize, VigilError> {
    let mut atb_start = None;
    let mut count = 0usize;
    for (position, (address, owner, is_writable)) in accounts.into_iter().enumerate() {
        if position == 0 && *address != GLOBAL_TRADER_INDEX_HEADER {
            return Err(VigilError::GlobalTraderIndexMissing);
        }
        if *owner != PHOENIX_PROGRAM_ID {
            return Err(VigilError::TraderIndexNotOwnedByPhoenix);
        }
        if !is_writable {
            return Err(VigilError::TraderIndexNotWritable);
        }
        if atb_start.is_none() && *address == ACTIVE_TRADER_BUFFER_HEADER {
            atb_start = Some(position);
        }
        count = position.checked_add(1).ok_or(VigilError::MathOverflow)?;
    }
    if count == 0 {
        return Err(VigilError::GlobalTraderIndexMissing);
    }
    atb_start.ok_or(VigilError::ActiveTraderBufferMissing)
}

/// The GTI and ATB lists taken from an instruction's remaining accounts.
pub struct TraderIndexAccounts<'a, 'info> {
    pub global_trader_index: &'a [AccountInfo<'info>],
    pub active_trader_buffer: &'a [AccountInfo<'info>],
    global_trader_index_keys: Vec<Pubkey>,
    active_trader_buffer_keys: Vec<Pubkey>,
}

impl<'a, 'info> TraderIndexAccounts<'a, 'info> {
    /// Validate and split `remaining`; see [`locate_trader_index`]. With
    /// `require_writable` false (Hawkeye's read-only views) a read-only
    /// account passes the writability check.
    pub fn from_remaining(
        remaining: &'a [AccountInfo<'info>],
        require_writable: bool,
    ) -> Result<Self> {
        let atb_start = locate_trader_index(
            remaining
                .iter()
                .map(|info| (info.key, info.owner, info.is_writable || !require_writable)),
        )
        .map_err(|code| error!(code))?;
        let (global_trader_index, active_trader_buffer) = remaining.split_at(atb_start);
        Ok(Self {
            global_trader_index,
            active_trader_buffer,
            global_trader_index_keys: global_trader_index.iter().map(|info| *info.key).collect(),
            active_trader_buffer_keys: active_trader_buffer.iter().map(|info| *info.key).collect(),
        })
    }

    /// The addresses, for the `phoenix-cpi` instruction builders.
    pub fn index(&self) -> TraderIndex<'_> {
        TraderIndex {
            global_trader_index: &self.global_trader_index_keys,
            active_trader_buffer: &self.active_trader_buffer_keys,
        }
    }

    /// Append the account infos, GTI list then ATB list, to a CPI's account list.
    pub fn extend_infos(&self, infos: &mut Vec<AccountInfo<'info>>) {
        infos.extend_from_slice(self.global_trader_index);
        infos.extend_from_slice(self.active_trader_buffer);
    }

    /// Number of accounts in both lists.
    pub fn len(&self) -> usize {
        self.global_trader_index
            .len()
            .saturating_add(self.active_trader_buffer.len())
    }

    /// Never true once constructed: both headers are always present.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Cross-program invocation with program-derived signers.
pub fn invoke_with_seeds(
    instruction: &Instruction,
    account_infos: &[AccountInfo],
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    invoke_signed(instruction, account_infos, signer_seeds).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_cpi::{
        CAPABILITY_CAN_PLACE_LIMIT, CAPABILITY_CAN_PLACE_MARKET, CAPABILITY_CAN_WITHDRAW,
        PREFERENCE_DISABLE_COLLATERAL_SWEEP, PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP,
    };

    fn authority() -> Pubkey {
        Pubkey::new_from_array([7; 32])
    }

    fn address() -> Pubkey {
        find_trader_account(&authority(), 0, 0).0
    }

    /// A header as Phoenix writes it for a freshly registered, activated account.
    fn good() -> TraderHeader {
        TraderHeader {
            key: address(),
            authority: authority(),
            quote_lot_collateral: 0,
            capability_flags: 0x3e,
            max_positions: 128,
            preference_bits: PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP,
            position_authority: authority(),
            pda_index: 0,
            subaccount_index: 0,
            last_deposit_slot: 0,
        }
    }

    fn check(header: &TraderHeader) -> core::result::Result<(), VigilError> {
        validate_trader_header(&address(), &address(), &authority(), header)
    }

    #[test]
    fn a_fresh_activated_account_is_accepted() {
        // Positive control for every rejection below.
        assert_eq!(check(&good()), Ok(()));
        // The delegate and the sweep preference do not matter to this function.
        let delegated = TraderHeader {
            position_authority: Pubkey::new_from_array([9; 32]),
            preference_bits: PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP
                | PREFERENCE_DISABLE_COLLATERAL_SWEEP,
            ..good()
        };
        assert_eq!(check(&delegated), Ok(()));
    }

    #[test]
    fn another_address_is_rejected() {
        let other = find_trader_account(&Pubkey::new_from_array([8; 32]), 0, 0).0;
        assert_eq!(
            validate_trader_header(&other, &address(), &authority(), &good()),
            Err(VigilError::TraderAddressMismatch)
        );
    }

    #[test]
    fn another_authority_is_rejected() {
        let header = TraderHeader {
            authority: Pubkey::new_from_array([8; 32]),
            ..good()
        };
        assert_eq!(check(&header), Err(VigilError::TraderAuthorityMismatch));
    }

    #[test]
    fn a_key_field_that_is_not_the_address_is_rejected() {
        let header = TraderHeader {
            key: Pubkey::new_from_array([8; 32]),
            ..good()
        };
        assert_eq!(check(&header), Err(VigilError::TraderKeyMismatch));
    }

    #[test]
    fn a_subaccount_or_another_pda_index_is_rejected() {
        for (pda_index, subaccount_index) in [(0u8, 1u8), (1, 0), (255, 100)] {
            let header = TraderHeader {
                pda_index,
                subaccount_index,
                ..good()
            };
            assert_eq!(check(&header), Err(VigilError::TraderNotCrossAccount));
        }
    }

    #[test]
    fn an_account_phoenix_has_not_activated_is_rejected() {
        // 0x6 is what mainnet shows right after RegisterTrader, before the onboarder acts.
        let registered_only = TraderHeader {
            capability_flags: CAPABILITY_CAN_PLACE_LIMIT | CAPABILITY_CAN_PLACE_MARKET,
            ..good()
        };
        assert_eq!(registered_only.capability_flags, 0x6);
        assert_eq!(
            check(&registered_only),
            Err(VigilError::TraderCapabilitiesInactive)
        );
        // Each required capability is required on its own.
        for missing in [
            CAPABILITY_CAN_PLACE_MARKET,
            phoenix_cpi::CAPABILITY_CAN_RISK_INCREASE,
            phoenix_cpi::CAPABILITY_CAN_DEPOSIT,
            CAPABILITY_CAN_WITHDRAW,
        ] {
            let header = TraderHeader {
                capability_flags: 0x3e & !missing,
                ..good()
            };
            assert_eq!(check(&header), Err(VigilError::TraderCapabilitiesInactive));
        }
        // The limit-order capability and the HOT bit are not required.
        let no_limit = TraderHeader {
            capability_flags: 0x3c,
            ..good()
        };
        assert_eq!(check(&no_limit), Ok(()));
        let hot = TraderHeader {
            capability_flags: 0x3f,
            ..good()
        };
        assert_eq!(check(&hot), Ok(()));
    }

    #[test]
    fn max_positions_outside_32_to_128_is_rejected() {
        for max_positions in [0u32, 1, 31, 129, u32::MAX] {
            let header = TraderHeader {
                max_positions,
                ..good()
            };
            assert_eq!(
                check(&header),
                Err(VigilError::TraderMaxPositionsOutOfRange)
            );
        }
        for max_positions in [32u32, 64, 128] {
            let header = TraderHeader {
                max_positions,
                ..good()
            };
            assert_eq!(check(&header), Ok(()));
        }
    }

    // -- locate_trader_index -------------------------------------------------

    const GTI: Pubkey = GLOBAL_TRADER_INDEX_HEADER;
    const ATB: Pubkey = ACTIVE_TRADER_BUFFER_HEADER;
    const PX: Pubkey = PHOENIX_PROGRAM_ID;

    fn arena(seed: u8) -> Pubkey {
        Pubkey::new_from_array([seed; 32])
    }

    fn locate(list: &[(Pubkey, Pubkey, bool)]) -> core::result::Result<usize, VigilError> {
        locate_trader_index(list.iter().map(|(k, o, w)| (k, o, *w)))
    }

    #[test]
    fn the_two_headers_alone_split_after_the_first() {
        // Positive control for every rejection below: today's mainnet layout.
        assert_eq!(locate(&[(GTI, PX, true), (ATB, PX, true)]), Ok(1));
    }

    #[test]
    fn overflow_arenas_stay_in_their_list_and_in_order() {
        let list = [
            (GTI, PX, true),
            (arena(1), PX, true),
            (arena(2), PX, true),
            (ATB, PX, true),
            (arena(3), PX, true),
        ];
        assert_eq!(locate(&list), Ok(3));
        let atb_with_arenas = [
            (GTI, PX, true),
            (ATB, PX, true),
            (arena(3), PX, true),
            (arena(4), PX, true),
        ];
        assert_eq!(locate(&atb_with_arenas), Ok(1));
    }

    #[test]
    fn a_missing_or_misplaced_gti_header_is_rejected() {
        assert_eq!(locate(&[]), Err(VigilError::GlobalTraderIndexMissing));
        assert_eq!(
            locate(&[(ATB, PX, true), (GTI, PX, true)]),
            Err(VigilError::GlobalTraderIndexMissing)
        );
        assert_eq!(
            locate(&[(arena(1), PX, true), (GTI, PX, true), (ATB, PX, true)]),
            Err(VigilError::GlobalTraderIndexMissing)
        );
    }

    #[test]
    fn a_missing_atb_header_is_rejected() {
        assert_eq!(
            locate(&[(GTI, PX, true)]),
            Err(VigilError::ActiveTraderBufferMissing)
        );
        assert_eq!(
            locate(&[(GTI, PX, true), (arena(1), PX, true)]),
            Err(VigilError::ActiveTraderBufferMissing)
        );
    }

    #[test]
    fn an_account_not_owned_by_phoenix_or_read_only_is_rejected() {
        let other = Pubkey::new_from_array([3; 32]);
        for position in 0..3 {
            let mut list = [(GTI, PX, true), (arena(1), PX, true), (ATB, PX, true)];
            list[position].1 = other;
            assert_eq!(
                locate(&list),
                Err(VigilError::TraderIndexNotOwnedByPhoenix),
                "position {position}"
            );
            let mut list = [(GTI, PX, true), (arena(1), PX, true), (ATB, PX, true)];
            list[position].2 = false;
            assert_eq!(
                locate(&list),
                Err(VigilError::TraderIndexNotWritable),
                "position {position}"
            );
        }
    }

    #[test]
    fn a_cleared_swap_protection_bit_is_rejected() {
        for preference_bits in [0u32, PREFERENCE_DISABLE_COLLATERAL_SWEEP] {
            let header = TraderHeader {
                preference_bits,
                ..good()
            };
            assert_eq!(
                check(&header),
                Err(VigilError::PositionAuthoritySwapEnabled)
            );
        }
    }
}
