use super::*;
use crate::error::TurfOpsError;

fn refusal(result: Result<()>) -> String {
    match result {
        Err(TurfOpsError::InvalidData(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

// @spec DEPLOY-HTTP-014
#[test]
fn text_is_measured_in_characters_after_trimming() {
    assert!(text("The product name", &"a".repeat(200), 200).is_ok());
    assert!(text("The product name", &format!("  {}  ", "a".repeat(200)), 200).is_ok());
    // Characters, not bytes.
    assert!(text("The product name", &"é".repeat(200), 200).is_ok());
    assert_eq!(
        refusal(text("The product name", &"a".repeat(201), 200)),
        "The product name can be at most 200 characters."
    );
    assert_eq!(
        refusal(text("The notes", &"é".repeat(5001), 5000)),
        "The notes can be at most 5,000 characters."
    );
}

// @spec DEPLOY-HTTP-015
#[test]
fn a_date_must_fall_in_the_window() {
    assert!(date("The date", day(2000, 1, 1)).is_ok());
    assert!(date("The date", day(2100, 12, 31)).is_ok());
    for outside in [
        day(1999, 12, 31),
        day(2101, 1, 1),
        NaiveDate::MAX,
        NaiveDate::MIN,
    ] {
        assert_eq!(
            refusal(date("The follow-up date", outside)),
            "The follow-up date must be between 2000 and 2100.",
            "{outside}"
        );
    }
}
