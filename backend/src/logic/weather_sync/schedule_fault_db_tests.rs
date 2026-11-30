//! Passes in which a step panics, against PostgreSQL with every outside source unreachable.

use super::schedule::{Pass, Schedule, ScheduleState, Step, FAULT_SENTENCE};
use super::schedule_db_tests::{at, located, state_of, unreachable};
use super::sensor_read_db_tests::{connect, map};
use crate::db::weather_queries::{fetch_state, sources};
use crate::models::weather_record::Input;
use sqlx::PgPool;
use std::time::Duration;

const STATION: &str = "station:Uscrn:a";
const PRISM: &str = "grid:prism:39.8600,-75.7900";
const ANALYSIS: &str = "analysis:39.8600,-75.7900";

fn faulting(schedule: &mut Schedule, steps: &[Step]) {
    schedule.fault_in = steps.iter().copied().collect();
}

// @spec SYNC-SCHED-024, SYNC-SCHED-025
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_record_fetch_that_panics_is_that_source_failing_and_is_retried(pool: PgPool) {
    located(&pool).await;
    let (mut schedule, _, _) = Schedule::new(pool.clone(), unreachable());
    faulting(&mut schedule, &[Step::Fetch]);
    schedule.pass(at(0)).await.unwrap();
    for key in [STATION, PRISM, ANALYSIS] {
        let state = state_of(&pool, key).await;
        assert_eq!(
            state.last_failure,
            Some(at(0)),
            "{key}: every fetch was still tried"
        );
        assert_eq!(state.last_error.as_deref(), Some(FAULT_SENTENCE), "{key}");
    }
    // Retried on the lengthening interval of any failed fetch: not before five minutes.
    faulting(&mut schedule, &[]);
    schedule.pass(at(4)).await.unwrap();
    assert_eq!(
        state_of(&pool, PRISM).await.last_error.as_deref(),
        Some(FAULT_SENTENCE)
    );
    schedule.pass(at(5)).await.unwrap();
    let retried = state_of(&pool, PRISM).await;
    assert_eq!(retried.last_failure, Some(at(5)));
    assert_ne!(
        retried.last_error.as_deref(),
        Some(FAULT_SENTENCE),
        "an ordinary outage now"
    );
}

// @spec SYNC-SCHED-024, SYNC-SCHED-026
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_sensor_read_that_panics_fails_every_home_assistant_sensor(pool: PgPool) {
    located(&pool).await;
    let air = map(&pool, Some("sensor.patio"), Input::AirTemp, None).await;
    let humidity = map(&pool, Some("sensor.patio_rh"), Input::Humidity, None).await;
    let _requests = connect(&pool, vec![]).await;
    let (mut schedule, _, _) = Schedule::new(pool.clone(), unreachable());
    faulting(&mut schedule, &[Step::Sensors]);
    schedule.pass(at(0)).await.unwrap();

    let all = sources::all(&pool).await.unwrap();
    let states = fetch_state::all(&pool).await.unwrap();
    for sensor in [&air, &humidity] {
        let source = all
            .iter()
            .find(|s| s.key == format!("sensor:{}", sensor.id))
            .unwrap_or_else(|| panic!("a source for {}", sensor.name));
        let state = states.iter().find(|s| s.source_id == source.id).unwrap();
        assert_eq!(state.last_failure, Some(at(0)), "{}", sensor.name);
        assert_eq!(
            state.last_error.as_deref(),
            Some(FAULT_SENTENCE),
            "{}",
            sensor.name
        );
    }
    // The steps after it still ran.
    assert_eq!(state_of(&pool, PRISM).await.last_failure, Some(at(0)));

    // Next read at the sensors' usual five minutes.
    faulting(&mut schedule, &[]);
    schedule.pass(at(4)).await.unwrap();
    let source = all
        .iter()
        .find(|s| s.key == format!("sensor:{}", air.id))
        .unwrap();
    let error_at = |states: Vec<crate::models::weather_record::FetchState>| {
        states
            .into_iter()
            .find(|s| s.source_id == source.id)
            .unwrap()
            .last_error
    };
    assert_eq!(
        error_at(fetch_state::all(&pool).await.unwrap()).as_deref(),
        Some(FAULT_SENTENCE)
    );
    schedule.pass(at(5)).await.unwrap();
    assert_ne!(
        error_at(fetch_state::all(&pool).await.unwrap()).as_deref(),
        Some(FAULT_SENTENCE),
        "read again, and failing for its own reason"
    );
}

// @spec SYNC-SCHED-024, SYNC-SCHED-027
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_forecast_fetch_that_panics_is_the_forecast_status_and_keeps_its_retry(pool: PgPool) {
    located(&pool).await;
    let (mut schedule, _, _) = Schedule::new(pool.clone(), unreachable());
    let slot = schedule.forecast_slot();
    let error = || {
        slot.status(crate::models::ForecastProvider::OpenMeteo)
            .last_error
    };
    faulting(&mut schedule, &[Step::Forecast]);
    schedule.pass(at(0)).await.unwrap();
    assert_eq!(error().as_deref(), Some(FAULT_SENTENCE));
    // Current data was still fetched after it.
    assert_eq!(state_of(&pool, PRISM).await.last_failure, Some(at(0)));

    faulting(&mut schedule, &[]);
    schedule.pass(at(4)).await.unwrap();
    assert_eq!(
        error().as_deref(),
        Some(FAULT_SENTENCE),
        "not retried before five minutes"
    );
    schedule.pass(at(5)).await.unwrap();
    let retried = error().expect("the provider is unreachable");
    assert_ne!(retried, FAULT_SENTENCE);
}

// @spec SYNC-SCHED-024, SYNC-SCHED-028
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_panic_keeping_the_estimate_does_not_stop_the_fetches(pool: PgPool) {
    located(&pool).await;
    let (mut schedule, waker, _) = Schedule::new(pool.clone(), unreachable());
    faulting(&mut schedule, &[Step::Estimate]);
    schedule.pass(at(0)).await.unwrap();
    assert_eq!(state_of(&pool, PRISM).await.last_failure, Some(at(0)));
    assert_eq!(waker.schedule_state().last_fault_at, Some(at(0)));
    // The estimate is tried again on the next pass: with the fault gone, the pass is clean.
    faulting(&mut schedule, &[]);
    schedule.pass(at(1)).await.unwrap();
    assert!(!waker.schedule_state().latest_faulted);
}

// @spec SYNC-SCHED-024, SYNC-SCHED-029
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_panic_rebuilding_the_plan_ends_that_pass_and_only_that_pass(pool: PgPool) {
    located(&pool).await;
    let (mut schedule, waker, _) = Schedule::new(pool.clone(), unreachable());
    faulting(&mut schedule, &[Step::Plan]);
    assert_eq!(schedule.pass(at(0)).await.unwrap(), Pass::Rest);
    assert!(fetch_state::all(&pool)
        .await
        .unwrap()
        .iter()
        .all(|s| s.last_attempt.is_none()));
    assert_eq!(waker.passes(), 1, "a faulted pass is a finished pass");

    faulting(&mut schedule, &[]);
    schedule.pass(at(1)).await.unwrap();
    assert_eq!(state_of(&pool, PRISM).await.last_attempt, Some(at(1)));
}

// @spec SYNC-SCHED-029
#[sqlx::test(migrations = "src/db/migrations")]
async fn a_refresh_waiting_on_a_faulted_pass_is_released(pool: PgPool) {
    located(&pool).await;
    let (mut schedule, waker, _) = Schedule::new(pool.clone(), unreachable());
    faulting(&mut schedule, &[Step::Plan]);
    let seen = waker.passes();
    waker.refresh();
    let waiting = tokio::spawn({
        let waker = waker.clone();
        async move { waker.pass_after(seen, Duration::from_secs(5)).await }
    });
    tokio::task::yield_now().await;
    schedule.pass(at(0)).await.unwrap();
    assert!(waiting.await.unwrap(), "the waiting request was released");
}

// @spec SYNC-SCHED-030
#[sqlx::test(migrations = "src/db/migrations")]
async fn the_schedule_reports_its_last_pass_and_its_last_fault(pool: PgPool) {
    located(&pool).await;
    let (mut schedule, waker, _) = Schedule::new(pool.clone(), unreachable());
    assert_eq!(waker.schedule_state(), ScheduleState::default());
    assert_eq!(
        serde_json::to_value(waker.schedule_state()).unwrap(),
        serde_json::json!({"last_pass_at": null, "last_fault_at": null})
    );

    schedule.pass(at(0)).await.unwrap();
    let clean = waker.schedule_state();
    assert_eq!(
        (clean.last_pass_at, clean.last_fault_at),
        (Some(at(0)), None)
    );
    assert!(!clean.latest_faulted);

    faulting(&mut schedule, &[Step::Fetch]);
    schedule.pass(at(5)).await.unwrap();
    let faulted = waker.schedule_state();
    assert_eq!(
        (faulted.last_pass_at, faulted.last_fault_at),
        (Some(at(5)), Some(at(5)))
    );
    assert!(faulted.latest_faulted);

    faulting(&mut schedule, &[]);
    schedule.pass(at(30)).await.unwrap();
    let recovered = waker.schedule_state();
    assert_eq!(
        (recovered.last_pass_at, recovered.last_fault_at),
        (Some(at(30)), Some(at(5)))
    );
    assert!(!recovered.latest_faulted);
}
