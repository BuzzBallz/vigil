//! Signing. The pipeline never asks for a signer before every check has
//! passed and `--send` was given; the keypair file is read only then.

use std::path::{Path, PathBuf};

use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;

use crate::error::{CliError, CliResult};

/// Something that can sign a transaction message for one public key.
pub trait TxSigner {
    fn pubkey(&self) -> Pubkey;
    fn sign_message(&self, message: &[u8]) -> CliResult<Signature>;
}

/// A keypair held in memory.
pub struct KeypairSigner(pub Keypair);

impl TxSigner for KeypairSigner {
    fn pubkey(&self) -> Pubkey {
        self.0.pubkey()
    }

    fn sign_message(&self, message: &[u8]) -> CliResult<Signature> {
        self.0
            .try_sign_message(message)
            .map_err(|e| CliError::Keypair(format!("signing failed: {e}")))
    }
}

/// Where the signer comes from, resolved only when a transaction is sent.
pub enum SignerSource {
    /// A keypair file (Solana CLI JSON format), read on `--send` only.
    KeypairFile(PathBuf),
    /// A signer already held (tests; never a file the tool did not create).
    Provided(Box<dyn TxSigner>),
    /// No signer configured: resolving it is refused (a dry run never does).
    Unavailable,
}

impl SignerSource {
    /// The signer, refused unless its key is `expected`.
    pub fn resolve(self, expected: &Pubkey) -> CliResult<Box<dyn TxSigner>> {
        let signer: Box<dyn TxSigner> = match self {
            Self::KeypairFile(path) => Box::new(KeypairSigner(load_keypair(&path)?)),
            Self::Provided(signer) => signer,
            Self::Unavailable => {
                return Err(CliError::Config(vec![
                    "VIGIL_KEYPAIR_PATH is required by --send".to_string(),
                ]))
            }
        };
        let actual = signer.pubkey();
        if actual != *expected {
            return Err(CliError::KeypairMismatch {
                expected: expected.to_string(),
                actual: actual.to_string(),
            });
        }
        Ok(signer)
    }
}

/// Read a Solana CLI keypair file. The path is never put in an error or a log.
pub fn load_keypair(path: &Path) -> CliResult<Keypair> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| CliError::Keypair(format!("cannot read the keypair file ({})", e.kind())))?;
    let bytes: Vec<u8> = serde_json::from_str(&text)
        .map_err(|_| CliError::Keypair("the keypair file is not a JSON array of bytes".into()))?;
    let array: [u8; 64] = bytes
        .try_into()
        .map_err(|_| CliError::Keypair("the keypair file does not hold 64 bytes".into()))?;
    Keypair::try_from(array.as_slice()).map_err(|_| {
        CliError::Keypair("the keypair file does not hold a valid ed25519 keypair".into())
    })
}

/// An unsigned legacy transaction: `SetComputeUnitLimit` first, then the
/// instructions. Commands go through [`crate::transaction::compile`], which
/// starts from this and switches to v0 only when it does not fit.
pub fn unsigned_transaction(
    instructions: &[Instruction],
    cu_limit: u32,
    payer: &Pubkey,
    blockhash: &Hash,
) -> VersionedTransaction {
    crate::transaction::legacy_transaction(instructions, cu_limit, payer, blockhash)
}

/// Sign the transaction's message (legacy or v0) with `signer`, which must be
/// its only signer and its fee payer.
pub fn sign(tx: &mut VersionedTransaction, signer: &dyn TxSigner) -> CliResult<()> {
    let required = usize::from(tx.message.header().num_required_signatures);
    if required != 1 || tx.message.static_account_keys().first() != Some(&signer.pubkey()) {
        return Err(CliError::Refused(format!(
            "the transaction needs {required} signature(s) and the fee payer must be the signer"
        )));
    }
    let signature = signer.sign_message(&tx.message.serialize())?;
    tx.signatures = vec![signature];
    Ok(())
}

pub use crate::transaction::wire_bytes;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keypair_of_another_key_is_refused_and_the_right_one_signs() {
        let expected = Keypair::new();
        let other = Keypair::new();
        let wrong = SignerSource::Provided(Box::new(KeypairSigner(other.insecure_clone())));
        match wrong.resolve(&expected.pubkey()) {
            Err(CliError::KeypairMismatch { actual, .. }) => {
                assert_eq!(actual, other.pubkey().to_string())
            }
            other => panic!("{:?}", other.err()),
        }
        let right = SignerSource::Provided(Box::new(KeypairSigner(expected.insecure_clone())))
            .resolve(&expected.pubkey())
            .expect("resolves");
        let mut tx = unsigned_transaction(&[], 1_000, &expected.pubkey(), &Hash::default());
        sign(&mut tx, right.as_ref()).expect("signs");
        assert!(tx.signatures[0].verify(expected.pubkey().as_ref(), &tx.message.serialize()));
        let bytes = wire_bytes(&tx);
        assert_eq!(bytes[0], 1);
        assert_eq!(&bytes[1..65], tx.signatures[0].as_ref());
    }

    #[test]
    fn a_v0_transaction_is_signed_over_its_versioned_message() {
        use solana_message::{v0, AddressLookupTableAccount, VersionedMessage};
        let key = Keypair::new();
        let looked_up = Pubkey::new_unique();
        let ix = Instruction {
            program_id: Pubkey::new_unique(),
            accounts: vec![solana_instruction::AccountMeta::new(looked_up, false)],
            data: vec![1],
        };
        let table = AddressLookupTableAccount {
            key: Pubkey::new_unique(),
            addresses: vec![looked_up],
        };
        let message = v0::Message::try_compile(
            &key.pubkey(),
            std::slice::from_ref(&ix),
            &[table],
            Hash::default(),
        )
        .expect("compiles");
        assert_eq!(message.address_table_lookups.len(), 1);
        let mut tx = VersionedTransaction {
            signatures: vec![Signature::default()],
            message: VersionedMessage::V0(message),
        };
        sign(&mut tx, &KeypairSigner(key.insecure_clone())).expect("signs");
        let bytes = tx.message.serialize();
        assert_eq!(bytes[0], 0x80, "the v0 prefix is part of what is signed");
        assert!(tx.signatures[0].verify(key.pubkey().as_ref(), &bytes));
        let wire = wire_bytes(&tx);
        assert_eq!(&wire[65..], bytes.as_slice());
        // A transaction whose fee payer is another key is refused.
        let other = Keypair::new();
        let mut theirs = unsigned_transaction(&[ix], 1_000, &other.pubkey(), &Hash::default());
        assert!(sign(&mut theirs, &KeypairSigner(key.insecure_clone())).is_err());
    }

    #[test]
    fn a_keypair_file_is_read_and_a_bad_file_is_refused_without_its_path() {
        let dir = std::env::temp_dir().join(format!("vigil-cli-signer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        // A throwaway key generated by the test.
        let key = Keypair::new();
        let path = dir.join("throwaway-keypair.json");
        let json = serde_json::to_string(&key.to_bytes().to_vec()).expect("json");
        std::fs::write(&path, json).expect("write");
        assert_eq!(load_keypair(&path).expect("loads").pubkey(), key.pubkey());
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "[1,2,3]").expect("write");
        let err = load_keypair(&bad).expect_err("refused").to_string();
        assert!(!err.contains(dir.to_string_lossy().as_ref()), "{err}");
        let missing = load_keypair(&dir.join("absent.json"))
            .expect_err("refused")
            .to_string();
        assert!(!missing.contains("absent.json"), "{missing}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
