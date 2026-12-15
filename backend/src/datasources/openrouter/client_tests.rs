//! What the shared OpenRouter client sends, and what it does with the answer.

use super::stub::{capture, completion, sample_plan, Captured};
use super::tests::sample_config;
use super::*;
use crate::error::Outage;

fn hydrangea(location: Option<&str>) -> PlantPlanRequest<'_> {
    PlantPlanRequest {
        input: "Panicle hydrangea (Hydrangea paniculata)",
        usda_zone: "7a",
        plant_type: PlantType::Shrub,
        location,
    }
}

/// One plan request against a stub that answers with the sample plan.
async fn send(location: Option<&str>) -> (PlantMaintenancePlan, Captured) {
    let (url, received) = capture(200, completion(&sample_plan())).await;
    let client = OpenRouterClient::new(OpenRouterConfig {
        base_url: url,
        ..sample_config()
    });
    let plan = client
        .generate_plant_plan(hydrangea(location))
        .await
        .unwrap();
    (plan, received.await.unwrap())
}

// @spec PLANT-AI-002
#[tokio::test]
async fn every_completion_carries_the_key_and_the_apps_attribution() {
    let (_, sent) = send(None).await;
    assert_eq!(sent.header("authorization"), Some("Bearer test_key"));
    assert_eq!(
        sent.header("http-referer"),
        Some("https://github.com/chainringlabs/turfops")
    );
    assert_eq!(sent.header("x-title"), Some("TurfOps"));
}

// @spec PLANT-AI-003
#[tokio::test]
async fn the_system_prompt_is_cached_and_the_reply_is_strict_json_read_into_the_type() {
    let (plan, sent) = send(None).await;
    let system = &sent.body["messages"][0]["content"][0];
    assert_eq!(sent.body["messages"][0]["role"], "system");
    assert_eq!(system["cache_control"]["type"], "ephemeral");
    assert_eq!(system["text"], SYSTEM_PROMPT);
    let format = &sent.body["response_format"];
    assert_eq!(format["type"], "json_schema");
    assert_eq!(format["json_schema"]["strict"], true);
    assert_eq!(format["json_schema"]["schema"], plan_json_schema());
    assert_eq!(plan.identified_name, "Panicle hydrangea");
    assert_eq!(plan.tasks.len(), 1);
}

// @spec PLANT-PROMPT-001
#[tokio::test]
async fn the_user_prompt_names_the_plant_zone_type_and_location() {
    let (_, sent) = send(Some("front bed")).await;
    let prompt = sent.user_prompt();
    assert!(
        prompt.contains("Input: Panicle hydrangea (Hydrangea paniculata)"),
        "{prompt}"
    );
    assert!(prompt.contains("USDA hardiness zone: 7a"), "{prompt}");
    assert!(
        prompt.contains("Plant type (user-reported): Shrub"),
        "{prompt}"
    );
    assert!(
        prompt.contains("Location on property: front bed"),
        "{prompt}"
    );

    let (_, sent) = send(None).await;
    assert!(
        sent.user_prompt()
            .contains("Location on property: unspecified"),
        "{}",
        sent.user_prompt()
    );
    let lower = sent.user_prompt().to_lowercase();
    assert!(!lower.contains("planting") && !lower.contains("notes"));
}

// @spec PLANT-PROMPT-009
#[tokio::test]
async fn care_plans_are_requested_at_temperature_0_2() {
    let (_, sent) = send(None).await;
    assert_eq!(sent.body["temperature"], 0.2);
}

// @spec PLANT-AI-004
#[test]
fn the_client_waits_5_s_to_connect_and_60_s_for_an_answer() {
    assert_eq!(CONNECT_TIMEOUT, Duration::from_secs(5));
    assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(60));
}

// @spec PLANT-AI-005
#[tokio::test]
async fn a_disabled_client_refuses_without_calling_openrouter() {
    let (url, received) = capture(200, completion(&sample_plan())).await;
    let client = OpenRouterClient::new(OpenRouterConfig {
        base_url: url,
        enabled: false,
        ..sample_config()
    });
    let err = client
        .generate_plant_plan(hydrangea(None))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TurfOpsError::Unavailable {
            origin: Source::PlanAssistant,
            outage: Outage::Disabled
        }
    ));
    let waited = tokio::time::timeout(Duration::from_millis(300), received).await;
    assert!(waited.is_err(), "OpenRouter was never called");
}

// @spec PLANT-AI-009
#[tokio::test]
async fn the_api_key_never_reaches_debug_output_or_a_logged_error() {
    let config = OpenRouterConfig {
        api_key: "sk-or-v1-very-secret".into(),
        ..sample_config()
    };
    assert!(!format!("{config:?}").contains("very-secret"));

    // A refused connection and an upstream error: neither the owner's message nor the
    // logged detail carries the key.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = format!("http://{}/v1", closed.local_addr().unwrap());
    drop(closed);
    let (failing, _received) = capture(401, r#"{"error":"bad key"}"#.into()).await;
    for base_url in [dead, failing] {
        let client = OpenRouterClient::new(OpenRouterConfig {
            base_url,
            ..config.clone()
        });
        let err = client
            .generate_plant_plan(hydrangea(None))
            .await
            .unwrap_err();
        let logged = format!("{err:?} {err} {}", err.owner_message());
        assert!(!logged.contains("very-secret"), "{logged}");
    }
}

/// `status` with `body`, as `stub_http_script` sends it.
fn answer(status: u16, body: &[u8]) -> Vec<u8> {
    let mut bytes = format!(
        "HTTP/1.1 {status} Upstream\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// The logged detail of a completion that failed.
fn logged_detail(err: TurfOpsError) -> String {
    match err {
        TurfOpsError::Unavailable {
            origin: Source::PlanAssistant,
            outage: Outage::Down(detail),
        } => detail,
        other => panic!("not a failed completion: {other:?}"),
    }
}

async fn plan_from(base_url: String, api_key: &str) -> Result<PlantMaintenancePlan> {
    OpenRouterClient::new(OpenRouterConfig {
        base_url,
        api_key: api_key.into(),
        ..sample_config()
    })
    .generate_plant_plan(hydrangea(None))
    .await
}

// @spec PLANT-AI-011
#[tokio::test]
async fn a_redirect_to_another_origin_is_not_followed() {
    let reply = completion(&sample_plan());
    let (elsewhere, mut asked_elsewhere) =
        crate::test_support::stub_http_script(vec![answer(200, reply.as_bytes())]).await;
    let (url, _) = crate::test_support::stub_http_script(vec![crate::test_support::redirect_to(
        &format!("{elsewhere}/v1/chat/completions"),
    )])
    .await;
    let err = plan_from(url, "test_key").await.unwrap_err();
    assert!(logged_detail(err).contains("302"));
    let waited = tokio::time::timeout(Duration::from_millis(300), asked_elsewhere.recv()).await;
    assert!(waited.is_err(), "the other origin was asked");
}

// @spec PLANT-AI-011
#[tokio::test]
async fn a_redirect_within_the_origin_is_followed() {
    let reply = completion(&sample_plan());
    let (url, mut asked) = crate::test_support::stub_http_script(vec![
        crate::test_support::redirect_to("/v2/chat/completions"),
        answer(200, reply.as_bytes()),
    ])
    .await;
    let plan = plan_from(url, "test_key").await.unwrap();
    assert_eq!(plan.identified_name, "Panicle hydrangea");
    asked.recv().await.unwrap();
    assert!(asked
        .recv()
        .await
        .unwrap()
        .contains(" /v2/chat/completions "));
}

// @spec PLANT-AI-012, PLANT-AI-007
#[tokio::test]
async fn a_reply_over_1_mib_is_a_failed_completion() {
    // A valid completion, padded past the cap with whitespace JSON allows.
    let mut padded = completion(&sample_plan()).into_bytes();
    padded.resize(1024 * 1024 + 1, b' ');
    for declared in [true, false] {
        let (url, _) = crate::test_support::stub_http_script(vec![crate::test_support::ok_with(
            &padded, declared,
        )])
        .await;
        let err = plan_from(url, "test_key").await.unwrap_err();
        assert!(err.owner_message().contains("plan assistant"), "{err}");
        assert!(logged_detail(err).contains("cap"), "declared: {declared}");
    }
    // A failure's body is refused at the cap the same way, not read whole and then cut.
    let (url, _) = crate::test_support::stub_http_script(vec![answer(500, &padded)]).await;
    let detail = logged_detail(plan_from(url, "test_key").await.unwrap_err());
    assert!(detail.contains("cap"), "{detail}");
    assert!(detail.len() < 4096, "{} bytes logged", detail.len());
}

// @spec PLANT-AI-013, PLANT-AI-009
#[tokio::test]
async fn a_logged_excerpt_has_no_key_and_at_most_2000_characters() {
    let key = "sk-or-v1-0123456789abcdef-very-secret";
    // Two-byte fillers, so the cut counts characters; the key straddles character 2,000,
    // so cutting before replacing would leave a piece of it.
    let echoed = format!("{}{key}{}", "é".repeat(1990), "ü".repeat(5000));
    let error_reply = answer(500, echoed.as_bytes());
    let bad_content = completion(&serde_json::Value::String(echoed.clone()));
    let content_reply = answer(200, bad_content.as_bytes());
    for (what, reply) in [
        ("error body", error_reply),
        ("model content", content_reply),
    ] {
        let (url, _) = crate::test_support::stub_http_script(vec![reply]).await;
        let detail = logged_detail(plan_from(url, key).await.unwrap_err());
        assert!(!detail.contains(&key[..12]), "{what}: a piece of the key");
        assert!(detail.contains("[key]"), "{what}: {detail}");
        let kept = detail.matches('é').count() + "[key]".len() + detail.matches('ü').count();
        assert!(
            kept <= 2000,
            "{what}: {kept} characters of the reply logged"
        );
        assert!(
            detail.matches('é').count() >= 1989,
            "{what}: the start is kept"
        );
    }
}

// @spec PLANT-AI-013, PLANT-AI-009
#[tokio::test]
async fn a_key_echoed_inside_json_is_replaced_too() {
    // A key with characters JSON escapes, echoed by a gateway inside a JSON error body.
    let key = r#"sk-test\with"quote-SECRETTAIL"#;
    let echoed = serde_json::json!({ "error": { "received_key": key } }).to_string();
    assert!(
        !echoed.contains(key),
        "the body holds only the escaped form"
    );
    let (url, _) =
        crate::test_support::stub_http_script(vec![answer(401, echoed.as_bytes())]).await;
    let detail = logged_detail(plan_from(url, key).await.unwrap_err());
    assert!(!detail.contains("SECRETTAIL"), "{detail}");
    assert!(detail.contains("[key]"), "{detail}");
}

// @spec PLANT-AI-007
#[tokio::test]
async fn every_failed_reply_logs_its_status_and_an_excerpt() {
    let html = b"<html><body>502 Bad Gateway from the proxy</body></html>".to_vec();
    let no_content = br#"{"choices":[{"message":{}}],"note":"empty reply"}"#.to_vec();
    let wrong_shape = completion(&serde_json::json!({ "tasks": "not a list" })).into_bytes();
    for (what, body, seen) in [
        (
            "a body that is not JSON",
            html,
            "Bad Gateway from the proxy",
        ),
        ("a reply without content", no_content, "empty reply"),
        ("content that misses the schema", wrong_shape, "not a list"),
    ] {
        let (url, _) = crate::test_support::stub_http_script(vec![answer(200, &body)]).await;
        let detail = logged_detail(plan_from(url, "test_key").await.unwrap_err());
        assert!(detail.contains("200"), "{what}: no status in {detail}");
        assert!(detail.contains(seen), "{what}: no excerpt in {detail}");
    }
}
