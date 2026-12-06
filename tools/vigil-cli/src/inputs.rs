//! The two committed input files: the calibration (`risk/out/risk-params.json`,
//! schema `docs/contracts/risk-params.schema.json`) and the NYSE calendar
//! (`tests/fixtures/calendar/nyse-2026-12_2027-12.json`). Read the same way
//! `tests/risk_params.rs` and `tests/src/calendar_data.rs` read them.

use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};
use solana_pubkey::Pubkey;
use vigil::state::{AssetClass, HedgeParams, WeightPair, WeightRow, WeightTable};

use crate::error::{CliError, CliResult};

/// The program's row order.
pub const ROW_ORDER: [&str; 5] = ["OPEN", "EXTENDED", "NIGHT", "WEEKEND", "EVENT"];

/// One token of the calibration.
#[derive(Clone, Debug)]
pub struct RiskToken {
    pub token: String,
    pub mint: Pubkey,
    pub decimals: u8,
    /// Phoenix perp symbol the calibration used (e.g. `TSLA`).
    pub perp: String,
    pub listed: bool,
    pub issuer: String,
    pub group: String,
    /// The weight table and the hedge margins; `None` for an unlisted token.
    pub table: Option<WeightTable>,
    pub hedge_margin: [WeightPair; 5],
    pub liq_bonus_bps: u16,
}

impl RiskToken {
    pub fn class(&self) -> AssetClass {
        match self.group.as_str() {
            "etf_equity" => AssetClass::Etf,
            _ => AssetClass::Stock,
        }
    }

    /// The tool's issuer numbering (the program stores the number, nothing reads it).
    pub fn issuer_id(&self) -> u16 {
        match self.issuer.as_str() {
            "xStocks (Backed)" => 1,
            "Backpack Securities" => 2,
            "Ondo Global Markets" => 3,
            _ => 0,
        }
    }

    /// The hedge parameters: the file's margins and bonus, and the two policy
    /// values the file does not carry (slippage cap, rebalance fee).
    pub fn hedge(&self, max_slippage_bps: u16, rebalance_fee_bps: u16) -> HedgeParams {
        HedgeParams {
            margin_bps: self.hedge_margin,
            max_slippage_bps,
            rebalance_fee_bps,
            liq_bonus_bps: self.liq_bonus_bps,
        }
    }
}

/// The calibration file.
#[derive(Clone, Debug)]
pub struct RiskParams {
    pub version: u32,
    pub hash: [u8; 32],
    pub hash_hex: String,
    pub calibration_date: String,
    pub tokens: Vec<RiskToken>,
}

impl RiskParams {
    pub fn token(&self, name: &str) -> CliResult<&RiskToken> {
        self.tokens
            .iter()
            .find(|t| t.token == name || t.mint.to_string() == name)
            .ok_or_else(|| {
                CliError::Input(format!(
                    "no token {name:?} in the calibration (tokens: {})",
                    self.tokens
                        .iter()
                        .map(|t| t.token.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })
    }
}

fn bad(what: &str) -> CliError {
    CliError::Input(format!("risk-params.json: {what}"))
}

fn u16_of(v: &Value, what: &str) -> CliResult<u16> {
    v.as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| bad(&format!("{what} is not a u16")))
}

fn pair(v: &Value, what: &str) -> CliResult<WeightPair> {
    Ok(WeightPair {
        initial: u16_of(&v["initial"], what)?,
        maintenance: u16_of(&v["maintenance"], what)?,
    })
}

/// The calibration's canonical serialization of a JSON value
/// (`vigil_risk.calibrate.canonical_bytes`: keys sorted, no whitespace,
/// non-ASCII escaped as `\uXXXX`), written out key by key so that it does
/// not depend on how `serde_json` orders a map.
pub fn canonical_json(value: &Value) -> String {
    fn string(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{08}' => out.push_str("\\b"),
                '\u{0c}' => out.push_str("\\f"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        out.push_str(&format!("\\u{unit:04x}"));
                    }
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }
    fn write(out: &mut String, value: &Value) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push('{');
                for (i, key) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    string(out, key);
                    out.push(':');
                    write(out, &map[key.as_str()]);
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(out, item);
                }
                out.push(']');
            }
            Value::String(text) => string(out, text),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(&mut out, value);
    out
}

pub fn parse_risk_params(text: &str) -> CliResult<RiskParams> {
    let file: Value = serde_json::from_str(text).map_err(|e| bad(&format!("not JSON: {e}")))?;
    let hashed = &file["hashed"];
    if hashed["format"] != "vigil-risk-params/2" {
        return Err(bad("format is not vigil-risk-params/2"));
    }
    let version = hashed["params_version"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| bad("params_version"))?;
    let bytes: Vec<u8> = file["hash"]["bytes32"]
        .as_array()
        .ok_or_else(|| bad("hash.bytes32"))?
        .iter()
        .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
        .collect::<Option<_>>()
        .ok_or_else(|| bad("hash.bytes32 holds a non-byte"))?;
    let hash: [u8; 32] = bytes
        .try_into()
        .map_err(|_| bad("hash.bytes32 is not 32 bytes"))?;
    let hash_hex = crate::config::encode_hex(&hash);
    if file["hash"]["hex"] != hash_hex.as_str() {
        return Err(bad("hash.hex and hash.bytes32 disagree"));
    }
    // The hash must be the calibration's own (`vigil_risk.calibrate.params_hash`):
    // a file edited without re-hashing would write weights the pool's
    // `risk_params_hash` does not identify.
    let canonical: [u8; 32] = Sha256::digest(canonical_json(hashed).as_bytes()).into();
    if canonical != hash {
        return Err(bad(&format!(
            "hash.hex is {hash_hex}, but the SHA-256 of the canonical form of `hashed` is {}: the file was edited without re-hashing",
            crate::config::encode_hex(&canonical)
        )));
    }
    let order: Vec<&str> = hashed["row_order"]
        .as_array()
        .ok_or_else(|| bad("row_order"))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if order != ROW_ORDER {
        return Err(bad("row_order is not the program's"));
    }
    let mut tokens = Vec::new();
    for asset in hashed["assets"].as_array().ok_or_else(|| bad("assets"))? {
        let token = asset["token"]
            .as_str()
            .ok_or_else(|| bad("token"))?
            .to_string();
        let mint: Pubkey = asset["mint"]
            .as_str()
            .and_then(|m| m.parse().ok())
            .ok_or_else(|| bad(&format!("{token}: mint")))?;
        let decimals = asset["decimals"]
            .as_u64()
            .and_then(|d| u8::try_from(d).ok())
            .ok_or_else(|| bad(&format!("{token}: decimals")))?;
        let listed = asset["listed"] == "true";
        let (table, hedge_margin, liq_bonus_bps) = if listed {
            let t = &asset["weight_table"];
            let rows_json = t["rows"]
                .as_array()
                .ok_or_else(|| bad(&format!("{token}: rows")))?;
            let mut rows = [WeightRow::default(); 5];
            let mut margins = [WeightPair::default(); 5];
            for (i, name) in ROW_ORDER.iter().enumerate() {
                // Rows are labelled: taken by name, not by position.
                let row = rows_json
                    .iter()
                    .find(|r| r["row"] == *name)
                    .ok_or_else(|| bad(&format!("{token}: row {name}")))?;
                let tiers = row["tiers"]
                    .as_array()
                    .ok_or_else(|| bad(&format!("{token}: tiers")))?;
                if tiers.len() != 3 {
                    return Err(bad(&format!("{token}: {name} has {} tiers", tiers.len())));
                }
                for (k, cell) in tiers.iter().enumerate() {
                    rows[i].tiers[k] = pair(cell, &format!("{token} {name} tier {k}"))?;
                }
                rows[i].hedged = pair(&row["hedged"], &format!("{token} {name} hedged"))?;
                margins[i] = pair(
                    &asset["components_bps"][*name]["hedge_margin"],
                    &format!("{token} {name} hedge_margin"),
                )?;
            }
            let th = t["size_thresholds_usd"]
                .as_array()
                .ok_or_else(|| bad(&format!("{token}: thresholds")))?;
            let threshold = |i: usize| {
                th.get(i)
                    .and_then(Value::as_u64)
                    .ok_or_else(|| bad(&format!("{token}: threshold {i}")))
            };
            let table = WeightTable {
                size_thresholds_usd: [threshold(0)?, threshold(1)?],
                rows,
            };
            (
                Some(table),
                margins,
                u16_of(&asset["liq_bonus_bps"], "liq_bonus_bps")?,
            )
        } else {
            (None, [WeightPair::default(); 5], 0)
        };
        tokens.push(RiskToken {
            token,
            mint,
            decimals,
            perp: asset["perp"].as_str().unwrap_or("").to_string(),
            listed,
            issuer: asset["issuer"].as_str().unwrap_or("").to_string(),
            group: asset["group"].as_str().unwrap_or("").to_string(),
            table,
            hedge_margin,
            liq_bonus_bps,
        });
    }
    Ok(RiskParams {
        version,
        hash,
        hash_hex,
        calibration_date: hashed["calibration_date"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        tokens,
    })
}

pub fn load_risk_params(path: &Path) -> CliResult<RiskParams> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| CliError::Input(format!("cannot read {}: {e}", path.display())))?;
    parse_risk_params(&text)
}

/// Calendar dates as day numbers (days since 1970-01-01 of the ET date).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarDates {
    pub first_day: u32,
    pub last_day: u32,
    pub closures: Vec<u32>,
    pub early_closes: Vec<u32>,
    pub first_iso: String,
    pub last_iso: String,
}

/// Day number of an ISO date `YYYY-MM-DD`.
pub fn day_number(iso: &str) -> CliResult<u32> {
    let bad = || CliError::Input(format!("calendar: {iso:?} is not an ISO date"));
    let parts: Vec<&str> = iso.split('-').collect();
    if parts.len() != 3 {
        return Err(bad());
    }
    let y: i64 = parts[0].parse().map_err(|_| bad())?;
    let m: u32 = parts[1].parse().map_err(|_| bad())?;
    let d: u32 = parts[2].parse().map_err(|_| bad())?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(bad());
    }
    u32::try_from(vigil::sessions::days_from_civil(y, m, d)).map_err(|_| bad())
}

pub fn parse_calendar(text: &str) -> CliResult<CalendarDates> {
    let v: Value = serde_json::from_str(text)
        .map_err(|e| CliError::Input(format!("calendar: not JSON: {e}")))?;
    let date = |key: &str| -> CliResult<(u32, String)> {
        let iso = v[key]
            .as_str()
            .ok_or_else(|| CliError::Input(format!("calendar: {key}")))?;
        Ok((day_number(iso)?, iso.to_string()))
    };
    let list = |key: &str| -> CliResult<Vec<u32>> {
        v[key]
            .as_array()
            .ok_or_else(|| CliError::Input(format!("calendar: {key}")))?
            .iter()
            .map(|d| day_number(d.as_str().unwrap_or("")))
            .collect()
    };
    let (first_day, first_iso) = date("first_day")?;
    let (last_day, last_iso) = date("last_day")?;
    Ok(CalendarDates {
        first_day,
        last_day,
        closures: list("full_closures")?,
        early_closes: list("early_closes")?,
        first_iso,
        last_iso,
    })
}

pub fn load_calendar(path: &Path) -> CliResult<CalendarDates> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| CliError::Input(format!("cannot read {}: {e}", path.display())))?;
    parse_calendar(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::repo_root;

    #[test]
    fn the_committed_calibration_loads_with_its_hash() {
        let rp = load_risk_params(&repo_root().join("risk/out/risk-params.json")).expect("loads");
        assert_eq!(rp.version, 2);
        assert_eq!(
            rp.hash_hex,
            "9f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549"
        );
        assert_eq!(rp.tokens.iter().filter(|t| t.listed).count(), 13);
        let tsla = rp.token("TSLAx").expect("TSLAx");
        // The same spot checks as tests/risk_params.rs.
        let table = tsla.table.expect("listed");
        assert_eq!(
            table.rows[0].tiers[0],
            WeightPair {
                initial: 8602,
                maintenance: 9147
            }
        );
        assert_eq!(
            tsla.hedge_margin[3],
            WeightPair {
                initial: 1829,
                maintenance: 1352
            }
        );
        assert_eq!(tsla.liq_bonus_bps, 164);
        assert_eq!(tsla.perp, "TSLA");
        assert!(rp.token("NVDAon").expect("present").table.is_none());
        assert!(rp.token("NOPE").is_err());
    }

    #[test]
    fn a_tampered_hash_is_refused() {
        let text =
            std::fs::read_to_string(repo_root().join("risk/out/risk-params.json")).expect("read");
        let tampered = text.replacen(
            "9f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549",
            "0f3b8e79419e950255239f6961aa9422011d42bc664b5d721a2f962a67607549",
            1,
        );
        assert_ne!(text, tampered);
        assert!(parse_risk_params(&tampered).is_err());
        assert!(parse_risk_params(&text).is_ok());
    }

    /// A weight edited without re-hashing is refused; the same edit with
    /// the hash of its canonical form (the calibration's) is accepted.
    #[test]
    fn a_weight_edited_without_rehashing_is_refused() {
        let text =
            std::fs::read_to_string(repo_root().join("risk/out/risk-params.json")).expect("read");
        let mut file: Value = serde_json::from_str(&text).expect("JSON");
        let tsla = file["hashed"]["assets"]
            .as_array_mut()
            .expect("assets")
            .iter_mut()
            .find(|a| a["token"] == "TSLAx")
            .expect("TSLAx");
        tsla["weight_table"]["rows"][0]["tiers"][0]["initial"] = serde_json::json!(8601);
        let edited = file.to_string();
        let error = parse_risk_params(&edited).expect_err("refused").to_string();
        assert!(error.contains("edited without re-hashing"), "{error}");
        let digest: [u8; 32] = Sha256::digest(canonical_json(&file["hashed"]).as_bytes()).into();
        file["hash"]["bytes32"] = serde_json::json!(digest.to_vec());
        file["hash"]["hex"] = serde_json::json!(crate::config::encode_hex(&digest));
        let rehashed = parse_risk_params(&file.to_string()).expect("accepted once re-hashed");
        assert_eq!(
            rehashed
                .token("TSLAx")
                .expect("TSLAx")
                .table
                .expect("listed")
                .rows[0]
                .tiers[0]
                .initial,
            8601
        );
    }

    /// The canonical form is Python's `json.dumps(sort_keys=True,
    /// separators=(",", ":"), ensure_ascii=True)`, whatever the input order.
    #[test]
    fn the_canonical_form_sorts_keys_and_escapes_like_the_calibration() {
        let v: Value =
            serde_json::from_str(r#"{"b": [1, {"z": "é\"\n", "a": -2}], "a": "\u007f"}"#)
                .expect("JSON");
        assert_eq!(
            canonical_json(&v),
            "{\"a\":\"\\u007f\",\"b\":[1,{\"a\":-2,\"z\":\"\\u00e9\\\"\\n\"}]}"
        );
    }

    #[test]
    fn the_committed_calendar_loads() {
        let c =
            load_calendar(&repo_root().join("tests/fixtures/calendar/nyse-2026-12_2027-12.json"))
                .expect("loads");
        assert_eq!(c.first_iso, "2026-12-01");
        assert_eq!(c.last_iso, "2027-12-31");
        assert_eq!((c.closures.len(), c.early_closes.len()), (11, 2));
        assert_eq!(c.first_day, day_number("2026-12-01").expect("date"));
        assert!(day_number("2026-13-01").is_err());
    }
}
