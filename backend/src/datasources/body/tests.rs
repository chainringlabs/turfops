use super::*;
use crate::test_support::{ok_with, stub_http_script};

const CAP: usize = 4096;

async fn read(answer: Vec<u8>) -> Result<Vec<u8>, Unread> {
    let (base, _requests) = stub_http_script(vec![answer]).await;
    let response = reqwest::get(format!("{base}/file")).await.unwrap();
    read_capped(response, CAP).await
}

// @spec WX-SRC-REQ-008
#[tokio::test]
async fn a_body_at_the_cap_is_read_whole() {
    for declared in [true, false] {
        let body = read(ok_with(&vec![b'x'; CAP], declared)).await.unwrap();
        assert_eq!(body.len(), CAP, "declared: {declared}");
    }
}

// @spec WX-SRC-REQ-008
#[tokio::test]
async fn a_declared_length_over_the_cap_is_refused() {
    match read(ok_with(&vec![b'x'; CAP + 1], true)).await {
        Err(Unread::TooLarge { cap, seen }) => {
            assert_eq!((cap, seen), (CAP, CAP as u64 + 1));
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// @spec WX-SRC-REQ-008
#[tokio::test]
async fn an_undeclared_body_stops_being_read_past_the_cap() {
    // Far more than the cap: reading must stop long before the end.
    let sent = 8 * 1024 * 1024;
    match read(ok_with(&vec![b'x'; sent], false)).await {
        Err(Unread::TooLarge { cap, seen }) => {
            assert_eq!(cap, CAP);
            assert!(seen > CAP as u64, "{seen}");
            assert!(
                seen < (sent / 2) as u64,
                "stopped early, having seen {seen}"
            );
        }
        other => panic!("expected a refusal, got {:?}", other.map(|body| body.len())),
    }
}
