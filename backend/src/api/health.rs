use crate::logic::data_sync::SourceStatusView;
use crate::logic::weather_sync::forecast::ForecastStatus;
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use serde::Serialize;
use std::time::Duration;

#[derive(Serialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub database: bool,
    /// One entry per source in use; empty while the database does not answer.
    pub sources: Vec<SourceStatusView>,
    /// The forecast's status; empty while the database does not answer.
    pub forecast: Option<ForecastStatus>,
    /// The fetch schedule's own state.
    pub schedule: crate::logic::weather_sync::schedule::ScheduleState,
    /// `enabled` when `/mcp` is mounted (MCP_TOKEN set), else `disabled`.
    pub mcp: &'static str,
}

// @spec SYNC-CONN-003, SYNC-CONN-004, SYNC-CONN-008, MCP-CFG-006, DEPLOY-HEALTH-001, DEPLOY-HEALTH-002, DEPLOY-HEALTH-003
pub async fn health_check(State(state): State<AppState>) -> Json<HealthResponse> {
    let db_ok = tokio::time::timeout(
        Duration::from_secs(2),
        sqlx::query("SELECT 1").fetch_one(&state.pool),
    )
    .await
    .map(|r| r.is_ok())
    .unwrap_or(false);

    let service = state.sync_service.read().await;
    // Both are read from the database; without one there is nothing to report.
    let (sources, forecast) = if db_ok {
        (
            service.sources().await.unwrap_or_default(),
            service.forecast_status().await.ok(),
        )
    } else {
        (Vec::new(), None)
    };

    let schedule = state
        .weather_waker
        .as_ref()
        .map(|waker| waker.schedule_state())
        .unwrap_or_default();
    // @spec DEPLOY-HEALTH-002
    let healthy = db_ok && !schedule.latest_faulted;

    Json(HealthResponse {
        status: if healthy { "ok" } else { "degraded" }.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        database: db_ok,
        sources,
        forecast,
        schedule,
        mcp: if state.mcp_enabled {
            "enabled"
        } else {
            "disabled"
        },
    })
}

#[cfg(all(test, feature = "db-tests"))]
mod db_tests;
#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod tests;
