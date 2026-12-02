//! The stale-artifact guard of the LiteSVM harness (`harness::vigil_program`):
//! a source file newer than `vigil.so` stops the suite, a file compiled only
//! under `cfg(test)` does not (the SBF artifact never contains it).

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use vigil_tests::harness::{cfg_test_only_paths, repo_root, source_newer_than};

/// A scratch crate under the system temp directory, removed on drop.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str, time: SystemTime) {
    fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    fs::write(path, text).expect("write");
    File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(time))
        .expect("set mtime");
}

#[test]
fn a_test_only_file_does_not_trip_the_guard_and_a_real_source_does() {
    let dir = std::env::temp_dir().join(format!("vigil-guard-{}", std::process::id()));
    let _cleanup = Scratch(dir.clone());
    let src = dir.join("src");
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let artifact = t0 + Duration::from_secs(100);
    let later = t0 + Duration::from_secs(200);
    write(
        &src.join("lib.rs"),
        "pub mod health;\n#[cfg(test)]\nmod tests;\n",
        t0,
    );
    write(
        &src.join("health.rs"),
        "pub fn f() {}\n\n#[cfg(test)]\nmod tests;\n",
        t0,
    );
    write(&src.join("tests.rs"), "", t0);
    write(&src.join("health/tests.rs"), "", t0);
    let roots = [src.clone()];
    assert_eq!(source_newer_than(artifact, &roots), None, "all older");

    // Test-only files edited after the build: ignored.
    write(&src.join("tests.rs"), "// edited", later);
    write(&src.join("health/tests.rs"), "// edited", later);
    assert_eq!(source_newer_than(artifact, &roots), None);
    let mut excluded = cfg_test_only_paths(&src);
    excluded.sort();
    assert_eq!(
        excluded,
        vec![
            src.join("health/tests"),
            src.join("health/tests.rs"),
            src.join("tests"),
            src.join("tests.rs"),
        ]
    );

    // A real source edited after the build: the guard fires and names it.
    write(
        &src.join("health.rs"),
        "pub fn f() {}\n#[cfg(test)]\nmod tests;\n",
        later,
    );
    assert_eq!(
        source_newer_than(artifact, &roots),
        Some(src.join("health.rs"))
    );
    // ...and a `#[cfg(test)]` that does not guard a module file excludes nothing.
    write(&src.join("health.rs"), "pub fn f() {}\n", t0);
    write(&src.join("health/tests.rs"), "", t0);
    write(
        &src.join("lib.rs"),
        "#[cfg(test)]\nfn helper() {}\nmod tests;\n",
        t0,
    );
    assert_eq!(
        source_newer_than(artifact, &roots),
        Some(src.join("tests.rs")),
        "tests.rs is a real module now"
    );
}

#[test]
fn the_repository_excludes_exactly_its_out_of_line_test_modules() {
    let src = repo_root().join("programs/vigil/src");
    let files: Vec<PathBuf> = cfg_test_only_paths(&src)
        .into_iter()
        .filter(|p| p.extension().is_some())
        .collect();
    let mut names: Vec<String> = files
        .iter()
        .map(|p| {
            p.strip_prefix(&src)
                .expect("under src")
                .display()
                .to_string()
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "health/tests.rs",
            "hedge/tests.rs",
            "lending/tests.rs",
            "recovery/tests.rs"
        ]
    );
    for file in &files {
        assert!(file.exists(), "{}", file.display());
    }
    assert!(cfg_test_only_paths(&repo_root().join("crates/phoenix-cpi/src")).is_empty());
}
