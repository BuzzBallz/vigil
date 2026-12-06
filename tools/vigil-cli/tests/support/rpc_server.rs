//! A JSON-RPC endpoint over a [`MainnetWorld`], on 127.0.0.1, so that the
//! programs a person runs on Monday (the `vigil` binary, the TypeScript
//! liquidator bot) can be run as they are, command line included, against
//! the rehearsal's world. It answers the read and simulation methods those
//! two programs call; it refuses `sendTransaction` (nothing is sent through
//! it: the rehearsal sends through the tool's own functions).
//!
//! Single-threaded: the child process runs while this thread serves its
//! requests one connection at a time (`Connection: close`), until it exits.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use solana_account::Account;
use solana_pubkey::Pubkey;
use solana_transaction::versioned::VersionedTransaction;

use super::mainnet::MainnetWorld;

/// A listener on a free local port, and its URL.
pub fn listener() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    (listener, url)
}

/// What a child process asked, method by method.
#[derive(Clone, Debug, Default)]
pub struct Served {
    pub methods: Vec<String>,
    /// `(wire bytes, error, units, logs)` of every simulation.
    pub simulations: Vec<(usize, Option<Value>, u64, Vec<String>)>,
    pub refused: Vec<String>,
}

pub struct RpcWorld<'w> {
    pub world: &'w mut MainnetWorld,
    pub genesis: String,
    /// Every account the world may hold beyond the snapshot's (for
    /// `getProgramAccounts`, which LiteSVM cannot enumerate).
    pub known: Vec<Pubkey>,
    pub served: Served,
}

fn account_json(a: &Account) -> Value {
    json!({
        "lamports": a.lamports,
        "owner": a.owner.to_string(),
        "data": [B64.encode(&a.data), "base64"],
        "executable": a.executable,
        "rentEpoch": a.rent_epoch,
        "space": a.data.len(),
    })
}

impl RpcWorld<'_> {
    fn context(&self) -> Value {
        json!({"slot": self.world.slot(), "apiVersion": "2.3.0"})
    }

    fn account(&self, key: &str) -> Value {
        key.parse::<Pubkey>()
            .ok()
            .and_then(|k| self.world.account(&k))
            .filter(|a| a.lamports > 0)
            .map_or(Value::Null, |a| account_json(&a))
    }

    fn program_accounts(&self, program: &str, config: &Value) -> Value {
        let Ok(program) = program.parse::<Pubkey>() else {
            return json!([]);
        };
        let mut keys: Vec<Pubkey> = self.world.snap.accounts.keys().copied().collect();
        keys.extend(self.known.iter().copied());
        keys.sort();
        keys.dedup();
        let filters = config["filters"].as_array().cloned().unwrap_or_default();
        let out: Vec<Value> = keys
            .iter()
            .filter_map(|k| self.world.account(k).map(|a| (k, a)))
            .filter(|(_, a)| a.owner == program && a.lamports > 0)
            .filter(|(_, a)| {
                filters.iter().all(|f| {
                    if let Some(size) = f["dataSize"].as_u64() {
                        return a.data.len() as u64 == size;
                    }
                    let m = &f["memcmp"];
                    let offset = m["offset"].as_u64().unwrap_or(0) as usize;
                    let bytes = match m["encoding"].as_str() {
                        Some("base64") => B64.decode(m["bytes"].as_str().unwrap_or("")).ok(),
                        _ => bs58::decode(m["bytes"].as_str().unwrap_or(""))
                            .into_vec()
                            .ok(),
                    };
                    bytes.is_some_and(|b| a.data.get(offset..offset + b.len()) == Some(&b[..]))
                })
            })
            .map(|(k, a)| json!({"pubkey": k.to_string(), "account": account_json(&a)}))
            .collect();
        Value::Array(out)
    }

    fn simulate(&mut self, encoded: &str, config: &Value) -> Result<Value, String> {
        let bytes = match config["encoding"].as_str() {
            Some("base58") => bs58::decode(encoded)
                .into_vec()
                .map_err(|e| e.to_string())?,
            _ => B64.decode(encoded).map_err(|e| e.to_string())?,
        };
        let size = bytes.len();
        if size > vigil_cli::transaction::PACKET_DATA_SIZE {
            return Err(format!(
                "transaction too large: {size} bytes (max: {} bytes)",
                vigil_cli::transaction::PACKET_DATA_SIZE
            ));
        }
        let mut tx: VersionedTransaction =
            bincode::deserialize(&bytes).map_err(|e| format!("decode: {e}"))?;
        if config["replaceRecentBlockhash"] == true {
            self.world.svm.expire_blockhash();
            let hash = self.world.svm.latest_blockhash();
            tx.message.set_recent_blockhash(hash);
        }
        let watch: Vec<Pubkey> = config["accounts"]["addresses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_str()?.parse().ok())
            .collect();
        let result = self.world.svm.simulate_transaction(tx);
        let value = match result {
            Ok(info) => {
                let accounts: Vec<Value> = watch
                    .iter()
                    .map(|k| {
                        info.post_accounts
                            .iter()
                            .find(|(a, _)| a == k)
                            .map(|(_, shared)| Account::from(shared.clone()))
                            .or_else(|| self.world.account(k))
                            .filter(|a| a.lamports > 0)
                            .map_or(Value::Null, |a| account_json(&a))
                    })
                    .collect();
                let rd = &info.meta.return_data;
                self.served.simulations.push((
                    size,
                    None,
                    info.meta.compute_units_consumed,
                    info.meta.logs.clone(),
                ));
                json!({
                    "err": null,
                    "logs": info.meta.logs,
                    "unitsConsumed": info.meta.compute_units_consumed,
                    "accounts": if watch.is_empty() { Value::Null } else { Value::Array(accounts) },
                    "returnData": if rd.data.is_empty() { Value::Null } else {
                        json!({"programId": rd.program_id.to_string(), "data": [B64.encode(&rd.data), "base64"]})
                    },
                })
            }
            Err(failed) => {
                let err = serde_json::to_value(&failed.err).map_err(|e| e.to_string())?;
                self.served.simulations.push((
                    size,
                    Some(err.clone()),
                    failed.meta.compute_units_consumed,
                    failed.meta.logs.clone(),
                ));
                json!({
                    "err": err,
                    "logs": failed.meta.logs,
                    "unitsConsumed": failed.meta.compute_units_consumed,
                    "accounts": Value::Null,
                    "returnData": Value::Null,
                })
            }
        };
        Ok(json!({"context": self.context(), "value": value}))
    }

    fn answer(&mut self, request: &Value) -> Value {
        let id = request["id"].clone();
        let method = request["method"].as_str().unwrap_or("").to_string();
        let params = request["params"].clone();
        self.served.methods.push(method.clone());
        let result: Result<Value, String> = match method.as_str() {
            "getGenesisHash" => Ok(json!(self.genesis)),
            "getVersion" => Ok(json!({"solana-core": "2.3.0", "feature-set": 0})),
            "getHealth" => Ok(json!("ok")),
            "getSlot" | "getBlockHeight" => Ok(json!(self.world.slot())),
            "getLatestBlockhash" => {
                let hash = self.world.svm.latest_blockhash();
                Ok(json!({"context": self.context(), "value": {
                    "blockhash": hash.to_string(),
                    "lastValidBlockHeight": self.world.slot() + 150,
                }}))
            }
            "getMinimumBalanceForRentExemption" => {
                let len = params[0].as_u64().unwrap_or(0) as usize;
                Ok(json!(self
                    .world
                    .svm
                    .minimum_balance_for_rent_exemption(len)))
            }
            "getBalance" => {
                let lamports = params[0]
                    .as_str()
                    .and_then(|k| k.parse().ok())
                    .map_or(0, |k| self.world.lamports(&k));
                Ok(json!({"context": self.context(), "value": lamports}))
            }
            "getAccountInfo" => Ok(json!({
                "context": self.context(),
                "value": self.account(params[0].as_str().unwrap_or("")),
            })),
            "getMultipleAccounts" => {
                let values: Vec<Value> = params[0]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|k| self.account(k.as_str().unwrap_or("")))
                    .collect();
                Ok(json!({"context": self.context(), "value": values}))
            }
            "getProgramAccounts" => {
                Ok(self.program_accounts(params[0].as_str().unwrap_or(""), &params[1]))
            }
            "simulateTransaction" => self.simulate(params[0].as_str().unwrap_or(""), &params[1]),
            other => Err(format!("method {other} is not served by the rehearsal")),
        };
        match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(message) => {
                self.served.refused.push(format!("{method}: {message}"));
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": message}})
            }
        }
    }

    fn handle(&mut self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let response = match &request {
            Value::Array(batch) => Value::Array(batch.iter().map(|r| self.answer(r)).collect()),
            single => self.answer(single),
        };
        let text = response.to_string();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        )?;
        stream.flush()
    }

    /// Serve `child`'s requests until it exits (or `limit` passes).
    pub fn serve(
        &mut self,
        listener: &TcpListener,
        mut child: Child,
        limit: Duration,
    ) -> ExitStatus {
        listener.set_nonblocking(true).expect("nonblocking");
        let start = Instant::now();
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Err(e) = self.handle(stream) {
                        self.served.refused.push(format!("connection: {e}"));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if let Some(status) = child.try_wait().expect("child") {
                        return status;
                    }
                    if start.elapsed() > limit {
                        let _ = child.kill();
                        return child.wait().expect("child");
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(e) => panic!("accept: {e}"),
            }
        }
    }
}
