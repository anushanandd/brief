//! A light, deterministic month view: category spending with pace, and cash runway from recent
//! spending. Whether bills ahead exceed cash is the cash line's (`cashline`, `attention`).
//! Amounts are summed in whole cents.
use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use ts_rs::TS;

use super::cashline::CashTimeline;
use super::{calendar, recap};
use crate::finance_contract::Transaction;
use crate::numeric::{from_minor, minor_units};

#[derive(Clone, Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CategoryPlan {
    pub category: String,
    pub spent: f64,
    /// Month-end spending if the month continues at its current daily pace.
    pub projected: f64,
    /// Average monthly spending over the last three complete months.
    pub typical: f64,
}

#[derive(Clone, Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub month_start: NaiveDate,
    pub days_elapsed: i64,
    pub days_in_month: i64,
    pub spent: f64,
    /// Month-end spending if the month continues at its current daily pace.
    pub projected: f64,
    pub categories: Vec<CategoryPlan>,
    /// Average monthly personal spending over the last three complete months.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub monthly_spending: Option<f64>,
    /// Months of that spending the cash line's known cash would cover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runway_months: Option<f64>,
}

/// Each calendar month's net spending, as Home's recap counts it, each purchase in the month
/// it was made, pending or posted.
fn monthly_spending(transactions: &[Transaction]) -> BTreeMap<NaiveDate, recap::Totals> {
    let mut months = BTreeMap::<NaiveDate, Vec<&Transaction>>::new();
    for transaction in transactions {
        if let Some(date) = calendar::Basis::Made.day(transaction) {
            months
                .entry(calendar::add_months_first(date, 0))
                .or_default()
                .push(transaction);
        }
    }
    months
        .into_iter()
        .map(|(month, rows)| (month, recap::totals(rows.into_iter())))
        .collect()
}

pub fn plan(transactions: &[Transaction], cash: &CashTimeline, today: NaiveDate) -> Plan {
    let month_start = calendar::add_months_first(today, 0);
    let month_end = calendar::month_end(today.year(), today.month());
    let days_in_month = month_end.day() as i64;
    let days_elapsed = today.day() as i64;
    let months = monthly_spending(transactions);
    let none = recap::Totals::default();
    let current = months.get(&month_start).unwrap_or(&none);
    let complete = (1..=3)
        .map(|offset| calendar::add_months_first(month_start, -offset))
        .collect::<Vec<_>>();
    let history_months = complete
        .iter()
        .filter(|month| months.keys().next().is_some_and(|first| first <= *month))
        .count() as i64;
    let typical = |category: &str| {
        if history_months == 0 {
            return 0;
        }
        complete
            .iter()
            .filter_map(|month| months.get(month)?.categories.get(category))
            .sum::<i64>()
            / history_months
    };
    let mut categories = current
        .categories
        .iter()
        .map(|(category, spent)| {
            let spent = (*spent).max(0);
            CategoryPlan {
                category: category.clone(),
                spent: from_minor(spent),
                projected: from_minor(spent * days_in_month / days_elapsed.max(1)),
                typical: from_minor(typical(category).max(0)),
            }
        })
        .collect::<Vec<_>>();
    categories.sort_by(|left, right| {
        right
            .spent
            .total_cmp(&left.spent)
            .then_with(|| left.category.cmp(&right.category))
    });
    let spent = current.spending();
    let known_cash = (!cash.cash_incomplete).then(|| minor_units(cash.cash));
    let monthly = (history_months >= 2).then(|| {
        complete
            .iter()
            .filter_map(|month| months.get(month))
            .map(recap::Totals::spending)
            .sum::<i64>()
            / history_months
    });
    Plan {
        month_start,
        days_elapsed,
        days_in_month,
        spent: from_minor(spent),
        projected: from_minor(spent * days_in_month / days_elapsed.max(1)),
        categories,
        monthly_spending: monthly.map(from_minor),
        runway_months: monthly
            .zip(known_cash)
            .filter(|(monthly, cash)| *monthly > 0 && *cash > 0)
            .map(|(monthly, cash)| (cash as f64 / monthly as f64 * 10.0).floor() / 10.0),
    }
}
