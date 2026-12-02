//! Pins every layout of `phoenix-cpi` against the Phoenix SDK builders
//! (rise-public 930d600, Rust v0.14.0) and against the hex strings wave 2
//! printed in `research/wave2/phoenix-control/ix_table.txt`.
//!
//! Each test compares the full instruction (program id, every account meta in
//! order, every data byte) and carries a positive control: a deliberately
//! different instruction that must NOT compare equal, so a comparison that
//! could never fail would be caught.

use phoenix_cpi::ix::{self, IocOrder, SelfTradeBehavior, Side, TraderIndex};
use phoenix_cpi::{ids, trader};
use phoenix_rise_ix::prelude as px;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

fn label(seed: u8) -> Pubkey {
    Pubkey::new_from_array([seed; 32])
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

struct Keys {
    authority: Pubkey,
    user: Pubkey,
    payer: Pubkey,
    orderbook: Pubkey,
    spline: Pubkey,
    permission: Pubkey,
    trader: Pubkey,
    other_trader: Pubkey,
    phusd_account: Pubkey,
    usdc_account: Pubkey,
    gti: Vec<Pubkey>,
    atb: Vec<Pubkey>,
}

fn keys() -> Keys {
    let authority = label(1);
    Keys {
        authority,
        user: label(2),
        payer: label(3),
        orderbook: label(4),
        spline: label(5),
        permission: label(7),
        trader: trader::find_trader_account(&authority, 0, 0).0,
        other_trader: trader::find_trader_account(&label(8), 0, 0).0,
        phusd_account: label(9),
        usdc_account: label(10),
        gti: vec![ids::GLOBAL_TRADER_INDEX_HEADER],
        atb: vec![ids::ACTIVE_TRADER_BUFFER_HEADER],
    }
}

fn index(k: &Keys) -> TraderIndex<'_> {
    TraderIndex {
        global_trader_index: &k.gti,
        active_trader_buffer: &k.atb,
    }
}

/// Full equality, with a readable diff on failure.
fn assert_same(name: &str, mine: &Instruction, sdk: &Instruction) {
    assert_eq!(mine.program_id, sdk.program_id, "{name}: program id");
    assert_eq!(hex(&mine.data), hex(&sdk.data), "{name}: data");
    assert_eq!(
        mine.accounts.len(),
        sdk.accounts.len(),
        "{name}: number of accounts"
    );
    for (i, (a, b)) in mine.accounts.iter().zip(&sdk.accounts).enumerate() {
        assert_eq!(a.pubkey, b.pubkey, "{name}: account {i} pubkey");
        assert_eq!(a.is_signer, b.is_signer, "{name}: account {i} signer flag");
        assert_eq!(
            a.is_writable, b.is_writable,
            "{name}: account {i} writable flag"
        );
    }
    assert_eq!(mine, sdk, "{name}: whole instruction");
}

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

#[test]
fn program_ids_and_global_accounts_match_the_sdk() {
    assert_eq!(ids::PHOENIX_PROGRAM_ID, px::PROD_PHOENIX_PROGRAM_ID);
    assert_eq!(ids::PHOENIX_LOG_AUTHORITY, px::PROD_PHOENIX_LOG_AUTHORITY);
    assert_eq!(
        ids::PHOENIX_GLOBAL_CONFIG,
        px::PROD_PHOENIX_GLOBAL_CONFIGURATION
    );
    assert_eq!(ids::EMBER_PROGRAM_ID, px::EMBER_PROGRAM_ID);
    assert_eq!(ids::HAWKEYE_PROGRAM_ID, px::HAWKEYE_PROGRAM_ID);
    assert_eq!(ids::FLIGHT_PROGRAM_ID, px::FLIGHT_PROGRAM_ID);
    assert_eq!(ids::FLICKER_PROGRAM_ID, phoenix_rise_ix::FLICKER_PROGRAM_ID);
    assert_eq!(ids::SPL_TOKEN_PROGRAM_ID, px::SPL_TOKEN_PROGRAM_ID);
    assert_eq!(ids::SYSTEM_PROGRAM_ID, px::SYSTEM_PROGRAM_ID);
    assert_eq!(ids::mainnet::USDC_MINT, px::USDC_MINT);

    // The SDK resolves its active addresses from PHOENIX_ENV; this suite pins
    // the production set, so make sure that is what the builders will use.
    assert_eq!(*px::PHOENIX_PROGRAM_ID, px::PROD_PHOENIX_PROGRAM_ID);

    // Positive control: the beta deployment is a different address.
    assert_ne!(ids::PHOENIX_PROGRAM_ID, px::BETA_PHOENIX_PROGRAM_ID);
}

#[test]
fn derived_addresses_match_the_sdk_derivations() {
    assert_eq!(ids::EMBER_STATE, px::get_ember_state_address().unwrap());
    assert_eq!(ids::EMBER_VAULT, px::get_ember_vault_address().unwrap());
    assert_eq!(
        ids::GLOBAL_TRADER_INDEX_HEADER,
        phoenix_rise_accounts::pda::derive_global_trader_index_address(&ids::PHOENIX_PROGRAM_ID, 0)
    );
    assert_eq!(
        ids::ACTIVE_TRADER_BUFFER_HEADER,
        phoenix_rise_accounts::pda::derive_active_trader_buffer_address(
            &ids::PHOENIX_PROGRAM_ID,
            0
        )
    );
    assert_eq!(
        ids::mainnet::PHUSD_GLOBAL_VAULT,
        px::get_global_vault_address(&ids::mainnet::PHUSD_MINT).unwrap()
    );
    assert_eq!(
        ids::find_global_vault(&ids::mainnet::PHUSD_MINT).0,
        ids::mainnet::PHUSD_GLOBAL_VAULT
    );
    let mint = label(42);
    assert_eq!(
        ids::find_global_vault(&mint).0,
        px::get_global_vault_address(&mint).unwrap()
    );

    // Positive controls: index 1 and another mint derive other addresses.
    assert_ne!(
        ids::GLOBAL_TRADER_INDEX_HEADER,
        phoenix_rise_accounts::pda::derive_global_trader_index_address(&ids::PHOENIX_PROGRAM_ID, 1)
    );
    assert_ne!(
        ids::find_global_vault(&mint).0,
        ids::mainnet::PHUSD_GLOBAL_VAULT
    );
}

#[test]
fn discriminators_match_the_sdk() {
    use phoenix_rise_ix::{EmberInstruction, PhoenixInstruction};
    let pairs: [(&str, [u8; 8], [u8; 8]); 9] = [
        (
            "register_trader",
            ix::DISC_REGISTER_TRADER,
            PhoenixInstruction::RegisterTrader.discriminant(),
        ),
        (
            "delegate_trader",
            ix::DISC_DELEGATE_TRADER,
            PhoenixInstruction::DelegateTrader.discriminant(),
        ),
        (
            "deposit_funds",
            ix::DISC_DEPOSIT_FUNDS,
            PhoenixInstruction::DepositFunds.discriminant(),
        ),
        (
            "withdraw_funds",
            ix::DISC_WITHDRAW_FUNDS,
            PhoenixInstruction::WithdrawFunds.discriminant(),
        ),
        (
            "place_market_order",
            ix::DISC_PLACE_MARKET_ORDER,
            PhoenixInstruction::PlaceMarketOrder.discriminant(),
        ),
        (
            "cancel_all",
            ix::DISC_CANCEL_ALL,
            PhoenixInstruction::CancelAll.discriminant(),
        ),
        (
            "transfer_collateral",
            ix::DISC_TRANSFER_COLLATERAL,
            PhoenixInstruction::TransferCollateral.discriminant(),
        ),
        (
            "ember deposit",
            ix::DISC_EMBER_DEPOSIT,
            EmberInstruction::Deposit.discriminant(),
        ),
        (
            "ember withdraw",
            ix::DISC_EMBER_WITHDRAW,
            EmberInstruction::Withdraw.discriminant(),
        ),
    ];
    for (name, mine, sdk) in pairs {
        assert_eq!(mine, sdk, "{name}");
        assert_eq!(
            mine,
            px::compute_discriminant(&format!("global:{}", name.trim_start_matches("ember "))),
            "{name}: sha256(global:<name>)[..8]"
        );
    }
    // Positive control: two different instructions do not share a discriminator.
    assert_ne!(
        ix::DISC_DEPOSIT_FUNDS,
        PhoenixInstruction::WithdrawFunds.discriminant()
    );
}

// ---------------------------------------------------------------------------
// Instructions
// ---------------------------------------------------------------------------

#[test]
fn register_trader_matches_the_sdk() {
    let k = keys();
    let sdk: Instruction = px::create_register_trader_ix(
        px::RegisterTraderParams::builder()
            .payer(k.payer)
            .trader(k.authority)
            .trader_account(k.trader)
            .max_positions(128)
            .trader_pda_index(0)
            .subaccount_index(0)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine = ix::register_trader(&k.payer, &k.authority, &k.trader, 128, 0, 0, 0);
    assert_same("RegisterTrader", &mine, &sdk);
    // ix_table.txt, "W2IX RegisterTrader".
    assert_eq!(hex(&mine.data), "4bf3e0a70105332080000000000000000000");
    // The authority is not a signer: registration is permissionless.
    assert!(!mine.accounts[4].is_signer && mine.accounts[4].pubkey == k.authority);
    assert!(mine.accounts[3].is_signer && mine.accounts[3].is_writable);

    // A child subaccount with explicit preference bits. The SDK builder masks
    // the bits it is given down to bit 0 (DisableCollateralSweep) before
    // encoding, so asking it for 3 yields 1; this crate encodes what it is
    // given. Phoenix sets bit 1 itself at registration either way.
    let child = trader::find_trader_account(&k.authority, 0, 1).0;
    let sdk_child: Instruction = px::create_register_trader_ix(
        px::RegisterTraderParams::builder()
            .payer(k.payer)
            .trader(k.authority)
            .trader_account(child)
            .max_positions(1)
            .trader_preference_bits(3)
            .trader_pda_index(0)
            .subaccount_index(1)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine_child = ix::register_trader(&k.payer, &k.authority, &child, 1, 1, 0, 1);
    assert_same("RegisterTrader child", &mine_child, &sdk_child);
    assert_eq!(
        hex(&mine_child.data),
        "4bf3e0a70105332001000000010000000001"
    );
    assert_ne!(
        ix::register_trader(&k.payer, &k.authority, &child, 1, 3, 0, 1),
        sdk_child
    );

    // Positive control.
    assert_ne!(mine, sdk_child);
}

#[test]
fn delegate_trader_matches_the_sdk() {
    let k = keys();
    let sdk: Instruction = px::create_delegate_trader_ix(
        px::DelegateTraderParams::builder()
            .trader_wallet(k.authority)
            .trader_account(k.trader)
            .new_position_authority(k.user)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine = ix::delegate_trader(&k.authority, &k.trader, &k.user);
    assert_same("DelegateTrader", &mine, &sdk);
    assert_eq!(hex(&mine.data), "03a4c06a775b7ae0");
    assert!(mine.accounts[3].is_signer && !mine.accounts[5].is_signer);

    // Positive control: the revoke form (authority as new position authority) differs.
    let revoke = ix::delegate_trader(&k.authority, &k.trader, &k.authority);
    assert_ne!(revoke, sdk);
    let sdk_revoke: Instruction = px::create_delegate_trader_ix(
        px::DelegateTraderParams::builder()
            .trader_wallet(k.authority)
            .trader_account(k.trader)
            .new_position_authority(k.authority)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    assert_same("DelegateTrader revoke", &revoke, &sdk_revoke);
}

#[test]
fn deposit_funds_matches_the_sdk() {
    let k = keys();
    let vault = ids::mainnet::PHUSD_GLOBAL_VAULT;
    let sdk_params = || {
        px::DepositFundsParams::builder()
            .trader(k.authority)
            .trader_account(k.trader)
            .canonical_mint(ids::mainnet::PHUSD_MINT)
            .global_vault(vault)
            .trader_token_account(k.phusd_account)
            .global_trader_index(k.gti.clone())
            .active_trader_buffer(k.atb.clone())
            .amount(1_000_000)
    };
    let sdk: Instruction = px::create_deposit_funds_ix(sdk_params().build().unwrap())
        .unwrap()
        .into();
    let mine = ix::deposit_funds(
        &k.authority,
        &k.phusd_account,
        &k.trader,
        &vault,
        index(&k),
        None,
        1_000_000,
    );
    assert_same("DepositFunds", &mine, &sdk);
    assert_eq!(hex(&mine.data), "ca2734d33514fa5840420f0000000000");
    assert_eq!(mine.accounts.len(), 10);

    let sdk_perm: Instruction = px::create_deposit_funds_ix(
        sdk_params()
            .permission_account(k.permission)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine_perm = ix::deposit_funds(
        &k.authority,
        &k.phusd_account,
        &k.trader,
        &vault,
        index(&k),
        Some(&k.permission),
        1_000_000,
    );
    assert_same("DepositFunds with permission", &mine_perm, &sdk_perm);

    // Positive controls.
    assert_ne!(mine, sdk_perm);
    assert_ne!(
        ix::deposit_funds(
            &k.authority,
            &k.phusd_account,
            &k.trader,
            &vault,
            index(&k),
            None,
            1_000_001
        ),
        sdk
    );
}

#[test]
fn withdraw_funds_matches_the_sdk() {
    let k = keys();
    let vault = ids::mainnet::PHUSD_GLOBAL_VAULT;
    let pam = ids::mainnet::PERP_ASSET_MAP;
    let wq = ids::mainnet::WITHDRAW_QUEUE;
    let sdk: Instruction = px::create_withdraw_funds_ix(
        px::WithdrawFundsParams::builder()
            .trader(k.authority)
            .trader_account(k.trader)
            .perp_asset_map(pam)
            .global_vault(vault)
            .trader_token_account(k.phusd_account)
            .global_trader_index(k.gti.clone())
            .active_trader_buffer(k.atb.clone())
            .withdraw_queue(wq)
            .amount(1_000_000)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine = ix::withdraw_funds(
        &k.authority,
        &k.trader,
        &pam,
        &vault,
        &k.phusd_account,
        index(&k),
        &wq,
        1_000_000,
    );
    assert_same("WithdrawFunds", &mine, &sdk);
    assert_eq!(hex(&mine.data), "f1241d6fd01f68d940420f0000000000");
    assert_eq!(mine.accounts.len(), 12);

    // Positive control: deposit and withdraw order their accounts differently.
    let deposit = ix::deposit_funds(
        &k.authority,
        &k.phusd_account,
        &k.trader,
        &vault,
        index(&k),
        None,
        1_000_000,
    );
    assert_ne!(deposit.accounts, sdk.accounts);
}

#[test]
fn ember_deposit_and_withdraw_match_the_sdk() {
    let k = keys();
    let usdc = ids::mainnet::USDC_MINT;
    let phusd = ids::mainnet::PHUSD_MINT;

    let sdk_deposit: Instruction = px::create_ember_deposit_ix(
        px::EmberDepositParams::builder()
            .trader(k.authority)
            .usdc_mint(usdc)
            .canonical_mint(phusd)
            .trader_usdc_account(k.usdc_account)
            .trader_phoenix_account(k.phusd_account)
            .amount(1_000_000)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine_deposit = ix::ember_deposit(
        &k.authority,
        &usdc,
        &phusd,
        &k.usdc_account,
        &k.phusd_account,
        1_000_000,
    );
    assert_same("EmberDeposit", &mine_deposit, &sdk_deposit);
    assert_eq!(hex(&mine_deposit.data), "f223c68952e1f2b640420f0000000000");

    let sdk_withdraw = |amount: Option<u64>| -> Instruction {
        px::create_ember_withdraw_ix(
            px::EmberWithdrawParams::builder()
                .trader(k.authority)
                .usdc_mint(usdc)
                .canonical_mint(phusd)
                .trader_usdc_account(k.usdc_account)
                .trader_phoenix_account(k.phusd_account)
                .amount(amount)
                .build()
                .unwrap(),
        )
        .unwrap()
        .into()
    };
    let mine_withdraw = |amount: Option<u64>| {
        ix::ember_withdraw(
            &k.authority,
            &usdc,
            &phusd,
            &k.usdc_account,
            &k.phusd_account,
            amount,
        )
    };
    assert_same(
        "EmberWithdraw Some",
        &mine_withdraw(Some(1_000_000)),
        &sdk_withdraw(Some(1_000_000)),
    );
    assert_eq!(
        hex(&mine_withdraw(Some(1_000_000)).data),
        "b712469c946da1220140420f0000000000"
    );
    assert_same(
        "EmberWithdraw None",
        &mine_withdraw(None),
        &sdk_withdraw(None),
    );
    assert_eq!(hex(&mine_withdraw(None).data), "b712469c946da12200");

    // Positive controls.
    assert_ne!(mine_withdraw(None), sdk_withdraw(Some(1_000_000)));
    assert_ne!(mine_deposit, sdk_withdraw(Some(1_000_000)));
}

fn sdk_market_order(k: &Keys, signer: Pubkey, order: &IocOrder) -> Instruction {
    let mut builder = px::MarketOrderParams::builder()
        .trader(signer)
        .trader_account(k.trader)
        .perp_asset_map(ids::mainnet::PERP_ASSET_MAP)
        .orderbook(k.orderbook)
        .spline_collection(k.spline)
        .global_trader_index(k.gti.clone())
        .active_trader_buffer(k.atb.clone())
        .side(match order.side {
            Side::Bid => px::Side::Bid,
            Side::Ask => px::Side::Ask,
        })
        .num_base_lots(order.num_base_lots)
        .min_base_lots_to_fill(order.min_base_lots_to_fill)
        .min_quote_lots_to_fill(order.min_quote_lots_to_fill)
        .self_trade_behavior(match order.self_trade_behavior {
            SelfTradeBehavior::Abort => px::SelfTradeBehavior::Abort,
            SelfTradeBehavior::CancelProvide => px::SelfTradeBehavior::CancelProvide,
            SelfTradeBehavior::DecrementTake => px::SelfTradeBehavior::DecrementTake,
        })
        .client_order_id(order.client_order_id)
        .order_flags(if order.reduce_only {
            px::OrderFlags::ReduceOnly
        } else {
            px::OrderFlags::None
        })
        .cancel_existing(order.cancel_existing);
    if let Some(price) = order.price_in_ticks {
        builder = builder.price_in_ticks(price);
    }
    if let Some(quote) = order.num_quote_lots {
        builder = builder.num_quote_lots(quote);
    }
    if let Some(limit) = order.match_limit {
        builder = builder.match_limit(limit);
    }
    if let Some(slot) = order.last_valid_slot {
        builder = builder.last_valid_slot(slot);
    }
    px::create_place_market_order_ix(builder.build().unwrap())
        .unwrap()
        .into()
}

fn my_market_order(k: &Keys, signer: Pubkey, order: &IocOrder) -> Instruction {
    ix::place_market_order(
        &signer,
        &k.trader,
        &ids::mainnet::PERP_ASSET_MAP,
        index(k),
        &k.orderbook,
        &k.spline,
        order,
    )
}

#[test]
fn place_market_order_matches_the_sdk() {
    let k = keys();

    // ix_table.txt, "PlaceMarketOrder ask 1000 lots reduce-only IOC".
    let reduce_only_ask = IocOrder {
        reduce_only: true,
        ..IocOrder::market(Side::Ask, 1000, None)
    };
    let mine = my_market_order(&k, k.authority, &reduce_only_ask);
    assert_same(
        "PlaceMarketOrder reduce-only ask",
        &mine,
        &sdk_market_order(&k, k.authority, &reduce_only_ask),
    );
    assert_eq!(
        hex(&mine.data),
        "5a76c0fcc0632791020100e803000000000000000000000000000000000000000000000000000000000000\
         0000000000000000000000008000"
    );
    assert_eq!(mine.data.len(), ix::MARKET_ORDER_MIN_DATA_LEN);
    assert_eq!(mine.data[mine.data.len() - 2], ix::ORDER_FLAG_REDUCE_ONLY);
    assert_eq!(mine.accounts.len(), 10);

    // ix_table.txt, "PlaceMarketOrder bid 1000 lots signed by USER as position authority".
    let plain_bid = IocOrder::market(Side::Bid, 1000, None);
    let mine_bid = my_market_order(&k, k.user, &plain_bid);
    assert_same(
        "PlaceMarketOrder bid by delegate",
        &mine_bid,
        &sdk_market_order(&k, k.user, &plain_bid),
    );
    assert_eq!(
        hex(&mine_bid.data),
        "5a76c0fcc0632791020000e803000000000000000000000000000000000000000000000000000000000000\
         0000000000000000000000000000"
    );
    assert!(mine_bid.accounts[3].is_signer && mine_bid.accounts[3].pubkey == k.user);

    // Every optional field set, every scalar non-zero.
    let full = IocOrder {
        side: Side::Ask,
        price_in_ticks: Some(0x0102_0304_0506_0708),
        num_base_lots: 0x1112_1314_1516_1718,
        num_quote_lots: Some(0x2122_2324_2526_2728),
        min_base_lots_to_fill: 0x3132_3334_3536_3738,
        min_quote_lots_to_fill: 0x4142_4344_4546_4748,
        self_trade_behavior: SelfTradeBehavior::DecrementTake,
        match_limit: Some(0x5152_5354_5556_5758),
        client_order_id: 0x6162_6364_6566_6768_696a_6b6c_6d6e_6f70,
        last_valid_slot: Some(0x7172_7374_7576_7778),
        reduce_only: true,
        cancel_existing: true,
    };
    let mine_full = my_market_order(&k, k.authority, &full);
    assert_same(
        "PlaceMarketOrder all fields",
        &mine_full,
        &sdk_market_order(&k, k.authority, &full),
    );
    assert_eq!(mine_full.data.len(), ix::MARKET_ORDER_MIN_DATA_LEN + 4 * 8);

    let cancel_provide = IocOrder {
        self_trade_behavior: SelfTradeBehavior::CancelProvide,
        ..IocOrder::market(Side::Bid, 7, Some(9))
    };
    assert_same(
        "PlaceMarketOrder cancel-provide",
        &my_market_order(&k, k.user, &cancel_provide),
        &sdk_market_order(&k, k.user, &cancel_provide),
    );

    // Positive controls: side, flag and signer each change the instruction.
    assert_ne!(mine, sdk_market_order(&k, k.authority, &plain_bid));
    assert_ne!(
        my_market_order(&k, k.authority, &IocOrder::market(Side::Ask, 1000, None)),
        sdk_market_order(&k, k.authority, &reduce_only_ask)
    );
    assert_ne!(mine_bid, sdk_market_order(&k, k.authority, &plain_bid));
}

#[test]
fn cancel_all_matches_the_sdk() {
    let k = keys();
    let sdk: Instruction = px::create_cancel_all_ix(
        px::CancelAllParams::builder()
            .trader(k.authority)
            .trader_account(k.trader)
            .perp_asset_map(ids::mainnet::PERP_ASSET_MAP)
            .orderbook(k.orderbook)
            .spline_collection(k.spline)
            .global_trader_index(k.gti.clone())
            .active_trader_buffer(k.atb.clone())
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine = ix::cancel_all(
        &k.authority,
        &k.trader,
        &ids::mainnet::PERP_ASSET_MAP,
        index(&k),
        &k.orderbook,
        &k.spline,
    );
    assert_same("CancelAll", &mine, &sdk);
    assert_eq!(hex(&mine.data), "62bf4bdc732847ed");

    // Positive control: same accounts as a market order, different data.
    let order = my_market_order(&k, k.authority, &IocOrder::market(Side::Bid, 1, None));
    assert_eq!(order.accounts, sdk.accounts);
    assert_ne!(order, sdk);
}

#[test]
fn transfer_collateral_matches_the_sdk() {
    let k = keys();
    let pam = ids::mainnet::PERP_ASSET_MAP;
    let sdk_params = || {
        px::TransferCollateralParams::builder()
            .trader(k.authority)
            .src_trader_account(k.trader)
            .dst_trader_account(k.other_trader)
            .perp_asset_map(pam)
            .global_trader_index(k.gti.clone())
            .active_trader_buffer(k.atb.clone())
            .amount(1_000_000)
    };
    let sdk: Instruction = px::create_transfer_collateral_ix(sdk_params().build().unwrap())
        .unwrap()
        .into();
    let mine = ix::transfer_collateral(
        &k.authority,
        &k.trader,
        &k.other_trader,
        &pam,
        index(&k),
        None,
        1_000_000,
    );
    assert_same("TransferCollateral", &mine, &sdk);
    assert_eq!(hex(&mine.data), "9da33f1bf248fb6140420f0000000000");
    assert_eq!(mine.accounts.len(), 9);
    // Global config and the perp asset map are read-only here.
    assert!(!mine.accounts[2].is_writable && !mine.accounts[6].is_writable);

    let sdk_perm: Instruction = px::create_transfer_collateral_ix(
        sdk_params()
            .permission_account(k.permission)
            .build()
            .unwrap(),
    )
    .unwrap()
    .into();
    let mine_perm = ix::transfer_collateral(
        &k.authority,
        &k.trader,
        &k.other_trader,
        &pam,
        index(&k),
        Some(&k.permission),
        1_000_000,
    );
    assert_same("TransferCollateral with permission", &mine_perm, &sdk_perm);

    // Positive control: swapping source and destination is a different instruction.
    assert_ne!(
        ix::transfer_collateral(
            &k.authority,
            &k.other_trader,
            &k.trader,
            &pam,
            index(&k),
            None,
            1_000_000
        ),
        sdk
    );
}

#[test]
fn overflow_arenas_follow_the_headers_like_in_the_sdk() {
    let mut k = keys();
    k.gti.push(label(20));
    k.atb.push(label(21));
    k.atb.push(label(22));
    let order = IocOrder::market(Side::Bid, 5, None);
    let mine = my_market_order(&k, k.user, &order);
    assert_same(
        "PlaceMarketOrder with arenas",
        &mine,
        &sdk_market_order(&k, k.user, &order),
    );
    assert_eq!(mine.accounts.len(), 13);
    assert_eq!(
        TraderIndex::HEADERS_ONLY.global_trader_index,
        &[ids::GLOBAL_TRADER_INDEX_HEADER]
    );
    assert_eq!(
        TraderIndex::HEADERS_ONLY.active_trader_buffer,
        &[ids::ACTIVE_TRADER_BUFFER_HEADER]
    );
}

// ---------------------------------------------------------------------------
// Trader account
// ---------------------------------------------------------------------------

#[test]
fn trader_pda_matches_the_wave2_derivation() {
    let authority = label(1);
    for (pda_index, sub) in [(0u8, 0u8), (0, 1), (0, 100), (1, 0)] {
        let expected = Pubkey::find_program_address(
            &[b"trader", authority.as_ref(), [pda_index, sub].as_ref()],
            &px::PROD_PHOENIX_PROGRAM_ID,
        );
        assert_eq!(
            trader::find_trader_account(&authority, pda_index, sub),
            expected
        );
    }
    // Positive control: another authority, another account.
    assert_ne!(
        trader::find_trader_account(&authority, 0, 0).0,
        trader::find_trader_account(&label(2), 0, 0).0
    );
}

#[test]
fn trader_header_decoder_matches_the_sdk_layout() {
    use phoenix_rise_accounts::discriminants::PhoenixAccount;
    use phoenix_rise_accounts::trader::TraderHeader as SdkHeader;

    assert_eq!(
        trader::TRADER_ACCOUNT_DISCRIMINANT,
        PhoenixAccount::Trader.discriminant()
    );
    assert_eq!(trader::TRADER_HEADER_LEN, core::mem::size_of::<SdkHeader>());
    assert_eq!(
        trader::PREFERENCE_DISABLE_COLLATERAL_SWEEP,
        phoenix_rise_accounts::trader::TRADER_PREFERENCE_DISABLE_COLLATERAL_SWEEP
    );
    assert_eq!(
        trader::PREFERENCE_DISABLE_POSITION_AUTHORITY_SWAP,
        phoenix_rise_accounts::trader::TraderPreferenceKind::DisablePositionAuthoritySwap.bit()
    );
    assert_eq!(
        trader::CAPABILITY_HOT,
        phoenix_rise_accounts::trader::TRADER_CAPABILITY_HOT
    );
    assert_eq!(
        trader::CAPABILITY_CAN_PLACE_LIMIT,
        phoenix_rise_accounts::trader::TRADER_CAPABILITY_CAN_PLACE_LIMIT
    );
    assert_eq!(
        trader::CAPABILITY_CAN_PLACE_MARKET,
        phoenix_rise_accounts::trader::TRADER_CAPABILITY_CAN_PLACE_MARKET
    );
    assert_eq!(
        trader::CAPABILITY_CAN_RISK_INCREASE,
        phoenix_rise_accounts::trader::TRADER_CAPABILITY_CAN_RISK_INCREASE
    );
    assert_eq!(
        trader::CAPABILITY_CAN_DEPOSIT,
        phoenix_rise_accounts::trader::TRADER_CAPABILITY_CAN_DEPOSIT
    );
    assert_eq!(
        trader::CAPABILITY_CAN_WITHDRAW,
        phoenix_rise_accounts::trader::TRADER_CAPABILITY_CAN_WITHDRAW
    );

    // Build a header through the SDK's own #[repr(C)] struct, every field
    // distinct, then read it back through both decoders.
    let mut sdk: SdkHeader = bytemuck::Zeroable::zeroed();
    sdk.discriminant = PhoenixAccount::Trader.tag();
    sdk.key = [0xa1; 32];
    sdk.authority = [0xb2; 32];
    sdk.trader_state.quote_lot_collateral = phoenix_rise_math::SignedQuoteLots::new(-123_456_789);
    sdk.trader_state.flags = 0x3e;
    sdk.max_positions = 128;
    sdk.trader_preference_bits = 2;
    sdk.position_authority = [0xc3; 32];
    sdk.num_markets_with_splines = 0x0d0e;
    sdk.trader_pda_index = 7;
    sdk.trader_subaccount_index = 9;
    sdk.funding_key = [0xd4; 32];
    sdk.last_deposit_slot = 0x0102_0304_0506_0708;
    sdk.conditional_order_bits = [0xe5; 24];

    let mut account = bytemuck::bytes_of(&sdk).to_vec();
    account.extend_from_slice(&[0u8; 16]); // position map prefix, as in a real account
    let mine = trader::decode_trader_header(&account).unwrap();
    let theirs = SdkHeader::try_read_from_account_bytes(&account).unwrap();

    assert_eq!(mine.key.to_bytes(), *theirs.key());
    assert_eq!(mine.authority.to_bytes(), *theirs.authority());
    assert_eq!(mine.quote_lot_collateral, -123_456_789);
    assert_eq!(mine.capability_flags, theirs.flags());
    assert_eq!(mine.max_positions, theirs.max_positions());
    assert_eq!(mine.preference_bits, theirs.trader_preference_bits());
    assert_eq!(
        mine.position_authority.to_bytes(),
        *theirs.position_authority()
    );
    assert_eq!(mine.pda_index, theirs.trader_pda_index());
    assert_eq!(mine.subaccount_index, theirs.trader_subaccount_index());
    assert_eq!(mine.last_deposit_slot, theirs.last_deposit_slot());
    assert_eq!(
        mine.position_authority_swap_disabled(),
        theirs.disable_position_authority_swap()
    );
    assert!(mine.position_authority_swap_disabled());
    assert!(mine.is_delegated());
    assert!(mine.has_capabilities(0x3c));
    assert!(!mine.has_capabilities(0x3f));

    // Positive controls: clearing bit 1 is seen by both decoders, and the two
    // error paths trigger.
    sdk.trader_preference_bits = 1;
    let cleared = bytemuck::bytes_of(&sdk).to_vec();
    assert!(!trader::decode_trader_header(&cleared)
        .unwrap()
        .position_authority_swap_disabled());
    assert!(!SdkHeader::try_read_from_account_bytes(&cleared)
        .unwrap()
        .disable_position_authority_swap());
    assert_eq!(
        trader::decode_trader_header(&account[..trader::TRADER_HEADER_LEN - 1]),
        Err(trader::TraderHeaderError::TooShort)
    );
    let mut wrong = account.clone();
    wrong[0] ^= 0xff;
    assert_eq!(
        trader::decode_trader_header(&wrong),
        Err(trader::TraderHeaderError::WrongDiscriminant)
    );
    assert!(SdkHeader::try_read_from_account_bytes(&wrong).is_err());
}
