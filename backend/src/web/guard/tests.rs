//! The request guard, driven through a router shaped like the application's.

use super::*;
use crate::error::SERVER_ERROR_MESSAGE;
use crate::web::tests::logs_during;
use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode};
use axum::routing::{get, post};
use tower::ServiceExt;

const REFUSED_HOST: &str = "TurfOps isn't set up to answer at this address. Add its host name \
to ALLOWED_HOSTS and restart.";
const REFUSED_SITE: &str = "This request came from another site and was refused.";

fn policy(hosts: &str, cors_origin: Option<&str>) -> Policy {
    Policy {
        hosts: AllowedHosts::parse(hosts).0,
        cors_origin: cors_origin.map(str::to_string),
    }
}

fn boom() -> &'static str {
    panic!("a stored value the handler could not take")
}

/// Routes of each kind the guard treats differently.
fn app(policy: Policy) -> Router {
    let routes = Router::new()
        .route(
            "/api/v1/things",
            get(|| async { "list" }).post(|| async { "made" }),
        )
        .route(
            "/api/v1/things/{id}",
            axum::routing::put(|| async { "put" })
                .patch(|| async { "patched" })
                .delete(|| async { "gone" }),
        )
        .route("/api/v1/boom", get(|| async { boom() }))
        .route("/api/v1/sensor-readings", post(|| async { "stored" }))
        .route("/api/v1/sensor-readings/extra", post(|| async { "extra" }))
        .route("/mcp", post(|| async { "mcp" }))
        .route("/mcp-other", post(|| async { "other" }))
        .route("/page", get(|| async { "page" }));
    guarded(routes, policy)
}

struct Ask {
    method: Method,
    path: &'static str,
    headers: Vec<(&'static str, String)>,
}

fn ask(method: Method, path: &'static str) -> Ask {
    Ask {
        method,
        path,
        headers: Vec::new(),
    }
}

impl Ask {
    fn with(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }

    async fn to(self, app: Router) -> Response<Body> {
        let mut request = Request::builder().method(self.method).uri(self.path);
        for (name, value) in &self.headers {
            request = request.header(*name, value);
        }
        app.oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }
}

async fn text(response: Response<Body>) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn error_of(response: Response<Body>) -> String {
    let body: serde_json::Value = serde_json::from_str(&text(response).await).unwrap();
    body["error"].as_str().unwrap().to_string()
}

fn assert_guard_headers(response: &Response<Body>, what: &str) {
    let header = |name: &str| response.headers().get(name).map(|v| v.to_str().unwrap());
    assert_eq!(header("x-content-type-options"), Some("nosniff"), "{what}");
    assert_eq!(header("x-frame-options"), Some("DENY"), "{what}");
    assert_eq!(
        header("content-security-policy"),
        Some("frame-ancestors 'none'"),
        "{what}"
    );
}

// @spec DEPLOY-GUARD-001
#[tokio::test]
async fn every_response_carries_the_fixed_headers() {
    let ok = ask(Method::GET, "/page").with("Host", "localhost:3000");
    assert_guard_headers(&ok.to(app(policy("", None))).await, "a page");
    let api = ask(Method::GET, "/api/v1/things").with("Host", "localhost:3000");
    assert_guard_headers(&api.to(app(policy("", None))).await, "an API answer");
    let refused = ask(Method::GET, "/page").with("Host", "evil.example.com");
    let refused = refused.to(app(policy("", None))).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_guard_headers(&refused, "a refusal");
    let fault = ask(Method::GET, "/api/v1/boom").with("Host", "localhost:3000");
    let fault = fault.to(app(policy("", None))).await;
    assert_eq!(fault.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_guard_headers(&fault, "a 500 after a panic");
}

// @spec DEPLOY-GUARD-002
#[tokio::test]
async fn a_panicking_handler_is_a_500_and_the_server_carries_on() {
    let app = app(policy("", None));
    let fault = ask(Method::GET, "/api/v1/boom").with("Host", "localhost:3000");
    let fault = fault.to(app.clone()).await;
    assert_eq!(fault.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error_of(fault).await, SERVER_ERROR_MESSAGE);
    let next = ask(Method::GET, "/api/v1/things").with("Host", "localhost:3000");
    assert_eq!(next.to(app).await.status(), StatusCode::OK);
}

// @spec DEPLOY-GUARD-002
#[test]
fn a_panic_is_logged_with_its_message_and_the_request() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (status, logs) = logs_during(|| {
        runtime.block_on(async {
            let fault = ask(Method::GET, "/api/v1/boom").with("Host", "localhost:3000");
            fault.to(app(policy("", None))).await.status()
        })
    });
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(logs.contains("ERROR"), "{logs}");
    assert!(
        logs.contains("a stored value the handler could not take"),
        "{logs}"
    );
    assert!(
        logs.contains("GET") && logs.contains("/api/v1/boom"),
        "{logs}"
    );
}

async fn status_for_host(host: &str, allowed: &str) -> StatusCode {
    let request = ask(Method::GET, "/api/v1/things").with("Host", host);
    request.to(app(policy(allowed, None))).await.status()
}

// @spec DEPLOY-GUARD-003
#[tokio::test]
async fn home_network_names_are_answered_with_no_setting() {
    for host in [
        "192.168.1.5:3000",
        "127.0.0.1",
        "[::1]:3000",
        "[fd00::12]",
        "localhost",
        "LOCALHOST:3000",
        "fridge",
        "fridge:3000",
        "fridge.",
        "turfops.local",
        "Turfops.Local:3000",
        "lawn.home.arpa",
        "lawn.internal",
        "app.localhost:5173",
    ] {
        assert_eq!(status_for_host(host, "").await, StatusCode::OK, "{host}");
    }
}

// @spec DEPLOY-GUARD-003, DEPLOY-CONFIG-018
#[tokio::test]
async fn a_listed_name_is_answered_whatever_its_case() {
    let allowed = "lawn.example.com, Other.Example.org";
    for host in [
        "lawn.example.com",
        "LAWN.example.com:443",
        "lawn.example.com.",
        "other.example.org",
    ] {
        assert_eq!(
            status_for_host(host, allowed).await,
            StatusCode::OK,
            "{host}"
        );
    }
    assert_eq!(
        status_for_host("sub.lawn.example.com", allowed).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status_for_host("anything.example.net", "*").await,
        StatusCode::OK
    );
}

// @spec DEPLOY-GUARD-004
#[tokio::test]
async fn any_other_host_is_refused_before_a_route_runs() {
    for host in [
        "evil.example.com",
        "evil.example.com:3000",
        "turfops.local.evil.example.com",
        "localhost.evil.example.com",
        "",
        ":3000",
        "owner@fridge",
        "fridge/elsewhere",
    ] {
        assert_eq!(
            status_for_host(host, "").await,
            StatusCode::FORBIDDEN,
            "{host:?}"
        );
    }
    let none = ask(Method::GET, "/api/v1/things")
        .to(app(policy("", None)))
        .await;
    assert_eq!(none.status(), StatusCode::FORBIDDEN, "no Host header");
    let two = ask(Method::GET, "/api/v1/things")
        .with("Host", "localhost")
        .with("Host", "fridge");
    assert_eq!(
        two.to(app(policy("", None))).await.status(),
        StatusCode::FORBIDDEN,
        "two hosts"
    );
    let absolute =
        ask(Method::GET, "http://evil.example.com/api/v1/things").with("Host", "localhost");
    assert_eq!(
        absolute.to(app(policy("", None))).await.status(),
        StatusCode::FORBIDDEN,
        "an absolute-form target naming another host"
    );
}

// @spec DEPLOY-GUARD-004
#[tokio::test]
async fn a_refused_host_is_told_what_to_set() {
    let api = ask(Method::POST, "/api/v1/things").with("Host", "lawn.example.com");
    let api = api.to(app(policy("", None))).await;
    assert_eq!(api.status(), StatusCode::FORBIDDEN);
    assert_eq!(error_of(api).await, REFUSED_HOST);
    let page = ask(Method::GET, "/page").with("Host", "lawn.example.com");
    let page = page.to(app(policy("", None))).await;
    assert_eq!(page.status(), StatusCode::FORBIDDEN);
    let kind = page.headers()["content-type"].to_str().unwrap().to_string();
    assert!(kind.starts_with("text/plain"), "{kind}");
    assert_eq!(text(page).await, REFUSED_HOST);
}

// @spec DEPLOY-GUARD-005
#[test]
fn a_refused_name_is_logged_once_quoted_and_cut() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let long = format!("{}.example.com", "a".repeat(300));
    let (_, logs) = logs_during(|| {
        runtime.block_on(async {
            let app = app(policy("", None));
            for host in ["lawn.example.com", "lawn.example.com", long.as_str()] {
                let request = ask(Method::GET, "/page").with("Host", host);
                request.to(app.clone()).await;
            }
        })
    });
    assert_eq!(logs.matches("WARN").count(), 2, "{logs}");
    assert!(logs.contains("\"lawn.example.com\""), "{logs}");
    assert!(
        !logs.contains(&"a".repeat(101)),
        "cut to 100 characters: {logs}"
    );
}

// @spec DEPLOY-GUARD-005
#[test]
fn at_most_twenty_refused_names_are_logged_in_an_hour() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (_, logs) = logs_during(|| {
        runtime.block_on(async {
            let app = app(policy("", None));
            for n in 0..30 {
                let host = format!("made-up-{n}.example.com");
                let request = ask(Method::GET, "/page").with("Host", &host);
                request.to(app.clone()).await;
            }
        })
    });
    assert_eq!(logs.matches("WARN").count(), 20, "{logs}");
}

// @spec DEPLOY-GUARD-006
#[tokio::test]
async fn forwarded_host_headers_are_not_read() {
    let request = ask(Method::GET, "/api/v1/things")
        .with("Host", "evil.example.com")
        .with("X-Forwarded-Host", "localhost")
        .with("Forwarded", "host=localhost");
    assert_eq!(
        request.to(app(policy("", None))).await.status(),
        StatusCode::FORBIDDEN
    );
}

fn write(method: Method) -> Ask {
    let path = if method == Method::POST {
        "/api/v1/things"
    } else {
        "/api/v1/things/7"
    };
    ask(method, path)
}

// @spec DEPLOY-GUARD-007
#[tokio::test]
async fn a_write_the_browser_calls_cross_site_is_refused() {
    for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
        for site in ["cross-site", "same-site"] {
            let request = write(method.clone())
                .with("Host", "localhost:3000")
                .with("Origin", "https://evil.example.com")
                .with("Sec-Fetch-Site", site);
            let response = request.to(app(policy("", None))).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {site}");
            assert_eq!(error_of(response).await, REFUSED_SITE);
        }
    }
}

// @spec DEPLOY-GUARD-007
#[tokio::test]
async fn the_allowed_origin_may_write_from_another_site() {
    let configured = write(Method::POST)
        .with("Host", "localhost:3000")
        .with("Origin", "http://localhost:5173")
        .with("Sec-Fetch-Site", "same-site");
    let allowed = policy("", Some("http://localhost:5173"));
    assert_eq!(configured.to(app(allowed)).await.status(), StatusCode::OK);
}

// @spec DEPLOY-GUARD-007, DEPLOY-GUARD-008
#[tokio::test]
async fn with_no_cors_origin_no_other_origin_may_write() {
    // TurfOps on another machine; the page is whatever the viewer runs on their own
    // `localhost` at the same port.
    for site in ["cross-site", "same-site"] {
        let flagged = write(Method::POST)
            .with("Host", "192.168.1.5:3000")
            .with("Origin", "http://localhost:3000")
            .with("Sec-Fetch-Site", site);
        let response = flagged.to(app(policy("", None))).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{site}");
        assert_eq!(error_of(response).await, REFUSED_SITE);
    }
    for host in ["192.168.1.5:3000", "fridge:3000", "turfops.home.arpa:3000"] {
        let unflagged = write(Method::DELETE)
            .with("Host", host)
            .with("Origin", "http://localhost:3000");
        let response = unflagged.to(app(policy("", None))).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{host}");
        assert_eq!(error_of(response).await, REFUSED_SITE);
    }
}

// @spec DEPLOY-GUARD-008, DEPLOY-GUARD-010
#[tokio::test]
async fn with_no_cors_origin_the_app_on_the_viewers_own_machine_may_write() {
    // (Host, Origin, Sec-Fetch-Site, ALLOWED_HOSTS)
    let cases = [
        // The browser on the machine TurfOps runs on.
        (
            "localhost:3000",
            "http://localhost:3000",
            Some("same-origin"),
            "",
        ),
        ("localhost:3000", "http://localhost:3000", None, ""),
        (
            "127.0.0.1:3000",
            "http://127.0.0.1:3000",
            Some("same-origin"),
            "",
        ),
        ("127.0.0.1:3000", "http://127.0.0.1:3000", None, ""),
        // A container published on another port (`-p 8080:3000`).
        ("localhost:8080", "http://localhost:8080", None, ""),
        // The Vite dev server, whose proxy rewrites Host.
        (
            "localhost:3000",
            "http://localhost:5173",
            Some("same-origin"),
            "",
        ),
        // A tunnel or reverse proxy that keeps Host.
        (
            "lawn.example.com",
            "https://lawn.example.com",
            Some("same-origin"),
            "lawn.example.com",
        ),
        // One that rewrites Host, over plain http.
        (
            "turfops:3000",
            "http://lawn.example.com",
            None,
            "lawn.example.com",
        ),
    ];
    for (host, origin, site, allowed) in cases {
        let mut request = write(Method::POST)
            .with("Host", host)
            .with("Origin", origin);
        if let Some(site) = site {
            request = request.with("Sec-Fetch-Site", site);
        }
        assert_eq!(
            request.to(app(policy(allowed, None))).await.status(),
            StatusCode::OK,
            "{host} from {origin} ({site:?})"
        );
    }
}

// @spec DEPLOY-GUARD-008
#[tokio::test]
async fn without_sec_fetch_site_the_origin_must_match_the_host() {
    let cases = [
        (
            "192.168.1.5:3000",
            "http://evil.example.com",
            "",
            StatusCode::FORBIDDEN,
        ),
        (
            "192.168.1.5:3000",
            "http://192.168.1.5:8080",
            "",
            StatusCode::FORBIDDEN,
        ),
        ("192.168.1.5:3000", "null", "", StatusCode::FORBIDDEN),
        (
            "192.168.1.5:3000",
            "http://192.168.1.5:3000",
            "",
            StatusCode::OK,
        ),
        ("Fridge:3000", "http://fridge:3000", "", StatusCode::OK),
        ("fridge:80", "http://fridge", "", StatusCode::OK),
        ("fridge", "https://fridge:443", "", StatusCode::OK),
        // Behind a proxy that rewrites Host, the public name is listed.
        (
            "turfops:3000",
            "http://lawn.example.com",
            "lawn.example.com",
            StatusCode::OK,
        ),
        (
            "turfops:3000",
            "http://other.example.com",
            "lawn.example.com",
            StatusCode::FORBIDDEN,
        ),
        // `*` widens the host check only.
        (
            "turfops:3000",
            "http://lawn.example.com",
            "*",
            StatusCode::FORBIDDEN,
        ),
    ];
    for (host, origin, allowed, expected) in cases {
        let request = write(Method::POST)
            .with("Host", host)
            .with("Origin", origin);
        let response = request.to(app(policy(allowed, None))).await;
        assert_eq!(
            response.status(),
            expected,
            "{host} from {origin} with {allowed:?}"
        );
        if expected == StatusCode::FORBIDDEN {
            assert_eq!(error_of(response).await, REFUSED_SITE);
        }
    }
}

// @spec DEPLOY-GUARD-009
#[tokio::test]
async fn a_permissive_cors_origin_accepts_every_origin() {
    let open = policy("", Some("*"));
    let flagged = write(Method::POST)
        .with("Host", "localhost:3000")
        .with("Origin", "https://anywhere.example.com")
        .with("Sec-Fetch-Site", "cross-site");
    assert_eq!(flagged.to(app(open.clone())).await.status(), StatusCode::OK);
    let plain = write(Method::DELETE)
        .with("Host", "192.168.1.5:3000")
        .with("Origin", "http://anywhere.example.com");
    assert_eq!(plain.to(app(open)).await.status(), StatusCode::OK);
}

// @spec DEPLOY-GUARD-010
#[tokio::test]
async fn scripts_and_same_origin_pages_may_write() {
    let script = write(Method::POST).with("Host", "192.168.1.5:3000");
    assert_eq!(
        script.to(app(policy("", None))).await.status(),
        StatusCode::OK
    );
    for site in ["same-origin", "none"] {
        // Through a dev or reverse proxy the Host no longer matches the page's origin.
        let page = write(Method::PUT)
            .with("Host", "localhost:3000")
            .with("Origin", "http://localhost:5173")
            .with("Sec-Fetch-Site", site);
        let allowed = policy("", Some("https://unrelated.example.com"));
        assert_eq!(
            page.to(app(allowed)).await.status(),
            StatusCode::OK,
            "{site}"
        );
    }
}

// @spec DEPLOY-GUARD-011
#[tokio::test]
async fn reads_are_not_checked_for_their_origin() {
    for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
        let request = ask(method.clone(), "/api/v1/things")
            .with("Host", "localhost:3000")
            .with("Origin", "https://evil.example.com")
            .with("Sec-Fetch-Site", "cross-site");
        let status = request.to(app(policy("", None))).await.status();
        assert_ne!(status, StatusCode::FORBIDDEN, "{method}");
    }
}

// @spec DEPLOY-GUARD-012
#[tokio::test]
async fn the_token_guarded_endpoints_are_outside_the_host_and_origin_checks() {
    for path in ["/mcp", "/api/v1/sensor-readings"] {
        let request = ask(Method::POST, path)
            .with("Host", "gateway.example.com")
            .with("Origin", "https://elsewhere.example.com")
            .with("Sec-Fetch-Site", "cross-site");
        let response = request.to(app(policy("", None))).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_guard_headers(&response, path);
    }
    // Only those exact paths.
    for path in ["/mcp-other", "/api/v1/sensor-readings/extra"] {
        let request = ask(Method::POST, path).with("Host", "gateway.example.com");
        assert_eq!(
            request.to(app(policy("", None))).await.status(),
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
}

// @spec DEPLOY-GUARD-001, DEPLOY-GUARD-004
#[test]
fn main_puts_the_guard_around_the_whole_application() {
    const MAIN: &str = include_str!("../../main.rs");
    let frontend = MAIN
        .find("web::with_frontend(")
        .expect("the SPA is mounted");
    let mcp = MAIN
        .find("mcp::router(")
        .expect("the MCP server is mounted");
    let guard = MAIN
        .find("web::guard::guarded(")
        .expect("the guard is applied");
    let serve = MAIN.find("axum::serve(").unwrap();
    assert!(frontend < guard && mcp < guard && guard < serve);
}
