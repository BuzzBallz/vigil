//! Oracle and band cadence: re-read the markets' `PerpAssetMap` entries every
//! few seconds for a short window and write one JSON line per read.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use phoenix_cpi::PerpPriceEntry;
use serde_json::{json, Value};

use crate::clock;
use crate::phoenix;
use crate::rpc::Rpc;

fn row(entry: &PerpPriceEntry) -> Value {
    json!({
        "mark": [entry.mark.slot, entry.mark.ticks],
        "spot": entry.spot.iter().map(|s| [s.slot, s.ticks]).collect::<Vec<_>>(),
        "flags": entry.asset_flags,
        "ahr_ticks": entry.after_hours_radius_ticks,
        "ahr_bps": entry.after_hours_radius_bps,
        "lki": entry.last_known_index_ticks,
        "lie": entry.last_index_expiry_timestamp,
    })
}

/// Re-read `located` every `every` for `span`, appending to `path`. Returns
/// the number of rows written; a failed read writes an error row.
pub fn run_cadence(
    rpc: &Rpc,
    located: &BTreeMap<String, PerpPriceEntry>,
    span: Duration,
    every: Duration,
    path: &Path,
) -> Result<usize> {
    let file = File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut out = BufWriter::new(file);
    let end = clock::now_ms() + span.as_millis() as u64;
    let mut rows = 0;
    while clock::now_ms() < end {
        let t0 = clock::now_ms();
        let line = match phoenix::reread_entries(rpc, located) {
            Ok((slot, entries)) => {
                let mut record = json!({"t_ms": t0, "ctx_slot": slot});
                for (symbol, entry) in &entries {
                    record[symbol] = row(entry);
                }
                record
            }
            Err(e) => json!({"t_ms": t0, "error": format!("{e:#}")}),
        };
        writeln!(out, "{line}")?;
        out.flush()?;
        rows += 1;
        let spent = clock::now_ms().saturating_sub(t0);
        std::thread::sleep(every.saturating_sub(Duration::from_millis(spent)));
    }
    Ok(rows)
}
