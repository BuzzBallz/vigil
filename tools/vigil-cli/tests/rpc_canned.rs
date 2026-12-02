//! The JSON-RPC cluster against a local HTTP server that answers canned
//! JSON-RPC responses: the request shapes the tool sends (simulation without
//! signature verification, base64 encoding, the watched accounts), the
//! decoding of a failed simulation, a retry after HTTP 429, and the send,
//! confirm and read-back path. No real endpoint is contacted.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};
use solana_hash::Hash;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use vigil_cli::cluster::Cluster;
use vigil_cli::rpc::{JsonRpcCluster, USER_AGENT};
use vigil_cli::signer::{sign, unsigned_transaction, KeypairSigner};

/// The requests a canned server received, with their User-Agent.
type Seen = Arc<Mutex<Vec<(Value, String)>>>;

/// Serve `answer(request body)` to every request; the first `fail_first`
/// requests get HTTP 429. Returns the URL and the requests received.
fn serve(fail_first: usize, answer: impl Fn(&Value) -> Value + Send + 'static) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        let mut count = 0usize;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut length = 0usize;
            let mut agent = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
                if lower.starts_with("user-agent:") {
                    agent = line["user-agent:".len()..].trim().to_string();
                }
            }
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).expect("body");
            let request: Value = serde_json::from_slice(&body).expect("JSON body");
            count += 1;
            let (status, payload) = if count <= fail_first {
                ("429 Too Many Requests", String::new())
            } else {
                let result = answer(&request);
                (
                    "200 OK",
                    json!({"jsonrpc": "2.0", "id": 1, "result": result}).to_string(),
                )
            };
            log.lock().expect("lock").push((request, agent));
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, seen)
}

#[test]
fn simulation_requests_and_failure_decoding() {
    let watched = Pubkey::new_unique();
    let (url, seen) = serve(1, move |request| match request["method"].as_str() {
        Some("getGenesisHash") => json!("5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d"),
        Some("simulateTransaction") => json!({
            "context": {"slot": 77},
            "value": {
                "err": {"InstructionError": [1, {"Custom": 6084}]},
                "logs": ["Program log: AccountDebtCapExceeded"],
                "unitsConsumed": 1234,
                "accounts": [{"lamports": 9, "owner": "11111111111111111111111111111111", "data": ["", "base64"], "executable": false, "rentEpoch": 0}],
                "returnData": null,
            }
        }),
        _ => Value::Null,
    });
    let mut cluster = JsonRpcCluster::new(&url).expect("client");
    // The first answer is HTTP 429: retried after 1 s, then answered.
    assert_eq!(
        cluster.genesis_hash().expect("genesis"),
        "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d"
    );
    let payer = Keypair::new();
    let tx = unsigned_transaction(&[], 50_000, &payer.pubkey(), &Hash::default());
    let sim = cluster.simulate(&tx, &[watched]).expect("simulate");
    assert_eq!(sim.custom_error, Some((1, 6084)));
    assert_eq!(sim.units_consumed, Some(1234));
    assert_eq!(sim.slot, 77);
    assert_eq!(sim.post_accounts.len(), 1);
    assert_eq!(sim.post_accounts[0].1.as_ref().map(|a| a.lamports), Some(9));
    let requests = seen.lock().expect("lock").clone();
    assert_eq!(requests.len(), 3, "one 429, then two answers");
    assert!(requests.iter().all(|(_, agent)| agent == USER_AGENT));
    let params = &requests[2].0["params"];
    assert_eq!(params[1]["sigVerify"], false);
    assert_eq!(params[1]["encoding"], "base64");
    assert_eq!(params[1]["accounts"]["addresses"][0], watched.to_string());
    // The transaction sent for simulation carries no signature (64 zero bytes).
    let wire = B64.decode(params[0].as_str().expect("tx")).expect("base64");
    assert_eq!(wire[0], 1);
    assert!(wire[1..65].iter().all(|b| *b == 0));
}

#[test]
fn send_confirm_and_read_back() {
    let (url, seen) = serve(0, move |request| match request["method"].as_str() {
        Some("getLatestBlockhash") => {
            json!({"context": {"slot": 1}, "value": {"blockhash": Hash::new_from_array([3; 32]).to_string(), "lastValidBlockHeight": 500}})
        }
        Some("sendTransaction") => {
            // Echo the transaction's own signature, as a real endpoint does.
            let wire = B64
                .decode(request["params"][0].as_str().unwrap_or(""))
                .unwrap_or_default();
            json!(bs58::encode(&wire[1..65]).into_string())
        }
        Some("getSignatureStatuses") => {
            json!({"context": {"slot": 2}, "value": [{"confirmationStatus": "confirmed", "err": null}]})
        }
        Some("getTransaction") => {
            json!({"slot": 42, "meta": {"err": null, "fee": 5000, "computeUnitsConsumed": 31000, "logMessages": ["Program data: AAAA"]}})
        }
        Some("getBlockHeight") => json!(10),
        _ => Value::Null,
    });
    let mut cluster = JsonRpcCluster::new(&url).expect("client");
    cluster.poll_interval = Duration::from_millis(10);
    let key = Keypair::new();
    let blockhash = cluster.latest_blockhash().expect("blockhash");
    let mut tx = unsigned_transaction(&[], 50_000, &key.pubkey(), &blockhash);
    sign(&mut tx, &KeypairSigner(key.insecure_clone())).expect("sign");
    let confirmation = cluster.send_and_confirm(&tx).expect("confirmed");
    assert_eq!(confirmation.signature, tx.signatures[0].to_string());
    assert_eq!(
        (
            confirmation.slot,
            confirmation.units_consumed,
            confirmation.fee_lamports
        ),
        (42, Some(31_000), Some(5_000))
    );
    assert!(confirmation.error.is_none());
    let methods: Vec<String> = seen
        .lock()
        .expect("lock")
        .iter()
        .map(|(r, _)| r["method"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        methods,
        [
            "getLatestBlockhash",
            "sendTransaction",
            "getSignatureStatuses",
            "getTransaction"
        ]
    );
}

#[test]
fn an_endpoint_that_answers_another_signature_is_refused() {
    let (url, _) = serve(0, |request| match request["method"].as_str() {
        Some("sendTransaction") => {
            json!("1111111111111111111111111111111111111111111111111111111111111111")
        }
        _ => Value::Null,
    });
    let mut cluster = JsonRpcCluster::new(&url).expect("client");
    let key = Keypair::new();
    let mut tx = unsigned_transaction(&[], 50_000, &key.pubkey(), &Hash::default());
    sign(&mut tx, &KeypairSigner(key.insecure_clone())).expect("sign");
    let err = cluster.send_and_confirm(&tx).expect_err("refused");
    assert!(err.to_string().contains("answered"), "{err}");
}
