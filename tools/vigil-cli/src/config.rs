//! Configuration: a dotenv-style file, overridden by the process
//! environment, validated at start. A missing or invalid value stops the tool
//! with the list of every problem. Each command class requires only the keys
//! it uses: the keypair path is required (and read) only with `--send`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use solana_pubkey::Pubkey;
use vigil_ix::Network;

use crate::error::{CliError, CliResult};
use crate::units::parse_usdc;

/// Every key of `.env.example`, in its order.
pub const ENV_KEYS: [&str; 10] = [
    "SOLANA_RPC_URL",
    "SOLANA_CLUSTER",
    "VIGIL_PROGRAM_ID",
    "VIGIL_PROGRAM_SHA256",
    "VIGIL_USDC_MINT",
    "VIGIL_SIGNER_PUBKEY",
    "VIGIL_KEYPAIR_PATH",
    "VIGIL_MAX_USDC_PER_COMMAND",
    "VIGIL_LOOKUP_TABLE",
    "APP_LOG_LEVEL",
];

/// Genesis hash of Solana mainnet-beta.
pub const MAINNET_GENESIS_HASH: &str = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";

/// The largest per-command ceiling the tool accepts, in USDC: this tool is for
/// a guarded launch with tiny funds.
pub const MAX_CEILING_USDC: u64 = 10_000;

/// What a command needs from the configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    /// Local only (`plan`, `program-hash`): nothing.
    Offline,
    /// Reads the chain (`status`, `clock`, `markets`).
    Read,
    /// Reads the chain and compares the program binary (`program-check`).
    ReadProgram,
    /// Builds, summarises and simulates a state-changing command.
    DryRun,
    /// As `DryRun`, then signs and sends: needs the keypair path.
    Send,
}

/// The cluster the endpoint must serve, recognised by its genesis hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClusterId {
    MainnetBeta,
    /// A local validator (for instance a test validator with mainnet
    /// accounts cloned): the tool uses mainnet's Phoenix addresses on it.
    Localnet {
        genesis_hash: String,
    },
}

impl ClusterId {
    pub fn name(&self) -> &str {
        match self {
            Self::MainnetBeta => "mainnet-beta",
            Self::Localnet { .. } => "localnet",
        }
    }

    pub fn genesis_hash(&self) -> &str {
        match self {
            Self::MainnetBeta => MAINNET_GENESIS_HASH,
            Self::Localnet { genesis_hash } => genesis_hash,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// The validated configuration.
#[derive(Clone, Debug)]
pub struct Config {
    pub rpc_url: Option<String>,
    pub cluster: Option<ClusterId>,
    pub program_sha256: Option<[u8; 32]>,
    pub signer: Option<Pubkey>,
    pub keypair_path: Option<PathBuf>,
    /// Per-command ceiling, USDC atoms.
    pub max_usdc: Option<u64>,
    /// Vigil's address lookup table (`VIGIL_LOOKUP_TABLE`, optional): read
    /// only when a transaction does not fit in a packet without it.
    pub lookup_table: Option<Pubkey>,
    pub log_level: LogLevel,
    /// Cluster-dependent addresses; the GTI and ATB lists are re-read from
    /// the chain before every build.
    pub network: Network,
    /// Where receipts are written (`docs/receipts/` by default).
    pub receipts_dir: PathBuf,
    /// The calibration file (`risk/out/risk-params.json` by default).
    pub risk_params_path: PathBuf,
    /// The committed calendar (`tests/fixtures/calendar/nyse-2026-12_2027-12.json`).
    pub calendar_path: PathBuf,
}

impl Config {
    fn missing(key: &str) -> CliError {
        CliError::Config(vec![format!("{key} is required by this command")])
    }

    pub fn signer(&self) -> CliResult<Pubkey> {
        self.signer
            .ok_or_else(|| Self::missing("VIGIL_SIGNER_PUBKEY"))
    }

    pub fn max_usdc(&self) -> CliResult<u64> {
        self.max_usdc
            .ok_or_else(|| Self::missing("VIGIL_MAX_USDC_PER_COMMAND"))
    }

    pub fn program_sha256(&self) -> CliResult<[u8; 32]> {
        self.program_sha256
            .ok_or_else(|| Self::missing("VIGIL_PROGRAM_SHA256"))
    }

    pub fn cluster(&self) -> CliResult<&ClusterId> {
        self.cluster
            .as_ref()
            .ok_or_else(|| Self::missing("SOLANA_CLUSTER"))
    }

    pub fn keypair_path(&self) -> CliResult<&Path> {
        self.keypair_path
            .as_deref()
            .ok_or_else(|| Self::missing("VIGIL_KEYPAIR_PATH"))
    }
}

/// The repository root (two levels above this crate's manifest).
pub fn repo_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| manifest.to_path_buf())
}

/// Default path of the configuration file: `tools/vigil-cli/.env`.
pub fn default_config_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".env")
}

/// Parse a dotenv-style text: `KEY=VALUE` lines, `#` comments, optional
/// surrounding quotes. Unknown keys are refused (a typo must not pass silently).
pub fn parse_dotenv(text: &str) -> CliResult<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mut problems = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            problems.push(format!("line {}: not KEY=VALUE", n + 1));
            continue;
        };
        let key = key.trim();
        if !ENV_KEYS.contains(&key) {
            problems.push(format!("line {}: unknown key {key}", n + 1));
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value);
        out.insert(key.to_string(), value.to_string());
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(CliError::Config(problems))
    }
}

/// The file's values (if the file exists), overridden by non-empty process
/// environment variables of the same keys.
pub fn read_source(
    file: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
) -> CliResult<BTreeMap<String, String>> {
    let mut merged = match file {
        Some(path) if path.exists() => {
            let text = std::fs::read_to_string(path).map_err(|e| {
                CliError::Config(vec![format!("cannot read the configuration file: {e}")])
            })?;
            parse_dotenv(&text)?
        }
        Some(path) if path != default_config_path() => {
            return Err(CliError::Config(vec![format!(
                "configuration file {} does not exist",
                path.display()
            )]))
        }
        _ => BTreeMap::new(),
    };
    for key in ENV_KEYS {
        if let Some(value) = env(key).filter(|v| !v.trim().is_empty()) {
            merged.insert(key.to_string(), value);
        }
    }
    Ok(merged)
}

fn required_keys(req: Requirement) -> &'static [&'static str] {
    const READ: &[&str] = &[
        "SOLANA_RPC_URL",
        "SOLANA_CLUSTER",
        "VIGIL_PROGRAM_ID",
        "VIGIL_USDC_MINT",
        "APP_LOG_LEVEL",
    ];
    const READ_PROGRAM: &[&str] = &[
        "SOLANA_RPC_URL",
        "SOLANA_CLUSTER",
        "VIGIL_PROGRAM_ID",
        "VIGIL_USDC_MINT",
        "VIGIL_PROGRAM_SHA256",
        "APP_LOG_LEVEL",
    ];
    const DRY: &[&str] = &[
        "SOLANA_RPC_URL",
        "SOLANA_CLUSTER",
        "VIGIL_PROGRAM_ID",
        "VIGIL_PROGRAM_SHA256",
        "VIGIL_USDC_MINT",
        "VIGIL_SIGNER_PUBKEY",
        "VIGIL_MAX_USDC_PER_COMMAND",
        "APP_LOG_LEVEL",
    ];
    const SEND: &[&str] = &[
        "SOLANA_RPC_URL",
        "SOLANA_CLUSTER",
        "VIGIL_PROGRAM_ID",
        "VIGIL_PROGRAM_SHA256",
        "VIGIL_USDC_MINT",
        "VIGIL_SIGNER_PUBKEY",
        "VIGIL_KEYPAIR_PATH",
        "VIGIL_MAX_USDC_PER_COMMAND",
        "APP_LOG_LEVEL",
    ];
    match req {
        Requirement::Offline => &[],
        Requirement::Read => READ,
        Requirement::ReadProgram => READ_PROGRAM,
        Requirement::DryRun => DRY,
        Requirement::Send => SEND,
    }
}

fn parse_pubkey(key: &str, value: &str) -> Result<Pubkey, String> {
    value
        .parse::<Pubkey>()
        .map_err(|_| format!("{key} is not a base58 Solana address (32 bytes)"))
}

fn expand_home(value: &str, home: Option<String>) -> PathBuf {
    for prefix in ["~/", "$HOME/", "${HOME}/"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            if let Some(home) = &home {
                return Path::new(home).join(rest);
            }
        }
    }
    PathBuf::from(value)
}

fn check_rpc_url(value: &str, cluster: Option<&ClusterId>) -> Result<String, String> {
    let lower = value.to_ascii_lowercase();
    let local = matches!(cluster, Some(ClusterId::Localnet { .. }));
    let (scheme_ok, rest) = if let Some(rest) = lower.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = lower.strip_prefix("http://") {
        let host = rest.split(['/', ':']).next().unwrap_or("");
        (local && (host == "127.0.0.1" || host == "localhost"), rest)
    } else {
        (false, lower.as_str())
    };
    if !scheme_ok {
        return Err(
            "SOLANA_RPC_URL must be an https:// URL (http:// only to 127.0.0.1 or localhost on a localnet cluster)"
                .to_string(),
        );
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.contains('@') || authority.is_empty() {
        return Err("SOLANA_RPC_URL must have a host and no user:password@".to_string());
    }
    Ok(value.to_string())
}

/// Validate the keys `req` needs out of `source` (and any other key that is
/// present: a wrong value never passes silently). `home` expands `~/`.
pub fn validate(
    source: &BTreeMap<String, String>,
    req: Requirement,
    home: Option<String>,
) -> CliResult<Config> {
    let mut problems = Vec::new();
    let get = |key: &str| source.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
    for key in required_keys(req) {
        if get(key).is_none() {
            problems.push(format!(
                "{key} is missing (see tools/vigil-cli/.env.example)"
            ));
        }
    }

    let cluster = match get("SOLANA_CLUSTER") {
        None => None,
        Some("mainnet-beta") => Some(ClusterId::MainnetBeta),
        Some(other) => match other.strip_prefix("localnet:") {
            Some(hash) if bs58::decode(hash).into_vec().map(|b| b.len()) == Ok(32) => {
                Some(ClusterId::Localnet {
                    genesis_hash: hash.to_string(),
                })
            }
            _ => {
                problems.push(format!(
                    "SOLANA_CLUSTER must be mainnet-beta or localnet:<genesis hash>, not {other:?} (Phoenix exists only on mainnet-beta)"
                ));
                None
            }
        },
    };

    let rpc_url = get("SOLANA_RPC_URL").and_then(|v| match check_rpc_url(v, cluster.as_ref()) {
        Ok(url) => Some(url),
        Err(problem) => {
            problems.push(problem);
            None
        }
    });

    if let Some(value) = get("VIGIL_PROGRAM_ID") {
        match parse_pubkey("VIGIL_PROGRAM_ID", value) {
            Ok(id) if id == vigil::ID => {}
            Ok(id) => problems.push(format!(
                "VIGIL_PROGRAM_ID is {id} but programs/vigil/src/lib.rs declares {} (declare_id!): this build of the tool only speaks to that program",
                vigil::ID
            )),
            Err(problem) => problems.push(problem),
        }
    }

    let program_sha256 = get("VIGIL_PROGRAM_SHA256").and_then(|value| {
        let bytes = decode_hex(value);
        match bytes.and_then(|b| <[u8; 32]>::try_from(b).ok()) {
            Some(hash) => Some(hash),
            None => {
                problems.push(
                    "VIGIL_PROGRAM_SHA256 must be 64 hex characters (vigil program-hash target/deploy/vigil.so)"
                        .to_string(),
                );
                None
            }
        }
    });

    let mut network = Network::mainnet();
    if let Some(value) = get("VIGIL_USDC_MINT") {
        match parse_pubkey("VIGIL_USDC_MINT", value) {
            Ok(mint) => {
                if mint != network.usdc_mint {
                    problems.push(format!(
                        "VIGIL_USDC_MINT is {mint}, but the pool's mint must be Circle's USDC {} (the Phoenix addresses this tool uses are mainnet's)",
                        network.usdc_mint
                    ));
                }
                network.usdc_mint = mint;
            }
            Err(problem) => problems.push(problem),
        }
    }

    let signer =
        get("VIGIL_SIGNER_PUBKEY").and_then(|v| match parse_pubkey("VIGIL_SIGNER_PUBKEY", v) {
            Ok(key) => Some(key),
            Err(problem) => {
                problems.push(problem);
                None
            }
        });

    let keypair_path = get("VIGIL_KEYPAIR_PATH").and_then(|v| {
        let path = expand_home(v, home.clone());
        if path.is_absolute() {
            Some(path)
        } else {
            problems.push(
                "VIGIL_KEYPAIR_PATH must be absolute, or start with ~/ or $HOME/".to_string(),
            );
            None
        }
    });

    let max_usdc = get("VIGIL_MAX_USDC_PER_COMMAND").and_then(|v| match parse_usdc(v) {
        Ok(0) => {
            problems.push("VIGIL_MAX_USDC_PER_COMMAND must be above 0".to_string());
            None
        }
        Ok(atoms) if atoms > MAX_CEILING_USDC * 1_000_000 => {
            problems.push(format!(
                "VIGIL_MAX_USDC_PER_COMMAND must be at most {MAX_CEILING_USDC} USDC"
            ));
            None
        }
        Ok(atoms) => Some(atoms),
        Err(e) => {
            problems.push(format!("VIGIL_MAX_USDC_PER_COMMAND: {e}"));
            None
        }
    });

    // Optional for every command: only a transaction above the packet limit
    // needs it, and that one is refused without it.
    let lookup_table =
        get("VIGIL_LOOKUP_TABLE").and_then(|v| match parse_pubkey("VIGIL_LOOKUP_TABLE", v) {
            Ok(key) => Some(key),
            Err(problem) => {
                problems.push(problem);
                None
            }
        });

    let log_level = match get("APP_LOG_LEVEL") {
        None | Some("info") => LogLevel::Info,
        Some("debug") => LogLevel::Debug,
        Some("warn") => LogLevel::Warn,
        Some("error") => LogLevel::Error,
        Some(_) => {
            problems.push("APP_LOG_LEVEL must be one of debug, info, warn, error".to_string());
            LogLevel::Info
        }
    };

    if !problems.is_empty() {
        return Err(CliError::Config(problems));
    }
    let root = repo_root();
    Ok(Config {
        rpc_url,
        cluster,
        program_sha256,
        signer,
        keypair_path,
        max_usdc,
        lookup_table,
        log_level,
        network,
        receipts_dir: root.join("docs/receipts"),
        risk_params_path: root.join("risk/out/risk-params.json"),
        calendar_path: root.join("tests/fixtures/calendar/nyse-2026-12_2027-12.json"),
    })
}

/// Lowercase or uppercase hex to bytes.
pub fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> BTreeMap<String, String> {
        [
            ("SOLANA_RPC_URL", "https://api.mainnet-beta.solana.com"),
            ("SOLANA_CLUSTER", "mainnet-beta"),
            (
                "VIGIL_PROGRAM_ID",
                "BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY",
            ),
            ("VIGIL_PROGRAM_SHA256", &"ab".repeat(32)),
            (
                "VIGIL_USDC_MINT",
                "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
            ),
            ("VIGIL_SIGNER_PUBKEY", "11111111111111111111111111111111"),
            ("VIGIL_KEYPAIR_PATH", "~/.config/solana/vigil/wallet.json"),
            ("VIGIL_MAX_USDC_PER_COMMAND", "25"),
            (
                "VIGIL_LOOKUP_TABLE",
                "E28CeoRY3g4RJcHN7LFPMvzCzUSp8Yg6nCFRUJSYkLES",
            ),
            ("APP_LOG_LEVEL", "info"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn a_complete_configuration_passes_for_every_requirement() {
        for req in [
            Requirement::Offline,
            Requirement::Read,
            Requirement::ReadProgram,
            Requirement::DryRun,
            Requirement::Send,
        ] {
            let c = validate(&full(), req, Some("/home/op".into())).expect("valid");
            assert_eq!(c.max_usdc, Some(25_000_000));
            assert_eq!(
                c.lookup_table.map(|k| k.to_string()).as_deref(),
                Some("E28CeoRY3g4RJcHN7LFPMvzCzUSp8Yg6nCFRUJSYkLES")
            );
            assert_eq!(
                c.keypair_path.as_deref(),
                Some(Path::new("/home/op/.config/solana/vigil/wallet.json"))
            );
        }
    }

    #[test]
    fn every_missing_key_is_listed_at_once() {
        let mut source = full();
        source.remove("VIGIL_SIGNER_PUBKEY");
        source.remove("VIGIL_KEYPAIR_PATH");
        // The lookup table is never required: its absence is not a problem.
        source.remove("VIGIL_LOOKUP_TABLE");
        // Read-only commands do not need them...
        assert!(validate(&source, Requirement::Read, None).is_ok(), "read");
        // ...a dry run needs the signer, not the keypair...
        match validate(&source, Requirement::DryRun, None) {
            Err(CliError::Config(p)) => {
                assert_eq!(p.len(), 1, "{p:?}");
                assert!(p[0].contains("VIGIL_SIGNER_PUBKEY"));
            }
            other => panic!("{other:?}"),
        }
        // ...and --send needs both, listed together.
        match validate(&source, Requirement::Send, None) {
            Err(CliError::Config(p)) => {
                assert_eq!(p.len(), 2, "{p:?}");
                assert!(p.iter().any(|x| x.contains("VIGIL_KEYPAIR_PATH")));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn invalid_values_are_refused_with_their_reason() {
        let cases: [(&str, &str, &str); 10] = [
            (
                "SOLANA_RPC_URL",
                "http://api.mainnet-beta.solana.com",
                "https",
            ),
            ("SOLANA_RPC_URL", "https://user:pw@host", "user:password"),
            ("SOLANA_CLUSTER", "devnet", "mainnet-beta or localnet"),
            (
                "VIGIL_PROGRAM_ID",
                "11111111111111111111111111111111",
                "declare_id",
            ),
            ("VIGIL_PROGRAM_SHA256", "abc", "64 hex"),
            (
                "VIGIL_USDC_MINT",
                "So11111111111111111111111111111111111111112",
                "Circle",
            ),
            ("VIGIL_MAX_USDC_PER_COMMAND", "10001", "at most"),
            ("VIGIL_MAX_USDC_PER_COMMAND", "0", "above 0"),
            ("APP_LOG_LEVEL", "verbose", "one of"),
            (
                "VIGIL_LOOKUP_TABLE",
                "not-a-key",
                "VIGIL_LOOKUP_TABLE is not a base58",
            ),
        ];
        for (key, value, needle) in cases {
            let mut source = full();
            source.insert(key.to_string(), value.to_string());
            match validate(&source, Requirement::Read, Some("/home/op".into())) {
                Err(CliError::Config(p)) => {
                    assert!(p.iter().any(|x| x.contains(needle)), "{key}={value}: {p:?}")
                }
                other => panic!("{key}={value}: {other:?}"),
            }
        }
        // Positive control: the unmodified source passes.
        assert!(validate(&full(), Requirement::Read, Some("/home/op".into())).is_ok());
        // A `~/` keypair path with no home directory to expand it is refused.
        assert!(validate(&full(), Requirement::Read, None).is_err());
    }

    #[test]
    fn the_example_file_lists_every_key_with_no_value() {
        let text = include_str!("../.env.example");
        let keys: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                l.strip_suffix('=')
                    .unwrap_or_else(|| panic!("a value in .env.example: {l}"))
            })
            .collect();
        assert_eq!(keys, ENV_KEYS);
        let parsed = parse_dotenv(text).expect("parses");
        assert!(parsed.values().all(String::is_empty));
    }

    #[test]
    fn dotenv_refuses_unknown_keys_and_reads_quotes() {
        let parsed =
            parse_dotenv("# c\nAPP_LOG_LEVEL=\"debug\"\n\nexport SOLANA_CLUSTER='mainnet-beta'\n")
                .expect("parses");
        assert_eq!(parsed["APP_LOG_LEVEL"], "debug");
        assert_eq!(parsed["SOLANA_CLUSTER"], "mainnet-beta");
        assert!(matches!(
            parse_dotenv("VIGIL_PROGRAM=abc\n"),
            Err(CliError::Config(_))
        ));
    }

    #[test]
    fn the_environment_overrides_the_file() {
        let dir = std::env::temp_dir().join(format!("vigil-cli-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("vigil.env");
        std::fs::write(&file, "APP_LOG_LEVEL=info\nSOLANA_CLUSTER=mainnet-beta\n").expect("write");
        let env = |key: &str| (key == "APP_LOG_LEVEL").then(|| "warn".to_string());
        let source = read_source(Some(&file), &env).expect("read");
        assert_eq!(source["APP_LOG_LEVEL"], "warn");
        assert_eq!(source["SOLANA_CLUSTER"], "mainnet-beta");
        // An explicitly named file that does not exist is an error.
        assert!(read_source(Some(&dir.join("absent.env")), &|_| None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
