//! `vigil-measure`: read-only measurement of Phoenix equity perps outside
//! market hours. See `evidence/weekend-20261205/README.md` for the weekend run.
//!
//! ```text
//! vigil-measure pass    --out DIR --payer PUBKEY --trader PUBKEY
//! vigil-measure cadence --out DIR [--seconds 120] [--every 2]
//! vigil-measure run     --out DIR --payer PUBKEY --trader PUBKEY --until 2026-12-07T09:30:00Z [--interval 1800]
//! ```
//!
//! Nothing is signed or sent. `--payer` is any existing system account that
//! holds SOL (simulations charge it nothing); `--trader` any registered
//! Phoenix trader account (the quotes do not check its margin).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use solana_pubkey::Pubkey;
use vigil_measure::pass::{
    self, PassConfig, DEFAULT_MARKETS, DEFAULT_SCRATCH_BYTES, DEFAULT_SIZES_USD,
};
use vigil_measure::rpc::{Rpc, DEFAULT_RPC};
use vigil_measure::{cadence, clock, log, phoenix};

#[derive(Parser)]
#[command(
    name = "vigil-measure",
    about = "Read-only measurement of Phoenix equity perps: simulates, never signs or sends"
)]
struct Cli {
    /// JSON-RPC endpoint. Never printed or written to an output.
    #[arg(long, default_value = DEFAULT_RPC)]
    rpc: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// One pass: band, oracles, book, funding and quotes both ways for every market.
    Pass(PassArgs),
    /// Re-read the markets' PerpAssetMap entries every few seconds.
    Cadence(CadenceArgs),
    /// Repeat a pass and a cadence window every interval until a UTC time.
    Run(RunArgs),
}

#[derive(Args, Clone)]
struct Common {
    /// Output folder (created if missing).
    #[arg(long)]
    out: PathBuf,
    /// Markets (Phoenix perp symbols), comma-separated.
    #[arg(long, value_delimiter = ',', default_values_t = DEFAULT_MARKETS.iter().map(|s| s.to_string()).collect::<Vec<_>>())]
    markets: Vec<String>,
}

#[derive(Args, Clone)]
struct QuoteArgs {
    /// Fee payer of the simulations: an existing system account holding SOL. Never signs.
    #[arg(long)]
    payer: Pubkey,
    /// Phoenix trader account the quotes and the funding view are taken for.
    #[arg(long)]
    trader: Pubkey,
    /// Order sizes in USD, comma-separated.
    #[arg(long, value_delimiter = ',', default_values_t = DEFAULT_SIZES_USD.to_vec())]
    sizes: Vec<u64>,
    /// Bytes of the scratch account each quote allocates.
    #[arg(long, default_value_t = DEFAULT_SCRATCH_BYTES)]
    scratch_bytes: u64,
    /// Milliseconds between two simulations.
    #[arg(long, default_value_t = 600)]
    pause_ms: u64,
}

#[derive(Args, Clone)]
struct CadenceWindow {
    /// Length of the cadence window, seconds.
    #[arg(long, default_value_t = 120)]
    seconds: u64,
    /// Seconds between two reads.
    #[arg(long, default_value_t = 2)]
    every: u64,
    /// Markets whose entries the cadence window re-reads, comma-separated.
    #[arg(long, value_delimiter = ',', default_values_t = ["NVDA", "SPY", "TSLA"].map(String::from).to_vec())]
    cadence_markets: Vec<String>,
}

#[derive(Args)]
struct PassArgs {
    #[command(flatten)]
    common: Common,
    #[command(flatten)]
    quote: QuoteArgs,
}

#[derive(Args)]
struct CadenceArgs {
    #[command(flatten)]
    common: Common,
    #[command(flatten)]
    window: CadenceWindow,
}

#[derive(Args)]
struct RunArgs {
    #[command(flatten)]
    common: Common,
    #[command(flatten)]
    quote: QuoteArgs,
    #[command(flatten)]
    window: CadenceWindow,
    /// Wait until this UTC time before the first pass, YYYY-MM-DDTHH:MM:SSZ.
    #[arg(long)]
    start: Option<String>,
    /// Stop starting passes at this UTC time, YYYY-MM-DDTHH:MM:SSZ.
    #[arg(long)]
    until: String,
    /// Seconds from the start of one pass to the start of the next.
    #[arg(long, default_value_t = 1800)]
    interval: u64,
    /// A window START/END (UTC, YYYY-MM-DDTHH:MM:SSZ each) where passes run every
    /// `--dense-interval` instead; repeatable.
    #[arg(long)]
    dense: Vec<String>,
    /// Seconds between passes inside a `--dense` window.
    #[arg(long, default_value_t = 300)]
    dense_interval: u64,
    /// Stop after this many passes (for a trial run).
    #[arg(long)]
    max_passes: Option<u64>,
}

fn config(rpc_url: &str, common: &Common, quote: &QuoteArgs) -> PassConfig {
    PassConfig {
        payer: quote.payer,
        trader: quote.trader,
        markets: common.markets.clone(),
        sizes_usd: quote.sizes.clone(),
        scratch_bytes: quote.scratch_bytes,
        pause: Duration::from_millis(quote.pause_ms),
        default_rpc: rpc_url == DEFAULT_RPC,
    }
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let text = serde_json::to_string(value)?;
    fs::write(path, text + "\n").with_context(|| format!("write {}", path.display()))
}

/// One pass written to `pass_<UTC>.json`; a pass that could not start is
/// written as `pass_<UTC>.error.json`.
fn one_pass(rpc: &Rpc, cfg: &PassConfig, out: &Path) -> Result<()> {
    let started = clock::now_ms() / 1000;
    let stamp = clock::compact(started);
    match pass::run_pass(rpc, cfg) {
        Ok(record) => {
            let quotes: usize = record.markets.values().map(|m| m.quotes.len()).sum();
            let failed: usize = record
                .markets
                .values()
                .map(|m| m.quotes.iter().filter(|q| q.sim.err.is_some()).count())
                .sum();
            let path = out.join(format!("pass_{stamp}.json"));
            write_json(&path, &record)?;
            log::info(
                "pass",
                &format!(
                    "{stamp}: {} markets, {quotes} quotes ({failed} failed), missing {:?} -> {}",
                    record.markets.len(),
                    record.missing,
                    path.file_name()
                        .map(|f| f.to_string_lossy())
                        .unwrap_or_default()
                ),
            );
        }
        Err(e) => {
            log::error("pass", &format!("{stamp}: {e:#}"));
            let path = out.join(format!("pass_{stamp}.error.json"));
            write_json(
                &path,
                &serde_json::json!({"schema": pass::PASS_SCHEMA, "utc": clock::iso(started), "error": format!("{e:#}")}),
            )?;
        }
    }
    Ok(())
}

fn one_cadence(rpc: &Rpc, window: &CadenceWindow, out: &Path) -> Result<()> {
    let stamp = clock::compact(clock::now_ms() / 1000);
    let map = match phoenix::read_map(rpc, &window.cadence_markets) {
        Ok(map) => map,
        Err(e) => {
            log::error("cadence", &format!("{stamp}: {e:#}"));
            return Ok(());
        }
    };
    let path = out.join(format!("cadence_{stamp}.jsonl"));
    let rows = cadence::run_cadence(
        rpc,
        &map.entries,
        Duration::from_secs(window.seconds),
        Duration::from_secs(window.every.max(1)),
        &path,
    )?;
    log::info(
        "cadence",
        &format!("{stamp}: {rows} reads of {} markets", map.entries.len()),
    );
    Ok(())
}

/// `START/END` pairs, each a UTC time.
fn parse_windows(windows: &[String]) -> Result<Vec<(u64, u64)>> {
    windows
        .iter()
        .map(|w| {
            let (a, b) = w
                .split_once('/')
                .with_context(|| format!("expected START/END, got {w:?}"))?;
            let (a, b) = (clock::parse_iso(a)?, clock::parse_iso(b)?);
            anyhow::ensure!(a < b, "window {w:?} ends before it starts");
            Ok((a, b))
        })
        .collect()
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let rpc = Rpc::new(&cli.rpc)?;
    match cli.command {
        Command::Pass(args) => {
            fs::create_dir_all(&args.common.out)?;
            one_pass(
                &rpc,
                &config(&cli.rpc, &args.common, &args.quote),
                &args.common.out,
            )
        }
        Command::Cadence(args) => {
            fs::create_dir_all(&args.common.out)?;
            one_cadence(&rpc, &args.window, &args.common.out)
        }
        Command::Run(args) => {
            fs::create_dir_all(&args.common.out)?;
            let until = clock::parse_iso(&args.until)?;
            let start = args.start.as_deref().map(clock::parse_iso).transpose()?;
            let dense = parse_windows(&args.dense)?;
            let cfg = config(&cli.rpc, &args.common, &args.quote);
            if let Some(start) = start {
                let now = clock::now_ms() / 1000;
                if start > now {
                    log::info("run", &format!("waiting until {}", clock::iso(start)));
                    std::thread::sleep(Duration::from_secs(start - now));
                }
            }
            log::info(
                "run",
                &format!(
                    "passes every {} s until {}, {} markets",
                    args.interval,
                    clock::iso(until),
                    cfg.markets.len()
                ),
            );
            let mut done = 0u64;
            while clock::now_ms() / 1000 < until && args.max_passes.is_none_or(|m| done < m) {
                let start = clock::now_ms();
                one_pass(&rpc, &cfg, &args.common.out)?;
                one_cadence(&rpc, &args.window, &args.common.out)?;
                done += 1;
                let in_dense = |t_ms: u64| {
                    dense
                        .iter()
                        .any(|(a, b)| (*a * 1000..*b * 1000).contains(&t_ms))
                };
                let mut next = start + args.interval * 1000;
                // Pull the next pass into a dense window that starts before it.
                if let Some((a, _)) = dense
                    .iter()
                    .find(|(a, _)| *a * 1000 > start && *a * 1000 < next)
                {
                    next = *a * 1000;
                }
                if in_dense(start) {
                    next = next.min(start + args.dense_interval * 1000);
                }
                let now = clock::now_ms();
                if next > now && args.max_passes.is_none_or(|m| done < m) {
                    std::thread::sleep(Duration::from_millis(next - now));
                }
            }
            log::info("run", &format!("finished after {done} passes"));
            Ok(())
        }
    }
}
