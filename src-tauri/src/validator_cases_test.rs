//! The validators that exist in both TypeScript (settings.svelte.ts) and Rust,
//! checked against the shared table in src/lib/validator-cases.json (the
//! frontend's validator-cases.test.ts checks the TS side).

use serde_json::Value;

use crate::{aws, sandbox};

fn cases(name: &str, list: &str) -> Vec<String> {
    let all: Value = serde_json::from_str(include_str!("../../src/lib/validator-cases.json")).unwrap();
    let cases: Vec<String> = all[name][list]
        .as_array()
        .unwrap_or_else(|| panic!("{name}.{list} missing"))
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert!(!cases.is_empty(), "{name}.{list} is empty");
    cases
}

fn check(name: &str, valid: impl Fn(&str) -> bool) {
    for c in cases(name, "valid") {
        assert!(valid(&c), "{name}: {c:?} should be valid");
    }
    for c in cases(name, "invalid") {
        assert!(!valid(&c), "{name}: {c:?} should be invalid");
    }
}

#[test]
fn hosts_match_the_shared_table() {
    check("host", sandbox::valid_host);
}

#[test]
fn aws_profiles_match_the_shared_table() {
    check("awsProfile", aws::valid_profile);
}

#[test]
fn aws_regions_match_the_shared_table() {
    check("awsRegion", aws::valid_region);
}

/// Only the rejected mount paths: the valid ones include Windows paths, and
/// Rust also needs the folder to exist.
#[test]
fn rejected_mount_paths_match_the_shared_table() {
    for c in cases("mountPath", "invalid") {
        assert!(sandbox::valid_mount(&c, None).is_err(), "mountPath: {c:?} should be invalid");
    }
}

/// The table's `/a:b` and `/a,b` are refused for not existing; existing
/// folders with those characters are refused too.
#[cfg(unix)]
#[test]
fn existing_folders_with_colons_or_commas_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["a:b", "a,b"] {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        let err = sandbox::valid_mount(&dir.to_string_lossy(), None).unwrap_err();
        assert!(err.contains("':' or ','"), "{err}");
    }
    assert!(sandbox::valid_mount(&tmp.path().to_string_lossy(), None).is_ok());
}
