//! The mainnet Phoenix program dumps the tests run against, and their guard.
//!
//! The hashes below are those of the 2026-12-03 dump: Phoenix redeployed Eternal
//! and Flight after the first dump of 2026-12-01 (Ember, Hawkeye and Flicker are
//! unchanged since). They are repeated in
//! `tests/fixtures/phoenix-mainnet/MANIFEST.md` and in
//! `scripts/fetch-mainnet-programs.sh`; the three must change together.

use std::fmt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use solana_pubkey::Pubkey;

/// One pinned program dump.
#[derive(Clone, Copy, Debug)]
pub struct ProgramDump {
    pub file: &'static str,
    pub program_id: Pubkey,
    pub sha256: &'static str,
}

/// Dump date of the pinned binaries.
pub const DUMP_DATE: &str = "2026-12-03";

pub const ETERNAL: ProgramDump = ProgramDump {
    file: "phoenix_eternal.so",
    program_id: phoenix_cpi::PHOENIX_PROGRAM_ID,
    sha256: "de072ffb995179fc20629f9eed1537ae43e02521edc0cba3d4c724d2409f4698",
};
pub const EMBER: ProgramDump = ProgramDump {
    file: "phoenix_ember_program.so",
    program_id: phoenix_cpi::EMBER_PROGRAM_ID,
    sha256: "cbf33bb02b0f6b30dcc8083e80ee7e3e9565647236b084074fc754aa6753ded0",
};
pub const HAWKEYE: ProgramDump = ProgramDump {
    file: "phoenix_hawkeye.so",
    program_id: phoenix_cpi::HAWKEYE_PROGRAM_ID,
    sha256: "20ce7b3580d8ead7000778c7f1622c9d1e4df0525e68b39bb34ff6822795dd84",
};
pub const FLIGHT: ProgramDump = ProgramDump {
    file: "phoenix_flight.so",
    program_id: phoenix_cpi::FLIGHT_PROGRAM_ID,
    sha256: "4346e812ddcd996c2d924a462099f73e27a61e0416ee181343b4621c47f27b08",
};
pub const FLICKER: ProgramDump = ProgramDump {
    file: "phoenix_flicker.so",
    program_id: phoenix_cpi::FLICKER_PROGRAM_ID,
    sha256: "54dd251a33a678519163264249160ab6f3d7d0ef1b93ec576483aa364e4c4208",
};

/// Every pinned dump, in the order of the manifest.
pub const ALL: [ProgramDump; 5] = [ETERNAL, EMBER, HAWKEYE, FLIGHT, FLICKER];

/// Why the fixture directory cannot be used.
#[derive(Debug, PartialEq, Eq)]
pub enum FixtureError {
    Missing {
        path: PathBuf,
        program_id: Pubkey,
    },
    Unreadable {
        path: PathBuf,
        reason: String,
    },
    HashMismatch {
        path: PathBuf,
        program_id: Pubkey,
        expected: &'static str,
        actual: String,
    },
}

impl fmt::Display for FixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { path, program_id } => write!(
                f,
                "mainnet program dump missing: {} (program {program_id}). Run \
                 scripts/fetch-mainnet-programs.sh to recreate the fixtures.",
                path.display()
            ),
            Self::Unreadable { path, reason } => {
                write!(
                    f,
                    "cannot read mainnet program dump {}: {reason}",
                    path.display()
                )
            }
            Self::HashMismatch {
                path,
                program_id,
                expected,
                actual,
            } => write!(
                f,
                "mainnet program dump {} (program {program_id}) is not the {DUMP_DATE} binary: \
                 sha256 expected {expected}, found {actual}. The layouts in crates/phoenix-cpi \
                 were checked against the pinned binary only; see \
                 tests/fixtures/phoenix-mainnet/MANIFEST.md.",
                path.display()
            ),
        }
    }
}

impl std::error::Error for FixtureError {}

/// The fixture directory inside the repository.
pub fn default_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/phoenix-mainnet")
}

/// Lower-case hex SHA-256 of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Check one dump: present, readable, and byte-identical to the pinned binary.
pub fn verify_dump(dir: &Path, dump: &ProgramDump) -> Result<PathBuf, FixtureError> {
    let path = dir.join(dump.file);
    if !path.is_file() {
        return Err(FixtureError::Missing {
            path,
            program_id: dump.program_id,
        });
    }
    let bytes = std::fs::read(&path).map_err(|error| FixtureError::Unreadable {
        path: path.clone(),
        reason: error.to_string(),
    })?;
    let actual = sha256_hex(&bytes);
    if actual != dump.sha256 {
        return Err(FixtureError::HashMismatch {
            path,
            program_id: dump.program_id,
            expected: dump.sha256,
            actual,
        });
    }
    Ok(path)
}

/// Check all five dumps in `dir`. Stops at the first problem.
pub fn verify_fixture_dir(dir: &Path) -> Result<(), FixtureError> {
    for dump in &ALL {
        verify_dump(dir, dump)?;
    }
    Ok(())
}
