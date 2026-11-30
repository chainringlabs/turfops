//! `ALLOWED_HOSTS` as the server reads it.

use super::load::from_vars;
use crate::web::guard::AllowedHosts;

/// The allowed hosts and the startup warnings for `value`.
fn read(value: Option<&str>) -> (AllowedHosts, Vec<String>) {
    let lookup = |key: &str| match key {
        "DATABASE_PASSWORD" => Some("secret".to_string()),
        "ALLOWED_HOSTS" => value.map(str::to_string),
        _ => None,
    };
    let (config, warnings) = from_vars(&lookup).unwrap();
    (config.server.allowed_hosts, warnings)
}

fn names(list: &[&str]) -> AllowedHosts {
    AllowedHosts {
        any: false,
        names: list.iter().map(|name| name.to_string()).collect(),
    }
}

// @spec DEPLOY-CONFIG-018
#[test]
fn unset_or_blank_adds_no_name_and_warns_of_nothing() {
    for value in [None, Some(""), Some("   "), Some(" , ")] {
        let (hosts, warnings) = read(value);
        assert_eq!(hosts, AllowedHosts::default(), "{value:?}");
        assert!(warnings.is_empty(), "{value:?}: {warnings:?}");
    }
}

// @spec DEPLOY-CONFIG-018
#[test]
fn names_are_read_comma_separated_in_lower_case() {
    let (hosts, warnings) = read(Some("lawn.example.com, Turf.Example.ORG ,fridge.lan"));
    assert_eq!(
        hosts,
        names(&["lawn.example.com", "turf.example.org", "fridge.lan"])
    );
    assert!(warnings.is_empty(), "{warnings:?}");
}

// @spec DEPLOY-CONFIG-018
#[test]
fn a_star_allows_every_name_and_says_so() {
    let (hosts, warnings) = read(Some("*"));
    assert!(hosts.any);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("ALLOWED_HOSTS"), "{warnings:?}");
}

// @spec DEPLOY-CONFIG-018
#[test]
fn an_entry_that_is_not_a_host_name_is_ignored_with_a_warning() {
    for bad in [
        "https://lawn.example.com",
        "lawn.example.com:8443",
        "lawn.example.com/path",
        "user@lawn.example.com",
        "lawn example.com",
        "*.example.com",
    ] {
        let (hosts, warnings) = read(Some(&format!("good.example.com,{bad}")));
        assert_eq!(hosts, names(&["good.example.com"]), "{bad}");
        assert_eq!(warnings.len(), 1, "{bad}: {warnings:?}");
        assert!(warnings[0].contains("ALLOWED_HOSTS"), "{warnings:?}");
    }
}
