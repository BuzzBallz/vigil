//! The guarded launch (`scripts/mainnet/GUARDED-LAUNCH.md`, sections 4 to 7)
//! rehearsed through the tool's own command functions on a LiteSVM world
//! built from a snapshot of mainnet's state (`support::mainnet`): the real
//! TSLA perp entry, order book and spline collection, the real TSLAx
//! Token-2022 mint, the two Phoenix trader accounts registered for the owner
//! on 2 Dec (the first mainnet check, `scripts/g0-mainnet`), Ember's state and vault, the USDC and PhUSD mints, the
//! programs mainnet ran at the snapshot and its feature gates.
//!
//! As the owner's address, "signed" without a key (the world does not verify
//! signatures), with every transaction held to the 1,232-byte packet limit
//! and Vigil's lookup table of 5.4 in place. Two sizes: (a) the agreed one
//! and (b) one that fits a wallet of about 25 USDC in all. Three more tests
//! run, on the same world after the launch's borrow, what the launch does
//! not exercise: `liquidate` with the hedge trim, `sweep`, and `view_health`
//! through the tool's reads.
//!
//! Nothing here touches the network: the snapshot is committed. Print the
//! per-step table with `-- --nocapture`. Nothing moves the clock unless a
//! step says so; nothing writes a price, a market parameter or a trader
//! account.

mod support;

use solana_pubkey::Pubkey;
use support::mainnet::{run, MainnetWorld, Ran};
use support::{lookup_table_bytes, temp_dir, vigil_table_addresses, TablePosition};
use vigil::state::{Asset, MarginAccount, Pool};
use vigil_cli::commands::{admin, borrower, keeper, lender, read, trade};
use vigil_cli::config::Config;
use vigil_cli::error::{CliError, CliResult};
use vigil_cli::pipeline::{Action, Env, Outcome};
use vigil_ix::MarginKeys;

const USDC: u64 = 1_000_000;
const WAD: u128 = 1_000_000_000_000_000_000;
const FEE: u64 = 5_000;
/// `VIGIL_MAX_USDC_PER_COMMAND` of the runbook.
const CEILING: u64 = 26 * USDC;
/// Phoenix's withdrawal fee on mainnet, in USDC atoms (read from the snapshot below).
const WITHDRAW_QUEUE_FEE_OFFSET: usize = 64;
const GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET: usize = 512;

/// One size of the launch.
#[derive(Clone, Copy, Debug)]
struct Size {
    name: &'static str,
    /// USDC the wallet holds before section 4.
    wallet_usdc: u64,
    /// SOL the wallet holds before section 4 (the runbook's figure).
    wallet_lamports: u64,
    lend: u64,
    /// Both debt caps.
    debt_cap: u64,
    borrow: u64,
    /// The collateral's target value in micro-USD.
    deposit_usd: u64,
    floor_bps: u16,
    /// Lots of the native trade (5.6, 7.1).
    trade_lots: u64,
    /// What the trading account repays in 7.2 (the rest from the wallet).
    repay_from_trade: u64,
}

/// (a) the agreed size (GUARDED-LAUNCH.md section 1).
const SIZE_A: Size = Size {
    name: "a",
    wallet_usdc: 28 * USDC,
    wallet_lamports: 30_000_000,
    lend: 25 * USDC,
    debt_cap: 11 * USDC,
    borrow: 10 * USDC,
    deposit_usd: 25 * USDC,
    floor_bps: 2_500,
    trade_lots: 2,
    repay_from_trade: 9 * USDC,
};

/// (b) a wallet of about 25 USDC in all: about 11 of it spent on TSLAx
/// outside the runbook, 14 left; 12 lent, 4 borrowed, a floor that keeps the
/// hedge's margin above Phoenix's 0.50 USDC withdrawal fee.
const SIZE_B: Size = Size {
    name: "b",
    wallet_usdc: 14 * USDC,
    wallet_lamports: 30_000_000,
    lend: 12 * USDC,
    debt_cap: 5_500_000,
    borrow: 4 * USDC,
    deposit_usd: 11 * USDC,
    floor_bps: 5_000,
    trade_lots: 2,
    repay_from_trade: 3 * USDC,
};

/// One step's record: the report's table row.
#[derive(Clone, Debug)]
struct Step {
    section: &'static str,
    label: String,
    accepted: bool,
    error: Option<String>,
    log_tail: Vec<String>,
    units: Option<u64>,
    limit: Option<u64>,
    wire: Option<usize>,
    version: Option<&'static str>,
    changes: String,
    /// The owner's lamports after the step.
    lamports_after: u64,
}

struct Rehearsal {
    w: MainnetWorld,
    config: Config,
    owner: Pubkey,
    size: Size,
    steps: Vec<Step>,
    receipts: std::path::PathBuf,
    /// Lamports the lookup table took (rent and 2 fees), as `lut` would.
    table_cost: u64,
}

fn limit_of(out: &str) -> Option<u64> {
    out.lines()
        .find(|l| l.starts_with("compute-unit limit"))
        .and_then(|l| l.split(':').nth(1)?.split_whitespace().next()?.parse().ok())
}

fn changes_of(receipt: &serde_json::Value) -> String {
    receipt["simulationBeforeSigning"]["balanceChanges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["delta"] != "0")
        .map(|c| {
            format!(
                "{} {}{}",
                c["label"].as_str().unwrap_or("?"),
                c["delta"].as_str().unwrap_or("?"),
                match c["unit"].as_str() {
                    Some("SOL") => " lamports",
                    Some("USDC") => " USDC atoms",
                    _ => " raw",
                }
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

impl Rehearsal {
    fn new(size: Size) -> Self {
        let mut w = MainnetWorld::load();
        let owner = w.owner;
        let net = w.network();
        // The owner's two token accounts, created by the real Associated
        // Token Account program (as acquiring the tokens would), then their
        // amounts written: he holds neither token today.
        w.setup(
            &owner,
            &[
                vigil_ix::create_ata_idempotent(&owner, &owner, &net.usdc_mint),
                vigil_ix::create_ata_idempotent_for(&owner, &owner, &w.mint, &w.token_program),
            ],
        );
        let usdc = vigil_ix::associated_token_address(&owner, &net.usdc_mint);
        w.set_token_amount(&usdc, size.wallet_usdc);
        w.set_lamports(&owner, size.wallet_lamports);
        let receipts = temp_dir(&format!("mainnet-{}", size.name));
        let config = w.config(&owner, CEILING, &receipts);
        Self {
            w,
            config,
            owner,
            size,
            steps: Vec::new(),
            receipts,
            table_cost: 0,
        }
    }

    fn record(&mut self, section: &'static str, label: &str, ran: &Ran) {
        let last = ran.sent.last().or(ran.simulated.last());
        let mut step = Step {
            section,
            label: label.to_string(),
            accepted: false,
            error: None,
            log_tail: Vec::new(),
            units: last.and_then(|m| m.units),
            limit: limit_of(&ran.out),
            wire: last.map(|m| m.wire_bytes),
            version: last.map(|m| m.version),
            changes: String::new(),
            lamports_after: self.w.lamports(&self.owner),
        };
        match &ran.result {
            Ok(o) => {
                step.accepted = true;
                if let Some(r) = &o.receipt {
                    step.changes = changes_of(r);
                    step.units = r["transaction"]["computeUnitsConsumed"].as_u64();
                }
            }
            Err(e) => {
                step.error = Some(e.to_string());
                let logs = match e {
                    CliError::SimulationFailed { logs, .. } => logs.clone(),
                    _ => last.map(|m| m.logs.clone()).unwrap_or_default(),
                };
                step.log_tail = logs.iter().rev().take(8).rev().cloned().collect();
            }
        }
        self.steps.push(step);
    }

    /// Send one command through the tool; record it either way.
    fn send(
        &mut self,
        section: &'static str,
        label: &str,
        build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>,
    ) -> bool {
        let ran = run(&mut self.w, &self.config, true, build);
        if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
            println!("{}", ran.out);
        }
        self.record(section, label, &ran);
        ran.result.is_ok()
    }

    /// A dry run (nothing sent); recorded with the step it checks.
    fn dry(
        &mut self,
        section: &'static str,
        label: &str,
        build: impl FnOnce(&mut Env<'_>) -> CliResult<Action>,
    ) -> CliResult<Outcome> {
        let before = self.w.slot();
        let ran = run(&mut self.w, &self.config, false, build);
        assert_eq!(self.w.slot(), before);
        self.record(section, label, &ran);
        ran.result
    }

    fn net(&self) -> vigil_ix::Network {
        self.w.network()
    }

    fn keys(&self) -> MarginKeys {
        MarginKeys::derive(&self.net().pool().pool, &self.owner)
    }

    fn read<T: anchor_lang::AccountDeserialize>(&self, key: &Pubkey) -> T {
        let data = self.w.account_data(key);
        T::try_deserialize(&mut data.as_slice()).expect("decodes")
    }

    fn pool(&self) -> Pool {
        self.read(&self.net().pool().pool)
    }

    fn margin(&self) -> MarginAccount {
        self.read(&self.keys().margin_account)
    }

    fn asset(&self) -> Asset {
        self.read(&vigil_ix::asset_address(
            &self.net().pool().pool,
            &self.w.mint,
        ))
    }

    fn debt(&self) -> u64 {
        let index = self.pool().ledger.borrow_index;
        u64::try_from((self.margin().debt_shares * index).div_ceil(WAD)).expect("debt")
    }

    fn wallet_usdc(&self) -> u64 {
        self.w.token_amount(&vigil_ix::associated_token_address(
            &self.owner,
            &self.net().usdc_mint,
        ))
    }

    fn wallet_tokens(&self) -> u64 {
        self.w.token_amount(&vigil_ix::associated_token_address_for(
            &self.owner,
            &self.w.mint,
            &self.w.token_program,
        ))
    }

    fn vault(&self) -> u64 {
        self.w.token_amount(&self.net().pool().usdc_vault)
    }

    fn entry(&self) -> phoenix_cpi::PerpPriceEntry {
        let map = self.w.account_data(&self.net().perp_asset_map);
        phoenix_cpi::decode_perp_entry(&map, self.w.perp_index).expect("TSLA entry")
    }

    fn short(&self) -> i64 {
        phoenix_cpi::trader_base_lots(
            &self.w.account_data(&self.keys().hedge_trader),
            self.entry().asset_id,
        )
        .expect("hedge map")
    }

    fn trader_cash(&self, key: &Pubkey) -> i64 {
        phoenix_cpi::decode_trader_header(&self.w.account_data(key))
            .expect("trader")
            .quote_lot_collateral
    }

    /// The deposit for `deposit_usd` at Phoenix's median oracle with the
    /// mint's multiplier now, as the runbook computes it, and the escrow cap
    /// (the deposit rounded up to 0.001 token).
    fn deposit_and_cap(&self) -> (u64, u64, u64) {
        let mint = self.w.account_data(&self.w.mint);
        let info = vigil::token_ext::parse_mint(&mint, true).expect("the TSLAx mint parses");
        let now = support::mainnet::clock(&self.w.svm).unix_timestamp;
        let multiplier =
            vigil::token_ext::effective_multiplier(info.scaled_ui_amount.as_ref(), now)
                .expect("multiplier");
        let e = self.entry();
        let price = e.micro_usd_per_unit(e.median_spot_ticks()).expect("price");
        let scale = 10u128.pow(u32::from(info.decimals));
        // value = raw · price · multiplier / 1e12 / 10^d  >=  deposit_usd
        let raw = (u128::from(self.size.deposit_usd) * 1_000_000_000_000u128 * scale)
            .div_ceil(u128::from(price) * u128::from(multiplier));
        let raw = u64::try_from(raw).expect("raw");
        let cap = raw.div_ceil(100_000) * 100_000;
        (raw, cap, multiplier)
    }

    /// Vigil's lookup table for this owner and TSLAx, as `lut` creates it
    /// (5.4): the TypeScript tool's 37 addresses, authority the owner,
    /// extended one slot ago; its rent and two fees are taken from the
    /// wallet, as `lut --send` would.
    fn install_table(&mut self) -> Pubkey {
        let net = self.net();
        let position = TablePosition::derive(
            &net,
            &self.owner,
            &self.w.mint,
            &self.w.token_program,
            &self.w.orderbook,
            &self.w.spline,
        );
        let owner_usdc = vigil_ix::associated_token_address(&self.owner, &net.usdc_mint);
        let addresses = vigil_table_addresses(&net, &self.owner, &[position], &owner_usdc);
        assert_eq!(
            addresses.len(),
            37,
            "the TypeScript tool's 37 for one position"
        );
        let slot = self.w.slot();
        let data = lookup_table_bytes(
            Some(&self.owner),
            vigil_cli::transaction::LOOKUP_TABLE_ACTIVE,
            slot - 1,
            0,
            &addresses,
        );
        let rent = self.w.svm.minimum_balance_for_rent_exemption(data.len());
        let key = Pubkey::new_unique();
        self.w.set_account(
            key,
            solana_account::Account {
                lamports: rent,
                data,
                owner: vigil_cli::transaction::ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
                executable: false,
                rent_epoch: 0,
            },
        );
        self.table_cost = rent + 2 * FEE;
        let lamports = self.w.lamports(&self.owner);
        self.w.set_lamports(&self.owner, lamports - self.table_cost);
        self.config.lookup_table = Some(key);
        key
    }

    fn limit_usd(&self, factor_bps: u64) -> String {
        let e = self.entry();
        let mark = e.micro_usd_per_unit(e.mark.ticks).expect("mark");
        // Rounded to the cent, up for a buy limit, down for a sell limit.
        let cents = u128::from(mark) * u128::from(factor_bps) / 10_000 / 10_000;
        let cents = if factor_bps > 10_000 {
            cents + 1
        } else {
            cents
        };
        format!("{}.{:02}", cents / 100, cents % 100)
    }

    fn print(&self) {
        for s in &self.steps {
            println!(
                "STEP | {} | {} | {} | {} | cu {} of {} | {} bytes {} | wallet {} lamports | {}{}",
                self.size.name,
                s.section,
                s.label,
                if s.accepted { "ACCEPTED" } else { "REFUSED" },
                s.units.map_or("-".into(), |u| u.to_string()),
                s.limit.map_or("-".into(), |u| u.to_string()),
                s.wire.map_or("-".into(), |u| u.to_string()),
                s.version.unwrap_or("-"),
                s.lamports_after,
                s.changes,
                s.error
                    .as_ref()
                    .map(|e| format!(
                        " | ERROR {} | LOGS {}",
                        e.lines().next().unwrap_or(""),
                        s.log_tail.join(" / ")
                    ))
                    .unwrap_or_default()
            );
        }
    }

    fn require(&self, label: &str) {
        let refused: Vec<String> = self
            .steps
            .iter()
            .filter(|s| !s.accepted && !s.label.starts_with("expect refusal"))
            .map(|s| {
                format!(
                    "{} {}: {}",
                    s.section,
                    s.label,
                    s.error.clone().unwrap_or_default()
                )
            })
            .collect();
        assert!(
            refused.is_empty(),
            "{label}: refused steps:\n{}",
            refused.join("\n")
        );
    }
}

/// Sections 4 and 5 up to the borrow (and the native buy when `trade`).
/// Returns the deposit's raw amount.
fn bootstrap_and_borrow(r: &mut Rehearsal, trade_too: bool) -> u64 {
    let s = r.size;
    let owner = r.owner;
    r.send("4.1", "init-pool", admin::init_pool);
    r.send("4.2", "set-lending", |env| {
        admin::set_lending(
            env,
            &admin::LendingArgs {
                max_total_lent: Some(s.lend),
                max_total_debt: Some(s.debt_cap),
                max_debt_per_account: Some(s.debt_cap),
                ..Default::default()
            },
        )
    });
    r.send("4.3", "init-calendar", admin::init_calendar);
    let (raw, cap, _) = r.deposit_and_cap();
    let cap_text = vigil_cli::units::format_decimal(u128::from(cap), 8);
    r.send(
        "4.4",
        &format!("list-asset TSLAx --cap {cap_text}"),
        |env| admin::list_asset(env, "TSLAx", None, &cap_text),
    );
    r.send("4.4", "set-weights TSLAx", |env| {
        admin::set_weights(env, "TSLAx", 100, 0)
    });
    r.send("4.5", "allow <WALLET>", |env| admin::allow(env, &owner));
    let lend = vigil_cli::units::format_decimal(u128::from(s.lend), 6);
    r.send("4.6", &format!("lend {lend}"), |env| {
        lender::lend(env, &lend)
    });
    r.send("5.1", "open-account", borrower::open_account);
    r.send("5.2", "link-phoenix", borrower::link_phoenix);
    // The wallet's TSLAx: what it acquired outside the runbook.
    let ata = vigil_ix::associated_token_address_for(&owner, &r.w.mint, &r.w.token_program);
    r.w.set_token_amount(&ata, raw);
    let amount = vigil_cli::units::format_decimal(u128::from(raw), 8);
    r.send("5.3", &format!("deposit TSLAx {amount}"), |env| {
        borrower::deposit(env, "TSLAx", &amount)
    });
    r.install_table();
    let borrow = vigil_cli::units::format_decimal(u128::from(s.borrow), 6);
    r.send("5.5", &format!("borrow {borrow}"), |env| {
        borrower::borrow(env, &borrow)
    });
    if trade_too {
        let limit = r.limit_usd(10_100);
        let lots = s.trade_lots;
        r.send(
            "5.6",
            &format!("trade TSLA --side buy --lots {lots} --limit-usd {limit}"),
            |env| {
                trade::trade(
                    env,
                    "TSLA",
                    true,
                    lots,
                    trade::Limit::Usd(limit.clone()),
                    false,
                )
            },
        );
    }
    raw
}

fn the_launch(size: Size) {
    let mut r = Rehearsal::new(size);
    let owner = r.owner;
    let lamports_start = r.w.lamports(&owner);
    let usdc_start = r.wallet_usdc();
    let ember_start = r.w.token_amount(&phoenix_cpi::EMBER_VAULT);
    let raw = bootstrap_and_borrow(&mut r, true);
    let tokens_start = raw;

    // 6. The hedge.
    let floor = size.floor_bps;
    r.send("6.1", &format!("set-hedge-floor TSLAx {floor}"), |env| {
        borrower::set_hedge_floor(env, "TSLAx", floor)
    });
    let (debt0, vault0) = (r.debt(), r.vault());
    r.send("6.2", "rebalance-hedge (open)", |env| {
        keeper::rebalance_hedge(env, &owner, "TSLAx")
    });
    let lots = -r.short();
    let margin_out = vault0.saturating_sub(r.vault());
    let margin_debt = r.debt().saturating_sub(debt0);
    let hedge_cash = r.trader_cash(&r.keys().hedge_trader);
    let again = r.dry(
        "6.3",
        "expect refusal: rebalance-hedge again (nothing to do)",
        |env| keeper::rebalance_hedge(env, &owner, "TSLAx"),
    );
    let nothing = matches!(&again, Err(CliError::SimulationFailed { error, .. }) if error.contains("NothingToRebalance"));
    r.send("6.4", "set-hedge-floor TSLAx 0", |env| {
        borrower::set_hedge_floor(env, "TSLAx", 0)
    });
    let (debt1, vault1) = (r.debt(), r.vault());
    r.send("6.4", "rebalance-hedge (release)", |env| {
        keeper::rebalance_hedge(env, &owner, "TSLAx")
    });
    let returned = r.vault().saturating_sub(vault1);
    let debt_fell = debt1.saturating_sub(r.debt());
    let hedge_cash_after_release = r.trader_cash(&r.keys().hedge_trader);

    // 7. Wind-down.
    let limit = r.limit_usd(9_900);
    let lots_trade = size.trade_lots;
    r.send(
        "7.1",
        &format!("trade TSLA --side sell --lots {lots_trade} --limit-usd {limit} --reduce-only"),
        |env| {
            trade::trade(
                env,
                "TSLA",
                false,
                lots_trade,
                trade::Limit::Usd(limit.clone()),
                true,
            )
        },
    );
    let trade_cash_closed = r.trader_cash(&r.keys().trade_trader);
    let debt_before_repay = r.debt();
    let from_trade = vigil_cli::units::format_decimal(u128::from(size.repay_from_trade), 6);
    r.send("7.2", &format!("repay {from_trade} --from trade"), |env| {
        borrower::repay(env, &from_trade, true)
    });
    let trade_cash_after_repay = r.trader_cash(&r.keys().trade_trader);
    let wallet_before = r.wallet_usdc();
    r.send("7.2", "repay all", |env| borrower::repay(env, "all", false));
    let repaid_from_wallet = wallet_before.saturating_sub(r.wallet_usdc());
    let wallet_before_cash = r.wallet_usdc();
    r.send("7.3", "withdraw-cash all", |env| {
        borrower::withdraw_cash(env, "all")
    });
    let cash_back = r.wallet_usdc().saturating_sub(wallet_before_cash);
    r.send("7.4", "withdraw TSLAx all", |env| {
        borrower::withdraw(env, "TSLAx", "all")
    });
    let wallet_before_redeem = r.wallet_usdc();
    r.send("7.6", "redeem all", |env| lender::redeem(env, "all"));
    let redeemed = r.wallet_usdc().saturating_sub(wallet_before_redeem);
    r.send("7.7", "revoke <WALLET>", |env| admin::revoke(env, &owner));

    r.print();
    let pool = r.pool();
    let vault_end = r.vault();
    let reserve = u64::try_from(pool.ledger.reserve_scaled / WAD).unwrap_or(0);
    let ember_net = r.w.token_amount(&phoenix_cpi::EMBER_VAULT) as i128 - ember_start as i128;
    let usdc_end = r.wallet_usdc();
    let lamports_end = r.w.lamports(&owner);
    let sent = r
        .steps
        .iter()
        .filter(|s| s.accepted && !s.label.starts_with("expect"))
        .count() as u64;
    println!(
        "MAINNET {} | deposit raw {raw} | hedge lots {lots} | margin out {margin_out} | margin booked {margin_debt} | hedge cash after open {hedge_cash} | \
         again NothingToRebalance {nothing} | release returned {returned} | debt fell {debt_fell} | trade cash after close {trade_cash_closed} | \
         debt before repay {debt_before_repay} | trade cash after repay {trade_cash_after_repay} | repaid from wallet {repaid_from_wallet} | \
         cash back {cash_back} | redeemed {redeemed} | vault left {vault_end} (reserve {reserve}) | Ember net {ember_net} | \
         wallet USDC {usdc_end} of {usdc_start} | TSLAx {} of {tokens_start} | lamports {lamports_end} of {lamports_start} (table {}) | transactions {sent}",
        size.name,
        r.wallet_tokens(),
        r.table_cost
    );
    let fee_atoms = u64::from_le_bytes(
        r.w.account_data(&r.net().withdraw_queue)
            [WITHDRAW_QUEUE_FEE_OFFSET..WITHDRAW_QUEUE_FEE_OFFSET + 8]
            .try_into()
            .expect("8 bytes"),
    );
    let cooldown = u64::from_le_bytes(
        r.w.account_data(&phoenix_cpi::PHOENIX_GLOBAL_CONFIG)
            [GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET..GLOBAL_CONFIG_DEPOSIT_COOLDOWN_OFFSET + 8]
            .try_into()
            .expect("8 bytes"),
    );
    println!("PHOENIX | withdrawal fee {fee_atoms} quote lots | deposit cooldown {cooldown} slots | notes {:?}", r.w.notes);

    // The market the launch met, and the mint's multiplier.
    let e = r.entry();
    let asset = r.asset();
    println!(
        "MARKET {} | slot {} unix {} | TSLA entry {} asset id {} | mark {} median oracle {} micro-USD per share | lot {} base-lot decimals {} tick {} | multiplier {} (1e12 = 1) | escrow cap raw {} | min wallet lamports {}",
        size.name,
        r.w.slot(),
        support::mainnet::clock(&r.w.svm).unix_timestamp,
        r.w.perp_index,
        e.asset_id,
        e.micro_usd_per_unit(e.mark.ticks).unwrap_or(0),
        e.micro_usd_per_unit(e.median_spot_ticks()).unwrap_or(0),
        e.micro_usd_per_unit(e.mark.ticks).unwrap_or(0) / 1_000,
        e.base_lot_decimals,
        e.tick_size,
        asset.last_multiplier,
        asset.cap_raw,
        r.steps.iter().map(|s| s.lamports_after).min().unwrap_or(0)
    );

    r.require(&format!("size {}", size.name));
    // The lamports: one fee per transaction, the table's rent and fees, and
    // the rent of the accounts no instruction closes, at mainnet's rate.
    let pool_keys = r.net().pool();
    let keys = r.keys();
    let mut rent_locked = 0;
    for (name, key) in [
        ("pool", pool_keys.pool),
        ("USDC vault", pool_keys.usdc_vault),
        ("PhUSD transit", pool_keys.phusd_transit),
        ("calendar", vigil_ix::calendar_address(&pool_keys.pool)),
        ("asset", vigil_ix::asset_address(&pool_keys.pool, &r.w.mint)),
        (
            "lender position",
            vigil_ix::lender_position_address(&pool_keys.pool, &owner),
        ),
        ("margin account", keys.margin_account),
        ("trade PhUSD", keys.trade_phusd),
        (
            "escrow",
            vigil_ix::escrow_address(&keys.margin_account, &r.w.mint),
        ),
        (
            "hedge PhUSD",
            vigil_ix::hedge_phusd_address(&keys.margin_account),
        ),
    ] {
        let a = r.w.account(&key).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            a.lamports,
            (a.data.len() as u64 + 128) * 5_080,
            "{name}: mainnet's rent rate of the snapshot"
        );
        rent_locked += a.lamports;
    }
    assert_eq!(
        lamports_start - lamports_end,
        sent * FEE + r.table_cost + rent_locked,
        "the wallet's lamports reconcile to the lamport"
    );
    println!(
        "LAMPORTS {} | fees {} | table {} | rent locked {rent_locked}",
        size.name,
        sent * FEE,
        r.table_cost
    );
    // The reconciliation, as the fixture rehearsal's.
    assert!(nothing, "a second rebalance has nothing to do");
    assert!(lots > 0, "a hedge was opened");
    assert_eq!(margin_out, margin_debt, "the margin left the pool as debt");
    assert_eq!(
        returned, debt_fell,
        "the release's return paid the debt down"
    );
    assert_eq!(
        hedge_cash_after_release, 0,
        "the release returned all the hedge's cash"
    );
    assert_eq!(
        r.trader_cash(&r.keys().trade_trader),
        0,
        "the trading account is empty"
    );
    assert_eq!(r.debt(), 0, "no debt left");
    assert_eq!(r.short(), 0, "no short left");
    assert_eq!(r.wallet_tokens(), tokens_start, "every TSLAx raw unit back");
    assert_eq!(
        pool.ledger.cash, vault_end,
        "the books hold exactly the vault"
    );
    assert_eq!(
        i128::from(usdc_start) - i128::from(usdc_end),
        i128::from(vault_end) + ember_net,
        "the wallet's USDC reconciles to the atom with the vault and Phoenix's net intake"
    );
    let _ = std::fs::remove_dir_all(&r.receipts);
}

#[test]
fn size_a_the_agreed_launch_runs_on_mainnet_state() {
    the_launch(SIZE_A);
}

#[test]
fn size_b_a_launch_for_a_25_usdc_wallet_runs_on_mainnet_state() {
    the_launch(SIZE_B);
}

/// The calibration with TSLAx's weights lowered (every row and tier to
/// 25% initial / 30% maintenance, hedged 30% / 34%), as a new version: what
/// an admin would write to make the account unhealthy without touching a
/// price.
fn lowered_calibration(dir: &std::path::Path) -> std::path::PathBuf {
    let path = vigil_cli::config::repo_root().join("risk/out/risk-params.json");
    let mut file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("calibration")).expect("JSON");
    let version = file["hashed"]["params_version"].as_u64().expect("version");
    file["hashed"]["params_version"] = serde_json::json!(version + 1);
    for asset in file["hashed"]["assets"].as_array_mut().expect("assets") {
        if asset["token"] != "TSLAx" {
            continue;
        }
        for row in asset["weight_table"]["rows"].as_array_mut().expect("rows") {
            for tier in row["tiers"].as_array_mut().expect("tiers") {
                tier["initial"] = serde_json::json!(2_500);
                tier["maintenance"] = serde_json::json!(3_000);
            }
            row["hedged"]["initial"] = serde_json::json!(3_000);
            row["hedged"]["maintenance"] = serde_json::json!(3_400);
        }
    }
    let digest: [u8; 32] =
        <sha2::Sha256 as sha2::Digest>::digest(file["hashed"].to_string().as_bytes()).into();
    file["hash"]["bytes32"] = serde_json::json!(digest.to_vec());
    file["hash"]["hex"] = serde_json::json!(vigil_cli::config::encode_hex(&digest));
    let out = dir.join("risk-params-lowered.json");
    std::fs::write(&out, file.to_string()).expect("write");
    out
}

/// A key that liquidates: SOL, 26 USDC, its own configuration.
fn liquidator(r: &mut Rehearsal) -> (Pubkey, Config) {
    let key = Pubkey::new_unique();
    r.w.set_lamports(&key, 1_000_000_000);
    let net = r.net();
    r.w.setup(
        &key,
        &[vigil_ix::create_ata_idempotent(&key, &key, &net.usdc_mint)],
    );
    r.w.set_token_amount(
        &vigil_ix::associated_token_address(&key, &net.usdc_mint),
        26 * USDC,
    );
    let mut config = r.w.config(&key, CEILING, &r.receipts);
    config.lookup_table = r.config.lookup_table;
    (key, config)
}

#[test]
fn after_the_hedge_liquidate_with_the_trim_requested_runs_on_mainnet_state() {
    let mut r = Rehearsal::new(SIZE_A);
    let owner = r.owner;
    bootstrap_and_borrow(&mut r, false);
    let floor = SIZE_A.floor_bps;
    r.send("6.1", "set-hedge-floor TSLAx 2500", |env| {
        borrower::set_hedge_floor(env, "TSLAx", floor)
    });
    r.send("6.2", "rebalance-hedge (open)", |env| {
        keeper::rebalance_hedge(env, &owner, "TSLAx")
    });
    let short_before = r.short();
    // Weights lowered through the admin command, from a new calibration file.
    let lowered = lowered_calibration(&r.receipts);
    r.config.risk_params_path = lowered;
    r.send(
        "8",
        "set-weights TSLAx (lowered calibration, version + 1)",
        |env| admin::set_weights(env, "TSLAx", 100, 0),
    );
    let health = {
        let mut cluster = support::mainnet::SnapshotCluster::new(&mut r.w);
        let mut out = Vec::new();
        let mut env = Env::connect(&r.config, &mut cluster, &mut out).expect("env");
        read::status(&mut env, Some(owner)).map(|v| v["health"].clone())
    };
    println!("HEALTH after lowering: {health:?}");
    let (liq, liq_config) = liquidator(&mut r);
    let debt_start = r.debt();
    // `liquidate --repay cap`, trim requested, again and again until the
    // program refuses: each one's trim is kept only when the program has a
    // hedge to rebalance after it.
    let mut trims = Vec::new();
    let mut last_error = None;
    for round in 1..=8 {
        let debt_before = r.debt();
        let escrow_before = r.margin().positions[0].amount;
        let short_before = r.short();
        let ran = run(&mut r.w, &liq_config, true, |env| {
            keeper::liquidate(env, &owner, "TSLAx", keeper::Repay::Cap, true, 0)
        });
        if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
            println!("{}", ran.out);
        }
        let trim = ran
            .result
            .as_ref()
            .ok()
            .and_then(|o| o.receipt.as_ref())
            .and_then(|rc| rc["arguments"]["trim"].as_bool());
        let note = ran
            .out
            .lines()
            .find(|l| l.starts_with("hedge short"))
            .unwrap_or("")
            .to_string();
        if let Err(e) = &ran.result {
            last_error = Some(e.to_string());
            // The refusal that ends the loop is recorded, not required.
            r.record(
                "8",
                &format!("expect refusal: liquidate round {round}"),
                &ran,
            );
            break;
        }
        r.record(
            "8",
            &format!("liquidate --repay cap round {round} (trim requested)"),
            &ran,
        );
        trims.push(trim);
        println!(
            "LIQUIDATE {round} | trim {trim:?} ({note}) | short {short_before} -> {} | debt {debt_before} -> {} | escrow {escrow_before} -> {}",
            r.short(),
            r.debt(),
            r.margin().positions[0].amount
        );
    }
    let liq_tokens = r.w.token_amount(&vigil_ix::associated_token_address_for(
        &liq,
        &r.w.mint,
        &r.w.token_program,
    ));
    println!(
        "LIQUIDATE | short before {short_before} after {} | debt {debt_start} -> {} | liquidator TSLAx {liq_tokens} | ended by {last_error:?}",
        r.short(),
        r.debt()
    );
    r.print();
    r.require("liquidate");
    assert!(!trims.is_empty(), "at least one liquidation");
    assert!(r.debt() < debt_start, "the liquidations repaid debt");
    assert!(liq_tokens > 0, "the liquidator received collateral");
    let _ = std::fs::remove_dir_all(&r.receipts);
}

#[test]
fn after_the_borrow_sweep_runs_on_mainnet_state() {
    let mut r = Rehearsal::new(SIZE_A);
    let owner = r.owner;
    bootstrap_and_borrow(&mut r, true);
    let lowered = lowered_calibration(&r.receipts);
    r.config.risk_params_path = lowered;
    r.send(
        "8",
        "set-weights TSLAx (lowered calibration, version + 1)",
        |env| admin::set_weights(env, "TSLAx", 100, 0),
    );
    let (_, keeper_config) = liquidator(&mut r);
    // One step at a time through the tool's own loop, sent.
    let mut cluster = support::mainnet::SnapshotCluster::new(&mut r.w);
    let mut out = Vec::new();
    let result = {
        let mut env = Env::connect(&keeper_config, &mut cluster, &mut out).expect("env");
        let signer = keeper_config.signer.expect("signer");
        let mut source = || support::mainnet::address_only(&signer);
        keeper::sweep(&mut env, &owner, true, &mut source)
    };
    let measures = cluster.sent.clone();
    let simulated = cluster.simulated.clone();
    drop(cluster);
    let text = String::from_utf8_lossy(&out).into_owned();
    if std::env::var_os("VIGIL_CLI_PRINT").is_some() {
        println!("{text}");
    }
    for (i, m) in measures.iter().enumerate() {
        println!(
            "SWEEP sent {i} | cu {:?} | {} bytes {}",
            m.units, m.wire_bytes, m.version
        );
    }
    match &result {
        Ok(outcomes) => println!("SWEEP | {} steps sent", outcomes.len()),
        Err(e) => println!(
            "SWEEP | refused: {e} | last simulated logs: {}",
            simulated
                .last()
                .map(|m| m
                    .logs
                    .iter()
                    .rev()
                    .take(8)
                    .rev()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" / "))
                .unwrap_or_default()
        ),
    }
    let recovery = r.margin().recovery;
    println!("SWEEP | recovery state {recovery:?} | debt {}", r.debt());
    r.print();
    r.require("sweep setup");
    let outcomes = result.expect("the sweep runs");
    assert!(!outcomes.is_empty(), "at least one sweep step was sent");
    let _ = std::fs::remove_dir_all(&r.receipts);
}

#[test]
fn after_the_borrow_view_health_through_the_tool_reads_mainnet_state() {
    let mut r = Rehearsal::new(SIZE_A);
    let owner = r.owner;
    bootstrap_and_borrow(&mut r, false);
    let mut cluster = support::mainnet::SnapshotCluster::new(&mut r.w);
    let mut out = Vec::new();
    let (status, clock) = {
        let mut env = Env::connect(&r.config, &mut cluster, &mut out).expect("env");
        (
            read::status(&mut env, Some(owner)).expect("status"),
            read::clock(&mut env, Some(owner)).expect("clock"),
        )
    };
    let views: Vec<_> = cluster
        .simulated
        .iter()
        .map(|m| (m.units, m.wire_bytes, m.version))
        .collect();
    drop(cluster);
    let text = String::from_utf8_lossy(&out).into_owned();
    println!("{text}");
    println!("VIEWS | {views:?}");
    println!("STATUS JSON | {}", status["health"]);
    println!("CLOCK JSON | {clock}");
    r.print();
    r.require("view_health");
    let health = &status["health"];
    assert_eq!(health["healthy"], true, "healthy after the borrow");
    let debt = health["debt"].as_str().and_then(|d| d.parse::<u64>().ok());
    assert_eq!(debt, Some(SIZE_A.borrow), "the view's debt is the borrow");
    assert!(!views.is_empty(), "view_health was simulated");
    let _ = std::fs::remove_dir_all(&r.receipts);
}

/// The ELF an SVM runs for `program` (trailing zeros removed), if any.
fn loaded_elf(svm: &litesvm::LiteSVM, program: &Pubkey) -> Option<Vec<u8>> {
    let account = svm.get_account(program)?;
    let elf = if account.owner == vigil_ix::BPF_LOADER_UPGRADEABLE_ID {
        let data_key = Pubkey::try_from(account.data.get(4..36)?).ok()?;
        svm.get_account(&data_key)?
            .data
            .get(vigil_ix::PROGRAM_DATA_METADATA_LEN..)?
            .to_vec()
    } else {
        account.data
    };
    Some(vigil_cli::snapshot::trim_zeros(&elf).to_vec())
}

/// The world runs the binaries mainnet ran at the snapshot, not LiteSVM's
/// bundled builds nor stale dumps: for every program of the manifest, the
/// ELF the world executes hashes to mainnet's. Prints how LiteSVM's bundled
/// builds and the pinned Phoenix dumps compare.
#[test]
fn the_world_runs_the_program_builds_mainnet_ran_at_the_snapshot() {
    let w = MainnetWorld::load();
    let bundled = litesvm::LiteSVM::new();
    let programs = w.snap.manifest["programs"]
        .as_array()
        .expect("programs")
        .clone();
    assert_eq!(programs.len(), 9);
    for p in &programs {
        let id: Pubkey = p["programId"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .expect("id");
        let mainnet = p["sha256"].as_str().expect("sha256");
        let loaded = loaded_elf(&w.svm, &id).expect("loaded");
        assert_eq!(
            vigil_cli::snapshot::sha256_hex(&loaded),
            mainnet,
            "{}: the world runs mainnet's build",
            p["label"]
        );
        let litesvm = loaded_elf(&bundled, &id).map(|e| vigil_cli::snapshot::sha256_hex(&e));
        println!(
            "PROGRAM | {} | {id} | mainnet {mainnet} | LiteSVM bundled {} | pinned dump {} | {} bytes",
            p["label"].as_str().unwrap_or("?"),
            litesvm.as_deref().unwrap_or("none"),
            p["pinnedDumpSha256"].as_str().unwrap_or("none"),
            p["elfBytes"]
        );
    }
    // The pinned Eternal dump is the build the world runs: the dumps were
    // refreshed on 2026-12-03, after this snapshot showed that Phoenix had
    // redeployed Eternal and Flight since the dump of 2026-12-01. If Phoenix
    // redeploys again, a later snapshot fails here and says so.
    let pinned = std::fs::read(
        vigil_cli::config::repo_root().join("tests/fixtures/phoenix-mainnet/phoenix_eternal.so"),
    )
    .expect("pinned dump");
    assert_eq!(
        vigil_cli::snapshot::sha256_hex(vigil_cli::snapshot::trim_zeros(&pinned)),
        vigil_cli::snapshot::sha256_hex(
            &loaded_elf(&w.svm, &phoenix_cpi::PHOENIX_PROGRAM_ID).expect("Eternal")
        ),
        "the pinned Eternal dump is the build mainnet ran at the snapshot"
    );
    // The sysvars are mainnet's: the Clock, the Rent (5,080 lamports a byte)
    // and the last restart slot Phoenix's global configuration acknowledges.
    let clock = support::mainnet::clock(&w.svm);
    assert_eq!(clock.slot, w.snap.slot());
    assert_eq!(w.svm.minimum_balance_for_rent_exemption(0), 128 * 5_080);
    let restart: solana_last_restart_slot::LastRestartSlot = w.svm.get_sysvar();
    let config = w.account_data(&phoenix_cpi::PHOENIX_GLOBAL_CONFIG);
    let acknowledged = u64::from_le_bytes(config[1096..1104].try_into().expect("8 bytes"));
    assert_eq!(
        restart.last_restart_slot, acknowledged,
        "Phoenix sees the exchange active"
    );
    println!(
        "SYSVARS | slot {} | unix {} | epoch {} | rent at 0 bytes {} | last restart slot {} | features {}",
        clock.slot,
        clock.unix_timestamp,
        clock.epoch,
        w.svm.minimum_balance_for_rent_exemption(0),
        restart.last_restart_slot,
        w.snap.features.len()
    );
}
