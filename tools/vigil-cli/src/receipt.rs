//! Receipts: one JSON file per sent transaction under `docs/receipts/`,
//! named `<command>-<first 16 characters of the signature>.json`, never
//! overwritten. The format is described in `docs/receipts/README.md`. A
//! receipt holds public chain data only: no key, no keypair path, no RPC URL.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{CliError, CliResult};

pub const SCHEMA: &str = "vigil.operator-receipt/1";

/// File name of a receipt.
pub fn file_name(receipt: &Value) -> CliResult<String> {
    let command = receipt["command"]
        .as_str()
        .ok_or_else(|| CliError::Receipt("no command".into()))?;
    let signature = receipt["transaction"]["signature"]
        .as_str()
        .ok_or_else(|| CliError::Receipt("no signature".into()))?;
    let short: String = signature.chars().take(16).collect();
    Ok(format!("{command}-{short}.json"))
}

/// Write `receipt` into `dir`; refuses to overwrite. Returns the path.
pub fn write(dir: &Path, receipt: &Value) -> CliResult<PathBuf> {
    let path = dir.join(file_name(receipt)?);
    std::fs::create_dir_all(dir)
        .map_err(|e| CliError::Receipt(format!("cannot create the receipts directory: {e}")))?;
    let text = serde_json::to_string_pretty(receipt)
        .map_err(|e| CliError::Receipt(format!("cannot serialise: {e}")))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| CliError::Receipt(format!("cannot create {}: {e}", path.display())))?;
    file.write_all(format!("{text}\n").as_bytes())
        .map_err(|e| CliError::Receipt(format!("cannot write {}: {e}", path.display())))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_receipt_is_written_once_and_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("vigil-cli-receipt-{}", std::process::id()));
        let receipt = json!({"command": "lend", "transaction": {"signature": "5VERYLONGSIGNATUREabcdefghijkl"}});
        let path = write(&dir, &receipt).expect("written");
        assert!(path.ends_with("lend-5VERYLONGSIGNATU.json"));
        assert!(
            write(&dir, &receipt).is_err(),
            "a second write must not overwrite"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
