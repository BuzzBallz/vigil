//! Real mainnet mint accounts (fetched read-only, `tests/fixtures/mints`) and
//! token accounts forged around them.
//!
//! Each fixture is the `getAccountInfo` answer for one mint at one slot:
//! owner, lamports and data (base64). Loading one into LiteSVM reproduces the
//! mint exactly, extensions included; nothing is fetched at test time.

use std::path::PathBuf;

use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use crate::harness::{World, ASSOCIATED_TOKEN_PROGRAM_ID};

pub const TOKEN_2022_PROGRAM_ID: Pubkey =
    solana_pubkey::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

/// One mint account as fetched from mainnet.
#[derive(Clone, Debug)]
pub struct MintFixture {
    pub name: String,
    pub address: Pubkey,
    pub owner: Pubkey,
    pub lamports: u64,
    pub data: Vec<u8>,
    pub slot: u64,
}

impl MintFixture {
    pub fn decimals(&self) -> u8 {
        self.data[44]
    }
}

/// Standard base64 (with padding), enough for the fixtures.
pub fn base64_decode(text: &str) -> Vec<u8> {
    let value = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("not base64: {c}"),
        }
    };
    let bytes: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    assert_eq!(bytes.len() % 4, 0, "base64 length");
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        let mut n = 0u32;
        for &c in &chunk[..4 - pad] {
            n = n << 6 | value(c);
        }
        n <<= 6 * pad as u32;
        let decoded = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&decoded[..3 - pad]);
    }
    out
}

/// Load `tests/fixtures/mints/<name>.json`.
pub fn load_mint(name: &str) -> MintFixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/mints")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let json: serde_json::Value = serde_json::from_str(&text).expect("mint fixture JSON");
    let key = |field: &str| -> Pubkey {
        json[field]
            .as_str()
            .unwrap_or_else(|| panic!("{field}"))
            .parse()
            .unwrap_or_else(|error| panic!("{field}: {error:?}"))
    };
    let data = base64_decode(json["data_base64"].as_str().expect("data_base64"));
    assert_eq!(
        data.len() as u64,
        json["space"].as_u64().expect("space"),
        "{name}: decoded length"
    );
    MintFixture {
        name: name.to_string(),
        address: key("address"),
        owner: key("owner"),
        lamports: json["lamports"].as_u64().expect("lamports"),
        data,
        slot: json["slot"].as_u64().expect("slot"),
    }
}

impl World {
    /// Write a mint fixture into the world at its mainnet address.
    pub fn install_mint(&mut self, mint: &MintFixture) {
        self.set_account(
            mint.address,
            Account {
                lamports: mint.lamports,
                data: mint.data.clone(),
                owner: mint.owner,
                executable: false,
                rent_epoch: 0,
            },
        );
    }

    /// Create `owner`'s associated token account for `mint` with the real
    /// token program (so every account extension the mint requires is
    /// there), then forge its balance to `amount`. Returns its address.
    pub fn forge_token_balance(
        &mut self,
        payer_seed: &str,
        payer: &Pubkey,
        owner: &Pubkey,
        mint: &MintFixture,
        amount: u64,
    ) -> Pubkey {
        let ata = associated_token_address_for(owner, &mint.address, &mint.owner);
        let create = Instruction {
            program_id: ASSOCIATED_TOKEN_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(*payer, true),
                AccountMeta::new(ata, false),
                AccountMeta::new_readonly(*owner, false),
                AccountMeta::new_readonly(mint.address, false),
                AccountMeta::new_readonly(phoenix_cpi::SYSTEM_PROGRAM_ID, false),
                AccountMeta::new_readonly(mint.owner, false),
            ],
            data: vec![1],
        };
        self.send_ok(
            &format!("create {} account", mint.name),
            vec![create],
            payer_seed,
        );
        self.set_token_amount(&ata, amount);
        ata
    }

    /// Overwrite the amount of a token account (either program).
    pub fn set_token_amount(&mut self, token_account: &Pubkey, amount: u64) {
        let mut account = self
            .account(token_account)
            .unwrap_or_else(|| panic!("{token_account} should exist"));
        account.data[64..72].copy_from_slice(&amount.to_le_bytes());
        self.set_account(*token_account, account);
    }

    /// Overwrite the `state` byte of a token account (1 initialized, 2 frozen).
    pub fn set_token_state(&mut self, token_account: &Pubkey, state: u8) {
        let mut account = self
            .account(token_account)
            .unwrap_or_else(|| panic!("{token_account} should exist"));
        account.data[108] = state;
        self.set_account(*token_account, account);
    }
}

/// The associated token account of `owner` for `mint` under `token_program`.
pub fn associated_token_address_for(
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
) -> Pubkey {
    Pubkey::find_program_address(
        &[owner.as_ref(), token_program.as_ref(), mint.as_ref()],
        &ASSOCIATED_TOKEN_PROGRAM_ID,
    )
    .0
}

/// Offset of a Token-2022 mint extension's value, by TLV walk; `None` if absent.
pub fn mint_extension_offset(data: &[u8], extension_type: u16) -> Option<usize> {
    let mut offset = 166;
    while offset + 4 <= data.len() {
        let kind = u16::from_le_bytes([data[offset], data[offset + 1]]);
        let len = usize::from(u16::from_le_bytes([data[offset + 2], data[offset + 3]]));
        if kind == extension_type {
            return Some(offset + 4);
        }
        if kind == 0 {
            return None;
        }
        offset += 4 + len;
    }
    None
}
