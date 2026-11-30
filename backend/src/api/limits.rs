//! The limits a request's fields are held to (DEPLOY-HTTP-014, DEPLOY-HTTP-015): one
//! helper, so every field is measured and refused the same way.

use crate::error::{Result, TurfOpsError};
use chrono::NaiveDate;

/// Refuses `value` when it is longer than `max` characters once trimmed. `field` is the
/// field as the form shows it, capitalised to start the sentence ("The product name").
// @spec DEPLOY-HTTP-014
pub fn text(field: &str, value: &str, max: usize) -> Result<()> {
    if value.trim().chars().count() <= max {
        return Ok(());
    }
    Err(TurfOpsError::InvalidData(format!(
        "{field} can be at most {} characters.",
        grouped(max)
    )))
}

/// `n` with a comma between thousands, as the sentences write it.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The first and last day a request's date may be.
pub fn window() -> (NaiveDate, NaiveDate) {
    (
        NaiveDate::from_ymd_opt(2000, 1, 1).expect("a real date"),
        NaiveDate::from_ymd_opt(2100, 12, 31).expect("a real date"),
    )
}

/// Refuses a date outside 2000-01-01 through 2100-12-31. `field` as for `text`.
// @spec DEPLOY-HTTP-015
pub fn date(field: &str, date: NaiveDate) -> Result<()> {
    let (first, last) = window();
    if (first..=last).contains(&date) {
        return Ok(());
    }
    Err(TurfOpsError::InvalidData(format!(
        "{field} must be between 2000 and 2100."
    )))
}

#[cfg(test)]
mod tests;
