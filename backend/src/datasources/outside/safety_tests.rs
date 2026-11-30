//! Where a request may be led and how much of an answer is read.

use super::*;
use crate::test_support::{ok_with, redirect_to, stub_http_script};

// @spec WX-SRC-REQ-007
#[tokio::test]
async fn a_redirect_to_another_origin_is_not_followed() {
    let (elsewhere, mut elsewhere_saw) = stub_http_script(vec![ok_with(b"other", true)]).await;
    let (base, _asked) =
        stub_http_script(vec![redirect_to(&format!("{elsewhere}/file.txt"))]).await;
    let got = Outside::unpaced()
        .get(&format!("{base}/file.txt"), None)
        .await;
    assert!(got.is_err(), "{got:?}");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        elsewhere_saw.try_recv().is_err(),
        "the other origin was asked"
    );
}

// @spec WX-SRC-REQ-007
#[tokio::test]
async fn a_posted_request_is_not_redirected_to_another_origin_either() {
    let (elsewhere, mut elsewhere_saw) = stub_http_script(vec![ok_with(b"{}", true)]).await;
    let mut redirect = redirect_to(&format!("{elsewhere}/grid"));
    // 307 keeps the method and body, the case that would carry a request elsewhere.
    redirect.splice(9..12, *b"307");
    let (base, _asked) = stub_http_script(vec![redirect]).await;
    let got = Outside::unpaced()
        .post_json(
            &format!("{base}/grid"),
            &serde_json::json!({}),
            REQUEST_TIMEOUT,
        )
        .await;
    assert!(got.is_err(), "{got:?}");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        elsewhere_saw.try_recv().is_err(),
        "the other origin was asked"
    );
}

// @spec WX-SRC-REQ-007
#[tokio::test]
async fn a_redirect_within_the_origin_asked_is_followed() {
    let (base, mut asked) = stub_http_script(vec![
        redirect_to("/points/39.74,-75.55"),
        ok_with(b"there", true),
    ])
    .await;
    let got = Outside::unpaced()
        .get(&format!("{base}/points/39.7400,-75.5500"), None)
        .await
        .unwrap();
    assert!(
        matches!(got, Fetched::Body { ref text, .. } if text == "there"),
        "{got:?}"
    );
    asked.recv().await.unwrap();
    let second = asked.recv().await.unwrap();
    assert!(second.starts_with("GET /points/39.74,-75.55 "), "{second}");
}

// @spec WX-SRC-REQ-007
#[tokio::test]
async fn no_more_than_five_redirects_in_a_row_are_followed() {
    let mut answers = vec![redirect_to("/again"); REDIRECT_LIMIT + 1];
    answers.push(ok_with(b"at last", true));
    let (base, mut asked) = stub_http_script(answers).await;
    let got = Outside::unpaced().get(&format!("{base}/start"), None).await;
    assert!(got.is_err(), "{got:?}");
    let mut requests = 0;
    while asked.try_recv().is_ok() {
        requests += 1;
    }
    assert_eq!(
        requests,
        REDIRECT_LIMIT + 1,
        "the first request and five redirects"
    );
}

// @spec WX-SRC-REQ-008
#[tokio::test]
async fn a_response_over_the_cap_is_an_outage_that_says_its_size() {
    for declared in [true, false] {
        let (base, _asked) = stub_http_script(vec![ok_with(&vec![b'x'; 300_000], declared)]).await;
        let got = Outside::unpaced_capped(4096)
            .get(&format!("{base}/file.txt"), None)
            .await;
        let error = got.expect_err("over the cap");
        assert!(error.contains("4096"), "declared {declared}: {error}");
    }
    let (base, _asked) = stub_http_script(vec![ok_with(&vec![b'x'; 300_000], true)]).await;
    let got = Outside::unpaced_capped(4096)
        .post_json(
            &format!("{base}/grid"),
            &serde_json::json!({}),
            REQUEST_TIMEOUT,
        )
        .await;
    assert!(got.expect_err("over the cap").contains("4096"));
}

// @spec WX-SRC-REQ-008
#[tokio::test]
async fn a_response_within_the_cap_is_read() {
    let (base, _asked) = stub_http_script(vec![ok_with(&vec![b'x'; 4096], false)]).await;
    let got = Outside::unpaced_capped(4096)
        .get(&format!("{base}/file.txt"), None)
        .await
        .unwrap();
    assert!(matches!(got, Fetched::Body { ref text, .. } if text.len() == 4096));
}

// @spec WX-SRC-REQ-009
#[test]
fn the_public_sources_cap_is_64_mib() {
    assert_eq!(RESPONSE_CAP, 64 * 1024 * 1024);
    // The production client is built with it.
    let code = include_str!("../outside.rs");
    let build = code.find("fn build(").unwrap();
    assert!(
        code[build..].contains("RESPONSE_CAP"),
        "the client reads up to RESPONSE_CAP"
    );
}
