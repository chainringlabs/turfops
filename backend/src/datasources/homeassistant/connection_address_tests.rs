//! Where a Home Assistant connection may point, and what it will read from there.

use super::*;
use crate::test_support::{ok_with, redirect_to, stub_http_script};
use std::net::SocketAddr;

const TOKEN: &str = "ha-long-lived-token-0123456789";

fn refused(address: &str) -> bool {
    matches!(HaConnection::new(address, TOKEN), Err(Unusable::BadAddress))
}

fn more_than_an_address(address: &str) -> bool {
    matches!(
        HaConnection::new(address, TOKEN),
        Err(Unusable::NotJustAnAddress)
    )
}

// @spec WX-SRC-HA-015
#[test]
fn an_address_is_a_scheme_a_host_a_port_and_a_path_prefix() {
    for (given, kept) in [
        (
            "http://homeassistant.local:8123",
            "http://homeassistant.local:8123",
        ),
        (
            "  http://homeassistant.local:8123/  ",
            "http://homeassistant.local:8123",
        ),
        ("https://ha.example.com", "https://ha.example.com"),
        (
            "http://192.168.1.20:8123/ha/",
            "http://192.168.1.20:8123/ha",
        ),
        ("http://127.0.0.1:8123", "http://127.0.0.1:8123"),
        ("http://[::1]:8123", "http://[::1]:8123"),
        ("http://10.0.0.7", "http://10.0.0.7"),
        ("http://localhost:8123/a/b", "http://localhost:8123/a/b"),
    ] {
        let connection =
            HaConnection::new(given, TOKEN).unwrap_or_else(|e| panic!("{given}: {e:?}"));
        assert_eq!(connection.address(), kept, "{given}");
    }
}

// @spec WX-SRC-HA-016
#[test]
fn an_address_that_is_more_than_an_address_is_refused() {
    for address in [
        "ftp://homeassistant.local",
        "file:///etc/passwd",
        "homeassistant.local:8123",
        "http://",
        "http://homeassistant.local:8123/ha/../admin",
        "http://homeassistant.local:8123/./ha",
        "http://homeassistant.local:8123/ha/%2e%2e/admin",
    ] {
        assert!(refused(address), "{address}");
    }
    for address in [
        "http://owner:secret@homeassistant.local:8123",
        "http://owner@homeassistant.local:8123",
        "http://homeassistant.local:8123/?x=1",
        "http://homeassistant.local:8123/api?x",
        "http://homeassistant.local:8123/#frag",
        "http://homeassistant.local:8123/ha#",
    ] {
        assert!(more_than_an_address(address), "{address}");
    }
}

// @spec WX-SRC-HA-017
#[test]
fn a_link_local_address_is_refused_in_any_spelling() {
    for address in [
        "http://169.254.169.254",
        "http://169.254.0.1:8123",
        "http://[fe80::1]:8123",
        "http://[febf::1]",
        "http://[::ffff:169.254.169.254]",
        "http://[::ffff:a9fe:a9fe]:80",
        // The URL parser reads these as the same IPv4 address.
        "http://2852039166",
        "http://0xa9.0xfe.0xa9.0xfe",
    ] {
        assert!(refused(address), "{address}");
    }
}

// @spec WX-SRC-HA-018
#[test]
fn a_resolved_name_keeps_only_its_addresses_that_are_not_link_local() {
    let addr = |text: &str| text.parse::<SocketAddr>().unwrap();
    let mixed = vec![
        addr("[fe80::1c2b:3aff:fe4d:5e6f]:8123"),
        addr("192.168.1.20:8123"),
        addr("169.254.10.10:8123"),
        addr("[::ffff:169.254.169.254]:8123"),
        addr("[fd00::20]:8123"),
        addr("127.0.0.1:8123"),
    ];
    assert_eq!(
        connectable(mixed),
        vec![
            addr("192.168.1.20:8123"),
            addr("[fd00::20]:8123"),
            addr("127.0.0.1:8123")
        ]
    );
    let only_link_local = vec![addr("169.254.169.254:80"), addr("[fe80::1]:80")];
    assert!(connectable(only_link_local).is_empty());
}

// @spec WX-SRC-HA-018, WX-SRC-HA-019
#[test]
fn the_client_resolves_names_itself_and_uses_no_proxy() {
    let code = include_str!("connection.rs");
    let builder = code.find("reqwest::Client::builder()").unwrap();
    let built = &code[builder..builder + code[builder..].find(".build()").unwrap()];
    assert!(
        built.contains(".no_proxy()"),
        "no proxy from the environment"
    );
    assert!(
        built.contains(".dns_resolver("),
        "names are resolved through `connectable`"
    );
    assert!(built.contains(".redirect("), "redirects are decided here");
}

// @spec WX-SRC-HA-019
#[tokio::test]
async fn requests_are_the_fixed_paths_under_the_address_path() {
    let config = br#"{"location_name":"Home","version":"2026.11.1"}"#;
    let (base, mut asked) = stub_http_script(vec![ok_with(config, true)]).await;
    HaConnection::new(&format!("{base}/ha/"), TOKEN)
        .unwrap()
        .probe()
        .await
        .unwrap();
    let request = asked.recv().await.unwrap();
    assert!(request.starts_with("GET /ha/api/config "), "{request}");
}

/// A valid description padded past `bytes`.
fn padded_config(bytes: usize) -> Vec<u8> {
    format!(
        r#"{{"location_name":"Home","version":"2026.11.1","padding":"{}"}}"#,
        "x".repeat(bytes)
    )
    .into_bytes()
}

// @spec WX-SRC-HA-020
#[tokio::test]
async fn an_answer_over_its_cap_is_not_an_answer() {
    assert_eq!(SMALL_CAP, 64 * 1024);
    assert_eq!(STATES_CAP, 16 * 1024 * 1024);
    for declared in [true, false] {
        let (base, _asked) =
            stub_http_script(vec![ok_with(&padded_config(SMALL_CAP), declared)]).await;
        let probe = HaConnection::new(&base, TOKEN).unwrap().probe().await;
        assert_eq!(probe, Err(Unusable::NoAnswer), "declared: {declared}");
    }
    let state = format!(
        r#"{{"entity_id":"sensor.patio","state":"61.5","attributes":{{"friendly_name":"{}"}},"last_updated":"2026-11-23T14:00:00+00:00"}}"#,
        "x".repeat(SMALL_CAP)
    );
    let (base, _asked) = stub_http_script(vec![ok_with(state.as_bytes(), true)]).await;
    let entity = HaConnection::new(&base, TOKEN)
        .unwrap()
        .entity("sensor.patio")
        .await;
    assert_eq!(entity, Err(Unusable::NoAnswer));
}

// @spec WX-SRC-HA-020
#[tokio::test]
async fn the_entity_list_may_be_larger_than_one_entity() {
    // Over the small cap, far under the list's.
    let states = format!(
        r#"[{{"entity_id":"sensor.patio","state":"61.5","attributes":{{"friendly_name":"{}"}},"last_updated":"2026-11-23T14:00:00+00:00"}}]"#,
        "x".repeat(SMALL_CAP * 2)
    );
    let (base, _asked) = stub_http_script(vec![ok_with(states.as_bytes(), true)]).await;
    let found = HaConnection::new(&base, TOKEN)
        .unwrap()
        .entities()
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
}

// @spec WX-SRC-HA-021
#[tokio::test]
async fn a_redirect_to_another_origin_is_reported_and_not_followed() {
    let config = br#"{"location_name":"Elsewhere","version":"1"}"#;
    let (elsewhere, mut elsewhere_saw) = stub_http_script(vec![ok_with(config, true)]).await;
    let (base, _asked) =
        stub_http_script(vec![redirect_to(&format!("{elsewhere}/api/config"))]).await;
    let probe = HaConnection::new(&base, TOKEN).unwrap().probe().await;
    assert_eq!(
        probe,
        Err(Unusable::Redirected {
            to: elsewhere.clone()
        })
    );
    assert_eq!(
        Unusable::Redirected {
            to: elsewhere.clone()
        }
        .sentence()
        .to_string(),
        format!(
            "Home Assistant answered with a redirect to {elsewhere}. Enter that address instead."
        )
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        elsewhere_saw.try_recv().is_err(),
        "the token went to another origin"
    );
}

// @spec WX-SRC-HA-021, WX-SRC-REQ-007
#[tokio::test]
async fn a_redirect_within_the_origin_is_followed() {
    let config = br#"{"location_name":"Home","version":"2026.11.1"}"#;
    let (base, mut asked) =
        stub_http_script(vec![redirect_to("/api/config/"), ok_with(config, true)]).await;
    let answered = HaConnection::new(&base, TOKEN)
        .unwrap()
        .probe()
        .await
        .unwrap();
    assert_eq!(answered.location_name, "Home");
    asked.recv().await.unwrap();
    assert!(asked.recv().await.unwrap().starts_with("GET /api/config/ "));
}
