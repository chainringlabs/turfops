use crate::config::OpenRouterConfig;
use crate::datasources::body::{read_capped, same_origin_redirects};
use crate::error::{Result, Source, TurfOpsError};
use crate::models::plant::{PlantMaintenancePlan, PlantType};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::json;
use std::time::Duration;

const APP_URL: &str = "https://github.com/chainringlabs/turfops";
const APP_TITLE: &str = "TurfOps";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The most of any reply that is read, success or failure (PLANT-AI-012).
const RESPONSE_CAP: usize = 1024 * 1024;
/// The most of a reply or of model content that reaches the log (PLANT-AI-013).
const LOGGED_CHARS: usize = 2000;
/// Redirects followed in a row, within the origin asked (PLANT-AI-011).
const REDIRECTS: usize = 5;

#[cfg(test)]
mod build_tests;
#[cfg(test)]
mod client_tests;
mod plant;
mod product;
#[cfg(test)]
mod prompt_spec_tests;
#[cfg(test)]
pub(crate) mod stub;
use plant::{plan_json_schema, SYSTEM_PROMPT};
pub use product::ProductProfileRequest;

pub struct OpenRouterClient {
    client: reqwest::Client,
    config: OpenRouterConfig,
}

#[derive(Debug, Serialize)]
pub struct PlantPlanRequest<'a> {
    pub input: &'a str,
    pub usda_zone: &'a str,
    pub plant_type: PlantType,
    pub location: Option<&'a str>,
}

impl OpenRouterClient {
    // @spec PLANT-AI-004, PLANT-AI-011
    pub fn new(config: OpenRouterConfig) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(same_origin_redirects(REDIRECTS))
            .build()
            .expect("failed to build OpenRouter HTTP client");
        Self { client, config }
    }

    /// The shared client, whenever a key is configured. A turned-off client is still built:
    /// it answers every request with the "turned off" 503 instead of calling out.
    // @spec PLANT-AI-001
    pub fn from_config(config: Option<&OpenRouterConfig>) -> Option<Self> {
        config.map(|c| Self::new(c.clone()))
    }

    /// Whether `LLM_ENABLED` lets this client call out.
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn model(&self) -> &str {
        &self.config.model
    }

    // @spec PLANT-PROMPT-001, PLANT-PROMPT-009
    /// Generate a structured plant maintenance plan via an LLM.
    /// The response is validated against a JSON schema by OpenRouter.
    pub async fn generate_plant_plan(
        &self,
        req: PlantPlanRequest<'_>,
    ) -> Result<PlantMaintenancePlan> {
        let user_prompt = format!(
            "Identify the plant and produce a year-round maintenance plan.\n\
             Input: {}\n\
             USDA hardiness zone: {}\n\
             Plant type (user-reported): {}\n\
             Location on property: {}\n",
            req.input,
            req.usda_zone,
            req.plant_type,
            req.location.unwrap_or("unspecified"),
        );

        self.complete_json(
            SYSTEM_PROMPT,
            user_prompt,
            "plant_maintenance_plan",
            plan_json_schema(),
            0.2,
        )
        .await
    }

    // @spec PLANT-AI-002, PLANT-AI-003, PLANT-AI-005, PLANT-AI-012
    /// One strict-JSON-schema chat completion: the system prompt is cached, the reply is
    /// validated by OpenRouter against `schema`, then deserialized into `T`.
    pub(super) async fn complete_json<T: DeserializeOwned>(
        &self,
        system_prompt: &str,
        user_prompt: String,
        schema_name: &str,
        schema: serde_json::Value,
        temperature: f64,
    ) -> Result<T> {
        // @spec PLANT-AI-008
        if !self.config.enabled {
            return Err(TurfOpsError::disabled(Source::PlanAssistant));
        }

        let body = json!({
            "model": self.config.model,
            "messages": [
                {
                    "role": "system",
                    "content": [
                        {
                            "type": "text",
                            "text": system_prompt,
                            "cache_control": { "type": "ephemeral" }
                        }
                    ]
                },
                {
                    "role": "user",
                    "content": user_prompt,
                }
            ],
            "response_format": {
                "type": "json_schema",
                "json_schema": {
                    "name": schema_name,
                    "strict": true,
                    "schema": schema,
                }
            },
            "temperature": temperature,
        });

        let url = format!("{}/chat/completions", self.config.base_url);
        let response = self
            .client
            .post(&url)
            .bearer_auth(&self.config.api_key)
            .header("HTTP-Referer", APP_URL)
            .header("X-Title", APP_TITLE)
            .json(&body)
            .send()
            .await
            .map_err(|e| TurfOpsError::unavailable(Source::PlanAssistant, e.without_url()))?;

        // @spec PLANT-AI-007
        let failed = |detail: String| TurfOpsError::unavailable(Source::PlanAssistant, detail);
        let status = response.status();
        let body = read_capped(response, RESPONSE_CAP)
            .await
            .map_err(|unread| failed(format!("OpenRouter answered {status}, but {unread}")))?;
        if !status.is_success() {
            return Err(failed(format!(
                "OpenRouter returned {status}: {}",
                self.excerpt(&String::from_utf8_lossy(&body))
            )));
        }

        let raw: serde_json::Value = serde_json::from_slice(&body).map_err(|e| {
            failed(format!(
                "OpenRouter answered {status} with a body that is not JSON ({}): {}",
                without_the_text(&e),
                self.excerpt(&String::from_utf8_lossy(&body))
            ))
        })?;

        let content = raw
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                failed(format!(
                    "OpenRouter answered {status} without content: {}",
                    self.excerpt(&raw.to_string())
                ))
            })?;

        serde_json::from_str::<T>(content).map_err(|e| {
            failed(format!(
                "OpenRouter answered {status}, but its {schema_name} content does not fit the \
                 schema ({}): {}",
                without_the_text(&e),
                self.excerpt(content)
            ))
        })
    }

    /// Upstream text as it may be logged: the key replaced, as written and as escaped
    /// inside a JSON string, then cut to its first `LOGGED_CHARS` characters, so no piece
    /// of the key survives the cut.
    // @spec PLANT-AI-013
    fn excerpt(&self, text: &str) -> String {
        let key = self.config.api_key.as_str();
        let mut redacted = text.to_string();
        if !key.is_empty() {
            // The escaped form is the longer one, so it goes first.
            let quoted = serde_json::to_string(key).unwrap_or_default();
            let escaped = quoted
                .strip_prefix('"')
                .and_then(|q| q.strip_suffix('"'))
                .unwrap_or(key);
            if escaped != key {
                redacted = redacted.replace(escaped, "[key]");
            }
            redacted = redacted.replace(key, "[key]");
        }
        redacted.chars().take(LOGGED_CHARS).collect()
    }
}

/// A JSON error's kind and position. Its message can quote the text it was reading
/// (`invalid type: string "…"`), which would carry the reply past `excerpt`.
fn without_the_text(error: &serde_json::Error) -> String {
    format!(
        "{:?} error at line {} column {}",
        error.classify(),
        error.line(),
        error.column()
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(super) fn sample_config() -> OpenRouterConfig {
        OpenRouterConfig {
            api_key: "test_key".to_string(),
            model: "anthropic/claude-haiku-4.5".to_string(),
            enabled: true,
            base_url: "http://localhost:9999/v1".to_string(),
        }
    }

    #[test]
    fn client_creation() {
        let client = OpenRouterClient::new(sample_config());
        assert_eq!(client.model(), "anthropic/claude-haiku-4.5");
    }

    #[test]
    fn disabled_client_errors() {
        let mut cfg = sample_config();
        cfg.enabled = false;
        let client = OpenRouterClient::new(cfg);
        let req = PlantPlanRequest {
            input: "hydrangea",
            usda_zone: "7a",
            plant_type: PlantType::Shrub,
            location: None,
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = rt.block_on(client.generate_plant_plan(req));
        assert!(matches!(result, Err(TurfOpsError::Unavailable { .. })));
    }

    // @spec PLANT-AI-007, INV-API-012
    #[tokio::test]
    async fn a_failed_completion_keeps_the_upstream_body_out_of_the_owner_message() {
        let mut cfg = sample_config();
        cfg.base_url = crate::test_support::stub_http(
            500,
            r#"{"error":{"message":"secret upstream detail"}}"#,
        )
        .await;
        let client = OpenRouterClient::new(cfg);
        let err = client
            .generate_plant_plan(PlantPlanRequest {
                input: "hydrangea",
                usda_zone: "7a",
                plant_type: PlantType::Shrub,
                location: None,
            })
            .await
            .unwrap_err();
        let msg = err.owner_message();
        assert!(!msg.contains("secret upstream detail"), "{msg}");
        assert!(!msg.contains("500"), "no status code: {msg}");
        assert!(msg.contains("plan assistant"), "{msg}");
    }

    #[test]
    fn schema_has_required_fields() {
        let schema = plan_json_schema();
        let required = schema["required"].as_array().unwrap();
        let names: Vec<&str> = required.iter().filter_map(|v| v.as_str()).collect();
        assert!(names.contains(&"tasks"));
        assert!(names.contains(&"identification_confidence"));
    }
}
