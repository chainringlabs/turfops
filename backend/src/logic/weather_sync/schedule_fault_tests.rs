//! Containing a panic inside one step.

use super::schedule::{contained, Fault, Step};

// @spec SYNC-SCHED-024
#[tokio::test]
async fn a_step_that_finishes_gives_its_value() {
    assert_eq!(contained(Step::Fetch, async { 7 }).await, Ok(7));
}

// @spec SYNC-SCHED-024
#[tokio::test]
async fn a_panic_in_a_step_is_caught_with_its_message() {
    let faulted = contained(Step::Fetch, async {
        tokio::task::yield_now().await;
        let days: Vec<u32> = Vec::new();
        assert!(!days.is_empty(), "a date the calendar cannot hold");
        days[0]
    })
    .await;
    match faulted {
        Err(Fault(message)) => assert!(
            message.contains("a date the calendar cannot hold"),
            "{message}"
        ),
        Ok(_) => panic!("the panic was not caught"),
    }
    // The task is still usable afterwards.
    assert_eq!(contained(Step::Fetch, async { 1 }).await, Ok(1));
}

// @spec SYNC-SCHED-024
#[test]
fn a_caught_fault_is_logged_as_an_error_naming_the_step() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (_, logs) = crate::web::tests::logs_during(|| {
        runtime.block_on(contained(Step::Forecast, async {
            let slots: Vec<u32> = Vec::new();
            slots[3]
        }))
    });
    assert!(logs.contains("ERROR"), "{logs}");
    assert!(logs.contains("Forecast"), "{logs}");
}
