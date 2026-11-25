//! Read-only ledger queries over the annotation-aware snapshot. They are the only figures
//! Apple Intelligence may cite: every amount is computed here, in whole cents.
//!
//! A new tool goes in `TOOLS` with its hint words, in the Swift bridge
//! (`native/FoundationModelBridge.swift`), and in `assistant-evals.jsonl`, whose tests run every
//! tool call against the synthetic career (`synthetic/career.rs`) and check the bridge defines
//! it. `assistant_answers_the_eval_set` (ignored) asks the on-device model the set and appends
//! its pass rate to the private `notes/assistant-eval-history.jsonl`. Every key a tool returns
//! has a `Unit` (`unit`), which the answer check and the interface read, and a test fails on a
//! key without one.
use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{calendar, recap};
use super::{Insights, View};
use crate::finance_contract::Transaction;
use crate::numeric::{from_minor, minor_units};

const MAX_ROWS: usize = 25;
/// What a forecast tool answers when the saved data is too old to say what's ahead.
const STALE_FORECAST: &str =
    "Saved data is more than three days old, so what's ahead is unknown; refresh first";

/// Every tool, with words a question that needs it is likely to use; a hint with a space is a
/// phrase. The on-device model reads about 4,096 tokens per question, and every tool's
/// definition takes some of them, so a question is offered only the tools its words point to
/// (`assistant_planner::plan`).
pub const TOOLS: [(&str, &[&str]); 13] = [
    (
        "listAccounts",
        &[
            "account",
            "accounts",
            "balance",
            "savings",
            "brokerage",
            "worth",
            "bank",
            "issue",
            "issues",
            "institution",
        ],
    ),
    (
        "spendingByCategory",
        &[
            "category",
            "categories",
            "spend on",
            "spent on",
            "went to",
            "food",
            "dining",
            "groceries",
            "rent",
            "transportation",
            "drink",
            "shopping",
        ],
    ),
    (
        "cashFlow",
        &[
            "earn", "earned", "income", "net", "spend", "spent", "flow", "made", "salary", "save",
            "saved",
        ],
    ),
    (
        "searchTransactions",
        &[
            "when",
            "transaction",
            "charge",
            "charged",
            "purchase",
            "bought",
            "pay",
            "paid",
            "bonus",
            "fee",
            "flight",
            "furniture",
            "post",
            "posted",
        ],
    ),
    (
        "merchantHistory",
        &["pay", "paid", "merchant", "history", "every", "monthly"],
    ),
    (
        "upcomingActivity",
        &[
            "when is", "next", "upcoming", "due", "expected", "paycheck", "bill", "bills", "coming",
        ],
    ),
    (
        "monthPlan",
        &[
            "month",
            "cash",
            "runway",
            "typical",
            "budget",
            "far",
            "cover",
            "covers",
            "so far",
            "typical monthly",
        ],
    ),
    (
        "topHoldings",
        &[
            "holding",
            "holdings",
            "stock",
            "stocks",
            "portfolio",
            "invested",
            "position",
        ],
    ),
    (
        "creditCards",
        &[
            "card",
            "cards",
            "owe",
            "utilization",
            "limit",
            "statement",
            "credit",
        ],
    ),
    (
        "taxSummary",
        &[
            "tax",
            "taxes",
            "gains",
            "wash",
            "wash sale",
            "taxable",
            "interest",
        ],
    ),
    (
        "trips",
        &["trip", "trips", "travel", "traveled", "vacation", "away"],
    ),
    (
        "subscriptions",
        &["subscription", "subscriptions", "streaming"],
    ),
    (
        "dividendIncome",
        &["dividend", "dividends", "dividend income"],
    ),
];

/// What a figure in a tool's result is, so an answer's figures are checked like for like and
/// the interface formats and masks each by what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "FigureUnit")]
pub enum Unit {
    Money,
    Count,
    Percent,
    Number,
    Date,
    Year,
    Text,
}

/// The unit of a result's field, by its key, which means the same in every tool.
pub fn unit(key: &str) -> Option<Unit> {
    Some(match key {
        "amount"
        | "annualIncome"
        | "balance"
        | "cash"
        | "dividends"
        | "estimatedAmount"
        | "estimatedTaxHigh"
        | "estimatedTaxLow"
        | "gettingThere"
        | "income"
        | "interest"
        | "interestCharged"
        | "limit"
        | "longTermGains"
        | "loss"
        | "monthlySpending"
        | "monthlyTotal"
        | "netAmount"
        | "netCashFlow"
        | "onTheGround"
        | "perDay"
        | "previousAmount"
        | "projected"
        | "qualifiedDividends"
        | "shortTermGains"
        | "spent"
        | "spending"
        | "spendingAfterReimbursements"
        | "staying"
        | "total"
        | "totalSpending"
        | "typical"
        | "value"
        | "washSaleDisallowed" => Unit::Money,
        "cardsWithoutLimit" | "daysElapsed" | "daysInMonth" | "matches" | "omittedRows"
        | "shown" | "transactions" => Unit::Count,
        "totalChangePercent" | "utilizationPercent" => Unit::Percent,
        "runwayMonths" => Unit::Number,
        "avoidBuyingThrough" | "date" | "end" | "exDate" | "from" | "month" | "monthStart"
        | "nextDate" | "payableDate" | "priceChangedOn" | "savedAt" | "searchedFrom" | "start"
        | "statementCloses" | "throughDate" => Unit::Date,
        "year" => Unit::Year,
        "account" | "accounts" | "card" | "category" | "currency" | "destination" | "frequency"
        | "ignoredCategory" | "institution" | "merchant" | "name" | "state" | "ticker"
        | "title" | "type" | "uncountedTickers" => Unit::Text,
        _ => return None,
    })
}

/// The unit of a tool's argument, where `limit` is a number of rows.
pub fn argument_unit(key: &str) -> Option<Unit> {
    Some(match key {
        "start" | "end" => Unit::Date,
        "limit" | "days" => Unit::Count,
        "text" | "category" | "merchant" => Unit::Text,
        _ => return None,
    })
}

/// The unit of every keyed field in a result.
pub fn units(result: &Value) -> BTreeMap<String, Unit> {
    fn walk(value: &Value, units: &mut BTreeMap<String, Unit>) {
        match value {
            Value::Object(fields) => {
                for (key, field) in fields {
                    if let Some(unit) = unit(key) {
                        units.insert(key.clone(), unit);
                    }
                    walk(field, units);
                }
            }
            Value::Array(rows) => rows.iter().for_each(|row| walk(row, units)),
            _ => {}
        }
    }
    let mut found = BTreeMap::new();
    walk(result, &mut found);
    found
}

fn to_json(value: &impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

pub struct Ledger<'a> {
    view: &'a View,
    pub today: NaiveDate,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Range {
    start: Option<String>,
    end: Option<String>,
}

fn parse_date(value: Option<&str>) -> Option<NaiveDate> {
    value.and_then(|value| NaiveDate::parse_from_str(value.get(..10)?, "%Y-%m-%d").ok())
}

impl<'a> Ledger<'a> {
    pub fn new(view: &'a View, today: NaiveDate) -> Self {
        Self { view, today }
    }

    fn reference(&self) -> &str {
        &self.view.snapshot.updated_at
    }

    /// The day a month counts a transaction on, as Spending and Home's recap do.
    fn date(&self, transaction: &Transaction) -> Option<NaiveDate> {
        calendar::Basis::Made.day(transaction)
    }

    fn account_name(&self, id: Option<&str>) -> String {
        id.and_then(|id| self.view.account_name(id))
            .unwrap_or("Unknown account")
            .to_owned()
    }

    /// The derived insights, which a snapshot whose insights failed doesn't have.
    fn insights(&self) -> Result<&'a Insights, String> {
        self.view
            .insights
            .as_ref()
            .ok_or_else(|| "Brief's insights are unavailable for this snapshot".into())
    }

    /// A date range, defaulting to the current month to date and capped at five years.
    fn range(&self, arguments: &Value) -> Result<(NaiveDate, NaiveDate), String> {
        let range: Range = serde_json::from_value(arguments.clone()).unwrap_or_default();
        let end = parse_date(range.end.as_deref())
            .unwrap_or(self.today)
            .min(self.today);
        let start = parse_date(range.start.as_deref())
            .unwrap_or_else(|| calendar::add_months_first(self.today, 0));
        if start > end {
            return Err("The start date is after the end date".into());
        }
        Ok((start.max(end - Duration::days(366 * 5)), end))
    }

    /// Every transaction made from `start` through `end`, pending or posted.
    fn made_in(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> impl Iterator<Item = (NaiveDate, &Transaction)> {
        self.view
            .snapshot
            .transactions
            .iter()
            .filter_map(move |transaction| {
                let date = self.date(transaction)?;
                (date >= start && date <= end).then_some((date, transaction))
            })
    }

    /// Runs a tool by name. Unknown tools and invalid arguments return an error message the
    /// model can relay, never a guessed value.
    pub fn call(&self, name: &str, arguments: &Value) -> Value {
        let result = match name {
            "listAccounts" => Ok(self.list_accounts()),
            "spendingByCategory" => self.spending_by_category(arguments),
            "cashFlow" => self.cash_flow(arguments),
            "searchTransactions" => self.search_transactions(arguments),
            "merchantHistory" => self.merchant_history(arguments),
            "upcomingActivity" => self.upcoming(arguments),
            "monthPlan" => self.month_plan(),
            "topHoldings" => Ok(self.top_holdings(arguments)),
            "creditCards" => self.credit_cards(),
            "taxSummary" => self.tax_summary(),
            "trips" => self.trips(arguments),
            "subscriptions" => self.subscriptions(),
            "dividendIncome" => self.dividend_income(),
            _ => Err(format!("Unknown tool {name}")),
        };
        result.unwrap_or_else(|error| json!({ "error": error }))
    }

    fn list_accounts(&self) -> Value {
        json!({
            "savedAt": self.reference(),
            "accounts": self.view.snapshot.accounts
                .iter()
                .filter(|account| account.id != "all")
                .map(|account| json!({
                    "name": self.account_name(Some(&account.id)),
                    "institution": account.institution,
                    "type": account.r#type,
                    "balance": account.value,
                    "currency": account.currency,
                }))
                .collect::<Vec<_>>(),
        })
    }

    fn spending_by_category(&self, arguments: &Value) -> Result<Value, String> {
        let (start, end) = self.range(arguments)?;
        let totals = recap::totals(self.made_in(start, end).map(|(_, transaction)| transaction));
        let mut rows = totals.categories.iter().collect::<Vec<_>>();
        rows.sort_by_key(|(_, amount)| std::cmp::Reverse(**amount));
        Ok(json!({
            "start": calendar::iso(start),
            "end": calendar::iso(end),
            "totalSpending": from_minor(totals.spending()),
            "categories": rows.into_iter().map(|(category, amount)| json!({
                "category": category,
                "spending": from_minor(*amount),
                "transactions": totals.counts.get(category).copied().unwrap_or_default(),
            })).collect::<Vec<_>>(),
        }))
    }

    fn cash_flow(&self, arguments: &Value) -> Result<Value, String> {
        let (start, end) = self.range(arguments)?;
        let made = || self.made_in(start, end).map(|(_, transaction)| transaction);
        let totals = recap::totals(made());
        // Spending someone else paid for is still yours, but no cash left your accounts.
        let covered =
            recap::totals(made().filter(|transaction| transaction.paid_by_someone_else()));
        let personal = totals.spending();
        let cash_spent = (personal - covered.spending()).max(0);
        Ok(json!({
            "start": calendar::iso(start),
            "end": calendar::iso(end),
            "income": from_minor(totals.income),
            "spendingAfterReimbursements": from_minor(personal),
            "netCashFlow": from_minor(totals.income + totals.refunded() - cash_spent),
        }))
    }

    fn search_transactions(&self, arguments: &Value) -> Result<Value, String> {
        let text = arguments["text"]
            .as_str()
            .map(str::to_lowercase)
            .filter(|text| !text.is_empty());
        // Without a start, the search covers the year to its end, as the tool says. Today alone with
        // words to find is the model filling both dates with today, which finds nothing; it
        // widens to the last year too, and the result says so.
        let year_back = self.today - Duration::days(366);
        let (mut start, end) = match parse_date(arguments["start"].as_str()) {
            Some(_) => self.range(arguments)?,
            None => {
                let end = parse_date(arguments["end"].as_str())
                    .unwrap_or(self.today)
                    .min(self.today);
                (end - Duration::days(366), end)
            }
        };
        let widened = text.is_some() && start == self.today && end == self.today;
        if widened {
            start = year_back;
        }
        // A category no saved transaction has (the model guesses names like "Bonus") would
        // find nothing; it is left out, and the result says so.
        let asked = arguments["category"].as_str().map(str::to_lowercase);
        let category = asked.clone().filter(|category| {
            self.view
                .snapshot
                .transactions
                .iter()
                .any(|transaction| transaction.category.to_lowercase() == *category)
        });
        let limit = arguments["limit"]
            .as_u64()
            .map_or(10, |limit| limit as usize)
            .clamp(1, MAX_ROWS);
        let mut matches = self
            .view
            .snapshot
            .transactions
            .iter()
            .filter_map(|transaction| {
                let date = self.date(transaction)?;
                let haystack = format!(
                    "{} {}",
                    transaction.merchant,
                    transaction.description.as_deref().unwrap_or("")
                )
                .to_lowercase();
                (date >= start
                    && date <= end
                    && text
                        .as_ref()
                        .is_none_or(|text| haystack.contains(text.as_str()))
                    && category
                        .as_ref()
                        .is_none_or(|category| transaction.category.to_lowercase() == *category))
                .then_some((date, transaction))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(date, _)| std::cmp::Reverse(*date));
        let total = matches.len();
        let mut result = json!({
            "matches": total,
            "shown": total.min(limit),
            "transactions": matches.into_iter().take(limit).map(|(date, transaction)| json!({
                "date": calendar::iso(date),
                "merchant": transaction.merchant,
                "category": transaction.category,
                "amount": transaction.amount,
                "account": self.account_name(transaction.account_id.as_deref()),
                "pending": transaction.pending,
            })).collect::<Vec<_>>(),
        });
        if let Some(asked) = asked.filter(|_| category.is_none()) {
            result["ignoredCategory"] = json!(asked);
        }
        if widened {
            result["searchedFrom"] = json!(calendar::iso(start));
        }
        Ok(result)
    }

    fn merchant_history(&self, arguments: &Value) -> Result<Value, String> {
        let merchant = arguments["merchant"]
            .as_str()
            .map(str::to_lowercase)
            .filter(|merchant| merchant.trim().len() >= 2)
            .ok_or("Name a merchant")?;
        let start = calendar::add_months_first(self.today, -11);
        let mut months = BTreeMap::<NaiveDate, (i64, usize)>::new();
        for (date, transaction) in self.made_in(start, self.today) {
            if !transaction
                .merchant
                .to_lowercase()
                .contains(merchant.trim())
            {
                continue;
            }
            let entry = months
                .entry(calendar::add_months_first(date, 0))
                .or_default();
            entry.0 += minor_units(transaction.amount);
            entry.1 += 1;
        }
        let count = months.values().map(|(_, count)| count).sum::<usize>();
        let total = months.values().map(|(amount, _)| amount).sum::<i64>();
        Ok(json!({
            "merchant": merchant,
            "from": calendar::iso(start),
            "transactions": count,
            "netAmount": from_minor(total),
            "months": months.into_iter().map(|(month, (amount, count))| json!({
                "month": format!("{}-{:02}", month.year(), month.month()),
                "netAmount": from_minor(amount),
                "transactions": count,
            })).collect::<Vec<_>>(),
        }))
    }

    fn upcoming(&self, arguments: &Value) -> Result<Value, String> {
        let days = arguments["days"].as_i64().unwrap_or(30).clamp(1, 60);
        let horizon = self.today + Duration::days(days);
        let insights = self.insights()?;
        if insights.forecast_stale {
            return Err(STALE_FORECAST.into());
        }
        let events = insights
            .expected
            .iter()
            .filter(|event| event.date <= horizon)
            .map(|event| {
                json!({
                    "title": event.title,
                    "date": event.date,
                    "estimatedAmount": event.amount,
                    "frequency": event.frequency,
                    "state": event.state,
                    "account": self.account_name(event.account_id.as_deref()),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({ "throughDate": calendar::iso(horizon), "estimates": events }))
    }

    /// The month's plan, with the cash line's known cash; none while a cash balance is unknown.
    fn month_plan(&self) -> Result<Value, String> {
        let insights = self.insights()?;
        let mut plan = to_json(&insights.plan)?;
        plan["cash"] = json!((!insights.cash.cash_incomplete).then_some(insights.cash.cash));
        Ok(plan)
    }

    fn credit_cards(&self) -> Result<Value, String> {
        let credit = &self.insights()?.credit;
        Ok(json!({
            "utilizationPercent": credit.utilization,
            "balance": credit.balance,
            "limit": credit.limit,
            "cardsWithoutLimit": credit.cards_without_limit,
            "interestCharged": credit.interest_charged,
            "cards": credit.cards.iter().take(MAX_ROWS).map(|card| json!({
                "card": self.account_name(Some(&card.account_id)),
                "balance": card.balance,
                "limit": card.limit,
                "utilizationPercent": card.utilization,
                "statementCloses": card.closes_on,
                "interestCharged": card.interest_charged,
            })).collect::<Vec<_>>(),
        }))
    }

    fn tax_summary(&self) -> Result<Value, String> {
        let taxes = &self.insights()?.taxes;
        let year = taxes
            .years
            .first()
            .ok_or("No taxable investment activity is saved")?;
        let estimate = year.estimate.as_ref();
        Ok(json!({
            "year": year.year,
            "interest": year.interest,
            "dividends": year.dividends.total,
            "qualifiedDividends": year.dividends.qualified,
            "shortTermGains": year.realized.short_term,
            "longTermGains": year.realized.long_term,
            "washSaleDisallowed": year.realized.wash_disallowed,
            "estimatedTaxLow": estimate.map(|estimate| estimate.low),
            "estimatedTaxHigh": estimate.map(|estimate| estimate.high),
            "hasTaxProfile": taxes.has_profile,
            "partialYear": year.partial,
            "openWashSaleWindows": taxes.wash_windows.iter().take(MAX_ROWS).map(|window| json!({
                "ticker": window.ticker,
                "avoidBuyingThrough": window.until,
                "loss": window.loss,
            })).collect::<Vec<_>>(),
        }))
    }

    fn trips(&self, arguments: &Value) -> Result<Value, String> {
        let limit = arguments["limit"]
            .as_u64()
            .map_or(10, |limit| limit as usize)
            .clamp(1, MAX_ROWS);
        Ok(json!({
            "trips": self.insights()?.trips.trips.iter().take(limit).map(|trip| json!({
                "destination": trip.destination,
                "start": trip.start,
                "end": trip.end,
                "total": trip.total,
                "gettingThere": trip.getting_there,
                "staying": trip.staying,
                "onTheGround": trip.on_the_ground,
                "perDay": trip.per_day,
                "transactions": trip.transaction_ids.len(),
            })).collect::<Vec<_>>(),
        }))
    }

    fn subscriptions(&self) -> Result<Value, String> {
        let insights = self.insights()?;
        if insights.forecast_stale {
            return Err(STALE_FORECAST.into());
        }
        let subscriptions = &insights.subscriptions;
        Ok(json!({
            "monthlyTotal": subscriptions.monthly,
            "subscriptions": subscriptions.items.iter().take(MAX_ROWS).map(|item| json!({
                "name": item.title,
                "amount": item.amount,
                "frequency": item.frequency,
                "nextDate": item.next_date,
                "previousAmount": item.price_change.as_ref().map(|change| change.previous),
                "priceChangedOn": item.price_change.as_ref().map(|change| change.changed_on),
            })).collect::<Vec<_>>(),
        }))
    }

    fn dividend_income(&self) -> Result<Value, String> {
        let dividends = &self.insights()?.dividends;
        Ok(json!({
            "annualIncome": dividends.annual_income,
            // Payers whose shares an account doesn't report, so the income leaves them out.
            "uncountedTickers": dividends.uncounted,
            "upcoming": dividends.upcoming.iter().take(MAX_ROWS).map(|next| json!({
                "ticker": next.ticker,
                "exDate": next.dividend.ex_date,
                "payableDate": next.dividend.payable_date,
                "amount": next.dividend.amount,
            })).collect::<Vec<_>>(),
        }))
    }

    fn top_holdings(&self, arguments: &Value) -> Value {
        let limit = arguments["limit"]
            .as_u64()
            .map_or(10, |limit| limit as usize)
            .clamp(1, MAX_ROWS);
        // One row per security, its accounts' positions summed, so a ticker held in two
        // accounts is listed once at its whole value.
        let mut holdings = crate::insights::rollup::holding_totals(&self.view.snapshot.holdings);
        holdings.sort_by(|left, right| {
            right
                .value
                .unwrap_or(f64::MIN)
                .total_cmp(&left.value.unwrap_or(f64::MIN))
        });
        json!({
            "holdings": holdings.into_iter().take(limit).map(|holding| json!({
                "ticker": holding.ticker,
                "name": holding.name,
                "value": holding.value,
                "totalChangePercent": holding.total_change_pct,
                "accounts": holding
                    .accounts
                    .iter()
                    .map(|part| self.account_name(Some(&part.account_id)))
                    .collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::calendar::NamedZone;
    use crate::transaction_policy::Kind;

    /// The synthetic seed as read, with a name given to Checking, and its insights on request.
    fn view(insights: bool) -> View {
        let mut snapshot: crate::finance_contract::Snapshot =
            serde_json::from_str(include_str!("../../../src/data/seed.json")).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-08-31T21:42:00Z")
            .unwrap()
            .to_utc();
        let insights = insights.then(|| {
            crate::insights::derive(
                &mut snapshot,
                &crate::settings::FinanceSettings::default(),
                now,
                &NamedZone::Utc,
            )
            .unwrap()
        });
        View {
            snapshot,
            insights,
            account_names: BTreeMap::from([("chase".into(), "Everyday".into())]),
            spending_account_id: None,
        }
    }

    #[test]
    fn spending_someone_else_paid_for_is_yours_but_no_cash_left_your_accounts() {
        let query = |view: &View| {
            Ledger::new(view, chrono::NaiveDate::from_ymd_opt(2026, 8, 31).unwrap()).call(
                "cashFlow",
                &json!({"start": "2026-07-01", "end": "2026-07-31"}),
            )
        };
        let mut view = view(false);
        let before = query(&view);
        let spending = |value: &Value| value["spendingAfterReimbursements"].as_f64().unwrap();
        let net = |value: &Value| value["netCashFlow"].as_f64().unwrap();
        let mut purchase = view
            .snapshot
            .transactions
            .iter()
            .find(|transaction| {
                transaction.kind() == Some(Kind::Expense)
                    && transaction.posted_date().starts_with("2026-07")
            })
            .unwrap()
            .clone();
        purchase.id = "wallet:one".into();
        purchase.account_id = Some("wallet:apple-card".into());
        purchase.amount = -100.0;
        view.snapshot.transactions.push(purchase);
        let after = query(&view);
        assert!((spending(&after) - spending(&before) - 100.0).abs() < 0.001);
        assert!((net(&after) - net(&before)).abs() < 0.001);
    }

    #[test]
    fn tools_count_a_month_as_spending_does() {
        let mut view = view(false);
        let mut purchase = view
            .snapshot
            .transactions
            .iter()
            .find(|transaction| transaction.kind() == Some(Kind::Expense))
            .unwrap()
            .clone();
        purchase.id = "late-post".into();
        purchase.category = "Example Category".into();
        purchase.splits.clear();
        purchase.date = "2026-08-31".into();
        purchase.posted_on = Some("2026-09-02".into());
        purchase.amount = -70.0;
        view.snapshot.transactions.push(purchase);
        let ledger = Ledger::new(&view, NaiveDate::from_ymd_opt(2026, 9, 5).unwrap());
        let august = ledger.call(
            "spendingByCategory",
            &json!({ "start": "2026-08-01", "end": "2026-08-31" }),
        );
        let row = august["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["category"] == "Example Category")
            .cloned();
        assert_eq!(row.map(|row| row["spending"].clone()), Some(json!(70.0)));
        let found = ledger.call("searchTransactions", &json!({ "text": "", "limit": 25 }));
        assert!(found["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["date"] != "2026-09-02"));
    }

    #[test]
    fn queries_sum_classified_activity_in_cents_and_reject_bad_input() {
        let view = view(false);
        let today = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
        let ledger = Ledger::new(&view, today);
        // Without insights, the tools that quote them say so.
        assert!(ledger.call("creditCards", &json!({}))["error"].is_string());
        let spending = ledger.call(
            "spendingByCategory",
            &json!({ "start": "2026-07-01", "end": "2026-07-31" }),
        );
        let entertainment = spending["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["category"] == "Entertainment")
            .unwrap()
            .clone();
        assert_eq!(entertainment["spending"], 37.47);
        assert_eq!(entertainment["transactions"], 3);
        let flow = ledger.call(
            "cashFlow",
            &json!({ "start": "2026-07-01", "end": "2026-07-31" }),
        );
        assert_eq!(flow["income"], 4_821.75 * 3.0);
        let search = ledger.call(
            "searchTransactions",
            &json!({ "text": "netflix", "limit": 2 }),
        );
        assert_eq!(search["matches"], 3);
        assert_eq!(search["shown"], 2);
        // A category no transaction has is left out rather than finding nothing.
        let guessed = ledger.call(
            "searchTransactions",
            &json!({ "text": "netflix", "category": "Streaming Bonus" }),
        );
        assert_eq!(guessed["matches"], 3);
        assert_eq!(guessed["ignoredCategory"], "streaming bonus");
        assert!(search.get("ignoredCategory").is_none());
        // Without a start, the year before the end; today alone, with words, the last year.
        let ended = ledger.call(
            "searchTransactions",
            &json!({ "text": "netflix", "end": "2026-08-31" }),
        );
        assert_eq!(ended["matches"], 3);
        let today = ledger.call(
            "searchTransactions",
            &json!({ "text": "netflix", "start": "2026-08-31", "end": "2026-08-31" }),
        );
        assert_eq!(
            (today["matches"].as_u64(), today["searchedFrom"].as_str()),
            (Some(3), Some("2025-08-30"))
        );
        let day = ledger.call(
            "searchTransactions",
            &json!({ "start": "2026-08-12", "end": "2026-08-12" }),
        );
        assert!(day.get("searchedFrom").is_none());
        assert_eq!(search["transactions"][0]["date"], "2026-08-12");
        let accounts = ledger.call("listAccounts", &json!({}));
        assert!(accounts["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|account| account["name"] == "Everyday"));
        let history = ledger.call("merchantHistory", &json!({ "merchant": "netflix" }));
        assert_eq!(history["transactions"], 3);
        assert_eq!(history["netAmount"], -46.47);
        assert!(ledger.call("merchantHistory", &json!({}))["error"].is_string());
        assert!(ledger.call(
            "cashFlow",
            &json!({ "start": "2026-08-31", "end": "2026-08-01" })
        )["error"]
            .is_string());
        assert!(ledger.call("deleteEverything", &json!({}))["error"].is_string());
    }

    #[test]
    fn insight_tools_quote_native_results() {
        let view = view(true);
        let today = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
        let ledger = Ledger::new(&view, today);
        let cards = ledger.call("creditCards", &json!({}));
        assert_eq!(cards["cards"][1]["card"], "Freedom Unlimited");
        assert_eq!(cards["cards"][1]["utilizationPercent"], 30.67);
        let taxes = ledger.call("taxSummary", &json!({}));
        assert_eq!(
            (taxes["year"].as_i64(), taxes["interest"].as_f64()),
            (Some(2026), Some(18.42))
        );
        assert_eq!(taxes["openWashSaleWindows"][0]["ticker"], "AAPL");
        assert!(taxes["estimatedTaxHigh"].is_null());
        assert_eq!(
            ledger.call("trips", &json!({}))["trips"][0]["destination"],
            "Austin, TX"
        );
        let subscriptions = ledger.call("subscriptions", &json!({}));
        assert!(subscriptions["subscriptions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "Spotify" && item["previousAmount"] == -11.99));
        assert_eq!(
            ledger.call("dividendIncome", &json!({}))["upcoming"][0]["ticker"],
            "MSFT"
        );
    }
}
