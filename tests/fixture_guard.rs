//! The guard on the mainnet program dumps must itself be able to fail.

use std::path::PathBuf;

use vigil_tests::fixtures::{self, FixtureError};

fn scratch_copy(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear scratch dir");
    }
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    for dump in &fixtures::ALL {
        std::fs::copy(
            fixtures::default_fixture_dir().join(dump.file),
            dir.join(dump.file),
        )
        .expect("copy dump");
    }
    dir
}

#[test]
fn pinned_dumps_are_present_and_match_their_hashes() {
    fixtures::verify_fixture_dir(&fixtures::default_fixture_dir())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(fixtures::ALL.len(), 5);
}

#[test]
fn an_exact_copy_passes() {
    // Positive control for the two negative tests below.
    let dir = scratch_copy("guard-exact-copy");
    assert_eq!(fixtures::verify_fixture_dir(&dir), Ok(()));
}

#[test]
fn a_missing_dump_is_reported_with_the_way_to_fix_it() {
    let dir = scratch_copy("guard-missing");
    std::fs::remove_file(dir.join(fixtures::HAWKEYE.file)).expect("remove one dump");
    let error = fixtures::verify_fixture_dir(&dir).expect_err("a missing dump must be refused");
    assert_eq!(
        error,
        FixtureError::Missing {
            path: dir.join(fixtures::HAWKEYE.file),
            program_id: fixtures::HAWKEYE.program_id,
        }
    );
    let message = error.to_string();
    assert!(message.contains("phoenix_hawkeye.so"), "{message}");
    assert!(
        message.contains("scripts/fetch-mainnet-programs.sh"),
        "{message}"
    );
}

#[test]
fn a_dump_with_one_changed_byte_is_refused() {
    let dir = scratch_copy("guard-tampered");
    let path = dir.join(fixtures::ETERNAL.file);
    let mut bytes = std::fs::read(&path).expect("read dump");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    std::fs::write(&path, &bytes).expect("write tampered dump");

    let error = fixtures::verify_fixture_dir(&dir).expect_err("a changed dump must be refused");
    match &error {
        FixtureError::HashMismatch {
            path: reported,
            program_id,
            expected,
            actual,
        } => {
            assert_eq!(reported, &path);
            assert_eq!(*program_id, fixtures::ETERNAL.program_id);
            assert_eq!(*expected, fixtures::ETERNAL.sha256);
            assert_eq!(actual, &fixtures::sha256_hex(&bytes));
            assert_ne!(actual, expected);
        }
        other => panic!("expected a hash mismatch, got {other:?}"),
    }
    let message = error.to_string();
    assert!(message.contains(fixtures::ETERNAL.sha256), "{message}");
    assert!(message.contains(fixtures::DUMP_DATE), "{message}");
}

#[test]
fn an_empty_directory_is_refused() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("guard-empty");
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    assert!(matches!(
        fixtures::verify_fixture_dir(&dir),
        Err(FixtureError::Missing { .. })
    ));
}
