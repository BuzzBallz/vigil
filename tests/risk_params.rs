//! The published calibration on chain: `risk/out/risk-params.json` loaded,
//! and for every listed token the admin instructions that store its weight
//! table and hedge parameters sent on LiteSVM. Every table must pass the
//! program's validation, the pool's `risk_params_hash` must equal the file's
//! 32 hash bytes, and the tables read back must give the file's numbers.
//! Unlisted tokens (`listed: "false"`, no table) are skipped and counted.
//!
//! What the file does not carry: the hedge order's slippage cap and the
//! rebalance fee are policy, not calibration; this test stores the desk's
//! (100 bps, 0). The perp link is a placeholder (the fixture exchange has
//! three perps, not the tokens' own): listing does not verify it, valuation
//! does, and no valuation runs here. A token with a mint fixture
//! (`tests/fixtures/mints`) is listed with its real mainnet bytes; the others
//! with a synthetic legacy SPL mint of the file's decimals at the file's
//! address (the token program is not what the test is about).

use serde_json::Value;
use solana_pubkey::Pubkey;
use vigil::state::{
    AssetClass, HedgeParams, PerpLink, ValuationKind, WeightPair, WeightRow, WeightTable,
};
use vigil::ListAssetParams;
use vigil_tests::client;
use vigil_tests::desk::{synthetic_mint, Desk, SEEDS};
use vigil_tests::harness::repo_root;
use vigil_tests::mints::load_mint;

fn u16_of(v: &Value) -> u16 {
    u16::try_from(v.as_u64().unwrap_or_else(|| panic!("integer: {v}"))).expect("fits a u16")
}

fn pair(v: &Value) -> WeightPair {
    WeightPair {
        initial: u16_of(&v["initial"]),
        maintenance: u16_of(&v["maintenance"]),
    }
}

/// The weight table and hedge parameters of one token, from the file.
fn from_file(asset: &Value, row_order: &[&str]) -> (WeightTable, HedgeParams) {
    let table = &asset["weight_table"];
    let rows_json = table["rows"].as_array().expect("rows");
    assert_eq!(rows_json.len(), 5);
    let mut rows = [WeightRow::default(); 5];
    let mut margin_bps = [WeightPair::default(); 5];
    for (i, name) in row_order.iter().enumerate() {
        // Rows are labelled: take them by name, not by position.
        let row = rows_json
            .iter()
            .find(|r| r["row"] == *name)
            .unwrap_or_else(|| panic!("row {name}"));
        let tiers = row["tiers"].as_array().expect("tiers");
        assert_eq!(tiers.len(), 3);
        for (t, cell) in tiers.iter().enumerate() {
            rows[i].tiers[t] = pair(cell);
        }
        rows[i].hedged = pair(&row["hedged"]);
        margin_bps[i] = pair(&asset["components_bps"][*name]["hedge_margin"]);
    }
    let thresholds = table["size_thresholds_usd"].as_array().expect("thresholds");
    let weights = WeightTable {
        size_thresholds_usd: [
            thresholds[0].as_u64().expect("u64"),
            thresholds[1].as_u64().expect("u64"),
        ],
        rows,
    };
    let hedge = HedgeParams {
        margin_bps,
        max_slippage_bps: 100,
        rebalance_fee_bps: 0,
        liq_bonus_bps: u16_of(&asset["liq_bonus_bps"]),
    };
    (weights, hedge)
}

#[test]
fn the_published_calibration_loads_validates_and_reads_back() {
    let path = repo_root().join("risk/out/risk-params.json");
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("risk-params.json"))
            .expect("JSON");
    let hashed = &file["hashed"];
    assert_eq!(hashed["format"], "vigil-risk-params/2");
    let version = u32::try_from(hashed["params_version"].as_u64().expect("version")).unwrap();
    let hash: [u8; 32] = file["hash"]["bytes32"]
        .as_array()
        .expect("bytes32")
        .iter()
        .map(|b| u8::try_from(b.as_u64().expect("byte")).expect("a byte"))
        .collect::<Vec<u8>>()
        .try_into()
        .expect("32 bytes");
    // The file's two spellings of its hash agree.
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(file["hash"]["hex"], hex.as_str());
    let row_order: Vec<&str> = hashed["row_order"]
        .as_array()
        .expect("row_order")
        .iter()
        .map(|r| r.as_str().expect("row name"))
        .collect();
    assert_eq!(
        row_order,
        ["OPEN", "EXTENDED", "NIGHT", "WEEKEND", "EVENT"],
        "the program's row order"
    );

    let mut d = Desk::new(0);
    let admin = d.admin;
    let sol = d.entry_index("SOL");
    let market = d.world.market("SOL");
    let mut stored: Vec<(String, Pubkey, WeightTable, HedgeParams)> = Vec::new();
    let mut skipped = Vec::new();
    for (i, asset) in hashed["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .enumerate()
    {
        let token = asset["token"].as_str().expect("token").to_string();
        if asset["listed"] != "true" {
            assert!(
                asset.get("weight_table").is_none(),
                "{token}: unlisted with a table"
            );
            skipped.push(token);
            continue;
        }
        let address: Pubkey = asset["mint"]
            .as_str()
            .expect("mint")
            .parse()
            .expect("pubkey");
        let decimals = u8::try_from(asset["decimals"].as_u64().expect("decimals")).unwrap();
        let fixture_name = token.replace('-', "_");
        let has_fixture = repo_root()
            .join(format!("tests/fixtures/mints/{fixture_name}.json"))
            .exists();
        let mint = if has_fixture {
            let real = load_mint(&fixture_name);
            assert_eq!(real.address, address, "{token}: fixture address");
            real
        } else {
            let mut synthetic = synthetic_mint(&token, 0x90 + i as u8, decimals);
            synthetic.address = address;
            synthetic
        };
        d.world.install_mint(&mint);
        let params = ListAssetParams {
            class: AssetClass::Stock,
            issuer_id: 0,
            valuation: ValuationKind::PhoenixIndex {
                perp_asset_index: sol,
            },
            perp: PerpLink {
                perp_asset_index: sol,
                orderbook: market.orderbook,
                spline_collection: market.spline_collection,
            },
            cap_raw: u64::MAX,
        };
        d.ok(
            &format!("list_asset {token}"),
            client::list_asset(&d.world, &admin, &address, params),
            SEEDS.admin,
        );
        let (table, hedge) = from_file(asset, &row_order);
        let ix = client::set_weight_table(&d.world, &admin, &address, table, version, hash, hedge);
        d.ok(&format!("set_weight_table {token}"), ix, SEEDS.admin);
        stored.push((token, address, table, hedge));
    }
    assert_eq!(skipped, ["NVDAon"], "the listing rule's one refusal");
    assert_eq!(stored.len(), 13);

    let pool = d.pool_state();
    assert_eq!(
        (pool.risk_params_version, pool.risk_params_hash),
        (version, hash)
    );
    for (token, address, table, hedge) in &stored {
        let asset: vigil::state::Asset =
            client::read_account(&d.world, &client::asset_address(&d.pool.pool, address));
        assert_eq!(asset.weights, *table, "{token}: weights");
        assert_eq!(asset.hedge, *hedge, "{token}: hedge parameters");
        assert_eq!(asset.params_version, version, "{token}");
        println!(
            "RISK | {token} | OPEN tier 0 {}/{} | WEEKEND hedged {}/{} | hedge_margin WEEKEND {}/{} EVENT {}/{} | bonus {}",
            table.rows[0].tiers[0].initial,
            table.rows[0].tiers[0].maintenance,
            table.rows[3].hedged.initial,
            table.rows[3].hedged.maintenance,
            hedge.margin_bps[3].initial,
            hedge.margin_bps[3].maintenance,
            hedge.margin_bps[4].initial,
            hedge.margin_bps[4].maintenance,
            hedge.liq_bonus_bps,
        );
    }
    // Spot checks written out from the file (TSLAx).
    let (_, _, tsla_table, tsla_hedge) = stored.iter().find(|(t, ..)| t == "TSLAx").expect("TSLAx");
    assert_eq!(
        tsla_table.rows[0].tiers[0],
        WeightPair {
            initial: 8602,
            maintenance: 9147
        }
    );
    assert_eq!(
        tsla_table.rows[4].hedged,
        WeightPair {
            initial: 8849,
            maintenance: 9349
        }
    );
    assert_eq!(
        tsla_hedge.margin_bps[0],
        WeightPair {
            initial: 982,
            maintenance: 694
        }
    );
    assert_eq!(
        tsla_hedge.margin_bps[3],
        WeightPair {
            initial: 1829,
            maintenance: 1352
        }
    );
    assert_eq!(tsla_hedge.liq_bonus_bps, 164);
    // The largest margin of the file (ANT-BP, an earnings night: 144% of
    // the notional) is inside the program's bound.
    let ant = stored.iter().find(|(t, ..)| t == "ANT-BP").expect("ANT-BP");
    assert_eq!(
        ant.3.margin_bps[4],
        WeightPair {
            initial: 14_400,
            maintenance: 9_645
        }
    );
}
