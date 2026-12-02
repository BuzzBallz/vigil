//! A small read-only JSON-RPC client over blocking HTTPS.
//!
//! Only two methods are used: `getAccountInfo` and `simulateTransaction`
//! (with `sigVerify` off). The endpoint URL is never printed, logged or
//! written to an output (it can carry an API key); errors from the HTTP
//! client are stripped of it. Transport failures, HTTP 429 and 5xx are
//! retried five times with backoff (1, 2, 4, 8 s); a JSON-RPC error answer
//! is returned at once.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use solana_pubkey::Pubkey;

/// Solana's public mainnet endpoint, the default.
pub const DEFAULT_RPC: &str = "https://api.mainnet-beta.solana.com";
/// A generic User-Agent: nothing that identifies the operator or the project.
const USER_AGENT: &str = "solana-rpc-client/1.0";
const ATTEMPTS: u32 = 5;
const COMMITMENT: &str = "confirmed";

pub struct Rpc {
    url: String,
    client: reqwest::blocking::Client,
}

/// What a simulation returned.
#[derive(Clone, Debug, Default)]
pub struct Simulation {
    /// Slot of the bank the simulation ran against.
    pub slot: u64,
    /// The transaction error, as the node printed it; `None` on success.
    pub err: Option<String>,
    pub units: Option<u64>,
    /// Program that set the return data, and the data.
    pub return_data: Option<(Pubkey, Vec<u8>)>,
    /// The last log lines, kept only when the simulation failed.
    pub logs_tail: Vec<String>,
}

impl Rpc {
    pub fn new(url: &str) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| anyhow!("HTTP client: {}", e.without_url()))?;
        Ok(Self {
            url: url.to_string(),
            client,
        })
    }

    /// One JSON-RPC call; transport errors, 429 and 5xx are retried.
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut wait = Duration::from_secs(1);
        let mut last = String::new();
        for attempt in 1..=ATTEMPTS {
            match self.client.post(&self.url).json(&body).send() {
                Ok(response) => {
                    let status = response.status();
                    if status.as_u16() == 429 || status.is_server_error() {
                        last = format!("HTTP {status}");
                    } else if !status.is_success() {
                        bail!("{method}: HTTP {status}");
                    } else {
                        let value: Value = response.json().map_err(|e| {
                            anyhow!("{method}: unreadable answer: {}", e.without_url())
                        })?;
                        if let Some(error) = value.get("error") {
                            bail!("{method}: {error}");
                        }
                        return value
                            .get("result")
                            .cloned()
                            .ok_or_else(|| anyhow!("{method}: answer without a result"));
                    }
                }
                Err(e) => last = e.without_url().to_string(),
            }
            if attempt < ATTEMPTS {
                std::thread::sleep(wait);
                wait *= 2;
            }
        }
        bail!("{method}: gave up after {ATTEMPTS} attempts ({last})")
    }

    /// An account's data, or a slice of it. `None` when the account does not
    /// exist. Returns the context slot with the data.
    pub fn account_data(
        &self,
        key: &Pubkey,
        slice: Option<(usize, usize)>,
    ) -> Result<Option<(u64, Vec<u8>)>> {
        let mut config = json!({"encoding": "base64", "commitment": COMMITMENT});
        if let Some((offset, length)) = slice {
            config["dataSlice"] = json!({"offset": offset, "length": length});
        }
        let result = self.call("getAccountInfo", json!([key.to_string(), config]))?;
        let slot = result["context"]["slot"].as_u64().unwrap_or(0);
        let value = &result["value"];
        if value.is_null() {
            return Ok(None);
        }
        let encoded = value["data"][0]
            .as_str()
            .ok_or_else(|| anyhow!("getAccountInfo: no base64 data"))?;
        let data = B64
            .decode(encoded)
            .map_err(|e| anyhow!("getAccountInfo: bad base64: {e}"))?;
        Ok(Some((slot, data)))
    }

    /// Simulate a transaction's wire bytes with signature verification off
    /// and the blockhash replaced by a recent one. Nothing is sent.
    pub fn simulate(&self, wire: &[u8]) -> Result<Simulation> {
        let result = self.call(
            "simulateTransaction",
            json!([B64.encode(wire), {
                "encoding": "base64",
                "sigVerify": false,
                "replaceRecentBlockhash": true,
                "commitment": COMMITMENT,
            }]),
        )?;
        let value = &result["value"];
        let err = (!value["err"].is_null()).then(|| value["err"].to_string());
        let return_data = value["returnData"].as_object().and_then(|rd| {
            let program = rd.get("programId")?.as_str()?.parse().ok()?;
            let data = B64.decode(rd.get("data")?.get(0)?.as_str()?).ok()?;
            Some((program, data))
        });
        let logs_tail = if err.is_some() {
            let logs: Vec<String> = value["logs"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            logs[logs.len().saturating_sub(6)..].to_vec()
        } else {
            Vec::new()
        };
        Ok(Simulation {
            slot: result["context"]["slot"].as_u64().unwrap_or(0),
            err,
            units: value["unitsConsumed"].as_u64(),
            return_data,
            logs_tail,
        })
    }
}
