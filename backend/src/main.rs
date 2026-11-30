mod api;
mod clock;
mod config;
mod contain;
mod datasources;
mod db;
#[cfg(test)]
mod deployment_tests;
mod error;
// Used by the scoring command now and by the weather record's station choice.
#[allow(dead_code)]
mod geo;
mod health_probe;
mod logging;
mod logic;
mod mcp;
mod models;
mod state;
#[cfg(test)]
mod test_support;
mod web;

use crate::config::Config;
use crate::datasources::OpenRouterClient;
use crate::db::{pool::create_pool, queries};
use crate::logic::data_sync::DataSyncService;
use crate::state::AppState;
use axum::routing::{get, patch, post, put};
use axum::Router;
use std::net::SocketAddr;
use std::path::PathBuf;
use tower_http::limit::RequestBodyLimitLayer;

// @spec DEPLOY-START-001, DEPLOY-START-003, DEPLOY-START-004, DEPLOY-HTTP-001, DEPLOY-LOG-002
// @spec DEPLOY-CONFIG-004, DEPLOY-CONFIG-011
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    #[cfg(feature = "dev-env")]
    {
        let _ = dotenvy::dotenv();
    }

    // The soil-estimate scoring command (maintainers only; not in the release build).
    #[cfg(feature = "scoring")]
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(at) = args.iter().position(|arg| arg == "score-estimate") {
            return logic::soil_estimate::scoring::run::run(&args[at + 1..]).await;
        }
    }

    // The container health check: probe our own /api/v1/health and exit.
    if std::env::args().any(|arg| arg == "--healthcheck") {
        let healthy = health_probe::probe(
            health_probe::local_addr(),
            std::time::Duration::from_secs(3),
        )
        .await;
        std::process::exit(if healthy { 0 } else { 1 });
    }

    // Initialize tracing before anything that may warn about configuration.
    let (filter, filter_warning) = logging::filter(std::env::var("RUST_LOG").ok().as_deref());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    if let Some(warning) = filter_warning {
        tracing::warn!("{warning}");
    }

    // Load config from environment
    let config = Config::from_env()?;
    tracing::info!("Configuration loaded");

    // Connect to app database and run migrations
    let pool = create_pool(
        config.database.connect_options(),
        config.database.max_connections,
    )
    .await?;

    // Create default profile if DB is empty
    ensure_default_profile(&pool, &config).await?;

    // The app's clock: the lawn's location's zone, or the host's default without one.
    // @spec DEPLOY-TZ-002, DEPLOY-TZ-003
    let clock = clock::Clock::of_lawn(queries::get_default_lawn_profile(&pool).await?.as_ref());
    tracing::info!("Clock: {}", clock.describe(chrono::Utc::now()));

    import_connections(&pool, &config).await?;
    log_integrations(&pool).await?;

    // Data sync: assembles the summary from the weather record; contacts nothing outside.
    let sync_service = DataSyncService::initialize(&config, pool.clone()).await;

    // Initialize OpenRouter client (optional, used for plant maintenance plans)
    // @spec PLANT-AI-001, DEPLOY-CONFIG-004
    let openrouter = OpenRouterClient::from_config(config.openrouter.as_ref());
    if let Some(c) = &openrouter {
        tracing::info!(model = %c.model(), enabled = c.enabled(), "OpenRouter client configured for plant plans and product profiles");
    }
    if openrouter.is_none() {
        tracing::info!("OpenRouter not configured — plant plans and product profiles unavailable");
    }

    // The weather record's fetch schedule. It makes no outside request until the lawn
    // has a location.
    // @spec SYNC-SCHED-001, SYNC-REFRESH-007
    let (schedule, weather_waker, weather_stopper) = logic::weather_sync::schedule::Schedule::new(
        pool.clone(),
        logic::weather_sync::fetcher::Clients::new(),
    );
    // The summary serves the forecast the schedule fetches and holds.
    // @spec SYNC-SCHED-020
    let sync_service = sync_service
        .with_forecast(schedule.forecast_slot())
        .with_waker(weather_waker.clone());
    let pool_for_setup = pool.clone();

    // Create app state
    let mcp_token = config.mcp.token.clone();
    let sensor_token = config.sensor_readings.token.clone();
    let state = AppState::new(pool, sync_service, openrouter, mcp_token.is_some(), clock)
        .waking(weather_waker)
        .posting_when(sensor_token.is_some())
        .fetching(logic::weather_sync::fetcher::Fetcher::new(
            pool_for_setup,
            logic::weather_sync::fetcher::Clients::new(),
        ));

    // Build router
    let app = Router::new()
        .route("/api/v1/health", get(api::health::health_check))
        .route("/api/v1/dashboard", get(api::dashboard::get_dashboard))
        .route(
            "/api/v1/profile",
            get(api::profile::get_profile).put(api::profile::update_profile),
        )
        .route("/api/v1/setup/places", get(api::setup::places))
        .route("/api/v1/sources/preview", get(api::sources::preview))
        .route("/api/v1/sources/stations", get(api::sources::stations_for))
        .route("/api/v1/setup/apply", post(api::setup::apply))
        .route("/api/v1/sources", get(api::sources::read::get_sources))
        .route(
            "/api/v1/sources/pins/{input}",
            put(api::sources::write::put_pin).delete(api::sources::write::delete_pin),
        )
        .route(
            "/api/v1/sources/forecast-provider",
            put(api::sources::write::put_forecast_provider),
        )
        .route(
            "/api/v1/sources/home-assistant",
            get(api::sources::home_assistant::get_connection)
                .put(api::sources::home_assistant::put_connection)
                .delete(api::sources::home_assistant::delete_connection),
        )
        .route(
            "/api/v1/sources/home-assistant/test",
            post(api::sources::home_assistant::test_connection),
        )
        .route(
            "/api/v1/sources/home-assistant/entities",
            get(api::sources::home_assistant::get_entities),
        )
        .route(
            "/api/v1/sources/sensors",
            get(api::sources::sensors::get_sensors).post(api::sources::sensors::post_sensor),
        )
        .route(
            "/api/v1/sources/sensors/check",
            post(api::sources::sensor_check::check_sensor),
        )
        .route(
            "/api/v1/sources/sensors/{id}",
            put(api::sources::sensors::put_sensor).delete(api::sources::sensors::delete_sensor),
        )
        .route(
            "/api/v1/applications",
            get(api::applications::list_applications).post(api::applications::create_application),
        )
        .route(
            "/api/v1/applications/{id}",
            put(api::applications::update_application)
                .delete(api::applications::delete_application),
        )
        .route(
            "/api/v1/applications/calendar",
            get(api::calendar::get_calendar),
        )
        .route(
            "/api/v1/environmental",
            get(api::environmental::get_environmental),
        )
        .route(
            "/api/v1/environmental/refresh",
            post(api::environmental::refresh_environmental),
        )
        .route(
            "/api/v1/recommendations",
            get(api::recommendations::list_recommendations),
        )
        .route(
            "/api/v1/recommendations/{id}",
            patch(api::recommendations::patch_recommendation),
        )
        .route("/api/v1/gdd", get(api::gdd::get_gdd))
        .route(
            "/api/v1/disease-risk",
            get(api::disease_risk::get_disease_risk),
        )
        .route("/api/v1/frac-classes", get(api::frac_classes::lookup))
        .route("/api/v1/historical", get(api::historical::get_historical))
        .route(
            "/api/v1/nitrogen-budget",
            get(api::nitrogen_budget::get_nitrogen_budget),
        )
        .route(
            "/api/v1/seasonal-plan",
            get(api::seasonal_plan::get_seasonal_plan),
        )
        .route(
            "/api/v1/timing-windows",
            get(api::timing::get_timing_windows),
        )
        .route(
            "/api/v1/plants",
            get(api::plants::list_plants).post(api::plants::create_plant),
        )
        .route(
            "/api/v1/plants/{id}",
            get(api::plants::get_plant)
                .put(api::plants::update_plant)
                .delete(api::plants::delete_plant),
        )
        .route(
            "/api/v1/plants/{id}/refresh-plan",
            post(api::plants::refresh_plant_plan),
        )
        .route(
            "/api/v1/products",
            get(api::products::list_products).post(api::products::create_product),
        )
        .route(
            "/api/v1/products/{id}",
            get(api::products::get_product)
                .put(api::products::update_product)
                .delete(api::products::delete_product),
        )
        .route(
            "/api/v1/products/{id}/refresh-profile",
            post(api::products::refresh_product_profile),
        )
        .route(
            "/api/v1/products/{id}/link-applications",
            post(api::products::link_applications),
        )
        .route(
            "/api/v1/inventory/suggestions",
            get(api::products::logged_product_suggestions),
        )
        .route(
            "/api/v1/inventory/shopping-list",
            get(api::inventory::get_shopping_list),
        )
        .route(
            "/api/v1/soil-temp-forecast",
            get(api::soil_temp_prediction::get_soil_temp_forecast),
        )
        .route(
            "/api/v1/soil-tests/recommendations",
            get(api::soil_tests::get_soil_test_recommendations),
        )
        .route(
            "/api/v1/soil-tests",
            get(api::soil_tests::list_soil_tests).post(api::soil_tests::create_soil_test),
        )
        .route("/api/v1/today", get(api::today::get_today))
        .route(
            "/api/v1/soil-tests/{id}",
            put(api::soil_tests::update_soil_test).delete(api::soil_tests::delete_soil_test),
        );
    // Readings posted by the owner's hubs: mounted only with SENSOR_TOKEN.
    // @spec WX-SRC-POST-002, DEPLOY-LOG-002
    let app = api::sensor_readings::mount(app, sensor_token.as_deref());
    // @spec UI-SRV-003
    let app = app.layer(RequestBodyLimitLayer::new(1024 * 1024)); // 1 MB request body limit
    if sensor_token.is_some() {
        tracing::info!(
            "Posted sensor readings accepted at /api/v1/sensor-readings (bearer token required)"
        );
    } else {
        tracing::info!("SENSOR_TOKEN not set — /api/v1/sensor-readings not mounted");
    }
    // Every /api/v1 error is JSON with a plain message, including unknown paths and
    // requests rejected before a handler runs.
    let app = api::json_errors::with_json_errors(app)
        .layer(web::cors_layer(
            config.server.cors_allowed_origin.as_deref(),
            config.server.port,
        ))
        .with_state(state.clone());

    // MCP server for LLM clients: server-to-server, so merged after the CORS layer.
    // @spec MCP-CFG-001, MCP-CFG-003, MCP-CFG-005
    let app = match mcp_token {
        Some(token) => {
            tracing::info!("MCP server mounted at /mcp (bearer token required)");
            app.merge(mcp::router(state, &token))
        }
        None => {
            tracing::info!("MCP_TOKEN not set — /mcp not mounted");
            app
        }
    };

    // Serve the React SPA, with client routes falling back to index.html.
    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "./static".to_string());
    let app = web::with_frontend(app, &PathBuf::from(&static_dir));
    // Around everything: fixed headers, fault containment, allowed hosts, same-origin writes.
    // @spec DEPLOY-GUARD-001, DEPLOY-GUARD-004
    let app = web::guard::guarded(
        app,
        web::guard::Policy {
            hosts: config.server.allowed_hosts.clone(),
            cors_origin: config.server.cors_allowed_origin.clone(),
            port: config.server.port,
        },
    );

    // Start server
    let addr = SocketAddr::new(
        config.server.host.parse().unwrap_or([0, 0, 0, 0].into()),
        config.server.port,
    );
    tracing::info!("Starting server on {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    // The schedule starts once the listener is bound.
    let weather_schedule = tokio::spawn(schedule.run());
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    tracing::info!("Server stopped");

    // @spec SYNC-SCHED-010
    weather_stopper.stop();
    if tokio::time::timeout(SCHEDULE_STOP_WAIT, weather_schedule)
        .await
        .is_err()
    {
        tracing::warn!("Weather schedule was still fetching at shutdown");
    }

    Ok(())
}

/// On a start that finds no connection ever stored for a service, stores the one the
/// environment gives. The app then uses only the stored one.
// @spec SETUP-CRED-002
async fn import_connections(pool: &sqlx::PgPool, config: &Config) -> anyhow::Result<()> {
    let ha = &config.homeassistant;
    let home_assistant =
        (!ha.url.trim().is_empty()).then_some((ha.url.as_str(), ha.token.as_str()));
    let key = config
        .openweathermap
        .as_ref()
        .map(|owm| owm.api_key.as_str());
    let imported = db::setup_queries::import_once(pool, home_assistant, key).await?;
    for service in imported {
        tracing::info!(
            ?service,
            "Connection imported from the environment; it is now managed in the app"
        );
    }
    // @spec SETUP-MAP-011
    use db::setup_queries::Mapped;
    let entities = [
        (
            "Patio temperature",
            ha.temperature_entity.as_str(),
            Mapped::AirTemp,
        ),
        (
            "Patio humidity",
            ha.humidity_entity.as_str(),
            Mapped::Humidity,
        ),
    ];
    for sensor in db::setup_queries::map_first_sensors(pool, &entities).await? {
        tracing::info!(
            sensor,
            "Sensor mapped from the environment; it is now managed in the app"
        );
    }
    Ok(())
}

/// The integrations this start runs with: whether a Home Assistant connection is stored
/// (never its token) and the forecast provider chosen.
// @spec DEPLOY-LOG-002
async fn log_integrations(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    use db::setup_queries::{credential, forecast_provider, Service};
    let home_assistant = credential(pool, Service::HomeAssistant).await?.is_some();
    let forecast = forecast_provider(pool).await?;
    tracing::info!(home_assistant, ?forecast, "Integrations configured");
    Ok(())
}

/// How long shutdown waits for a weather fetch in progress before leaving it.
const SCHEDULE_STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// SIGTERM (`docker stop`) or Ctrl-C: stop accepting connections and let in-flight
/// requests finish before exiting.
// @spec DEPLOY-START-006
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(e) => {
                tracing::warn!("Could not listen for SIGTERM: {e}");
                std::future::pending::<()>().await
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Shutdown signal received; finishing in-flight requests");
}

/// Create a default lawn profile from config if no profile exists in the DB.
// @spec APP-PROF-005, DEPLOY-CONFIG-009
async fn ensure_default_profile(pool: &sqlx::PgPool, config: &Config) -> anyhow::Result<()> {
    if let Some(profile) = queries::get_default_lawn_profile(pool).await? {
        return seed_missing_location(pool, config, profile).await;
    }

    tracing::info!("No lawn profile found, creating default from config");

    let (profile, warnings) = config.lawn.seed_profile();
    for warning in warnings {
        tracing::warn!("{warning}");
    }

    queries::create_lawn_profile(pool, &profile).await?;
    tracing::info!("Default lawn profile created: {}", config.lawn.name);

    Ok(())
}

/// Gives a profile that has no location the one the environment describes, so an
/// installation that predates the location comes up located. A profile that has one is
/// left alone.
// @spec APP-PROF-015, APP-PROF-016
async fn seed_missing_location(
    pool: &sqlx::PgPool,
    config: &Config,
    mut profile: models::LawnProfile,
) -> anyhow::Result<()> {
    if profile.location.is_some() {
        return Ok(());
    }
    let (location, warnings) = config.lawn.seed_location();
    for warning in warnings {
        tracing::warn!("{warning}");
    }
    if let Some(location) = location {
        tracing::info!(timezone = %location.timezone, "Lawn location set from the environment");
        profile.location = Some(location);
        queries::update_lawn_profile(pool, &profile).await?;
    }
    Ok(())
}
