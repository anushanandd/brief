//! Expected recurring activity: deterministic cadence detection over posted transactions.
//! Pending transactions are only unambiguous matches, never recurrence evidence; stale
//! snapshots and stale accounts produce no forecast rather than an invented one.
use std::{collections::HashMap, sync::LazyLock};

use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use serde::Serialize;
use ts_rs::TS;

use super::calendar;
use super::AccountView;
use crate::finance_contract::Transaction;
use crate::numeric::{minor_units, round2};
use crate::transaction_policy::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cadence {
    Weekly,
    Biweekly,
    SemiMonthly,
    Monthly,
    Quarterly,
    Annual,
}

const CADENCES: [Cadence; 6] = [
    Cadence::SemiMonthly,
    Cadence::Biweekly,
    Cadence::Weekly,
    Cadence::Monthly,
    Cadence::Quarterly,
    Cadence::Annual,
];

impl Cadence {
    fn label(self) -> &'static str {
        match self {
            Self::Weekly => "Weekly",
            Self::Biweekly => "Every two weeks",
            Self::SemiMonthly => "Twice monthly",
            Self::Monthly => "Monthly",
            Self::Quarterly => "Quarterly",
            Self::Annual => "Yearly",
        }
    }

    /// Occurrences in a year, for normalizing a series to a monthly cost.
    fn per_year(self) -> u32 {
        match self {
            Self::Weekly => 52,
            Self::Biweekly => 26,
            Self::SemiMonthly => 24,
            Self::Monthly => 12,
            Self::Quarterly => 4,
            Self::Annual => 1,
        }
    }

    fn months(self) -> i64 {
        match self {
            Self::Monthly => 1,
            Self::Quarterly => 3,
            _ => 12,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, TS, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Credit,
    Income,
    Payment,
    Subscription,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, TS, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum EventState {
    Expected,
    Pending,
    AwaitingPost,
    /// Due more than a week of business days ago with nothing posted or pending.
    Missed,
}

/// How long a missed occurrence is worth raising before the series is taken as ended.
pub const MISSED_DAYS: i64 = 45;
/// Business days a bill may post late before it is missed rather than awaiting its post.
const LATE_BUSINESS_DAYS: u32 = 5;

#[derive(Clone, Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedEvent {
    pub id: String,
    pub recurring_id: String,
    pub title: String,
    pub kind: EventKind,
    pub date: NaiveDate,
    pub amount: f64,
    pub amount_low: f64,
    pub amount_high: f64,
    pub frequency: &'static str,
    pub observations: usize,
    pub last_seen: NaiveDate,
    pub state: EventState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub matched_transaction_id: Option<String>,
    /// The latest posted transaction in the series, for its mark and account.
    pub source_transaction_id: String,
    /// Occurrences after `date` within the forecast horizon; not part of the contract.
    #[serde(skip)]
    pub later: Vec<NaiveDate>,
    /// Occurrences per year at the detected cadence; not part of the contract.
    #[serde(skip)]
    pub per_year: u32,
}

fn re(source: &str) -> Regex {
    Regex::new(source).expect("valid pattern")
}

static REFERENCE_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?-u:\b)(?:reference|ref|confirmation|transaction)\s*(?:number|no)?\s*:?\s*[a-z0-9-]{5,}(?-u:\b).*$",
    )
});
static MASKED_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?-u:\b)[x*]{3,}\d{2,}(?-u:\b)"));
static LONG_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"(?-u:\b)\d{5,}(?-u:\b)"));
static NON_ALPHANUMERIC: LazyLock<Regex> = LazyLock::new(|| re(r"[^a-z0-9]+"));
static PAYROLL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)payroll|paycheck|salary|direct deposit"));
static BANK_DEBIT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?-u:\b)ach(?-u:\b)|direct debit|rent|mortgage|loan|utility|utilities|electric|water|insurance",
    )
});
static BANKING_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?-u:\b)ach(?-u:\b)|direct deposit|automatic payment|autopay|bill payment|banking|income|loan payments|loan_payments|rent and utilities|rent_and_utilities",
    )
});
static DEBT_PAYMENT: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)loan payments?|credit card payment|card payment|autopay payment"));
static SUBSCRIPTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)subscription|streaming|membership|recurring"));
/// Never a subscription however fixed the amount: people, transfers, and household bills.
static NOT_SUBSCRIPTION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)transfer|payments to people|zelle|venmo|(?-u:\b)ach(?-u:\b)|direct debit|(?-u:\b)rent(?-u:\b)|rent and utilities|rent_and_utilities|mortgage|lease|housing|loan|(?-u:\b)tax(?-u:\b)|(?-u:\b)fees?(?-u:\b)",
    )
});
static VARIABLE_BILL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)utility|utilities|electric|water|internet|phone|insurance"));
static HABITUAL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)grocer|supermarket|food and drink|food_and_drink|restaurant|dining|coffee|gas station|fuel|rideshare|taxi|transit|general merchandise|general_merchandise|shopping|department store|retail",
    )
});

/// The hostname of a website value, without `www.`.
pub fn website_domain(value: &str) -> Option<String> {
    let rest = value.split_once("://").map_or(value, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return None;
    }
    let host = host.strip_prefix("www.").unwrap_or(&host);
    (!host.is_empty()).then(|| host.to_owned())
}

fn recurring_merchant(transaction: &Transaction) -> String {
    if let Some(domain) = transaction.website.as_deref().and_then(website_domain) {
        return format!("domain:{domain}");
    }
    let lower = transaction.merchant.to_lowercase();
    let text = REFERENCE_SUFFIX.replace(&lower, " ");
    let text = MASKED_NUMBER.replace_all(&text, " ");
    let text = LONG_NUMBER.replace_all(&text, " ");
    NON_ALPHANUMERIC.replace_all(&text, " ").trim().to_owned()
}

/// A stable series identity: account, direction, and merchant (or recognized benefit).
pub fn recurring_key(transaction: &Transaction) -> String {
    let benefit = transaction.benefit_credit.as_ref();
    let string = |value: &str| serde_json::to_string(value).expect("strings serialize");
    format!(
        "{{\"version\":3,\"account\":{},\"direction\":{},\"merchant\":{}}}",
        string(
            transaction
                .account_id
                .as_deref()
                .unwrap_or(&transaction.account)
        ),
        string(if transaction.amount < 0.0 {
            "out"
        } else {
            "in"
        }),
        string(&match benefit {
            Some((id, _)) => format!("card-benefit:{id}"),
            None => recurring_merchant(transaction),
        }),
    )
}

/// The upper middle of `values`: for an even count, an amount that was charged, not an average
/// of two.
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

fn median_day(values: &[u32]) -> u32 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

fn matches_cadence(left: NaiveDate, right: NaiveDate, cadence: Cadence) -> bool {
    let days = calendar::days_between(left, right);
    match cadence {
        Cadence::Weekly => (days - 7).abs() <= 2,
        Cadence::Biweekly => (days - 14).abs() <= 3,
        Cadence::SemiMonthly => (12..=19).contains(&days),
        // By days apart, so a debit that slips into the next month keeps its place.
        Cadence::Monthly => (26..=35).contains(&days),
        Cadence::Quarterly => (85..=98).contains(&days),
        Cadence::Annual => (355..=375).contains(&days),
    }
}

struct Anchors {
    first: u32,
    second: u32,
    end_of_month: bool,
}

fn semi_monthly_anchors(dates: &[NaiveDate]) -> Option<Anchors> {
    if dates.len() < 4 {
        return None;
    }
    let days = dates.iter().map(|date| date.day()).collect::<Vec<_>>();
    let groups = [
        days.iter().step_by(2).copied().collect::<Vec<_>>(),
        days.iter().skip(1).step_by(2).copied().collect::<Vec<_>>(),
    ];
    let anchors = [median_day(&groups[0]), median_day(&groups[1])];
    let first = anchors[0].min(anchors[1]);
    let second = anchors[0].max(anchors[1]);
    if second - first < 12
        || groups.iter().zip(anchors).any(|(group, anchor)| {
            group
                .iter()
                .any(|day| (*day as i64 - anchor as i64).abs() > 3)
        })
    {
        return None;
    }
    Some(Anchors {
        first,
        second,
        end_of_month: dates
            .iter()
            .filter(|date| (date.day() as i64 - second as i64).abs() <= 3)
            .all(|date| calendar::is_month_end(*date)),
    })
}

fn next_month_date(date: NaiveDate, months: i64, day: u32, end_of_month: bool) -> NaiveDate {
    let first = calendar::add_months_first(date, months);
    let last = calendar::month_end(first.year(), first.month()).day();
    first + Duration::days(if end_of_month { last } else { day.min(last) } as i64 - 1)
}

fn evidence(transaction: &Transaction, with_code: bool) -> String {
    format!(
        "{} {} {} {}{}",
        transaction.merchant,
        transaction.category,
        transaction.category_detail.as_deref().unwrap_or(""),
        transaction.description.as_deref().unwrap_or(""),
        if with_code {
            format!(" {}", transaction.transaction_code.as_deref().unwrap_or(""))
        } else {
            String::new()
        }
    )
}

/// A merchant charge of the same amount every month, quarter, or year reads as a
/// subscription even when the provider category doesn't say so.
/// Charges at one price throughout, or at one price and then, after a single change, at
/// another: a fixed charge that was repriced is still a fixed charge.
fn repriced_at(transactions: &[&Transaction]) -> Option<Option<usize>> {
    let amounts = transactions
        .iter()
        .map(|transaction| crate::numeric::minor_units(transaction.amount))
        .collect::<Vec<_>>();
    let changes = (1..amounts.len())
        .filter(|index| amounts[*index] != amounts[index - 1])
        .collect::<Vec<_>>();
    match changes.as_slice() {
        [] => Some(None),
        [index] => Some(Some(*index)),
        _ => None,
    }
}

fn fixed_charge(transactions: &[&Transaction], cadence: Cadence, traits: &Traits) -> bool {
    let Some(last) = transactions.last() else {
        return false;
    };
    matches!(
        cadence,
        Cadence::Monthly | Cadence::Quarterly | Cadence::Annual
    ) && last.amount < 0.0
        && last.kind() == Some(Kind::Expense)
        && !traits.variable_bill
        && !traits.habitual
        && !NOT_SUBSCRIPTION.is_match(&evidence(last, false))
        && repriced_at(transactions).is_some()
}

fn next_occurrence(dates: &[NaiveDate], cadence: Cadence, transaction: &Transaction) -> NaiveDate {
    let last = *dates.last().expect("a cadence has dates");
    let next = match cadence {
        Cadence::Weekly => last + Duration::days(7),
        Cadence::Biweekly => last + Duration::days(14),
        Cadence::SemiMonthly => {
            let anchors = semi_monthly_anchors(dates).expect("semi-monthly runs have anchors");
            if last.day() <= anchors.first + 3 {
                next_month_date(last, 0, anchors.second, anchors.end_of_month)
            } else {
                next_month_date(last, 1, anchors.first, false)
            }
        }
        _ => {
            let day = median_day(&dates.iter().map(|date| date.day()).collect::<Vec<_>>());
            let end_of_month = dates.iter().all(|date| calendar::is_month_end(*date));
            // A charge well before its usual day in its own month slipped there from the
            // month before, so the cycle counts from that one.
            let slipped =
                calendar::days_between(last, next_month_date(last, 0, day, end_of_month)) > 14;
            next_month_date(
                last,
                cadence.months() - i64::from(slipped),
                day,
                end_of_month,
            )
        }
    };
    let evidence = evidence(transaction, true);
    if PAYROLL.is_match(&evidence) {
        calendar::shift_to_business_day(next, -1)
    } else if BANK_DEBIT.is_match(&evidence) {
        calendar::shift_to_business_day(next, 1)
    } else {
        next
    }
}

struct Traits {
    benefit_credit: Option<(String, String)>,
    credit: bool,
    debt_payment: bool,
    income: bool,
    subscription: bool,
    variable_bill: bool,
    habitual: bool,
}

fn traits(transaction: &Transaction) -> Traits {
    let evidence = evidence(transaction, false);
    let kind = transaction.kind();
    let benefit_credit = transaction.benefit_credit.clone();
    let debt_payment = transaction.amount < 0.0
        && kind == Some(Kind::Transfer)
        && DEBT_PAYMENT.is_match(&evidence);
    Traits {
        credit: benefit_credit.is_some()
            || transaction
                .classification
                .as_ref()
                .is_some_and(|classification| classification.credit),
        benefit_credit,
        debt_payment,
        income: matches!(kind, Some(Kind::Income | Kind::Dividend | Kind::Interest)),
        subscription: SUBSCRIPTION.is_match(&evidence),
        variable_bill: debt_payment || VARIABLE_BILL.is_match(&evidence),
        habitual: HABITUAL.is_match(&format!(
            "{} {}",
            transaction.category,
            transaction.category_detail.as_deref().unwrap_or("")
        )),
    }
}

fn title(transaction: &Transaction, benefit_name: Option<&str>) -> String {
    if let Some(name) = benefit_name {
        return name.to_owned();
    }
    let description = transaction
        .description
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let banking = BANKING_TITLE.is_match(&format!(
        "{} {} {} {}",
        transaction.merchant,
        transaction.category,
        transaction.category_detail.as_deref().unwrap_or(""),
        transaction.transaction_code.as_deref().unwrap_or("")
    ));
    match (banking, description) {
        (true, Some(description)) => description.to_owned(),
        _ => transaction.merchant.clone(),
    }
}

fn amount_clusters<'a>(values: &[&'a Transaction]) -> Vec<Vec<&'a Transaction>> {
    let mut clusters: Vec<Vec<&Transaction>> = Vec::new();
    for transaction in values {
        let amount = transaction.amount.abs();
        let best = clusters
            .iter()
            .enumerate()
            .filter_map(|(index, entries)| {
                let typical = median(
                    &entries
                        .iter()
                        .map(|entry| entry.amount.abs())
                        .collect::<Vec<_>>(),
                );
                ((amount - typical).abs() <= 2f64.max(typical * 0.08))
                    .then_some((index, (amount - typical).abs()))
            })
            // The first of equally close clusters wins, like a stable sort.
            .fold(None, |best: Option<(usize, f64)>, candidate| match best {
                Some((_, distance)) if distance <= candidate.1 => best,
                _ => Some(candidate),
            });
        match best {
            Some((index, _)) => clusters[index].push(transaction),
            None => clusters.push(vec![transaction]),
        }
    }
    clusters
}

struct Run<'a> {
    cadence: Cadence,
    transactions: Vec<&'a Transaction>,
    dates: Vec<NaiveDate>,
}

fn cadence_for<'a>(values: &[&'a Transaction], strong_annual_evidence: bool) -> Option<Run<'a>> {
    // Cadence follows the charge date: a bank posts a month-end charge on the 30th one
    // month and the 1st the next, which would break the run or skip a cycle.
    let mut ordered = values
        .iter()
        .map(|transaction| (calendar::transaction_date(&transaction.date), *transaction))
        .collect::<Vec<_>>();
    ordered.sort_by_key(|(date, _)| *date);
    let dates = ordered
        .iter()
        .map(|(date, _)| *date)
        .collect::<Option<Vec<_>>>()?;
    let mut selected: Option<(Cadence, usize)> = None;
    let last = ordered.len().checked_sub(1)?;
    for cadence in CADENCES {
        let mut start = last;
        while start > 0 && matches_cadence(dates[start - 1], dates[start], cadence) {
            start -= 1;
        }
        let run = &dates[start..];
        let minimum = match cadence {
            Cadence::SemiMonthly => 4,
            Cadence::Annual => 2,
            _ => 3,
        };
        if run.len() < minimum || (cadence == Cadence::Annual && !strong_annual_evidence) {
            continue;
        }
        if cadence == Cadence::SemiMonthly && semi_monthly_anchors(run).is_none() {
            continue;
        }
        if selected.is_none_or(|(_, selected_start)| run.len() > ordered.len() - selected_start) {
            selected = Some((cadence, start));
        }
    }
    let (cadence, start) = selected?;
    Some(Run {
        cadence,
        transactions: ordered[start..]
            .iter()
            .map(|(_, transaction)| *transaction)
            .collect(),
        dates: dates[start..].to_vec(),
    })
}

fn date_of(transaction: &Transaction) -> Option<NaiveDate> {
    calendar::transaction_date(transaction.posted_date())
}

/// Whether a snapshot saved on the local day `saved` is too old to forecast from on `today`: an
/// old one can't establish that a missing payment has stopped, so what's ahead is unknown.
pub fn stale(saved: Option<NaiveDate>, today: NaiveDate) -> bool {
    saved.is_some_and(|saved| calendar::days_between(saved, today) > 3)
}

/// The recurring series in a history, grouped once so every horizon forecasts from them.
pub struct Series<'a> {
    today: NaiveDate,
    transactions: &'a [Transaction],
    /// Each transaction's `recurring_key`, in the same order.
    keys: Vec<String>,
    groups: Vec<Group<'a>>,
}

/// One series' current amount runs, each with the transactions its amount is judged from, and
/// its pending transactions.
struct Group<'a> {
    key: String,
    series: Vec<(Vec<&'a Transaction>, Vec<&'a Transaction>)>,
    pending: Vec<&'a Transaction>,
}

impl<'a> Series<'a> {
    pub fn new(
        transactions: &'a [Transaction],
        accounts: &[AccountView],
        saved: Option<NaiveDate>,
        today: NaiveDate,
    ) -> Self {
        let keys = transactions.iter().map(recurring_key).collect::<Vec<_>>();
        let groups = if stale(saved, today) {
            Vec::new()
        } else {
            recurring_groups(transactions, &keys)
                .into_iter()
                .filter_map(|(key, values)| {
                    let mut ordered = values
                        .iter()
                        .filter(|transaction| !transaction.pending)
                        .map(|transaction| (date_of(transaction), *transaction))
                        .collect::<Vec<_>>();
                    ordered.sort_by_key(|(date, _)| *date);
                    let ordered = ordered[ordered.len().saturating_sub(12)..]
                        .iter()
                        .map(|(_, transaction)| *transaction)
                        .collect::<Vec<_>>();
                    if !source_current(ordered.last()?, accounts, today) {
                        return None;
                    }
                    Some(Group {
                        key,
                        series: amount_series(&ordered),
                        pending: values
                            .iter()
                            .filter(|transaction| transaction.pending)
                            .copied()
                            .collect(),
                    })
                })
                .collect()
        };
        Self {
            today,
            transactions,
            keys,
            groups,
        }
    }

    /// The next occurrence of each series within 30 days.
    pub fn expected(&self) -> Vec<ExpectedEvent> {
        self.within(30)
    }

    /// Each series whose next occurrence falls within `horizon_days`, with the occurrences after
    /// it up to the same horizon in `later`.
    pub fn within(&self, horizon_days: i64) -> Vec<ExpectedEvent> {
        self.forecast(Horizon {
            today: self.today,
            horizon_days,
            missed: false,
        })
    }

    /// Series whose occurrence was due more than a week of business days ago, within the last
    /// `MISSED_DAYS`, with nothing posted or pending for it: a bill that didn't arrive, or
    /// income that didn't. Each is the series' forecast, in the `Missed` state.
    pub fn missed(&self) -> Vec<ExpectedEvent> {
        let mut events = self.forecast(Horizon {
            today: self.today,
            horizon_days: 0,
            missed: true,
        });
        // A pending charge that matches the forecast is arriving, not missed.
        events.retain(|event| event.state == EventState::Missed);
        events
    }

    fn forecast(&self, horizon: Horizon) -> Vec<ExpectedEvent> {
        let mut events = Vec::new();
        for group in &self.groups {
            events.extend(group.forecast(&horizon));
        }
        events.sort_by_key(|event| event.date);
        events
    }
}

impl Group<'_> {
    fn forecast(&self, horizon: &Horizon) -> Vec<ExpectedEvent> {
        let key = &self.key;
        let mut candidates = self
            .series
            .iter()
            .filter_map(|(series, amount_basis)| candidate(key, series, amount_basis, horizon))
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| {
            right
                .2
                .last_seen
                .cmp(&left.2.last_seen)
                .then_with(|| right.2.observations.cmp(&left.2.observations))
        });
        // Each transaction belongs to one forecast; the most recent, best-observed series wins,
        // whether or not its next charge is within the horizon.
        let mut used = std::collections::HashSet::new();
        let mut accepted = Vec::new();
        for (ids, within, event) in candidates {
            if ids.iter().any(|id| used.contains(id)) {
                continue;
            }
            used.extend(ids);
            if within {
                accepted.push(event);
            }
        }
        let single = accepted.len() == 1;
        let group_events = accepted
            .into_iter()
            .enumerate()
            .map(|(index, mut event)| {
                if !single {
                    event.id = format!("{key}:amount:{}:{index}", minor_units(event.amount.abs()));
                }
                event
            })
            .collect::<Vec<_>>();
        match_pending(group_events, &self.pending)
    }
}

/// What a forecast is made against: today, how far ahead to look, and whether it looks instead
/// for occurrences that were due and never came.
#[derive(Clone, Copy)]
struct Horizon {
    today: NaiveDate,
    horizon_days: i64,
    missed: bool,
}

/// Transactions grouped by recurring series, in the order each series first appears. Transfers
/// are left out unless they pay down debt.
fn recurring_groups<'a>(
    transactions: &'a [Transaction],
    keys: &[String],
) -> Vec<(String, Vec<&'a Transaction>)> {
    let mut order = Vec::<String>::new();
    let mut groups = HashMap::<String, Vec<&Transaction>>::new();
    for (transaction, key) in transactions.iter().zip(keys) {
        if (transaction.kind() == Some(Kind::Transfer) && !traits(transaction).debt_payment)
            || transaction.merchant.trim().is_empty()
        {
            continue;
        }
        let key = key.clone();
        groups
            .entry(key.clone())
            .or_insert_with(|| {
                order.push(key);
                Vec::new()
            })
            .push(transaction);
    }
    order
        .into_iter()
        .map(|key| {
            let values = groups.remove(&key).unwrap_or_default();
            (key, values)
        })
        .collect()
}

/// Whether the account behind a series was read recently enough that a missing payment means
/// something. A Plaid account never read has no say.
fn source_current(latest: &Transaction, accounts: &[AccountView], today: NaiveDate) -> bool {
    // The user doesn't pay this card, so a charge coming up on it is no cash of theirs.
    if latest.paid_by_someone_else() {
        return false;
    }
    let account = latest
        .account_id
        .as_deref()
        .and_then(|id| accounts.iter().find(|account| account.id == id));
    let source_updated_at = account.and_then(|account| {
        account
            .activity_as_of
            .as_deref()
            .or(account.balance_fetched_at.as_deref())
    });
    if latest
        .account_id
        .as_deref()
        .is_some_and(|id| id.starts_with("plaid:"))
        && source_updated_at.is_none()
    {
        return false;
    }
    !source_updated_at.is_some_and(|source| {
        source
            .get(..10)
            .and_then(|value| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
            .is_some_and(|date| calendar::days_between(date, today) > 3)
    })
}

/// The series a group may hold: one per amount cluster, or the whole group when its amounts
/// vary by nature, and each pair of clusters where one followed the other, as when a price
/// changed. Each comes with the transactions its amount is judged from.
fn amount_series<'a>(
    ordered: &[&'a Transaction],
) -> Vec<(Vec<&'a Transaction>, Vec<&'a Transaction>)> {
    let flexible_amounts = ordered.iter().all(|transaction| {
        let traits = traits(transaction);
        traits.income || traits.credit
    }) || ordered
        .iter()
        .any(|transaction| traits(transaction).variable_bill);
    let clusters = if flexible_amounts {
        vec![ordered.to_vec()]
    } else {
        amount_clusters(ordered)
    };
    let mut series = clusters
        .iter()
        .map(|cluster| (cluster.clone(), cluster.clone()))
        .collect::<Vec<_>>();
    // A single charge at a new price continues the older series when it lands on that series'
    // next step; once the old price charges again, the order check below drops the pair.
    let continues = |older: &[&Transaction], newer: &[&Transaction]| match newer {
        [first] => cadence_for(older, true).is_some_and(|run| {
            run.dates
                .last()
                .zip(calendar::transaction_date(&first.date))
                .is_some_and(|(last, date)| matches_cadence(*last, date, run.cadence))
        }),
        _ => newer.len() >= 2,
    };
    for (older_index, older) in clusters.iter().enumerate() {
        for (newer_index, newer) in clusters.iter().enumerate() {
            if older_index == newer_index
                || older.len() < 2
                || !continues(older, newer)
                || date_of(older[older.len() - 1]) >= date_of(newer[0])
            {
                continue;
            }
            series.push(([older.clone(), newer.clone()].concat(), newer.clone()));
        }
    }
    series
}

/// The forecast one series makes when it repeats on a cadence, with the transactions it
/// explains and whether its next charge falls within the horizon.
fn candidate(
    key: &str,
    transactions: &[&Transaction],
    amount_basis: &[&Transaction],
    horizon: &Horizon,
) -> Option<(Vec<String>, bool, ExpectedEvent)> {
    let (today, horizon_days) = (horizon.today, horizon.horizon_days);
    let latest = *transactions.last()?;
    let traits = traits(latest);
    if !traits.income && !traits.credit && traits.habitual && !traits.subscription {
        return None;
    }
    // Two payments to or from a person a year apart are a coincidence, not a yearly series;
    // a person's payments forecast only from a run of three or more, like monthly rent.
    let run = cadence_for(
        transactions,
        !super::people::person_to_person(latest)
            && (traits.income || traits.credit || traits.subscription || traits.variable_bill),
    )?;
    let last = *run.transactions.last()?;
    let last_seen = *run.dates.last()?;
    let expected = next_occurrence(&run.dates, run.cadence, last);
    // A late posting can be pending, but a missed occurrence never advances a cycle.
    let missed =
        expected < today && calendar::business_days_after(expected, today) > LATE_BUSINESS_DAYS;
    let within = if horizon.missed {
        missed && calendar::days_between(expected, today) <= MISSED_DAYS
    } else {
        calendar::days_between(today, expected) <= horizon_days && !missed
    };
    let mut later = Vec::new();
    let mut dates = run.dates.clone();
    dates.push(expected);
    // Bounded: a cadence advances at least a week per step.
    while later.len() < 60 {
        if run.cadence == Cadence::SemiMonthly && semi_monthly_anchors(&dates).is_none() {
            break;
        }
        let next = next_occurrence(&dates, run.cadence, last);
        if next <= dates[dates.len() - 1] || calendar::days_between(today, next) > horizon_days {
            break;
        }
        later.push(next);
        dates.push(next);
    }
    let amounts = run
        .transactions
        .iter()
        .map(|transaction| transaction.amount.abs())
        .collect::<Vec<_>>();
    let fixed = fixed_charge(&run.transactions, run.cadence, &traits);
    // A repriced fixed charge will next charge its new price.
    let typical = match repriced_at(&run.transactions).filter(|_| fixed) {
        Some(Some(_)) => last.amount.abs(),
        _ => median(
            &amount_basis
                .iter()
                .map(|transaction| transaction.amount.abs())
                .collect::<Vec<_>>(),
        ),
    };
    let ids = run
        .transactions
        .iter()
        .map(|transaction| transaction.id.clone())
        .collect::<Vec<_>>();
    Some((
        ids,
        within,
        ExpectedEvent {
            id: key.to_owned(),
            recurring_id: key.to_owned(),
            title: title(
                last,
                traits
                    .benefit_credit
                    .as_ref()
                    .map(|(_, name)| name.as_str()),
            ),
            kind: if traits.benefit_credit.is_some() {
                EventKind::Credit
            } else if traits.income {
                EventKind::Income
            } else if traits.subscription || fixed {
                EventKind::Subscription
            } else {
                EventKind::Payment
            },
            date: expected,
            amount: round2(if last.amount > 0.0 { typical } else { -typical }),
            amount_low: round2(amounts.iter().copied().fold(f64::INFINITY, f64::min)),
            amount_high: round2(amounts.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
            frequency: run.cadence.label(),
            observations: run.transactions.len(),
            last_seen,
            state: if missed {
                EventState::Missed
            } else if expected < today {
                EventState::AwaitingPost
            } else {
                EventState::Expected
            },
            account_id: last.account_id.clone(),
            matched_transaction_id: None,
            source_transaction_id: last.id.clone(),
            later,
            per_year: run.cadence.per_year(),
        },
    ))
}

/// A series is new while its first posting is this recent.
pub const NEW_SERIES_DAYS: i64 = 100;
/// The account must have history from at least this long before a series' first posting, or
/// the series may only be as old as the account's history and not new at all.
const NEW_SERIES_PRIOR_DAYS: i64 = 45;
/// A paycheck is worth raising while it is this recent.
pub const PAY_RECENT_DAYS: i64 = 35;
/// A paycheck's band needs this many earlier paychecks.
const PAY_HISTORY_MINIMUM: usize = 3;

/// A recurring series seen for the first time: every posting it has made is the run the
/// forecast found, the first of them is recent, and its account was read well before it.
#[derive(Clone, Debug, PartialEq)]
pub struct NewSeries {
    pub recurring_id: String,
    pub title: String,
    pub kind: EventKind,
    pub frequency: &'static str,
    pub account_id: Option<String>,
    /// The forecast's typical amount, signed.
    pub amount: f64,
    pub first_seen: NaiveDate,
    /// The latest posting, which marking reviewed dismisses.
    pub transaction_id: String,
    /// Every posting in the series, oldest first.
    pub evidence: Vec<String>,
    /// The rule of succession over the run: after `n` postings on cadence, the chance the
    /// next one follows is (n + 1) / (n + 2).
    pub confidence: f64,
}

/// A paycheck whose amount falls outside the range its series' earlier paychecks span.
#[derive(Clone, Debug, PartialEq)]
pub struct PayChange {
    pub recurring_id: String,
    pub title: String,
    pub account_id: Option<String>,
    pub amount: f64,
    /// The earlier paychecks' smallest and largest amounts.
    pub low: f64,
    pub high: f64,
    pub date: NaiveDate,
    pub transaction_id: String,
    /// The earlier paychecks, oldest first, then this one.
    pub evidence: Vec<String>,
    /// For `n` earlier amounts drawn alike, the chance another lands outside their range is
    /// 2 / (n + 1), so the confidence that this one differs is (n − 1) / (n + 1).
    pub confidence: f64,
}

impl<'a> Series<'a> {
    /// Posted transactions of each series a forecast names, oldest first.
    fn postings(
        &self,
        events: &[ExpectedEvent],
    ) -> HashMap<&str, Vec<(NaiveDate, &'a Transaction)>> {
        let wanted = events
            .iter()
            .map(|event| event.recurring_id.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut series = HashMap::<&str, Vec<(NaiveDate, &Transaction)>>::new();
        for (transaction, key) in self.transactions.iter().zip(&self.keys) {
            if transaction.pending || !wanted.contains(key.as_str()) {
                continue;
            }
            if let Some(date) = date_of(transaction) {
                series.entry(key).or_default().push((date, transaction));
            }
        }
        for postings in series.values_mut() {
            postings.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.id.cmp(&right.1.id)));
        }
        series
    }

    /// Series in `events` (the forecast) that began within `NEW_SERIES_DAYS`. A card credit
    /// is a benefit, not a commitment, so it never counts.
    pub fn new_series(&self, events: &[ExpectedEvent]) -> Vec<NewSeries> {
        new_series(self.transactions, self.postings(events), events, self.today)
    }

    /// Paychecks in the last `PAY_RECENT_DAYS` outside their series' band: below the smallest
    /// or above the largest of up to eleven earlier paychecks by more than a dollar and 1% of
    /// their median, so rounding and a cent of tax drift never count. Only wages count;
    /// interest and dividends vary by nature.
    pub fn pay_changes(&self, events: &[ExpectedEvent]) -> Vec<PayChange> {
        pay_changes(self.postings(events), events, self.today)
    }
}

fn new_series(
    transactions: &[Transaction],
    postings: HashMap<&str, Vec<(NaiveDate, &Transaction)>>,
    events: &[ExpectedEvent],
    today: NaiveDate,
) -> Vec<NewSeries> {
    // Each account's first posted day, so a series as old as the history isn't new.
    let mut first_by_account = HashMap::<&str, NaiveDate>::new();
    for transaction in transactions
        .iter()
        .filter(|transaction| !transaction.pending)
    {
        if let (Some(account), Some(date)) =
            (transaction.account_id.as_deref(), date_of(transaction))
        {
            let first = first_by_account.entry(account).or_insert(date);
            *first = (*first).min(date);
        }
    }
    let mut found = events
        .iter()
        .filter(|event| event.kind != EventKind::Credit)
        .filter_map(|event| {
            let series = postings.get(event.recurring_id.as_str())?;
            let (first_seen, _) = *series.first()?;
            let (_, latest) = *series.last()?;
            let account = event.account_id.as_deref()?;
            let read_before = first_by_account.get(account).is_some_and(|first| {
                calendar::days_between(*first, first_seen) >= NEW_SERIES_PRIOR_DAYS
            });
            let n = series.len();
            (n == event.observations
                && read_before
                && calendar::days_between(first_seen, today) <= NEW_SERIES_DAYS)
                .then(|| NewSeries {
                    recurring_id: event.recurring_id.clone(),
                    title: event.title.clone(),
                    kind: event.kind,
                    frequency: event.frequency,
                    account_id: event.account_id.clone(),
                    amount: event.amount,
                    first_seen,
                    transaction_id: latest.id.clone(),
                    evidence: series
                        .iter()
                        .map(|(_, posting)| posting.id.clone())
                        .collect(),
                    confidence: (n as f64 + 1.0) / (n as f64 + 2.0),
                })
        })
        .collect::<Vec<_>>();
    found.sort_by(|left, right| {
        right
            .first_seen
            .cmp(&left.first_seen)
            .then(left.recurring_id.cmp(&right.recurring_id))
    });
    found.dedup_by(|left, right| left.recurring_id == right.recurring_id);
    found
}

fn pay_changes(
    postings: HashMap<&str, Vec<(NaiveDate, &Transaction)>>,
    events: &[ExpectedEvent],
    today: NaiveDate,
) -> Vec<PayChange> {
    let mut found = events
        .iter()
        .filter(|event| event.kind == EventKind::Income && event.amount > 0.0)
        .filter_map(|event| {
            let series = postings.get(event.recurring_id.as_str())?;
            let series = &series[series.len().saturating_sub(12)..];
            let (&(date, latest), earlier) = series.split_last()?;
            if latest.kind() != Some(Kind::Income)
                || latest.amount <= 0.0
                || earlier.len() < PAY_HISTORY_MINIMUM
                || calendar::days_between(date, today) > PAY_RECENT_DAYS
            {
                return None;
            }
            let mut cents = earlier
                .iter()
                .map(|(_, posting)| crate::numeric::minor_units(posting.amount))
                .collect::<Vec<_>>();
            let (low, high) = (*cents.iter().min()?, *cents.iter().max()?);
            let usual = crate::numeric::median_i64(&mut cents)?;
            let tolerance = (usual.abs() / 100).max(100);
            let amount = crate::numeric::minor_units(latest.amount);
            if amount >= low - tolerance && amount <= high + tolerance {
                return None;
            }
            let n = earlier.len() as f64;
            Some(PayChange {
                recurring_id: event.recurring_id.clone(),
                title: event.title.clone(),
                account_id: latest.account_id.clone(),
                amount: crate::numeric::from_minor(amount),
                low: crate::numeric::from_minor(low),
                high: crate::numeric::from_minor(high),
                date,
                transaction_id: latest.id.clone(),
                evidence: series
                    .iter()
                    .map(|(_, posting)| posting.id.clone())
                    .collect(),
                confidence: (n - 1.0) / (n + 1.0),
            })
        })
        .collect::<Vec<_>>();
    found.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then(left.recurring_id.cmp(&right.recurring_id))
    });
    found.dedup_by(|left, right| left.recurring_id == right.recurring_id);
    found
}

/// Forecasts with the pending transaction each awaits, when exactly one matches it and no other
/// forecast in the group claims it.
fn match_pending(events: Vec<ExpectedEvent>, pending: &[&Transaction]) -> Vec<ExpectedEvent> {
    let matches = events
        .iter()
        .map(|event| {
            pending
                .iter()
                .filter(|transaction| {
                    let Some(date) = date_of(transaction) else {
                        return false;
                    };
                    let amount = transaction.amount.abs();
                    let tolerance = 5f64.max(event.amount.abs() * 0.25);
                    calendar::days_between(event.date, date).abs() <= 5
                        && amount >= event.amount_low - tolerance
                        && amount <= event.amount_high + tolerance
                })
                .copied()
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    events
        .into_iter()
        .enumerate()
        .map(|(index, mut event)| {
            let matched = (matches[index].len() == 1).then(|| matches[index][0]);
            let unambiguous = matched.filter(|matched| {
                matches.iter().enumerate().all(|(other, candidates)| {
                    other == index
                        || !candidates
                            .iter()
                            .any(|candidate| candidate.id == matched.id)
                })
            });
            if let Some(matched) = unambiguous {
                event.amount = round2(matched.amount);
                event.state = EventState::Pending;
                event.matched_transaction_id = Some(matched.id.clone());
            }
            event
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn website_domains_ignore_scheme_port_credentials_and_www() {
        assert_eq!(
            website_domain("https://www.Example.com:8443/path").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            website_domain("user@shop.example").as_deref(),
            Some("shop.example")
        );
        assert_eq!(website_domain("not a host"), None);
    }
}
