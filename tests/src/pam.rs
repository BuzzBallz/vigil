//! Phoenix's mainnet `PerpAssetMap` (`tests/fixtures/perp-asset-map`),
//! fetched once, read-only, by `tests/tools/fetch_perp_asset_map.py`, with
//! the answers of Phoenix's public API for nine markets at the same moment.
//!
//! The raw account data is stored gzip-compressed (1,622,064 bytes, mostly
//! empty slots); its length and SHA-256 are in `mainnet.json` and are checked
//! on every load, so a corrupted or edited fixture fails loudly.

use std::io::Read;
use std::path::PathBuf;

use solana_account::Account;
use solana_pubkey::Pubkey;

use crate::fixtures::sha256_hex;
use crate::harness::World;

/// The fixture and its metadata.
pub struct PamFixture {
    pub address: Pubkey,
    pub owner: Pubkey,
    pub lamports: u64,
    pub slot: u64,
    pub fetched_at_unix: f64,
    pub data: Vec<u8>,
    pub meta: serde_json::Value,
}

/// The markets whose API values were recorded at fetch time.
pub const MARKETS: [&str; 9] = [
    "NVDA", "TSLA", "SPY", "QQQ", "AAPL", "GOOGL", "META", "MU", "CRCL",
];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/perp-asset-map")
}

/// Load and verify the mainnet fixture.
pub fn load_mainnet_pam() -> PamFixture {
    let meta_path = dir().join("mainnet.json");
    let text = std::fs::read_to_string(&meta_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", meta_path.display()));
    let meta: serde_json::Value = serde_json::from_str(&text).expect("mainnet.json");
    let gz_path = dir().join("mainnet.bin.gz");
    let compressed = std::fs::read(&gz_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", gz_path.display()));
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(compressed.as_slice())
        .read_to_end(&mut data)
        .expect("gunzip the PerpAssetMap fixture");
    assert_eq!(
        data.len() as u64,
        meta["length"].as_u64().expect("length"),
        "PerpAssetMap fixture length"
    );
    assert_eq!(
        sha256_hex(&data),
        meta["sha256"].as_str().expect("sha256"),
        "PerpAssetMap fixture SHA-256: re-fetch with tests/tools/fetch_perp_asset_map.py"
    );
    let key = |field: &str| -> Pubkey {
        meta[field]
            .as_str()
            .unwrap_or_else(|| panic!("{field}"))
            .parse()
            .unwrap_or_else(|error| panic!("{field}: {error:?}"))
    };
    PamFixture {
        address: key("address"),
        owner: key("owner"),
        lamports: meta["lamports"].as_u64().expect("lamports"),
        slot: meta["slot"].as_u64().expect("slot"),
        fetched_at_unix: meta["fetched_at_unix"].as_f64().expect("fetched_at_unix"),
        data,
        meta,
    }
}

impl PamFixture {
    /// Phoenix's asset id (= entry index) of `symbol`, from the API answer.
    pub fn asset_id(&self, symbol: &str) -> u32 {
        self.meta["api_market"][symbol]["assetId"]
            .as_u64()
            .unwrap_or_else(|| panic!("assetId of {symbol}")) as u32
    }

    /// The orderbook of `symbol`, from the API answer.
    pub fn market_pubkey(&self, symbol: &str) -> Pubkey {
        self.meta["api_market"][symbol]["marketPubkey"]
            .as_str()
            .unwrap_or_else(|| panic!("marketPubkey of {symbol}"))
            .parse()
            .expect("marketPubkey")
    }

    /// `(price in USD, slot)` of the API's mark price for `symbol`.
    pub fn api_mark(&self, symbol: &str) -> (f64, u64) {
        let mark = &self.meta["api_mark_price"][symbol]["markPrice"];
        (
            mark["price"].as_f64().expect("markPrice.price"),
            mark["slot"].as_u64().expect("markPrice.slot"),
        )
    }

    /// Byte range of entry `index` in `data`.
    pub fn entry_range(index: u32) -> std::ops::Range<usize> {
        let start = phoenix_cpi::PERP_ASSET_MAP_HEADER_LEN
            + index as usize * phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN;
        start..start + phoenix_cpi::PERP_ASSET_MAP_ENTRY_LEN
    }
}

impl World {
    /// Write `data` as Phoenix's perp asset map at `address` (owner Phoenix).
    pub fn install_pam(&mut self, address: Pubkey, data: Vec<u8>, lamports: u64) {
        self.set_account(
            address,
            Account {
                lamports,
                data,
                owner: phoenix_cpi::PHOENIX_PROGRAM_ID,
                executable: false,
                rent_epoch: 0,
            },
        );
    }
}
