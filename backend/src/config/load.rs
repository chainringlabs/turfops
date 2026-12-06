//! Reading configuration from a variable lookup, so it can be tested without touching
//! the process environment.

use super::*;

/// A variable's value; `None` when unset.
pub(super) type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn var(get: Lookup, key: &str) -> Option<String> {
    get(key)
}

fn env_or(get: Lookup, key: &str, default: &str) -> String {
    get(key).unwrap_or_else(|| default.to_string())
}

/// A setting that must be set to something; unset or blank stops startup.
// @spec DEPLOY-CONFIG-002
fn required(get: Lookup, key: &str) -> Result<String> {
    get(key)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| TurfOpsError::Config(format!("{key} must be set (it is unset or empty)")))
}

/// A setting parsed as `T`; unset or blank uses `default`, and a value that won't parse
/// uses it too with a warning naming the setting and the default.
// @spec DEPLOY-CONFIG-012, DEPLOY-CONFIG-007
fn parsed<T: std::str::FromStr>(
    get: Lookup,
    key: &str,
    default: T,
    default_text: &str,
    warnings: &mut Vec<String>,
) -> T {
    match get(key).filter(|v| !v.trim().is_empty()) {
        None => default,
        Some(raw) => raw.trim().parse().unwrap_or_else(|_| {
            warnings.push(format!("{key}={raw:?} isn't usable; using {default_text}."));
            default
        }),
    }
}

/// `ALLOWED_HOSTS`: the names the request guard answers for beside the home-network ones.
// @spec DEPLOY-CONFIG-018
fn allowed_hosts(
    raw: Option<String>,
    warnings: &mut Vec<String>,
) -> crate::web::guard::AllowedHosts {
    let (hosts, ignored) =
        crate::web::guard::AllowedHosts::parse(raw.as_deref().unwrap_or_default());
    if hosts.any {
        warnings.push(
            "ALLOWED_HOSTS=* answers for every host name; list the names TurfOps is reached by \
             unless a proxy in front of it refuses unknown ones."
                .to_string(),
        );
    }
    for entry in ignored {
        warnings.push(format!(
            "ALLOWED_HOSTS entry {entry:?} isn't a host name (no scheme, port or path); ignoring it."
        ));
    }
    hosts
}

/// `CORS_ALLOWED_ORIGIN`: blank = unset, `*` = any, otherwise exactly an http(s) origin
/// (scheme, host, optional port, nothing after). Anything else stops startup.
// @spec UI-SRV-009
fn cors_origin(raw: Option<String>) -> Result<Option<String>> {
    let Some(origin) = raw.map(|o| o.trim().to_string()).filter(|o| !o.is_empty()) else {
        return Ok(None);
    };
    if origin == "*" {
        return Ok(Some(origin));
    }
    let valid = reqwest::Url::parse(&origin).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.origin().ascii_serialization() == origin.trim_end_matches('/')
    });
    if valid {
        Ok(Some(origin))
    } else {
        Err(TurfOpsError::Config(format!(
            "CORS_ALLOWED_ORIGIN={origin:?} isn't an origin; use * or a value like \
             https://lawn.example.com (scheme, host and optional port, no path)"
        )))
    }
}

/// The OpenWeatherMap key, when `OWM_API_KEY` is set: imported once into the app's stored
/// settings. The forecast's other old settings are named as having no effect.
// @spec SETUP-CRED-002, DEPLOY-CONFIG-017
fn forecast_config(get: Lookup, w: &mut Vec<String>) -> Option<OpenWeatherMapConfig> {
    for retired in ["OWM_ENABLED", "OWM_LATITUDE", "OWM_LONGITUDE"] {
        if get(retired).is_some_and(|value| !value.trim().is_empty()) {
            w.push(format!(
                "{retired} no longer has any effect: the forecast is fetched from the provider \
                 chosen in the app, for the lawn's location. Remove it from your settings."
            ));
        }
    }
    var(get, "OWM_API_KEY")
        .filter(|key| !key.trim().is_empty())
        .map(|api_key| OpenWeatherMapConfig { api_key })
}

/// Settings the retired weather lake and Home Assistant reading took; nothing reads them.
const RETIRED: [&str; 5] = [
    "DATALAKE_ROOT",
    "WEATHER_SILVER_PATH",
    "WEATHER_GOLD_PATH",
    "NOAA_STATION_WBANNO",
    "HA_TEMPERATURE_UNIT",
];

// @spec DEPLOY-CONFIG-015
/// One line for each retired setting that is set, saying it no longer has any effect.
fn retired_settings(get: Lookup, w: &mut Vec<String>) {
    for retired in RETIRED {
        if get(retired).is_some_and(|value| !value.trim().is_empty()) {
            w.push(format!(
                "{retired} no longer has any effect: TurfOps fetches its own weather for the \
                 lawn's location. Remove it from your settings."
            ));
        }
    }
}

/// A feature flag: `true`, `1` or `yes` in any case is on, anything else off, unset on.
// @spec DEPLOY-CONFIG-013
fn flag(get: Lookup, key: &str) -> bool {
    get(key).is_none_or(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
}

/// The first of `keys` that is set to something other than blank.
fn first_set(get: Lookup, keys: [&str; 2]) -> Option<String> {
    keys.into_iter()
        .find_map(|key| get(key).filter(|v| !v.trim().is_empty()))
}

/// The plan and product assistants' client settings, or `None` without a key. Each setting
/// has a provider-neutral `LLM_*` name and the `OPENROUTER_*` name it replaced, read only
/// where the `LLM_*` one is not set; the four resolve independently. The flag is a kill
/// switch, so `LLM_ENABLED` decides as soon as it is set at all, even to nothing.
// @spec DEPLOY-CONFIG-004, DEPLOY-CONFIG-019
fn assistant_config(get: Lookup) -> Option<OpenRouterConfig> {
    let api_key = first_set(get, ["LLM_API_KEY", "OPENROUTER_API_KEY"])?;
    let enabled_key = if get("LLM_ENABLED").is_some() {
        "LLM_ENABLED"
    } else {
        "OPENROUTER_ENABLED"
    };
    Some(OpenRouterConfig {
        api_key,
        model: first_set(get, ["LLM_MODEL", "OPENROUTER_MODEL"])
            .unwrap_or_else(|| DEFAULT_OPENROUTER_MODEL.to_string()),
        enabled: flag(get, enabled_key),
        base_url: first_set(get, ["LLM_BASE_URL", "OPENROUTER_BASE_URL"])
            .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string()),
    })
}

/// The configuration the variables describe, and a warning for each value it could not use.
// @spec DEPLOY-CONFIG-001, DEPLOY-CONFIG-003, DEPLOY-CONFIG-008
pub fn from_vars(get: Lookup) -> Result<(Config, Vec<String>)> {
    let mut warnings: Vec<String> = Vec::new();
    let w = &mut warnings;
    retired_settings(get, w);
    let config = Config {
        lawn: LawnConfig {
            name: env_or(get, "LAWN_NAME", "Main Lawn"),
            grass_type: env_or(get, "LAWN_GRASS_TYPE", "TallFescue"),
            usda_zone: env_or(get, "LAWN_USDA_ZONE", "7a"),
            soil_type: var(get, "LAWN_SOIL_TYPE"),
            lawn_size_sqft: var(get, "LAWN_SIZE_SQFT"),
            irrigation_type: var(get, "LAWN_IRRIGATION_TYPE"),
            location: super::location_seed::LocationSettings::from_vars(get),
        },
        // @spec DEPLOY-CONFIG-003, DEPLOY-CONFIG-016
        // Read only to seed the app's stored connection on a first run; blank is not set.
        homeassistant: HomeAssistantConfig {
            url: var(get, "HA_URL")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            token: var(get, "HA_TOKEN")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            temperature_entity: env_or(
                get,
                "HA_TEMPERATURE_ENTITY",
                "sensor.temp_humidity_sensor_temperature",
            ),
            humidity_entity: env_or(
                get,
                "HA_HUMIDITY_ENTITY",
                "sensor.temp_humidity_sensor_humidity",
            ),
        },
        // docker-compose passes unset optional keys as empty strings; empty = not configured.
        openweathermap: forecast_config(get, w),
        openrouter: assistant_config(get),
        server: ServerConfig {
            host: parsed::<std::net::IpAddr>(get, "SERVER_HOST", [0, 0, 0, 0].into(), "0.0.0.0", w)
                .to_string(),
            port: parsed(get, "SERVER_PORT", 3000, "3000", w),
            cors_allowed_origin: cors_origin(var(get, "CORS_ALLOWED_ORIGIN"))?,
            allowed_hosts: allowed_hosts(var(get, "ALLOWED_HOSTS"), w),
        },
        database: DatabaseConfig {
            host: env_or(get, "DATABASE_HOST", "localhost"),
            port: parsed(get, "DATABASE_PORT", 5432, "5432", w),
            name: env_or(get, "DATABASE_NAME", "turfops"),
            user: env_or(get, "DATABASE_USER", "turfops"),
            password: required(get, "DATABASE_PASSWORD")?,
            max_connections: parsed(get, "DB_MAX_CONNECTIONS", 10, "10", w),
        },
        // The app's clock comes from the lawn's location once the database is read.
        clock: crate::clock::Clock::System,
        mcp: McpConfig {
            token: crate::mcp::parse_token(var(get, "MCP_TOKEN"))?,
        },
        sensor_readings: crate::api::sensor_readings::SensorReadingsConfig {
            token: crate::api::sensor_readings::parse_token(var(get, "SENSOR_TOKEN"))?,
        },
    };
    Ok((config, warnings))
}

/// The configuration `pairs` describe (every other variable unset), for tests.
#[cfg(test)]
pub(crate) fn test_config(pairs: &[(&str, &str)]) -> Config {
    let vars: std::collections::HashMap<String, String> = [("DATABASE_PASSWORD", "test-password")]
        .iter()
        .chain(pairs)
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    from_vars(&|key| vars.get(key).cloned()).unwrap().0
}
