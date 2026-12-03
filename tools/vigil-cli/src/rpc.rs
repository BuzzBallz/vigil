//! JSON-RPC implementation of [`Cluster`], over blocking HTTPS.
//!
//! The endpoint URL is never printed, logged or put in an error (it can carry
//! an API key): errors from the HTTP client are stripped of it. Transport
//! failures, HTTP 429 and 5xx are retried five times with backoff (1, 2, 4,
//! 8 s); a JSON-RPC error answer is not retried.

use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use solana_account::Account;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_transaction::versioned::VersionedTransaction;

use crate::cluster::{Cluster, Confirmation, Simulation};
use crate::error::{CliError, CliResult};
use crate::log;
use crate::transaction::wire_bytes;

/// A generic User-Agent: nothing that identifies the operator or the project.
pub const USER_AGENT: &str = "solana-rpc-client/1.0";
const ATTEMPTS: u32 = 5;
const COMMITMENT: &str = "confirmed";

pub struct JsonRpcCluster {
    url: String,
    client: reqwest::blocking::Client,
    last_valid_block_height: Option<u64>,
    /// Seconds between status polls while confirming (tests may shorten it).
    pub poll_interval: Duration,
    /// Give up confirming after this long even if the blockhash is still valid.
    pub confirm_timeout: Duration,
}

impl JsonRpcCluster {
    pub fn new(url: &str) -> CliResult<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| CliError::Rpc(format!("HTTP client: {}", e.without_url())))?;
        Ok(Self {
            url: url.to_string(),
            client,
            last_valid_block_height: None,
            poll_interval: Duration::from_secs(1),
            confirm_timeout: Duration::from_secs(120),
        })
    }

    /// One JSON-RPC call, retried on transport errors, 429 and 5xx.
    pub fn call(&self, method: &str, params: Value) -> CliResult<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut wait = Duration::from_secs(1);
        let mut last = String::new();
        for attempt in 1..=ATTEMPTS {
            let outcome = self.client.post(&self.url).json(&body).send();
            match outcome {
                Ok(response) => {
                    let status = response.status();
                    if status.as_u16() == 429 || status.is_server_error() {
                        last = format!("HTTP {status}");
                    } else if !status.is_success() {
                        return Err(CliError::Rpc(format!("{method}: HTTP {status}")));
                    } else {
                        let value: Value = response.json().map_err(|e| {
                            CliError::Rpc(format!(
                                "{method}: unreadable answer: {}",
                                e.without_url()
                            ))
                        })?;
                        if let Some(error) = value.get("error") {
                            return Err(CliError::Rpc(format!("{method}: {error}")));
                        }
                        return value
                            .get("result")
                            .cloned()
                            .ok_or_else(|| CliError::Rpc(format!("{method}: no result")));
                    }
                }
                Err(e) => last = e.without_url().to_string(),
            }
            if attempt < ATTEMPTS {
                log::warn(
                    "rpc",
                    "retrying",
                    &[
                        ("method", method.into()),
                        ("attempt", attempt.into()),
                        ("reason", last.clone().into()),
                    ],
                );
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(8));
            }
        }
        Err(CliError::Rpc(format!(
            "{method}: failed after {ATTEMPTS} attempts ({last})"
        )))
    }
}

/// One account of a JSON-RPC answer (`base64` encoding); `None` for null.
pub fn decode_account(value: &Value) -> CliResult<Option<Account>> {
    if value.is_null() {
        return Ok(None);
    }
    let bad = || CliError::Rpc(format!("unexpected account shape: {value}"));
    let data = value["data"][0].as_str().ok_or_else(bad)?;
    let data = B64.decode(data).map_err(|_| bad())?;
    Ok(Some(Account {
        lamports: value["lamports"].as_u64().ok_or_else(bad)?,
        data,
        owner: value["owner"]
            .as_str()
            .and_then(|o| o.parse().ok())
            .ok_or_else(bad)?,
        executable: value["executable"].as_bool().unwrap_or(false),
        rent_epoch: value["rentEpoch"].as_u64().unwrap_or(u64::MAX),
    }))
}

/// `{"InstructionError":[i,{"Custom":c}]}` → `(i, c)`.
pub fn custom_error_of(err: &Value) -> Option<(u8, u32)> {
    let pair = err.get("InstructionError")?.as_array()?;
    let index = u8::try_from(pair.first()?.as_u64()?).ok()?;
    let code = u32::try_from(pair.get(1)?.get("Custom")?.as_u64()?).ok()?;
    Some((index, code))
}

impl Cluster for JsonRpcCluster {
    fn genesis_hash(&mut self) -> CliResult<String> {
        self.call("getGenesisHash", json!([]))?
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| CliError::Rpc("getGenesisHash: not a string".into()))
    }

    fn slot(&mut self) -> CliResult<u64> {
        self.call("getSlot", json!([{"commitment": COMMITMENT}]))?
            .as_u64()
            .ok_or_else(|| CliError::Rpc("getSlot: not a number".into()))
    }

    fn get_accounts(&mut self, keys: &[Pubkey]) -> CliResult<Vec<Option<Account>>> {
        let mut out = Vec::with_capacity(keys.len());
        for chunk in keys.chunks(100) {
            let addresses: Vec<String> = chunk.iter().map(Pubkey::to_string).collect();
            let result = self.call(
                "getMultipleAccounts",
                json!([addresses, {"encoding": "base64", "commitment": COMMITMENT}]),
            )?;
            let values = result["value"]
                .as_array()
                .ok_or_else(|| CliError::Rpc("getMultipleAccounts: no value".into()))?;
            if values.len() != chunk.len() {
                return Err(CliError::Rpc("getMultipleAccounts: wrong count".into()));
            }
            for value in values {
                out.push(decode_account(value)?);
            }
        }
        Ok(out)
    }

    fn latest_blockhash(&mut self) -> CliResult<Hash> {
        let result = self.call("getLatestBlockhash", json!([{"commitment": COMMITMENT}]))?;
        self.last_valid_block_height = result["value"]["lastValidBlockHeight"].as_u64();
        result["value"]["blockhash"]
            .as_str()
            .and_then(|h| h.parse().ok())
            .ok_or_else(|| CliError::Rpc("getLatestBlockhash: no blockhash".into()))
    }

    fn minimum_balance(&mut self, data_len: usize) -> CliResult<u64> {
        self.call("getMinimumBalanceForRentExemption", json!([data_len]))?
            .as_u64()
            .ok_or_else(|| CliError::Rpc("getMinimumBalanceForRentExemption: not a number".into()))
    }

    fn simulate(&mut self, tx: &VersionedTransaction, watch: &[Pubkey]) -> CliResult<Simulation> {
        let encoded = B64.encode(wire_bytes(tx));
        let addresses: Vec<String> = watch.iter().map(Pubkey::to_string).collect();
        let result = self.call(
            "simulateTransaction",
            json!([encoded, {
                "encoding": "base64",
                "sigVerify": false,
                "replaceRecentBlockhash": true,
                "commitment": COMMITMENT,
                "accounts": {"addresses": addresses, "encoding": "base64"},
            }]),
        )?;
        let value = &result["value"];
        let err = &value["err"];
        let mut post_accounts = Vec::new();
        if let Some(accounts) = value["accounts"].as_array() {
            for (key, account) in watch.iter().zip(accounts) {
                post_accounts.push((*key, decode_account(account)?));
            }
        }
        let return_data = value["returnData"].as_object().and_then(|rd| {
            let program = rd.get("programId")?.as_str()?.parse().ok()?;
            let data = B64.decode(rd.get("data")?.get(0)?.as_str()?).ok()?;
            Some((program, data))
        });
        Ok(Simulation {
            error: (!err.is_null()).then(|| err.to_string()),
            custom_error: custom_error_of(err),
            logs: value["logs"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            units_consumed: value["unitsConsumed"].as_u64(),
            return_data,
            post_accounts,
            slot: result["context"]["slot"].as_u64().unwrap_or(0),
        })
    }

    fn send_and_confirm(&mut self, tx: &VersionedTransaction) -> CliResult<Confirmation> {
        let signature = tx
            .signatures
            .first()
            .map(ToString::to_string)
            .ok_or_else(|| CliError::Send("unsigned transaction".into()))?;
        let encoded = B64.encode(wire_bytes(tx));
        let sent = self.call(
            "sendTransaction",
            json!([encoded, {"encoding": "base64", "skipPreflight": false, "preflightCommitment": COMMITMENT}]),
        )?;
        if sent.as_str() != Some(signature.as_str()) {
            return Err(CliError::Send(format!(
                "the endpoint answered {sent} for signature {signature}"
            )));
        }
        log::info("rpc", "sent", &[("signature", signature.clone().into())]);
        let start = Instant::now();
        loop {
            std::thread::sleep(self.poll_interval);
            let statuses = self.call(
                "getSignatureStatuses",
                json!([[signature], {"searchTransactionHistory": false}]),
            )?;
            let status = &statuses["value"][0];
            let level = status["confirmationStatus"].as_str();
            if matches!(level, Some("confirmed" | "finalized")) {
                break;
            }
            let height = self
                .call("getBlockHeight", json!([{"commitment": COMMITMENT}]))?
                .as_u64();
            if let (Some(height), Some(last)) = (height, self.last_valid_block_height) {
                if height > last {
                    return Err(CliError::Send(format!(
                        "transaction {signature} expired without landing (block height {height} > {last}); nothing was spent"
                    )));
                }
            }
            if start.elapsed() > self.confirm_timeout {
                return Err(CliError::Send(format!(
                    "transaction {signature} not confirmed after {} s: check it with `vigil status` and an explorer before anything else",
                    self.confirm_timeout.as_secs()
                )));
            }
        }
        let detail = self.call(
            "getTransaction",
            json!([signature, {"encoding": "json", "commitment": COMMITMENT, "maxSupportedTransactionVersion": 0}]),
        )?;
        let meta = &detail["meta"];
        Ok(Confirmation {
            signature,
            slot: detail["slot"].as_u64().unwrap_or(0),
            units_consumed: meta["computeUnitsConsumed"].as_u64(),
            fee_lamports: meta["fee"].as_u64(),
            logs: meta["logMessages"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            error: (!meta["err"].is_null()).then(|| meta["err"].to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_errors_are_read_from_the_json_shape() {
        let err = json!({"InstructionError": [0, {"Custom": 6089}]});
        assert_eq!(custom_error_of(&err), Some((0, 6089)));
        assert_eq!(
            custom_error_of(&json!({"InstructionError": [1, "InvalidAccountData"]})),
            None
        );
        assert_eq!(custom_error_of(&json!("AccountNotFound")), None);
    }

    #[test]
    fn account_shapes_decode() {
        let value = json!({
            "lamports": 5, "owner": "11111111111111111111111111111111",
            "data": [B64.encode([1u8, 2, 3]), "base64"], "executable": false, "rentEpoch": 0
        });
        let account = decode_account(&value).expect("decodes").expect("present");
        assert_eq!((account.lamports, account.data), (5, vec![1, 2, 3]));
        assert!(decode_account(&Value::Null).expect("null").is_none());
        assert!(decode_account(&json!({"lamports": 1})).is_err());
    }
}
