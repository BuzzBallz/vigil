//! `vigil`: the operator command line. See `scripts/mainnet/GUARDED-LAUNCH.md`.
//!
//! Exit codes: 0 done; 1 refused or failed (the message says which check);
//! 2 the configuration is incomplete or invalid (every problem listed).

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use solana_pubkey::Pubkey;
use vigil_cli::commands::{admin, borrower, keeper, lender, plan, read, trade};
use vigil_cli::config::{self, Requirement};
use vigil_cli::error::CliError;
use vigil_cli::log;
use vigil_cli::pipeline::{self, Action, Env};
use vigil_cli::rpc::JsonRpcCluster;
use vigil_cli::signer::SignerSource;
use vigil_cli::units::{parse_usdc, MAINNET_RENT_LAMPORTS_PER_BYTE_2026_12_02};

#[derive(Parser)]
#[command(
    name = "vigil",
    about = "Vigil operator tool: every state-changing command is summarised and simulated; nothing is signed without --send"
)]
struct Cli {
    /// Configuration file (dotenv format); default tools/vigil-cli/.env.
    /// Environment variables of the same names override it.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Print the read commands' data as JSON on stdout too.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone, Copy)]
struct Send {
    /// Sign and send after every check passed (reads VIGIL_KEYPAIR_PATH).
    #[arg(long)]
    send: bool,
}

#[derive(Subcommand)]
enum Command {
    /// The ordered commands of a scenario with their effect and cost (offline).
    Plan {
        /// bootstrap, onboard, hedge or wind-down.
        scenario: String,
        #[arg(long, default_value = "<WALLET>")]
        owner: String,
        #[arg(long, default_value = "TSLAx")]
        token: String,
        /// Rent rate in lamports per byte (mainnet answered 5080 on 2026-12-02; the spec's formula uses 6960).
        #[arg(long, default_value_t = MAINNET_RENT_LAMPORTS_PER_BYTE_2026_12_02)]
        rent_per_byte: u64,
    },
    /// SHA-256 of a local program binary, trailing zeros removed: the value of VIGIL_PROGRAM_SHA256.
    ProgramHash { path: PathBuf },
    /// Compare the deployed binary with VIGIL_PROGRAM_SHA256.
    ProgramCheck,
    /// The program, the pool and an owner's accounts with their health.
    Status {
        #[arg(long)]
        owner: Option<Pubkey>,
    },
    /// Buying power now and under each session override.
    Clock {
        #[arg(long)]
        owner: Option<Pubkey>,
    },
    /// The perp of each calibrated token: price, flags, freshness.
    Markets,
    /// The configuration against the chain (cluster, USDC mint, Phoenix accounts), read only.
    CheckConfig,
    /// Admin: create the pool (upgrade authority only).
    InitPool(Send),
    /// Admin: lending parameters and caps (USDC amounts, bps).
    SetLending {
        #[arg(long)]
        max_total_lent: Option<String>,
        #[arg(long)]
        max_total_debt: Option<String>,
        #[arg(long)]
        max_debt_per_account: Option<String>,
        #[arg(long)]
        max_utilisation_bps: Option<u16>,
        #[arg(long)]
        base_rate_bps: Option<u16>,
        #[arg(long)]
        slope_below_bps: Option<u16>,
        #[arg(long)]
        kink_bps: Option<u16>,
        #[arg(long)]
        slope_above_bps: Option<u16>,
        #[arg(long)]
        reserve_factor_bps: Option<u16>,
        #[arg(long)]
        sweep_slippage_bps: Option<u16>,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: the calendar, from the committed file.
    InitCalendar(Send),
    /// Admin: list a calibrated token (cap in token units).
    ListAsset {
        token: String,
        #[arg(long)]
        cap: String,
        /// Another Phoenix perp symbol than the calibration's.
        #[arg(long)]
        perp: Option<String>,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: a token's weight table and hedge parameters from the calibration.
    SetWeights {
        token: String,
        #[arg(long, default_value_t = 100)]
        max_slippage_bps: u16,
        #[arg(long, default_value_t = 0)]
        rebalance_fee_bps: u16,
        /// Calibration file; default risk/out/risk-params.json. Its hash must be
        /// the canonical one and its version not below the pool's.
        #[arg(long)]
        risk_params: Option<PathBuf>,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: valuation guards of an asset.
    SetGuards {
        token: String,
        #[arg(long)]
        deviation_bps: u16,
        #[arg(long)]
        band_margin_bps: u16,
        #[arg(long)]
        corporate_action_bps: u16,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: an asset's status and deposit cap.
    SetAssetConfig {
        token: String,
        #[arg(long)]
        cap: Option<String>,
        #[arg(long)]
        deposits_paused: Option<bool>,
        #[arg(long)]
        borrowing_frozen: Option<bool>,
        #[arg(long)]
        delisted: Option<bool>,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: allowlist an owner.
    Allow {
        owner: Pubkey,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: remove an owner from the allowlist.
    Revoke {
        owner: Pubkey,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: pool switches.
    SetSwitches {
        #[arg(long)]
        guarded: Option<bool>,
        #[arg(long)]
        deposits_paused: Option<bool>,
        #[arg(long)]
        borrowing_paused: Option<bool>,
        #[command(flatten)]
        send: Send,
    },
    /// Admin: propose a new admin (the default key cancels).
    ProposeAdmin {
        new_admin: Pubkey,
        #[command(flatten)]
        send: Send,
    },
    /// Accept the admin role (the proposed admin signs).
    AcceptAdmin(Send),
    /// Lender: lend USDC.
    Lend {
        amount: String,
        #[command(flatten)]
        send: Send,
    },
    /// Lender: redeem shares (a number or all).
    Redeem {
        shares: String,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: open the margin account.
    OpenAccount(Send),
    /// Borrower: link the two registered Phoenix accounts.
    LinkPhoenix(Send),
    /// Borrower: deposit collateral (token units).
    Deposit {
        token: String,
        amount: String,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: withdraw collateral (token units or all).
    Withdraw {
        token: String,
        amount: String,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: borrow USDC into the trading account.
    Borrow {
        amount: String,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: repay (USDC or all) from the wallet or the trading account.
    Repay {
        amount: String,
        /// wallet or trade.
        #[arg(long, default_value = "wallet")]
        from: String,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: trading-account cash to the wallet (USDC or all).
    WithdrawCash {
        amount: String,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: the carry floor of a position (bps of its value).
    SetHedgeFloor {
        token: String,
        floor_bps: u16,
        #[command(flatten)]
        send: Send,
    },
    /// Borrower: take the delegation back after a sweep.
    RestoreDelegate(Send),
    /// Keeper: accrue the pool.
    Accrue(Send),
    /// Keeper: refresh an asset's multiplier record.
    RefreshAsset {
        token: String,
        #[command(flatten)]
        send: Send,
    },
    /// Keeper: rebalance an owner's hedge of a position.
    RebalanceHedge {
        #[arg(long)]
        owner: Pubkey,
        token: String,
        #[command(flatten)]
        send: Send,
    },
    /// Keeper: sweep an account, step after step, until swept or a step fails.
    Sweep {
        #[arg(long)]
        owner: Pubkey,
        #[command(flatten)]
        send: Send,
    },
    /// Keeper: liquidate a position (repay USDC or cap), with the hedge trim.
    Liquidate {
        #[arg(long)]
        owner: Pubkey,
        token: String,
        #[arg(long)]
        repay: String,
        /// Do not trim the hedge in the same transaction.
        #[arg(long)]
        no_trim: bool,
        /// With `--repay cap`, when the cap is the bound: repay the cap less
        /// this many bps (rounded down, at least 1 atom), because the cap
        /// moves with the price between the probe and the send. 0 repays
        /// the cap exactly; at most 1000.
        #[arg(long, default_value_t = keeper::DEFAULT_CAP_MARGIN_BPS)]
        cap_margin_bps: u16,
        #[command(flatten)]
        send: Send,
    },
    /// Trade natively on Phoenix as the wallet (IOC).
    Trade {
        symbol: String,
        /// buy or sell.
        #[arg(long)]
        side: String,
        #[arg(long)]
        lots: u64,
        #[arg(long)]
        limit_usd: Option<String>,
        #[arg(long)]
        limit_ticks: Option<u64>,
        #[arg(long)]
        reduce_only: bool,
        #[command(flatten)]
        send: Send,
    },
}

impl Command {
    fn requirement(&self) -> Requirement {
        use Command::*;
        let send = |s: &Send| {
            if s.send {
                Requirement::Send
            } else {
                Requirement::DryRun
            }
        };
        match self {
            Plan { .. } | ProgramHash { .. } => Requirement::Offline,
            Status { .. } | Clock { .. } | Markets | CheckConfig => Requirement::Read,
            ProgramCheck => Requirement::ReadProgram,
            InitPool(s) | InitCalendar(s) | AcceptAdmin(s) | OpenAccount(s) | LinkPhoenix(s)
            | RestoreDelegate(s) | Accrue(s) => send(s),
            SetLending { send: s, .. }
            | ListAsset { send: s, .. }
            | SetWeights { send: s, .. }
            | SetGuards { send: s, .. }
            | SetAssetConfig { send: s, .. }
            | Allow { send: s, .. }
            | Revoke { send: s, .. }
            | SetSwitches { send: s, .. }
            | ProposeAdmin { send: s, .. }
            | Lend { send: s, .. }
            | Redeem { send: s, .. }
            | Deposit { send: s, .. }
            | Withdraw { send: s, .. }
            | Borrow { send: s, .. }
            | Repay { send: s, .. }
            | WithdrawCash { send: s, .. }
            | SetHedgeFloor { send: s, .. }
            | RefreshAsset { send: s, .. }
            | RebalanceHedge { send: s, .. }
            | Sweep { send: s, .. }
            | Liquidate { send: s, .. }
            | Trade { send: s, .. } => send(s),
        }
    }
}

fn usdc_opt(v: &Option<String>) -> Result<Option<u64>, CliError> {
    v.as_deref()
        .map(|t| parse_usdc(t).map_err(|e| CliError::Refused(format!("amount: {e}"))))
        .transpose()
}

fn build(env: &mut Env<'_>, command: &Command) -> Result<(Action, bool), CliError> {
    use Command::*;
    Ok(match command {
        InitPool(s) => (admin::init_pool(env)?, s.send),
        SetLending {
            max_total_lent,
            max_total_debt,
            max_debt_per_account,
            max_utilisation_bps,
            base_rate_bps,
            slope_below_bps,
            kink_bps,
            slope_above_bps,
            reserve_factor_bps,
            sweep_slippage_bps,
            send,
        } => {
            let args = admin::LendingArgs {
                max_total_lent: usdc_opt(max_total_lent)?,
                max_total_debt: usdc_opt(max_total_debt)?,
                max_debt_per_account: usdc_opt(max_debt_per_account)?,
                max_utilisation_bps: *max_utilisation_bps,
                base_rate_bps: *base_rate_bps,
                slope_below_bps: *slope_below_bps,
                kink_utilisation_bps: *kink_bps,
                slope_above_bps: *slope_above_bps,
                reserve_factor_bps: *reserve_factor_bps,
                sweep_slippage_bps: *sweep_slippage_bps,
            };
            (admin::set_lending(env, &args)?, send.send)
        }
        InitCalendar(s) => (admin::init_calendar(env)?, s.send),
        ListAsset {
            token,
            cap,
            perp,
            send,
        } => (
            admin::list_asset(env, token, perp.as_deref(), cap)?,
            send.send,
        ),
        SetWeights {
            token,
            max_slippage_bps,
            rebalance_fee_bps,
            risk_params,
            send,
        } => (
            match risk_params {
                Some(path) => admin::set_weights_from(
                    env,
                    token,
                    *max_slippage_bps,
                    *rebalance_fee_bps,
                    path,
                )?,
                None => admin::set_weights(env, token, *max_slippage_bps, *rebalance_fee_bps)?,
            },
            send.send,
        ),
        SetGuards {
            token,
            deviation_bps,
            band_margin_bps,
            corporate_action_bps,
            send,
        } => (
            admin::set_guards(
                env,
                token,
                *deviation_bps,
                *band_margin_bps,
                *corporate_action_bps,
            )?,
            send.send,
        ),
        SetAssetConfig {
            token,
            cap,
            deposits_paused,
            borrowing_frozen,
            delisted,
            send,
        } => (
            admin::set_asset_config(
                env,
                token,
                cap.as_deref(),
                *deposits_paused,
                *borrowing_frozen,
                *delisted,
            )?,
            send.send,
        ),
        Allow { owner, send } => (admin::allow(env, owner)?, send.send),
        Revoke { owner, send } => (admin::revoke(env, owner)?, send.send),
        SetSwitches {
            guarded,
            deposits_paused,
            borrowing_paused,
            send,
        } => (
            admin::set_switches(env, *guarded, *deposits_paused, *borrowing_paused)?,
            send.send,
        ),
        ProposeAdmin { new_admin, send } => (admin::propose_admin(env, new_admin)?, send.send),
        AcceptAdmin(s) => (admin::accept_admin(env)?, s.send),
        Lend { amount, send } => (lender::lend(env, amount)?, send.send),
        Redeem { shares, send } => (lender::redeem(env, shares)?, send.send),
        OpenAccount(s) => (borrower::open_account(env)?, s.send),
        LinkPhoenix(s) => (borrower::link_phoenix(env)?, s.send),
        Deposit {
            token,
            amount,
            send,
        } => (borrower::deposit(env, token, amount)?, send.send),
        Withdraw {
            token,
            amount,
            send,
        } => (borrower::withdraw(env, token, amount)?, send.send),
        Borrow { amount, send } => (borrower::borrow(env, amount)?, send.send),
        Repay { amount, from, send } => {
            let from_trade = match from.as_str() {
                "wallet" => false,
                "trade" => true,
                other => {
                    return Err(CliError::Refused(format!(
                        "--from must be wallet or trade, not {other}"
                    )))
                }
            };
            (borrower::repay(env, amount, from_trade)?, send.send)
        }
        WithdrawCash { amount, send } => (borrower::withdraw_cash(env, amount)?, send.send),
        SetHedgeFloor {
            token,
            floor_bps,
            send,
        } => (
            borrower::set_hedge_floor(env, token, *floor_bps)?,
            send.send,
        ),
        RestoreDelegate(s) => (borrower::restore_delegate(env)?, s.send),
        Accrue(s) => (keeper::accrue(env)?, s.send),
        RefreshAsset { token, send } => (keeper::refresh_asset(env, token)?, send.send),
        RebalanceHedge { owner, token, send } => {
            (keeper::rebalance_hedge(env, owner, token)?, send.send)
        }
        Liquidate {
            owner,
            token,
            repay,
            no_trim,
            cap_margin_bps,
            send,
        } => (
            keeper::liquidate(
                env,
                owner,
                token,
                keeper::parse_repay(repay)?,
                !no_trim,
                *cap_margin_bps,
            )?,
            send.send,
        ),
        Trade {
            symbol,
            side,
            lots,
            limit_usd,
            limit_ticks,
            reduce_only,
            send,
        } => {
            let buy = match side.as_str() {
                "buy" => true,
                "sell" => false,
                other => {
                    return Err(CliError::Refused(format!(
                        "--side must be buy or sell, not {other}"
                    )))
                }
            };
            let limit = match (limit_usd, limit_ticks) {
                (Some(usd), None) => trade::Limit::Usd(usd.clone()),
                (None, Some(t)) => trade::Limit::Ticks(*t),
                _ => {
                    return Err(CliError::Refused(
                        "give exactly one of --limit-usd and --limit-ticks".into(),
                    ))
                }
            };
            (
                trade::trade(env, symbol, buy, *lots, limit, *reduce_only)?,
                send.send,
            )
        }
        Plan { .. }
        | ProgramHash { .. }
        | ProgramCheck
        | Status { .. }
        | Clock { .. }
        | Markets
        | CheckConfig
        | Sweep { .. } => return Err(CliError::Refused("not a single-transaction command".into())),
    })
}

fn run(cli: Cli) -> Result<(), CliError> {
    let req = cli.command.requirement();
    let file = cli
        .config
        .clone()
        .unwrap_or_else(config::default_config_path);
    let source = config::read_source(Some(&file), &|k| std::env::var(k).ok())?;
    let cfg = config::validate(&source, req, std::env::var("HOME").ok())?;
    log::set_level(cfg.log_level);
    let mut stdout = std::io::stdout().lock();

    match &cli.command {
        Command::Plan {
            scenario,
            owner,
            token,
            rent_per_byte,
        } => {
            let v = plan::plan(&mut stdout, scenario, owner, token, *rent_per_byte)?;
            if cli.json {
                let _ = writeln!(stdout, "{v}");
            }
            return Ok(());
        }
        Command::ProgramHash { path } => {
            let (hash, len) = read::program_hash(path)?;
            let _ = writeln!(
                stdout,
                "{hash}  ({len} bytes; SHA-256 with trailing zero bytes removed)"
            );
            return Ok(());
        }
        _ => {}
    }

    let url = cfg
        .rpc_url
        .clone()
        .ok_or_else(|| CliError::Config(vec!["SOLANA_RPC_URL is missing".into()]))?;
    let mut cluster = JsonRpcCluster::new(&url)?;
    let mut env = Env::connect(&cfg, &mut cluster, &mut stdout)?;
    let keypair = cfg.keypair_path.clone();
    // The path is only read by a --send that passed every check.
    let source = move || match &keypair {
        Some(path) => SignerSource::KeypairFile(path.clone()),
        None => SignerSource::Unavailable,
    };

    let data = match &cli.command {
        Command::Status { owner } => Some(read::status(&mut env, *owner)?),
        Command::Clock { owner } => Some(read::clock(&mut env, *owner)?),
        Command::Markets => Some(read::markets(&mut env)?),
        Command::CheckConfig => Some(read::check_config(&mut env)?),
        Command::ProgramCheck => Some(read::program_check(&mut env)?),
        Command::Sweep { owner, send } => {
            let mut factory = source.clone();
            keeper::sweep(&mut env, owner, send.send, &mut factory)?;
            None
        }
        command => {
            let (action, send) = build(&mut env, command)?;
            pipeline::run(&mut env, action, send, source())?;
            None
        }
    };
    if let (true, Some(v)) = (cli.json, data) {
        env.line(v.to_string());
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).context("vigil") {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let code = match error.downcast_ref::<CliError>() {
                Some(CliError::Config(_)) => 2,
                _ => 1,
            };
            if let Some(CliError::SimulationFailed { logs, .. }) = error.downcast_ref::<CliError>()
            {
                log::debug(
                    "main",
                    "simulation logs",
                    &[("logs", serde_json::json!(logs))],
                );
            }
            log::error("main", &format!("{error:#}"), &[]);
            eprintln!("REFUSED OR FAILED: {}", error.root_cause());
            ExitCode::from(code)
        }
    }
}
