//! The request guard around the whole application (DEPLOY-GUARD): fixed response headers,
//! fault containment, the allowed host names and same-origin writes.

use crate::error::SERVER_ERROR_MESSAGE;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{HeaderName, HeaderValue, CONTENT_TYPE, HOST, ORIGIN};
use axum::http::uri::Authority;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use std::collections::HashSet;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The host names `ALLOWED_HOSTS` adds to the ones the guard always accepts.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
pub struct AllowedHosts {
    /// `*`: every host name.
    pub any: bool,
    /// Lower-case names, no port.
    pub names: Vec<String>,
}

impl AllowedHosts {
    /// Reads `ALLOWED_HOSTS`; the second value is the entries that are not host names.
    // @spec DEPLOY-CONFIG-018
    pub fn parse(raw: &str) -> (Self, Vec<String>) {
        let mut hosts = Self::default();
        let mut ignored = Vec::new();
        for entry in raw.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            if entry == "*" {
                hosts.any = true;
            } else if is_host_name(entry) {
                hosts.names.push(entry.to_ascii_lowercase());
            } else {
                ignored.push(entry.to_string());
            }
        }
        (hosts, ignored)
    }

    fn lists(&self, host: &str) -> bool {
        self.names.iter().any(|name| name == host)
    }
}

/// Labels of letters, digits and hyphens joined by dots: no scheme, port, path or wildcard.
fn is_host_name(text: &str) -> bool {
    text.len() <= 253
        && text.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// What the guard needs to know about this installation.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub hosts: AllowedHosts,
    /// `CORS_ALLOWED_ORIGIN` as configured: `None`, `*`, or one origin.
    pub cors_origin: Option<String>,
}

const REFUSED_HOST: &str = "TurfOps isn't set up to answer at this address. Add its host name \
to ALLOWED_HOSTS and restart.";
const REFUSED_SITE: &str = "This request came from another site and was refused.";
/// Reached with a bearer token, by a gateway or a hub under any name.
const TOKEN_GUARDED: [&str; 2] = ["/mcp", "/api/v1/sensor-readings"];
/// Names under these are never an outside site's to register.
const HOME_SUFFIXES: [&str; 4] = [".local", ".home.arpa", ".internal", ".localhost"];
const LOGGED_NAMES: usize = 20;
const LOG_WINDOW: Duration = Duration::from_secs(3600);
const LOGGED_LENGTH: usize = 100;

struct Guard {
    policy: Policy,
    /// The names refused since the window opened, so each is logged once.
    refused: Mutex<(Instant, HashSet<String>)>,
}

/// `app` behind the request guard.
// @spec DEPLOY-GUARD-001, DEPLOY-GUARD-002, DEPLOY-GUARD-004, DEPLOY-GUARD-012
pub fn guarded(app: Router, policy: Policy) -> Router {
    let guard = Arc::new(Guard {
        policy,
        refused: Mutex::new((Instant::now(), HashSet::new())),
    });
    app.layer(axum::middleware::from_fn(
        move |request: Request, next: Next| {
            let guard = guard.clone();
            async move { guard.answer(request, next).await }
        },
    ))
}

impl Guard {
    async fn answer(&self, request: Request, next: Next) -> Response {
        let path = request.uri().path().to_string();
        let method = request.method().clone();
        let mut response = match self.refusal(&request) {
            Some(sentence) => plain(StatusCode::FORBIDDEN, &path, sentence),
            None => match crate::contain::caught(next.run(request)).await {
                Ok(response) => response,
                Err(panic) => {
                    tracing::error!(%method, %path, %panic, "A request handler panicked");
                    plain(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &path,
                        SERVER_ERROR_MESSAGE,
                    )
                }
            },
        };
        let headers = response.headers_mut();
        headers.insert(
            HeaderName::from_static("x-content-type-options"),
            HeaderValue::from_static("nosniff"),
        );
        headers.insert(
            HeaderName::from_static("x-frame-options"),
            HeaderValue::from_static("DENY"),
        );
        headers.insert(
            HeaderName::from_static("content-security-policy"),
            HeaderValue::from_static("frame-ancestors 'none'"),
        );
        response
    }

    /// Why the request is refused before any route runs, if it is.
    // @spec DEPLOY-GUARD-011, DEPLOY-GUARD-012
    fn refusal(&self, request: &Request) -> Option<&'static str> {
        if TOKEN_GUARDED.contains(&request.uri().path()) {
            return None;
        }
        let Some(host) = self.accepted_host(request) else {
            return Some(REFUSED_HOST);
        };
        let unsafe_method = matches!(
            *request.method(),
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        );
        (unsafe_method && self.is_from_another_site(request, &host)).then_some(REFUSED_SITE)
    }

    /// The request's host and port when the server answers for that host.
    // @spec DEPLOY-GUARD-003, DEPLOY-GUARD-004, DEPLOY-GUARD-005, DEPLOY-GUARD-006
    fn accepted_host(&self, request: &Request) -> Option<(String, Option<u16>)> {
        let mut named = request.headers().get_all(HOST).iter();
        let header = named.next();
        if named.next().is_some() {
            return None;
        }
        let header = match header {
            Some(value) => Some(value.to_str().ok()?),
            None => None,
        };
        let target = request.uri().authority().map(Authority::as_str);
        let raw = header.or(target)?;
        let host = host_of(raw);
        // An absolute-form target may not name another host than `Host` does.
        let agree = match (header, target, &host) {
            (Some(_), Some(target), Some((name, _))) => {
                host_of(target).is_some_and(|(other, _)| &other == name)
            }
            _ => true,
        };
        match host {
            Some((name, port)) if agree && self.answers_for(&name) => Some((name, port)),
            _ => {
                self.note_refused(raw);
                None
            }
        }
    }

    fn answers_for(&self, host: &str) -> bool {
        let address = host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .map(|inner| inner.parse::<Ipv6Addr>().is_ok())
            .unwrap_or_else(|| host.parse::<Ipv4Addr>().is_ok());
        let single_label = !host.contains('.')
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        address
            || single_label
            || HOME_SUFFIXES.iter().any(|suffix| host.ends_with(suffix))
            || self.policy.hosts.any
            || self.policy.hosts.lists(host)
    }

    fn note_refused(&self, raw: &str) {
        let name: String = raw.chars().take(LOGGED_LENGTH).collect();
        let mut refused = self.refused.lock().unwrap_or_else(|held| held.into_inner());
        if refused.0.elapsed() > LOG_WINDOW {
            *refused = (Instant::now(), HashSet::new());
        }
        if refused.1.len() < LOGGED_NAMES && refused.1.insert(name.clone()) {
            tracing::warn!(
                host = ?name,
                "A request for a host name TurfOps does not answer for was refused; add it to \
                 ALLOWED_HOSTS if it is yours"
            );
        }
    }

    /// Whether a browser sent this write from a site other than the app's own.
    // @spec DEPLOY-GUARD-007, DEPLOY-GUARD-008, DEPLOY-GUARD-009, DEPLOY-GUARD-010
    fn is_from_another_site(&self, request: &Request, host: &(String, Option<u16>)) -> bool {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
        let origin = header(ORIGIN.as_str()).map(|o| o.trim_end_matches('/'));
        // With no CORS_ALLOWED_ORIGIN no origin is excepted: the app's own pages pass below.
        match self.policy.cors_origin.as_deref() {
            Some("*") => return false,
            Some(configured) => {
                let allowed = configured.trim_end_matches('/');
                if origin.is_some_and(|o| o.eq_ignore_ascii_case(allowed)) {
                    return false;
                }
            }
            None => {}
        }
        match (header("sec-fetch-site"), origin) {
            (Some("cross-site" | "same-site"), _) => true,
            (Some("same-origin" | "none"), _) => false,
            // No word from the browser (plain http to a LAN address): compare for ourselves.
            (_, None) => false,
            (_, Some(origin)) => !self.same_origin(origin, host),
        }
    }

    fn same_origin(&self, origin: &str, host: &(String, Option<u16>)) -> bool {
        let Some((scheme, authority)) = origin.split_once("://") else {
            return false; // `null`, or not an origin
        };
        let default_port = match scheme.to_ascii_lowercase().as_str() {
            "http" => 80,
            "https" => 443,
            _ => return false,
        };
        let Some((origin_host, origin_port)) = host_of(authority) else {
            return false;
        };
        let same = origin_host == host.0
            && origin_port.unwrap_or(default_port) == host.1.unwrap_or(default_port);
        same || self.policy.hosts.lists(&origin_host)
    }
}

/// The host (lower case, one trailing dot dropped) and port of a URI authority; `None` for
/// an empty host, a user name, or anything that is not an authority.
fn host_of(raw: &str) -> Option<(String, Option<u16>)> {
    if raw.contains('@') {
        return None;
    }
    let authority: Authority = raw.parse().ok()?;
    let host = authority.host().to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host).to_string();
    (!host.is_empty()).then(|| (host, authority.port_u16()))
}

/// A one-sentence answer: `{"error"}` where the API's clients expect JSON, text elsewhere.
fn plain(status: StatusCode, path: &str, sentence: &str) -> Response {
    let json = path.starts_with("/api/v1") || path == "/mcp";
    let (kind, body) = if json {
        (
            "application/json",
            serde_json::json!({ "error": sentence }).to_string(),
        )
    } else {
        ("text/plain; charset=utf-8", sentence.to_string())
    };
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    response
}

#[cfg(test)]
mod tests;
