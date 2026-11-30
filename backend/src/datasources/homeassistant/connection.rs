//! A Home Assistant the owner connected in the app: testing the connection and listing
//! the sensor entities it has. The token is sent only as a header and never appears in
//! an error.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

#[cfg(test)]
#[path = "connection_address_tests.rs"]
mod address_tests;
#[cfg(test)]
#[path = "connection_tests.rs"]
mod tests;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// What the status of a sensor says while the stored address does not fit the address rule.
// @spec SETUP-CRED-005
pub const STORED_ADDRESS_UNUSABLE: &str =
    "The stored Home Assistant address can't be used. Enter it again in Setup.";

/// The instance's description and one entity's state are a few hundred bytes.
// @spec WX-SRC-HA-020
pub const SMALL_CAP: usize = 64 * 1024;
/// The list of every entity; a large installation's is a few megabytes.
// @spec WX-SRC-HA-020
pub const STATES_CAP: usize = 16 * 1024 * 1024;

/// The addresses of a resolved name the client may connect to: all but link-local ones.
// @spec WX-SRC-HA-018
pub fn connectable(resolved: Vec<SocketAddr>) -> Vec<SocketAddr> {
    resolved
        .into_iter()
        .filter(|addr| !link_local(addr.ip()))
        .collect()
}

/// 169.254.0.0/16 or fe80::/10, an IPv4-mapped IPv6 form included.
// @spec WX-SRC-HA-017
fn link_local(ip: IpAddr) -> bool {
    let v4 = |ip: Ipv4Addr| ip.is_link_local();
    let v6 =
        |ip: Ipv6Addr| (ip.segments()[0] & 0xffc0) == 0xfe80 || ip.to_ipv4_mapped().is_some_and(v4);
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => v6(ip),
    }
}

/// A name resolved to nothing but link-local addresses.
#[derive(Debug)]
struct OnlyLinkLocal;

impl std::fmt::Display for OnlyLinkLocal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the name resolves only to link-local addresses")
    }
}

impl std::error::Error for OnlyLinkLocal {}

/// Resolves a host name and hands the client only the addresses it may connect to.
// @spec WX-SRC-HA-018
struct Routable;

impl reqwest::dns::Resolve for Routable {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let resolved: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            let kept = connectable(resolved);
            if kept.is_empty() {
                return Err(Box::new(OnlyLinkLocal) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(kept.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Whether `error` came from a name that resolved only to link-local addresses.
fn only_link_local(error: &reqwest::Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = cause {
        if error.is::<OnlyLinkLocal>() {
            return true;
        }
        cause = error.source();
    }
    false
}

/// The address as requests are sent to it: scheme, host, port and path prefix with no
/// trailing slash. Anything more than that, or a host that may not be asked, is refused.
// @spec WX-SRC-HA-015, WX-SRC-HA-016, WX-SRC-HA-017
pub fn normalised(address: &str) -> Result<String, Unusable> {
    let address = address.trim();
    let parsed = reqwest::Url::parse(address).map_err(|_| Unusable::BadAddress)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Unusable::BadAddress);
    }
    let host = parsed.host_str().ok_or(Unusable::BadAddress)?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(Unusable::NotJustAnAddress);
    }
    // The parser resolves `.` and `..` away, so they are looked for as written.
    let written_path = address
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map_or("", |(_, path)| path);
    let dotted = written_path.split('/').any(|segment| {
        let plain = segment.to_ascii_lowercase().replace("%2e", ".");
        plain == "." || plain == ".."
    });
    let refused_host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .is_ok_and(link_local);
    if dotted || refused_host {
        return Err(Unusable::BadAddress);
    }
    let port = parsed
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Ok(format!(
        "{}://{}{port}{}",
        parsed.scheme(),
        host,
        parsed.path().trim_end_matches('/')
    ))
}

/// Why a Home Assistant could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// The address is not one Home Assistant may be asked at.
    BadAddress,
    /// The address carries a user name, a password, a query or a fragment.
    NotJustAnAddress,
    /// The address stored for the connection does not fit the address rule.
    StoredAddress,
    /// Nothing answered there as Home Assistant.
    NoAnswer,
    /// It answered and refused the token.
    Refused,
    /// It answered with a redirect to another origin, which is not followed.
    Redirected { to: String },
}

impl Unusable {
    /// The sentence the owner sees.
    // @spec SETUP-FAIL-002, SETUP-HA-003, SETUP-HA-006, SETUP-CRED-005
    pub fn sentence(&self) -> Cow<'static, str> {
        match self {
            Unusable::BadAddress => "That address can't be used for Home Assistant.".into(),
            Unusable::NotJustAnAddress => "Enter only the address Home Assistant answers at, like \
                 http://homeassistant.local:8123, with no user name, password or anything \
                 after a ? or #."
                .into(),
            Unusable::StoredAddress => STORED_ADDRESS_UNUSABLE.into(),
            Unusable::NoAnswer => "Home Assistant did not answer at that address.".into(),
            Unusable::Refused => "Home Assistant refused the token.".into(),
            Unusable::Redirected { to } => format!(
                "Home Assistant answered with a redirect to {to}. Enter that address instead."
            )
            .into(),
        }
    }

    /// The same refusal for an address that was stored, not just entered: the owner is
    /// told to enter it again, and is not shown what is wrong with one they cannot see.
    pub fn of_stored_address(self) -> Self {
        match self {
            Unusable::BadAddress | Unusable::NotJustAnAddress => Unusable::StoredAddress,
            other => other,
        }
    }
}

/// Nothing usable answered at `path`. Why goes to the log; the address and the token
/// never do.
// @spec WX-SRC-ERR-001, WX-SRC-ERR-002
fn no_answer(path: &str, why: impl std::fmt::Display) -> Unusable {
    tracing::warn!(path, %why, "Home Assistant did not answer as expected");
    Unusable::NoAnswer
}

/// A request error without the URL it was sent to.
fn plain(error: reqwest::Error) -> reqwest::Error {
    error.without_url()
}

fn refused(path: &str, status: reqwest::StatusCode) -> Unusable {
    tracing::warn!(path, %status, "Home Assistant refused the token");
    Unusable::Refused
}

/// What Home Assistant says about one entity.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    Reading(Entity),
    /// It exists, and its state is not a number just now (`unavailable`, `unknown`).
    NotANumber,
    /// Home Assistant has no such sensor.
    Missing,
}

/// What answered a probe.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Answered {
    /// The name the installation gives itself, such as "Home".
    #[serde(default)]
    pub location_name: String,
    #[serde(default)]
    pub version: String,
}

/// A numeric sensor entity as Home Assistant reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub entity_id: String,
    pub friendly_name: String,
    pub value: f64,
    pub unit: Option<String>,
    pub device_class: Option<String>,
    pub state_class: Option<String>,
    /// When the device last reported, even if the value did not change.
    pub reported_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct State {
    entity_id: String,
    state: String,
    #[serde(default)]
    attributes: Attributes,
    last_reported: Option<DateTime<Utc>>,
    last_updated: Option<DateTime<Utc>>,
}

#[derive(Deserialize, Default)]
struct Attributes {
    friendly_name: Option<String>,
    unit_of_measurement: Option<String>,
    device_class: Option<String>,
    state_class: Option<String>,
}

impl State {
    /// The entity, when it is a sensor whose state is a number. `unavailable` and
    /// `unknown` are no reading.
    // @spec WX-SRC-HA-001, WX-SRC-HA-002, WX-SRC-HA-004
    fn entity(self) -> Option<Entity> {
        if !self.entity_id.starts_with("sensor.") {
            return None;
        }
        let value = self
            .state
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())?;
        Some(Entity {
            friendly_name: self
                .attributes
                .friendly_name
                .unwrap_or_else(|| self.entity_id.clone()),
            entity_id: self.entity_id,
            value,
            unit: self.attributes.unit_of_measurement,
            device_class: self.attributes.device_class,
            state_class: self.attributes.state_class,
            // Older versions have no `last_reported`; `last_updated` is the nearest thing.
            reported_at: self.last_reported.or(self.last_updated)?,
        })
    }
}

pub struct HaConnection {
    http: reqwest::Client,
    address: String,
    token: String,
}

impl HaConnection {
    /// A connection to the Home Assistant at `address` (WX-SRC-HA-015). The client it
    /// makes resolves names itself, uses no proxy, and stays on the origin it asked.
    // @spec SETUP-HA-003, WX-SRC-HA-018, WX-SRC-HA-019, WX-SRC-HA-021
    pub fn new(address: &str, token: &str) -> Result<Self, Unusable> {
        let address = normalised(address)?;
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .no_proxy()
            .dns_resolver(Arc::new(Routable))
            .redirect(crate::datasources::body::same_origin_redirects(
                crate::datasources::outside::REDIRECT_LIMIT,
            ))
            .build()
            .map_err(|e| no_answer("(no client)", plain(e)))?;
        Ok(Self {
            http,
            address,
            token: token.trim().to_string(),
        })
    }

    /// The address requests are sent to, as it was normalised.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// One request to a fixed API path under the address. A redirect off the origin comes
    /// back as its own outcome; it was not followed.
    // @spec WX-SRC-HA-019, WX-SRC-HA-021
    async fn send(&self, path: &str) -> Result<reqwest::Response, Unusable> {
        let response = self
            .http
            .get(format!("{}{path}", self.address))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| {
                if only_link_local(&error) {
                    tracing::warn!(
                        path,
                        "The Home Assistant address resolves only to link-local addresses"
                    );
                    Unusable::BadAddress
                } else {
                    no_answer(path, plain(error))
                }
            })?;
        if response.status().is_redirection() {
            let to = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|location| response.url().join(location).ok())
                .map(|target| target.origin().ascii_serialization());
            return Err(match to {
                Some(to) => {
                    tracing::warn!(path, %to, "Home Assistant answered with a redirect elsewhere");
                    Unusable::Redirected { to }
                }
                None => no_answer(path, "answered with a redirect it did not name"),
            });
        }
        Ok(response)
    }

    async fn get(&self, path: &str) -> Result<reqwest::Response, Unusable> {
        let response = self.send(path).await?;
        match response.status() {
            status if status.is_success() => Ok(response),
            status @ (reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN) => {
                Err(refused(path, status))
            }
            status => Err(no_answer(path, format!("answered {status}"))),
        }
    }

    /// The JSON body of `response`, read no further than `cap`.
    // @spec WX-SRC-HA-020
    async fn json<T: serde::de::DeserializeOwned>(
        path: &str,
        response: reqwest::Response,
        cap: usize,
    ) -> Result<T, Unusable> {
        let body = crate::datasources::body::read_capped(response, cap)
            .await
            .map_err(|unread| no_answer(path, unread))?;
        serde_json::from_slice(&body).map_err(|e| no_answer(path, e))
    }

    /// One authenticated request: did it answer, did it accept the token, and what is it.
    // @spec WX-SRC-HA-005, SETUP-HA-001
    pub async fn probe(&self) -> Result<Answered, Unusable> {
        const PATH: &str = "/api/config";
        Self::json(PATH, self.get(PATH).await?, SMALL_CAP).await
    }

    /// One entity by id: its reading, or why there is none.
    // @spec WX-SRC-HA-001, WX-SRC-HA-002
    pub async fn entity(&self, entity_id: &str) -> Result<Lookup, Unusable> {
        // An id is a domain and a name of lowercase letters, digits and underscores;
        // anything else is not sent, so it cannot reach another path.
        let well_formed = entity_id.split_once('.').is_some_and(|(domain, name)| {
            let plain = |part: &str| {
                !part.is_empty()
                    && part
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            };
            plain(domain) && plain(name)
        });
        if !well_formed {
            return Ok(Lookup::Missing);
        }
        let path = format!("/api/states/{entity_id}");
        let response = self.send(&path).await?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(Lookup::Missing),
            status @ (reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN) => {
                Err(refused(&path, status))
            }
            status if status.is_success() => {
                let state: State = Self::json(&path, response, SMALL_CAP).await?;
                Ok(state.entity().map_or(Lookup::NotANumber, Lookup::Reading))
            }
            status => Err(no_answer(&path, format!("answered {status}"))),
        }
    }

    /// Every sensor entity whose state is a number.
    // @spec WX-SRC-HA-004
    pub async fn entities(&self) -> Result<Vec<Entity>, Unusable> {
        const PATH: &str = "/api/states";
        let states: Vec<State> = Self::json(PATH, self.get(PATH).await?, STATES_CAP).await?;
        Ok(states.into_iter().filter_map(State::entity).collect())
    }
}
