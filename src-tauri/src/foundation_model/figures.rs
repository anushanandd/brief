//! Checks that every figure an answer states came from the queries behind it. The model is told
//! to quote tool results exactly; this makes that a checked property instead of a request.
use std::{collections::BTreeSet, sync::LazyLock};

use regex::Regex;
use serde_json::Value;

use super::ToolCall;
use crate::insights::assistant_tools::{argument_unit, Unit};

/// The most figures an answer lists as unverified.
const MAX_UNVERIFIED: usize = 5;

/// A figure as written: an optional sign and dollar sign, digits with optional thousands
/// separators and decimals, and an optional percent sign or thousands suffix.
static FIGURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?P<sign>[-−])?(?P<dollar>\$)?(?P<number>\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?)(?P<suffix>%|k\b|m\b)?")
        .expect("valid figure pattern")
});

/// Dates the answer may write, whose numbers are days and years rather than amounts.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b\d{4}-\d{2}-\d{2}\b|\b(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+\d{1,2}(?:st|nd|rd|th)?(?:,?\s+\d{4})?\b|\b(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+\d{4}\b|\b\d{1,2}/\d{1,2}(?:/\d{2,4})?\b",
    )
    .expect("valid date pattern")
});

/// The figures in `text` that no query returned, as written, at most five.
///
/// A figure matches a returned number of its kind exactly or rounded to a whole: one written
/// with `$`, `k` or `m` matches only money, one with `%` only a percent, and a plain one money,
/// a count, a number, or digits in a name. Dates and years count for nothing. Plain whole
/// numbers up to 31 are counts and days, which tool arguments and list lengths already explain,
/// so they are not checked; neither are years and the numbers inside dates.
pub fn unverified(text: &str, evidence: &[ToolCall]) -> Vec<String> {
    let mut known = Known::default();
    for call in evidence {
        collect(&call.arguments, None, &argument_unit, &mut known);
        collect(
            &call.result,
            None,
            &|key| call.units.get(key).copied(),
            &mut known,
        );
    }
    check(text, &known)
}

/// The figures in `text` that `source`, a document's text, doesn't print in any form.
pub fn unverified_in_text(text: &str, source: &str) -> Vec<String> {
    let mut known = Known::default();
    for capture in FIGURE.captures_iter(source) {
        if let Ok(number) = capture["number"].replace(',', "").parse::<f64>() {
            for kind in [&mut known.money, &mut known.percent, &mut known.plain] {
                add(number, kind);
            }
        }
    }
    check(text, &known)
}

/// The figures the queries returned, in whole cents of their absolute value, by kind.
#[derive(Default)]
struct Known {
    money: BTreeSet<i64>,
    percent: BTreeSet<i64>,
    plain: BTreeSet<i64>,
}

fn check(text: &str, known: &Known) -> Vec<String> {
    let mut masked = text.to_owned();
    for date in DATE.find_iter(text) {
        masked.replace_range(date.range(), &" ".repeat(date.len()));
    }
    let mut missing = Vec::<String>::new();
    for capture in FIGURE.captures_iter(&masked) {
        let whole = capture.get(0).expect("match").as_str().trim();
        let dollar = capture.name("dollar").is_some();
        let suffix = capture
            .name("suffix")
            .map(|suffix| suffix.as_str().to_ascii_lowercase());
        let digits = capture["number"].replace(',', "");
        let Ok(value) = digits.parse::<f64>() else {
            continue;
        };
        let plain = !dollar && suffix.is_none() && !digits.contains('.');
        if plain && (value <= 31.0 || (1900.0..=2100.0).contains(&value)) {
            continue;
        }
        let (value, kind) = match suffix.as_deref() {
            Some("k") => (value * 1_000.0, &known.money),
            Some("m") => (value * 1_000_000.0, &known.money),
            Some("%") => (value, &known.percent),
            _ if dollar => (value, &known.money),
            _ => (value, &known.plain),
        };
        if kind.contains(&cents(value)) {
            continue;
        }
        let shown = whole.to_owned();
        if !missing.contains(&shown) {
            missing.push(shown);
        }
        if missing.len() == MAX_UNVERIFIED {
            break;
        }
    }
    missing
}

/// Adds what `value` holds, its fields' units read from `units`; a list of values takes its
/// key's unit, and a list's length is a count.
fn collect(
    value: &Value,
    unit: Option<Unit>,
    units: &dyn Fn(&str) -> Option<Unit>,
    known: &mut Known,
) {
    match (value, unit) {
        (Value::Number(number), Some(unit)) => {
            let Some(number) = number.as_f64() else {
                return;
            };
            match unit {
                Unit::Money => {
                    add(number, &mut known.money);
                    add(number, &mut known.plain);
                }
                Unit::Percent => add(number, &mut known.percent),
                Unit::Count | Unit::Number => add(number, &mut known.plain),
                Unit::Date | Unit::Year | Unit::Text => {}
            }
        }
        (Value::String(text), Some(Unit::Text)) => {
            for capture in FIGURE.captures_iter(text) {
                if let Ok(number) = capture["number"].replace(',', "").parse::<f64>() {
                    add(number, &mut known.plain);
                }
            }
        }
        (Value::Array(rows), _) => {
            known.plain.insert(cents(rows.len() as f64));
            for row in rows {
                collect(row, unit, units, known);
            }
        }
        (Value::Object(fields), _) => {
            for (key, field) in fields {
                collect(field, units(key), units, known);
            }
        }
        _ => {}
    }
}

/// A figure exactly and rounded to a whole.
fn add(number: f64, known: &mut BTreeSet<i64>) {
    known.insert(cents(number));
    known.insert(cents(number.round()));
}

/// The absolute value in whole cents.
fn cents(value: f64) -> i64 {
    (value.abs() * 100.0).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(result: Value) -> ToolCall {
        ToolCall::new(
            "cashFlow",
            json!({ "start": "2026-08-01", "end": "2026-08-31" }),
            result,
        )
    }

    #[test]
    fn quoted_figures_pass_and_invented_ones_are_listed() {
        let evidence = [call(json!({
            "spendingAfterReimbursements": -1234.56,
            "income": 4200.0,
            "utilizationPercent": 12.3,
            "categories": [{ "category": "Groceries", "spending": 310.40 }],
        }))];
        assert!(unverified(
            "You spent $1,234.56 and earned $4,200 in August 2026, using 12.3%. \
             Groceries were $310.40, about $1,235 in all.",
            &evidence,
        )
        .is_empty());
        assert_eq!(
            unverified("You spent $1,300 and saved $2.1k.", &evidence),
            vec!["$1,300", "$2.1k"]
        );
    }

    #[test]
    fn dates_counts_and_years_are_not_amounts() {
        let evidence = [call(json!({ "total": 50.0 }))];
        assert!(unverified(
            "Between 2026-08-01 and Aug 31, 2026 you had 3 charges totaling $50 on 8/14.",
            &evidence,
        )
        .is_empty());
        assert_eq!(unverified("That was 412 charges.", &evidence), vec!["412"]);
    }

    #[test]
    fn date_digits_and_hundredfolds_are_not_amounts() {
        let evidence = [call(json!({
            "start": "2026-08-01",
            "end": "2026-08-31",
            "spendingAfterReimbursements": 37.47,
        }))];
        assert_eq!(
            unverified("You spent $800, or $3,747.", &evidence),
            vec!["$800", "$3,747"]
        );
        assert!(unverified("You spent $37.47, about $37.", &evidence).is_empty());
    }

    #[test]
    fn a_count_is_not_money() {
        let evidence = [call(json!({ "matches": 412 }))];
        assert_eq!(unverified("They came to $412.", &evidence), vec!["$412"]);
        assert!(unverified("That was 412 charges.", &evidence).is_empty());
    }

    #[test]
    fn a_percent_is_not_money_and_digits_in_a_name_are_plain() {
        let evidence = [call(json!({
            "utilizationPercent": 30.0,
            "accounts": [{ "name": "Premier Checking - 5678", "balance": 100.0 }],
        }))];
        assert!(unverified("Premier Checking 5678 holds $100, 30% used.", &evidence).is_empty());
        assert_eq!(
            unverified("It is $30, or $5,678, or 100%.", &evidence),
            vec!["$30", "$5,678", "100%"]
        );
    }

    #[test]
    fn a_document_s_figures_match_however_they_are_written() {
        let source = "Gross pay $4,200.00 at a 12.3% rate, 80 hours.";
        assert!(unverified_in_text("Pay was 4,200, rate 12.3%, 80 hours.", source).is_empty());
        assert_eq!(
            unverified_in_text("Pay was $420,000.", source),
            vec!["$420,000"]
        );
    }

    #[test]
    fn an_answer_without_queries_has_every_amount_unverified() {
        assert_eq!(unverified("Rent is $2,400.", &[]), vec!["$2,400"]);
        assert!(unverified("No saved data covers that.", &[]).is_empty());
    }
}
