//! The example Compose stack, checked as text.

use super::COMPOSE;

/// The lines of service `name` (indented under it), comments dropped.
fn service(name: &str) -> Vec<&'static str> {
    let header = format!("  {name}:");
    COMPOSE
        .lines()
        .skip_while(|l| *l != header)
        .skip(1)
        .take_while(|l| l.is_empty() || l.starts_with("    "))
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .collect()
}

fn has(lines: &[&str], line: &str) -> bool {
    lines.iter().any(|l| l.trim() == line)
}

/// `KEY: value` pairs of the app service's `environment:` block.
fn app_environment() -> Vec<(&'static str, &'static str)> {
    service("app")
        .into_iter()
        .skip_while(|l| l.trim() != "environment:")
        .skip(1)
        .take_while(|l| l.starts_with("      "))
        .filter_map(|l| l.trim().split_once(": "))
        .collect()
}

// @spec DEPLOY-COMPOSE-001
#[test]
fn the_stack_is_postgres_and_the_app_both_restarting() {
    let db = service("db");
    let app = service("app");
    assert!(
        db.iter()
            .any(|l| l.trim().starts_with("image: postgres:19-alpine@sha256:")),
        "postgres:19-alpine pinned by digest"
    );
    assert!(has(&db, "POSTGRES_DB: turfops") && has(&db, "POSTGRES_USER: turfops"));
    assert!(has(&db, "- turfops_data:/var/lib/postgresql"));
    assert!(COMPOSE.ends_with("volumes:\n  turfops_data:\n"));
    assert!(has(&app, "build:") && has(&app, "dockerfile: Dockerfile"));
    for lines in [&db, &app] {
        assert!(has(lines, "restart: unless-stopped"));
    }
    let services: Vec<&str> = COMPOSE
        .lines()
        .skip(1)
        .take_while(|l| !l.starts_with("volumes:"))
        .filter(|l| l.starts_with("  ") && !l.starts_with("   ") && l.ends_with(':'))
        .collect();
    assert_eq!(services, ["  db:", "  app:"]);
}

// @spec DEPLOY-COMPOSE-002
#[test]
fn one_required_password_feeds_both_services_in_the_bare_form() {
    assert!(has(&service("db"), "POSTGRES_PASSWORD: ${DB_PASSWORD:?}"));
    assert!(app_environment().contains(&("DATABASE_PASSWORD", "${DB_PASSWORD:?}")));
    assert_eq!(COMPOSE.matches("${DB_PASSWORD").count(), 2);
    assert_eq!(
        COMPOSE.matches("${DB_PASSWORD:?}").count(),
        2,
        "no message form, no default"
    );
}

// @spec DEPLOY-COMPOSE-003
#[test]
fn the_app_waits_for_a_healthy_database() {
    let app = service("app").join("\n");
    assert!(app.contains("depends_on:\n      db:\n        condition: service_healthy"));
    let db = service("db").join("\n");
    assert!(db.contains(r#"test: ["CMD-SHELL", "pg_isready -U turfops"]"#));
    assert!(db.contains("interval: 5s") && db.contains("retries: 5"));
}

// @spec DEPLOY-COMPOSE-011
#[test]
fn the_app_mounts_nothing_from_the_host() {
    let app = service("app").join("\n");
    assert!(!app.contains("volumes:"), "{app}");
    for retired in [
        "DATALAKE",
        "NOAA_STATION_WBANNO",
        "WEATHER_SILVER_PATH",
        "HA_TEMPERATURE_UNIT",
    ] {
        assert!(!app.contains(retired), "{retired}");
    }
}

// @spec DEPLOY-COMPOSE-005
#[test]
fn the_app_gets_no_timezone_the_location_gives_it() {
    assert!(app_environment().iter().all(|(key, _)| *key != "TZ"));
}

// @spec DEPLOY-COMPOSE-006
#[test]
fn every_optional_setting_passes_through_empty_or_defaulted() {
    let env = app_environment();
    assert!(env.len() > 20, "{env:?}");
    for (key, value) in env {
        match key {
            "SERVER_HOST" => assert_eq!(value, r#""0.0.0.0""#),
            "SERVER_PORT" => assert_eq!(value, r#""3000""#),
            "STATIC_DIR" => assert_eq!(value, "/app/static"),
            "DATABASE_PASSWORD" => assert_eq!(value, "${DB_PASSWORD:?}"),
            "RUST_LOG" => assert_eq!(value, "${RUST_LOG:-info}"),
            _ => assert!(
                value.starts_with(&format!("${{{key}:-")) && value.ends_with('}'),
                "{key}: {value}"
            ),
        }
    }
}

/// Every setting name the backend reads: the configuration loader's, and those read
/// directly from the environment anywhere in the production code (`RUST_LOG`, `STATIC_DIR`).
fn settings_the_backend_reads() -> Vec<String> {
    const LOAD: &str = include_str!("../config/load.rs");
    let setting = |s: &&str| {
        s.len() > 3
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && !s.ends_with('_')
            && s.contains('_')
    };
    let mut names: Vec<String> = LOAD
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(setting)
        .map(str::to_string)
        .collect();
    for file in crate::test_support::production_sources() {
        let code = crate::test_support::production_code(&file);
        for read in code.split("env::var(\"").skip(1) {
            let name = read.split('"').next().unwrap();
            if setting(&name) {
                names.push(name.to_string());
            }
        }
    }
    names.sort_unstable();
    names.dedup();
    for direct in ["RUST_LOG", "STATIC_DIR"] {
        assert!(
            names.iter().any(|n| n == direct),
            "{direct} found: {names:?}"
        );
    }
    names
}

// @spec DEPLOY-COMPOSE-006
#[test]
fn every_setting_the_backend_reads_is_passed() {
    // Read only as fallbacks for their LLM_* names, which Compose passes with them inside.
    const LEGACY: [&str; 4] = [
        "OPENROUTER_API_KEY",
        "OPENROUTER_MODEL",
        "OPENROUTER_ENABLED",
        "OPENROUTER_BASE_URL",
    ];
    // Read only to warn that they no longer have any effect.
    const RETIRED: [&str; 8] = [
        "DATALAKE_ROOT",
        "WEATHER_SILVER_PATH",
        "WEATHER_GOLD_PATH",
        "NOAA_STATION_WBANNO",
        "HA_TEMPERATURE_UNIT",
        "OWM_ENABLED",
        "OWM_LATITUDE",
        "OWM_LONGITUDE",
    ];
    let env = app_environment();
    let passed = |name: &str| env.iter().any(|(k, _)| *k == name);
    for name in settings_the_backend_reads() {
        let name = name.as_str();
        if LEGACY.contains(&name) {
            // Passed beside its LLM_* name, or as the fallback inside it.
            let modern = name.replace("OPENROUTER_", "LLM_");
            let nested = env
                .iter()
                .find(|(k, _)| *k == modern)
                .is_some_and(|(_, v)| v.contains(&format!("${{{name}:-")));
            assert!(passed(name) || nested, "{name} reaches the backend");
        } else if !RETIRED.contains(&name) {
            assert!(passed(name), "{name} is not passed");
        }
    }
    // A blank LLM_BASE_URL is unset to the backend, which then reads OPENROUTER_BASE_URL:
    // nesting one in the other would leave the backend nothing to fall back on, and the
    // key would go to the default endpoint.
    assert!(
        env.contains(&("LLM_BASE_URL", "${LLM_BASE_URL:-}")),
        "{env:?}"
    );
    assert!(passed("OPENROUTER_BASE_URL"));
}
