//! The application request's shape: what is required, and what an empty field means.

use super::validate::validate;
use super::{fungicide_classes, CreateApplicationRequest};
use crate::models::{ApplicationType, FracClass};
use serde_json::json;

fn parse(body: serde_json::Value) -> Result<CreateApplicationRequest, serde_json::Error> {
    serde_json::from_value(body)
}

// @spec APP-LOG-006
#[test]
fn only_the_type_and_a_calendar_date_are_required() {
    let bare = parse(json!({ "application_type": "Mowing", "application_date": "2026-05-01" }))
        .expect("type and date are enough");
    assert!(validate(&bare, None).is_ok());

    assert!(
        parse(json!({ "application_type": "Mowing" })).is_err(),
        "no date"
    );
    assert!(
        parse(json!({ "application_date": "2026-05-01" })).is_err(),
        "no type"
    );

    let timed = parse(json!({
        "application_type": "Mowing", "application_date": "2026-05-01T08:00:00"
    }))
    .unwrap();
    assert!(validate(&timed, None).is_err(), "a date has no time");

    let full = parse(json!({
        "application_type": "Fungicide", "application_date": "2026-05-01",
        "product_name": "Heritage G", "product_id": 4, "rate_per_1000sqft": 3.0,
        "coverage_sqft": 5000.0, "nitrogen_pct": 0.0, "phosphorus_pct": 0.0,
        "potassium_pct": 0.0, "frac_classes": ["Frac11"], "plant_id": null,
        "follow_up_date": "2026-05-29", "notes": "front yard"
    }))
    .unwrap();
    assert!(validate(&full, None).is_ok());
}

// @spec APP-FRAC-001
#[test]
fn frac_classes_belong_to_a_fungicide_and_an_empty_pick_is_unrecorded() {
    let premix = Some(vec![FracClass::Frac3, FracClass::Frac11]);
    assert_eq!(
        fungicide_classes(ApplicationType::Fungicide, premix.clone()),
        premix
    );
    assert_eq!(
        fungicide_classes(ApplicationType::Fungicide, Some(vec![])),
        None
    );
    assert_eq!(fungicide_classes(ApplicationType::Fungicide, None), None);
    assert_eq!(fungicide_classes(ApplicationType::Fertilizer, premix), None);
}

fn refusal(body: serde_json::Value) -> String {
    match validate(&parse(body).unwrap(), None) {
        Err(crate::error::TurfOpsError::InvalidData(message)) => message,
        Err(other) => panic!("expected a 400, got {other:?}"),
        Ok(_) => panic!("expected a 400, and the request was accepted"),
    }
}

// @spec APP-API-013, DEPLOY-HTTP-015
#[test]
fn the_dates_of_an_entry_fall_between_2000_and_2100() {
    for inside in ["2000-01-01", "2100-12-31"] {
        let ok = parse(json!({
            "application_type": "Mowing", "application_date": inside, "follow_up_date": "2100-12-31"
        }))
        .unwrap();
        assert!(validate(&ok, None).is_ok(), "{inside}");
    }
    for outside in [
        "1999-12-31",
        "2101-01-01",
        "9999-12-31",
        "+262142-12-31",
        "0001-01-01",
    ] {
        assert_eq!(
            refusal(json!({ "application_type": "Mowing", "application_date": outside })),
            "The date must be between 2000 and 2100.",
            "{outside}"
        );
    }
    for outside in ["2101-01-01", "9999-12-31", "+262142-12-31"] {
        assert_eq!(
            refusal(json!({
                "application_type": "Mowing", "application_date": "2026-05-01",
                "follow_up_date": outside
            })),
            "The follow-up date must be between 2000 and 2100.",
            "{outside}"
        );
    }
}

// @spec APP-API-014, DEPLOY-HTTP-014
#[test]
fn the_product_name_and_the_notes_have_limits() {
    let entry = |name: String, notes: String| {
        json!({
            "application_type": "Fertilizer", "application_date": "2026-05-01",
            "product_name": name, "notes": notes
        })
    };
    let at_limit = parse(entry(format!(" {} ", "é".repeat(200)), "n".repeat(5000))).unwrap();
    assert!(validate(&at_limit, None).is_ok());
    assert_eq!(
        refusal(entry("p".repeat(201), String::new())),
        "The product name can be at most 200 characters."
    );
    assert_eq!(
        refusal(entry("Milorganite".into(), "n".repeat(5001))),
        "The notes can be at most 5,000 characters."
    );
}

// @spec APP-FRAC-001
#[test]
fn a_class_sent_more_than_once_is_kept_once_in_the_order_first_sent() {
    let mut sent = vec![FracClass::Frac11, FracClass::Frac3, FracClass::Frac11];
    sent.extend(vec![FracClass::Frac3; 1000]);
    sent.push(FracClass::Frac7);
    assert_eq!(
        fungicide_classes(ApplicationType::Fungicide, Some(sent.clone())),
        Some(vec![FracClass::Frac11, FracClass::Frac3, FracClass::Frac7])
    );
    assert_eq!(
        fungicide_classes(ApplicationType::Fertilizer, Some(sent)),
        None
    );
}
