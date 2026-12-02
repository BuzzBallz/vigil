//! Names from the committed IDL (`docs/contracts/vigil.idl.json`, pinned to
//! the code by `tests/idl.rs`): error codes, event and instruction
//! discriminators, so that a simulation failure or a receipt says
//! `InitialHealthViolated` rather than `Custom(6089)`.

use std::sync::OnceLock;

use serde_json::Value;

const IDL: &str = include_str!("../../../docs/contracts/vigil.idl.json");

struct Names {
    errors: Vec<(u32, String, String)>,
    events: Vec<([u8; 8], String)>,
    instructions: Vec<([u8; 8], String)>,
}

fn disc(value: &Value) -> Option<[u8; 8]> {
    let bytes: Vec<u8> = value
        .as_array()?
        .iter()
        .filter_map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
        .collect();
    bytes.try_into().ok()
}

fn names() -> &'static Names {
    static NAMES: OnceLock<Names> = OnceLock::new();
    NAMES.get_or_init(|| {
        let idl: Value = serde_json::from_str(IDL).unwrap_or(Value::Null);
        let list = |key: &str| idl[key].as_array().cloned().unwrap_or_default();
        Names {
            errors: list("errors")
                .iter()
                .filter_map(|e| {
                    Some((
                        u32::try_from(e["code"].as_u64()?).ok()?,
                        e["name"].as_str()?.to_string(),
                        e["msg"].as_str().unwrap_or("").to_string(),
                    ))
                })
                .collect(),
            events: list("events")
                .iter()
                .filter_map(|e| Some((disc(&e["discriminator"])?, e["name"].as_str()?.to_string())))
                .collect(),
            instructions: list("instructions")
                .iter()
                .filter_map(|e| Some((disc(&e["discriminator"])?, e["name"].as_str()?.to_string())))
                .collect(),
        }
    })
}

/// `(name, message)` of a Vigil error code.
pub fn error(code: u32) -> Option<(&'static str, &'static str)> {
    names()
        .errors
        .iter()
        .find(|(c, ..)| *c == code)
        .map(|(_, n, m)| (n.as_str(), m.as_str()))
}

/// Name of the event whose data starts with `data`'s discriminator.
pub fn event(data: &[u8]) -> Option<&'static str> {
    let head: [u8; 8] = data.get(..8)?.try_into().ok()?;
    names()
        .events
        .iter()
        .find(|(d, _)| *d == head)
        .map(|(_, n)| n.as_str())
}

/// Name of the Vigil instruction whose data starts with `data`'s discriminator.
pub fn instruction(data: &[u8]) -> Option<&'static str> {
    let head: [u8; 8] = data.get(..8)?.try_into().ok()?;
    names()
        .instructions
        .iter()
        .find(|(d, _)| *d == head)
        .map(|(_, n)| n.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anchor_lang::Discriminator;

    #[test]
    fn names_come_from_the_committed_idl() {
        assert_eq!(error(6089).map(|e| e.0), Some("InitialHealthViolated"));
        assert_eq!(error(6118).map(|e| e.0), Some("LiquidationLowersHealth"));
        assert_eq!(error(42), None);
        assert_eq!(
            instruction(vigil::instruction::RebalanceHedge::DISCRIMINATOR),
            Some("rebalance_hedge")
        );
        assert_eq!(
            event(vigil::events::HedgeRebalanced::DISCRIMINATOR),
            Some("HedgeRebalanced")
        );
    }
}
