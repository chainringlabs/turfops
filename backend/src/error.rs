use crate::datasources::grid::Grid as DailyGrid;
use crate::models::weather_record::Network;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum TurfOpsError {
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON parsing error: {0}")]
    Json(#[from] serde_json::Error),

    /// A data source cannot answer. The owner sees a fixed sentence for the source and
    /// the reason; any detail goes to the log only.
    #[error("{origin:?} unavailable: {outage:?}")]
    Unavailable { origin: Source, outage: Outage },

    #[error("Invalid data: {0}")]
    InvalidData(String),

    #[error("Not found: {0}")]
    NotFound(String),

    /// The server's own data is inconsistent; the detail is logged, the owner sees the
    /// generic server-error sentence.
    #[error("Internal inconsistency: {0}")]
    Internal(String),

    /// The request clashes with what is already stored; the message says what and is shown
    /// to the owner as written.
    #[error("Conflict: {0}")]
    Conflict(String),
}

/// What a unique-index violation means to the user. The only unique indexes writable
/// through the API are the application-log duplicate guards.
const DUPLICATE_MESSAGE: &str =
    "An identical entry (same type, product and date) is already logged. \
     Edit the existing entry, or change the product name if this was a different product.";

pub type Result<T> = std::result::Result<T, TurfOpsError>;

/// The status and owner message for a unique-index violation on `constraint`.
// @spec DEPLOY-HTTP-011, DEPLOY-HTTP-006
pub(crate) fn unique_violation(constraint: Option<&str>) -> (StatusCode, &'static str) {
    let message = if is_application_duplicate(constraint) {
        DUPLICATE_MESSAGE
    } else {
        CONFLICT_MESSAGE
    };
    (StatusCode::CONFLICT, message)
}

/// Any other unique index: the record clashes with one already stored.
const CONFLICT_MESSAGE: &str =
    "That conflicts with a record that already exists. Change it, or edit the existing one.";

/// Whether a unique violation on `constraint` is an application-log duplicate.
// @spec APP-DUP-003
pub(crate) fn is_application_duplicate(constraint: Option<&str>) -> bool {
    matches!(
        constraint,
        Some("applications_unique_turf" | "applications_unique_plant")
    )
}

/// The sentence the owner sees when `source` cannot answer: what is unavailable, what it
/// affects and what to do.
fn outage_message(source: Source, outage: &Outage) -> String {
    use Outage::*;
    use Source::*;
    // @spec DEPLOY-HTTP-013
    if let HistoryLoading { held, wanted } = outage {
        return format!(
            "Weather history is still loading ({held} of {wanted} years), so typical dates \
             aren't available yet. Current conditions and the forecast already are."
        );
    }
    match (source, outage) {
        // @spec DEPLOY-HTTP-012
        (_, LocationNotSet) => {
            "TurfOps doesn't know where your lawn is yet, so weather, timing and disease \
             information are unavailable. Set the location in Setup."
        }
        // @spec WX-SRC-HA-022
        (OwnerSensors, Busy) => {
            "Home Assistant is busy with another request. Try again in a moment."
        }
        (OwnerSensors, _) => "Home Assistant did not answer at that address.",
        (WeatherRecord, _) => {
            "The stored weather can't be read right now, so weather, timing and disease \
             information are unavailable. Try again in a few minutes."
        }
        // @spec WX-SRC-ERR-001
        (Forecast, NotConfigured | Disabled) => {
            "The weather forecast isn't set up, so forecast-based advice is unavailable. \
             Choose a forecast provider, and its key if it needs one, on the Sources page."
        }
        (Forecast, _) => {
            "The weather forecast is unavailable right now, so forecast-based advice is \
             limited. Try again later."
        }
        (PlanAssistant, NotConfigured) => {
            "The plan assistant isn't configured, so care plans and product profiles can't \
             be generated. Set OPENROUTER_API_KEY and restart TurfOps."
        }
        (PlanAssistant, Disabled) => {
            "The plan assistant is turned off. Set OPENROUTER_ENABLED=true to generate care \
             plans and product profiles."
        }
        (PlanAssistant, _) => {
            "The plan assistant couldn't answer just now. Try again in a few minutes."
        }
        (ProductAssistant, NotConfigured) => {
            "The product assistant isn't configured. Pick a category to save the product by \
             hand, or set OPENROUTER_API_KEY and restart TurfOps."
        }
        (ProductAssistant, Disabled) => {
            "The product assistant is turned off. Pick a category to save the product by \
             hand, or set OPENROUTER_ENABLED=true."
        }
        // @spec INV-LLM-012
        (ProfileRefresh, NotConfigured) => {
            "The product assistant isn't configured, so the product's profile can't be \
             refreshed. Set OPENROUTER_API_KEY and restart TurfOps."
        }
        (ProfileRefresh, Disabled) => {
            "The product assistant is turned off, so the product's profile can't be \
             refreshed. Set OPENROUTER_ENABLED=true to use it."
        }
        (ProfileRefresh, _) => {
            "The product assistant couldn't answer just now, so the product's profile \
             wasn't refreshed. Try again in a few minutes."
        }
        (ProductAssistant, _) => {
            "The assistant couldn't identify this product just now. Pick a category to save \
             it by hand, or try again in a few minutes."
        }
        // @spec WX-SRC-ERR-001
        (SoilStation(Network::Uscrn), _) => {
            "NOAA's USCRN weather station network can't be reached right now, so station \
             soil temperature, soil moisture, air and humidity readings aren't updating. \
             The readings TurfOps already holds are still used; newer ones arrive when it \
             answers."
        }
        (SoilStation(Network::Scan), _) => {
            "USDA's SCAN weather station network can't be reached right now, so station \
             soil temperature, soil moisture, air and humidity readings aren't updating. \
             The readings TurfOps already holds are still used; newer ones arrive when it \
             answers."
        }
        (Grid(DailyGrid::Prism), _) => {
            "The PRISM daily grid can't be reached right now, so daily temperature and rain \
             for recent days aren't updating, and growing degree days and freeze dates wait \
             on them. The days TurfOps already holds are still used; newer ones arrive when \
             it answers."
        }
        (Grid(DailyGrid::Nrcc), _) => {
            "The NRCC daily grid can't be reached right now, so the days PRISM has not \
             published yet aren't filled, and growing degree days and freeze dates for them \
             wait. The days TurfOps already holds are still used; newer ones arrive when it \
             answers."
        }
        (HourlyAnalysis, _) => {
            "Open-Meteo's hourly weather analysis can't be reached right now, so hourly air, \
             humidity and rain where no sensor or station reports them aren't updating, and \
             the disease models' approximate days wait on them. The hours TurfOps already \
             holds are still used; newer ones arrive when it answers."
        }
        // @spec WX-SRC-ERR-001, SETUP-FAIL-001
        (PlaceSearch, _) => "Place search is unavailable; enter coordinates instead.",
        (SoilOutlook, _) => {
            "Not enough recent soil data to project soil temperature. Try again once a few \
             more days have been recorded."
        }
    }
    .to_string()
}

/// A data source as the owner knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The weather forecast, from whichever provider is in use.
    Forecast,
    /// OpenRouter, which writes plant care plans and product profiles.
    PlanAssistant,
    /// OpenRouter answering for a shelf product being added (product profiles).
    ProductAssistant,
    /// OpenRouter regenerating a shelf product's profile.
    ProfileRefresh,
    /// The 10 cm soil-temperature outlook.
    SoilOutlook,
    /// The stored weather for the lawn, as a whole.
    WeatherRecord,
    /// The owner's Home Assistant, asked on behalf of a page.
    OwnerSensors,
    /// A measured station network (USCRN, SCAN).
    SoilStation(Network),
    /// One of the daily air-temperature and rain grids (PRISM, NRCC).
    Grid(DailyGrid),
    /// Open-Meteo's hourly analysis of past air temperature, humidity and rain.
    HourlyAnalysis,
    /// Open-Meteo's place search, used in setup.
    PlaceSearch,
}

/// Why a source cannot answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outage {
    NotConfigured,
    Disabled,
    /// It failed; the detail is for the log only.
    Down(String),
    /// It answered, but there is too little data to work with.
    NotEnoughData,
    /// It is answering another request and this one has waited long enough.
    Busy,
    /// The lawn has no location, so there is no weather to speak of.
    LocationNotSet,
    /// The first-run download of past years has not finished.
    HistoryLoading {
        held: u32,
        wanted: u32,
    },
}

impl TurfOpsError {
    /// The message the owner sees for this error (the `error` field of the response):
    /// a request problem as written, a data-source sentence naming the source, the
    /// duplicate-entry explanation, or the generic server-error sentence.
    pub fn owner_message(&self) -> String {
        match self {
            TurfOpsError::NotFound(msg)
            | TurfOpsError::InvalidData(msg)
            | TurfOpsError::Conflict(msg) => msg.clone(),
            TurfOpsError::Unavailable { origin, outage } => outage_message(*origin, outage),
            TurfOpsError::Database(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                unique_violation(db.constraint()).1.to_string()
            }
            _ => SERVER_ERROR_MESSAGE.to_string(),
        }
    }

    /// `source` failed; `detail` goes to the log, never to the owner.
    pub fn unavailable(source: Source, detail: impl std::fmt::Display) -> Self {
        TurfOpsError::Unavailable {
            origin: source,
            outage: Outage::Down(detail.to_string()),
        }
    }

    /// `source` is not set up.
    pub fn not_configured(source: Source) -> Self {
        TurfOpsError::Unavailable {
            origin: source,
            outage: Outage::NotConfigured,
        }
    }

    /// `source` is set up but switched off.
    pub fn disabled(source: Source) -> Self {
        TurfOpsError::Unavailable {
            origin: source,
            outage: Outage::Disabled,
        }
    }

    /// The same outage, worded for a shelf product (OpenRouter answering for products).
    pub fn for_products(self) -> Self {
        match self {
            TurfOpsError::Unavailable {
                origin: Source::PlanAssistant,
                outage,
            } => TurfOpsError::Unavailable {
                origin: Source::ProductAssistant,
                outage,
            },
            other => other,
        }
    }

    /// The same outage, worded for refreshing a product's profile.
    // @spec INV-LLM-012
    pub fn for_refresh(self) -> Self {
        match self {
            TurfOpsError::Unavailable {
                origin: Source::PlanAssistant | Source::ProductAssistant,
                outage,
            } => TurfOpsError::Unavailable {
                origin: Source::ProfileRefresh,
                outage,
            },
            other => other,
        }
    }

    /// The lawn has no location.
    pub fn location_not_set() -> Self {
        TurfOpsError::Unavailable {
            origin: Source::WeatherRecord,
            outage: Outage::LocationNotSet,
        }
    }

    /// Past years are still being downloaded: `held` of `wanted` are in.
    pub fn history_loading(held: u32, wanted: u32) -> Self {
        TurfOpsError::Unavailable {
            origin: Source::WeatherRecord,
            outage: Outage::HistoryLoading { held, wanted },
        }
    }

    /// `source` has too little data to answer.
    pub fn not_enough_data(source: Source) -> Self {
        TurfOpsError::Unavailable {
            origin: source,
            outage: Outage::NotEnoughData,
        }
    }
}

/// What the owner sees for any server-side failure; the details are logged.
pub const SERVER_ERROR_MESSAGE: &str =
    "Something went wrong on the server. Try again; the details are in the server log.";

// @spec DEPLOY-HTTP-008, DEPLOY-HTTP-009, UI-ERR-003, UI-ERR-001, DEPLOY-HTTP-005, DEPLOY-HTTP-006
impl IntoResponse for TurfOpsError {
    fn into_response(self) -> Response {
        let status = match &self {
            TurfOpsError::NotFound(_) => StatusCode::NOT_FOUND,
            TurfOpsError::InvalidData(_) => StatusCode::BAD_REQUEST,
            TurfOpsError::Unavailable { outage, .. } => {
                if let Outage::Down(detail) = outage {
                    tracing::warn!(error = %detail, "{}", self);
                }
                StatusCode::SERVICE_UNAVAILABLE
            }
            TurfOpsError::Database(sqlx::Error::Database(db)) if db.is_unique_violation() => {
                unique_violation(db.constraint()).0
            }
            TurfOpsError::Conflict(_) => StatusCode::CONFLICT,
            // @spec UI-ERR-002, DEPLOY-HTTP-007
            other => {
                tracing::error!("Internal error: {}", other);
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let mut body = serde_json::json!({ "error": self.owner_message() });
        // @spec DEPLOY-HTTP-012
        // The web UI shows its setup notice, not an error, for a lawn with no location.
        if matches!(
            self,
            TurfOpsError::Unavailable {
                outage: Outage::LocationNotSet,
                ..
            }
        ) {
            body["reason"] = "location_not_set".into();
        }
        (status, axum::Json(body)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn body_of(err: TurfOpsError) -> (StatusCode, String) {
        let response = err.into_response();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        (status, json["error"].as_str().unwrap().to_string())
    }

    // @spec DEPLOY-HTTP-012
    #[tokio::test]
    async fn no_location_is_a_503_whose_reason_says_so() {
        let response = TurfOpsError::location_not_set().into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            json["error"],
            "TurfOps doesn't know where your lawn is yet, so weather, timing and disease \
             information are unavailable. Set the location in Setup."
        );
        assert_eq!(json["reason"], "location_not_set");
        let other = TurfOpsError::history_loading(3, 15).into_response();
        let bytes = axum::body::to_bytes(other.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(json.get("reason").is_none());
    }

    // @spec DEPLOY-HTTP-009, UI-ERR-003, PLANT-AI-007
    #[tokio::test]
    async fn an_outage_names_the_source_and_keeps_the_detail_in_the_log() {
        let (status, msg) = body_of(TurfOpsError::unavailable(
            Source::PlanAssistant,
            "OpenRouter returned 500: {\"secret\":\"upstream body\"}",
        ))
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(msg.contains("plan assistant"), "{msg}");
        assert!(
            !msg.contains("secret") && !msg.contains("OpenRouter returned"),
            "{msg}"
        );
    }

    // @spec DEPLOY-HTTP-009, UI-ERR-007
    #[tokio::test]
    async fn an_unconfigured_source_says_what_is_missing_and_what_it_affects() {
        let (status, msg) = body_of(TurfOpsError::not_configured(Source::PlanAssistant)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(msg.contains("plan assistant isn't configured"), "{msg}");
        assert!(
            msg.contains("care plans"),
            "names the affected features: {msg}"
        );
    }

    // @spec WX-SRC-ERR-001
    #[test]
    fn a_weather_outage_names_its_source_and_what_waits_on_it() {
        use crate::datasources::grid::Grid;
        use crate::models::weather_record::Network;
        let said = |source| TurfOpsError::unavailable(source, "detail").owner_message();
        for (source, names, waits) in [
            (
                Source::SoilStation(Network::Uscrn),
                "USCRN",
                "soil temperature",
            ),
            (
                Source::SoilStation(Network::Scan),
                "SCAN",
                "soil temperature",
            ),
            (Source::Grid(Grid::Prism), "PRISM", "growing degree days"),
            (Source::Grid(Grid::Nrcc), "NRCC", "growing degree days"),
            (Source::HourlyAnalysis, "Open-Meteo", "disease"),
        ] {
            let msg = said(source);
            assert!(msg.contains(names), "{msg}");
            assert!(msg.contains(waits), "{msg}");
            assert!(msg.contains("already holds"), "{msg}");
            assert!(!msg.contains("detail"), "{msg}");
        }
    }

    // @spec WX-SRC-ERR-001
    #[test]
    fn a_forecast_not_set_up_points_to_the_sources_page_not_a_setting() {
        for err in [
            TurfOpsError::not_configured(Source::Forecast),
            TurfOpsError::disabled(Source::Forecast),
        ] {
            let msg = err.owner_message();
            assert!(msg.contains("Sources page"), "{msg}");
            assert!(
                !msg.contains("OWM_API_KEY") && !msg.contains("restart"),
                "{msg}"
            );
        }
    }

    // @spec PLANT-AI-008
    #[tokio::test]
    async fn a_disabled_assistant_says_how_to_turn_it_on() {
        let (_, msg) = body_of(TurfOpsError::disabled(Source::PlanAssistant)).await;
        assert!(msg.contains("OPENROUTER_ENABLED=true"), "{msg}");
    }

    // @spec WX-OUTLOOK-API-003
    #[tokio::test]
    async fn too_little_data_for_the_outlook_is_a_plain_503() {
        let (status, msg) = body_of(TurfOpsError::not_enough_data(Source::SoilOutlook)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(msg.starts_with("Not enough recent soil data"), "{msg}");
    }

    // @spec INV-API-012
    #[tokio::test]
    async fn a_failed_product_lookup_says_what_to_do_next() {
        let err = TurfOpsError::unavailable(Source::PlanAssistant, "raw model output: {…}");
        let (status, msg) = body_of(err.for_products()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(msg.contains("couldn't identify this product"), "{msg}");
        assert!(msg.contains("Pick a category"), "{msg}");
        assert!(!msg.contains("raw model output"));
    }

    // @spec DEPLOY-HTTP-011
    #[test]
    fn another_unique_index_is_a_generic_conflict() {
        let (status, msg) = unique_violation(Some("products_lower_name_idx"));
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(!msg.contains("same type, product and date"), "{msg}");
        assert!(msg.contains("already exists"), "{msg}");
        assert_eq!(
            unique_violation(Some("applications_unique_turf")).1,
            DUPLICATE_MESSAGE
        );
    }

    // @spec APP-DUP-003
    #[test]
    fn only_the_application_indexes_are_application_duplicates() {
        assert!(is_application_duplicate(Some("applications_unique_turf")));
        assert!(is_application_duplicate(Some("applications_unique_plant")));
        assert!(!is_application_duplicate(Some("products_name_key")));
        assert!(!is_application_duplicate(None));
    }

    // @spec INV-API-013
    #[tokio::test]
    async fn a_conflict_is_a_409_with_its_own_message() {
        let (status, msg) = body_of(TurfOpsError::Conflict("Already on the shelf.".into())).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(msg, "Already on the shelf.");
    }

    // @spec DEPLOY-HTTP-008
    #[tokio::test]
    async fn a_server_error_says_to_try_again_without_internals() {
        let (status, msg) = body_of(TurfOpsError::Config("DATABASE_PASSWORD=hunter2".into())).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(msg.contains("Try again"), "{msg}");
        assert!(msg.contains("server log"), "{msg}");
        assert!(!msg.contains("hunter2"));
    }
}

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod error_body_tests;
#[cfg(test)]
mod log_level_tests;
