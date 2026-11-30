//! Home Assistant requests made for a page run one at a time (WX-SRC-HA-022).

use crate::error::{Outage, Result, Source, TurfOpsError};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How long a page's request waits for its turn before it is told to try again.
pub const WAIT: Duration = Duration::from_secs(10);

/// The turn every page-made Home Assistant request takes. The scheduled read takes none.
#[derive(Clone)]
pub struct PageTurn {
    turn: Arc<Semaphore>,
    wait: Duration,
}

impl Default for PageTurn {
    fn default() -> Self {
        Self {
            turn: Arc::new(Semaphore::new(1)),
            wait: WAIT,
        }
    }
}

/// Held for as long as the request runs.
pub struct Held(#[allow(dead_code)] OwnedSemaphorePermit);

impl PageTurn {
    /// A turn whose wait is `wait`, where a test cannot spend `WAIT`.
    #[cfg(test)]
    pub fn waiting(wait: Duration) -> Self {
        Self {
            wait,
            ..Self::default()
        }
    }

    /// Waits for the turn; after the wait, the busy outage.
    // @spec WX-SRC-HA-022
    pub async fn take(&self) -> Result<Held> {
        let busy = || TurfOpsError::Unavailable {
            origin: Source::OwnerSensors,
            outage: Outage::Busy,
        };
        match tokio::time::timeout(self.wait, self.turn.clone().acquire_owned()).await {
            Ok(Ok(permit)) => Ok(Held(permit)),
            _ => Err(busy()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    // @spec WX-SRC-HA-022
    #[tokio::test]
    async fn a_second_request_waits_its_turn_then_is_told_to_try_again() {
        assert_eq!(WAIT, Duration::from_secs(10));
        let wait = Duration::from_millis(150);
        let turn = PageTurn::waiting(wait);
        let held = turn.take().await.unwrap();
        let started = tokio::time::Instant::now();
        let outcome = turn.take().await.map(|_| ());
        let error = outcome.expect_err("the turn was held throughout");
        assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
        assert_eq!(
            error.owner_message(),
            "Home Assistant is busy with another request. Try again in a moment."
        );
        assert_eq!(
            error.into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        drop(held);
    }

    // @spec WX-SRC-HA-022
    #[tokio::test]
    async fn the_turn_passes_on_when_a_request_finishes() {
        let turn = PageTurn::waiting(Duration::from_secs(5));
        let held = turn.take().await.unwrap();
        let waiting = tokio::spawn({
            let turn = turn.clone();
            async move { turn.take().await.map(|_| ()) }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished(), "it waits while the turn is held");
        drop(held);
        assert!(waiting.await.unwrap().is_ok());
    }
}
