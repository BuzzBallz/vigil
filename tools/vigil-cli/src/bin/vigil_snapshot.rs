//! `vigil-snapshot`: take a read-only snapshot of the mainnet accounts the
//! guarded launch touches, for the rehearsal on LiteSVM
//! (`tools/vigil-cli/tests/mainnet_rehearsal.rs`).
//!
//! ```text
//! cargo run -p vigil-cli --bin vigil-snapshot -- [--out DIR] [--owner ADDRESS] [--token TSLAx] [--extra ADDRESS]...
//! ```
//!
//! Read-only: `getSlot`, `getMultipleAccounts`, `getAccountInfo`,
//! `getBlockTime` on the public mainnet-beta endpoint (or `--rpc-url`; a URL
//! is never printed or written). No key is read, nothing is signed or sent.
//! Take it during the US cash session (15:30 to 22:00 Paris), when Phoenix
//! prices the stock perps externally. The default output directory is
//! `tests/fixtures/mainnet-state/<UTC date and time>/`.
//!
//! Exit codes: 0 written; 1 failed (the message says why).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use solana_pubkey::Pubkey;
use vigil_cli::config::repo_root;
use vigil_cli::rpc::JsonRpcCluster;
use vigil_cli::snapshot::{self, TakeArgs, LAUNCH_OWNER, PUBLIC_MAINNET_RPC};

#[derive(Parser)]
#[command(
    name = "vigil-snapshot",
    about = "Read-only snapshot of the mainnet accounts the guarded launch touches"
)]
struct Args {
    /// Output directory; default tests/fixtures/mainnet-state/<UTC date and time>.
    #[arg(long)]
    out: Option<PathBuf>,
    /// The launch's owner.
    #[arg(long, default_value_t = LAUNCH_OWNER)]
    owner: Pubkey,
    /// The calibration's token (its mint and perp come from risk/out/risk-params.json).
    #[arg(long, default_value = "TSLAx")]
    token: String,
    /// JSON-RPC endpoint; default the public mainnet-beta endpoint. Never printed.
    #[arg(long)]
    rpc_url: Option<String>,
    /// An account to read with the launch's (repeatable): Vigil's lookup
    /// table, for a sequence that runs after the launch.
    #[arg(long)]
    extra: Vec<Pubkey>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let root = repo_root();
    let stamp = vigil_cli::log::now_iso8601()
        .replace([':', '-'], "")
        .replace('.', "_");
    let out = args.out.unwrap_or_else(|| {
        root.join("tests/fixtures/mainnet-state")
            .join(format!("{}Z", stamp.get(..15).unwrap_or(&stamp)))
    });
    let (url, label) = match &args.rpc_url {
        Some(url) => (
            url.clone(),
            "a configured endpoint (URL not recorded)".to_string(),
        ),
        None => (
            PUBLIC_MAINNET_RPC.to_string(),
            PUBLIC_MAINNET_RPC.to_string(),
        ),
    };
    let rpc = match JsonRpcCluster::new(&url) {
        Ok(rpc) => rpc,
        Err(e) => {
            eprintln!("FAILED: {e}");
            return ExitCode::from(1);
        }
    };
    let feature_ids: Vec<Pubkey> = agave_feature_set::FEATURE_NAMES
        .keys()
        .map(|k| Pubkey::new_from_array(k.to_bytes()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let take = TakeArgs {
        endpoint_label: label,
        owner: args.owner,
        token: args.token,
        risk_params_path: root.join("risk/out/risk-params.json"),
        fixture_dir: root.join("tests/fixtures/phoenix-mainnet"),
        feature_ids,
        extra: args.extra,
        out: out.clone(),
    };
    match snapshot::take(&rpc, &take) {
        Ok(manifest) => {
            let accounts = manifest["accounts"].as_array().map_or(0, Vec::len);
            let present = manifest["accounts"]
                .as_array()
                .map_or(0, |a| a.iter().filter(|r| r["exists"] == true).count());
            println!("snapshot written to {}", out.display());
            println!(
                "slot {} block time {} | {accounts} accounts listed, {present} exist | {} calls | {} features active",
                manifest["slot"],
                manifest["blockTime"],
                manifest["calls"].as_array().map_or(0, Vec::len),
                manifest["features"].as_array().map_or(0, Vec::len),
            );
            for p in manifest["programs"].as_array().into_iter().flatten() {
                println!(
                    "program {} {}: sha256 {} same as pinned dump: {}",
                    p["label"].as_str().unwrap_or("?"),
                    p["programId"].as_str().unwrap_or("?"),
                    p["sha256"].as_str().unwrap_or("?"),
                    p["sameAsPinnedDump"]
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::from(1)
        }
    }
}
